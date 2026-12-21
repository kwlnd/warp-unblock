use crate::platform::{self, Job, Process};
use crate::{strategies, vless::Vless};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};

const STAGES: usize = 5;

#[derive(Debug)]
struct WarpTimeout(Duration);

impl std::fmt::Display for WarpTimeout {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(
            f,
            "WARP не ответил за {} с. Попробуйте другую стратегию.",
            self.0.as_secs_f32()
        )
    }
}
impl std::error::Error for WarpTimeout {}

#[derive(Debug, PartialEq)]
enum TunFailure {
    AddressInUse,
    Other,
}

impl std::fmt::Display for TunFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Self::AddressInUse => {
                "TUN address already in use. Check other VPN clients and mihomo.log."
            }
            Self::Other => "Failed to start the TUN interface. See mihomo.log.",
        })
    }
}
impl std::error::Error for TunFailure {}

// A successful proxy delay does not prove that the local TUN listener started.
// Both launchers append to the log. Never attribute a previous process's error
// to this attempt or require a particular success message or logging level.
fn tun_failure_since(path: &Path, offset: u64) -> Option<TunFailure> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = fs::File::open(path).ok()?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = Vec::new();
    file.take(1024 * 1024).read_to_end(&mut bytes).ok()?;
    let mut conflict = None;
    for line in String::from_utf8_lossy(&bytes).lines() {
        if line.contains("Start TUN listening error") {
            let lower = line.to_ascii_lowercase();
            if lower.contains("already exists")
                || lower.contains("file exists")
                || lower.contains("address already in use")
            {
                conflict = Some(TunFailure::AddressInUse);
            } else {
                return Some(TunFailure::Other);
            }
        }
    }
    conflict
}

fn retryable_startup_error(error: &anyhow::Error) -> bool {
    error.is::<WarpTimeout>()
        || error.downcast_ref::<TunFailure>() == Some(&TunFailure::AddressInUse)
}

// Only a timed-out WARP request is evidence against a profile. A local
// startup error or cancellation must leave its reliability history untouched.
fn measured_delay(result: Result<u64>) -> Result<Option<u64>> {
    match result {
        Ok(ms) => Ok(Some(ms)),
        Err(error) if error.is::<WarpTimeout>() => Ok(None),
        Err(error) => Err(error),
    }
}

fn error_reason(error: &anyhow::Error) -> String {
    if let Some(timeout) = error.downcast_ref::<WarpTimeout>() {
        format!("WARP timed out after {} s", timeout.0.as_secs_f32())
    } else if let Some(request) = error.downcast_ref::<reqwest::Error>() {
        if let Some(status) = request.status() {
            format!("HTTP {status}")
        } else if request.is_timeout() {
            "Request timed out".into()
        } else if request.is_connect() {
            "Connection failed".into()
        } else {
            "HTTP request failed".into()
        }
    } else if let Some(io) = error.downcast_ref::<std::io::Error>() {
        if error.chain().nth(1).is_some() {
            format!("{} ({:?})", error, io.kind())
        } else {
            format!("I/O error ({:?})", io.kind())
        }
    } else {
        error.to_string()
    }
}

const READY_TIMEOUT: Duration = Duration::from_secs(3);
const STARTUP_READY_TIMEOUT: Duration = Duration::from_secs(8);
// Keep the first core alive long enough for WireGuard's own handshake retry.
const STARTUP_BUDGET: Duration = Duration::from_secs(10);
const CONNECT_BUDGET: Duration = Duration::from_secs(5);
const PROBE_TARGETS: [&str; 2] = [
    "https://www.gstatic.com/generate_204",
    // The second target works independently of the first host's DNS resolution.
    "https://1.1.1.1/cdn-cgi/trace",
];
// This total is shared by two HTTPS targets. At 1.5 s the first cold
// handshake had only 700 ms and the second one had even less.
const PICK_BUDGET_MIN: Duration = Duration::from_secs(3);

/// Scale the probe window on slower networks using the best historical mean.
pub fn pick_budget(root: &Path) -> Duration {
    let fastest = crate::features::stats(root)
        .values()
        .filter(|s| s.successes > 0)
        .map(|s| s.total_ms / s.successes)
        .min();
    match fastest {
        Some(ms) => {
            Duration::from_millis(ms.saturating_mul(5) / 2).clamp(PICK_BUDGET_MIN, CONNECT_BUDGET)
        }
        None => PICK_BUDGET_MIN,
    }
}

// The controller can answer /version before the file-backed WARP group is populated.
// Keep startup time separate from the time allowed for traffic through WireGuard.
fn probe_delay(
    port: u16,
    ready: Duration,
    budget: Duration,
    check: impl Fn() -> Result<()>,
) -> Result<u64> {
    let client = reqwest::blocking::Client::builder().no_proxy().build()?;
    let group = format!("http://127.0.0.1:{port}/proxies/WARP");
    let ready_deadline = Instant::now() + ready;
    loop {
        check()?;
        let remaining = ready_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!(
                "mihomo WARP group unavailable after {} s. See mihomo.log",
                ready.as_secs_f32()
            );
        }
        let up = client
            .get(&group)
            .timeout(remaining.min(Duration::from_millis(300)))
            .send()
            .and_then(|r| r.error_for_status()?.json::<serde_json::Value>())
            .is_ok_and(|v| {
                v["all"]
                    .as_array()
                    .is_some_and(|members| members.iter().any(|name| name == "WARP-WG"))
            });
        if up {
            break;
        }
        thread::sleep(
            Duration::from_millis(50).min(ready_deadline.saturating_duration_since(Instant::now())),
        );
    }
    let deadline = Instant::now() + budget;
    // Leave room for another target even in the short automatic search window.
    let per_request = (budget / 2).min(Duration::from_secs(2));
    for url in PROBE_TARGETS.into_iter().cycle() {
        check()?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let request_budget = per_request.min(remaining);
        let kernel_ms = request_budget
            .as_millis()
            .saturating_sub(50)
            .max(1)
            .to_string();
        let response = client
            .get(format!("{group}/delay"))
            .timeout(request_budget)
            .query(&[
                ("timeout", kernel_ms.as_str()),
                ("url", url),
                (
                    "expected",
                    if url == PROBE_TARGETS[0] {
                        "204"
                    } else {
                        "200"
                    },
                ),
            ])
            .send();
        check()?;
        if let Ok(response) = response {
            if response.status().is_client_error()
                && response.status() != reqwest::StatusCode::REQUEST_TIMEOUT
            {
                response.error_for_status_ref()?;
            }
            if response.status().is_success() {
                if let Ok(value) = response.json::<serde_json::Value>() {
                    if Instant::now() < deadline {
                        if let Some(delay) = value["delay"].as_u64().filter(|d| *d > 0) {
                            check()?;
                            return Ok(delay);
                        }
                    }
                }
            }
        }
        thread::sleep(
            Duration::from_millis(100).min(deadline.saturating_duration_since(Instant::now())),
        );
    }
    Err(WarpTimeout(budget).into())
}

/// Пишет data/mihomo/warp.yaml для профиля без PowerShell, если аккаунт и reserved уже есть.
/// false — нужен warp.ps1 (регистрация аккаунта или первое получение reserved).
fn write_profile(root: &Path, profile: &strategies::Strategy) -> Result<bool> {
    write_profile_with(root, profile, true)
}

/// `reserved_required = false` — писать профиль и без reserved (WARP обычно работает и так).
fn write_profile_with(
    root: &Path,
    profile: &strategies::Strategy,
    reserved_required: bool,
) -> Result<bool> {
    let warp = root.join("data/warp");
    let Ok(conf) = fs::read_to_string(warp.join("wgcf-profile.conf")) else {
        return Ok(false);
    };
    if !warp.join("wgcf-account.toml").is_file() {
        return Ok(false);
    }
    let field = |name: &str| -> Option<String> {
        conf.lines()
            .filter_map(|line| line.split_once('='))
            .find(|(key, _)| key.trim() == name)
            .map(|(_, value)| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let (Some(private), Some(public), Some(addresses)) =
        (field("PrivateKey"), field("PublicKey"), field("Address"))
    else {
        return Ok(false);
    };
    let pick = |v6: bool| {
        addresses
            .split(',')
            .map(|a| a.trim().split('/').next().unwrap_or("").to_owned())
            .find(|a| a.contains(':') == v6 && !a.is_empty())
    };
    let (Some(ipv4), Some(ipv6)) = (pick(false), pick(true)) else {
        return Ok(false);
    };
    let bytes: Vec<u8> = fs::read_to_string(warp.join("reserved.txt"))
        .ok()
        .and_then(|text| serde_json::from_str(text.trim()).ok())
        .unwrap_or_default();
    if bytes.len() != 3 && reserved_required {
        return Ok(false);
    }
    let mut lines = vec![
        "# Сгенерировано WarpUnblock из data/warp/wgcf-profile.conf, пересоздаётся при каждом запуске."
            .to_owned(),
        "proxies:".into(),
        "  - name: WARP-WG".into(),
        "    type: wireguard".into(),
        format!("    server: {}", profile.endpoint),
        format!("    port: {}", profile.port),
        format!("    ip: {ipv4}"),
        format!("    ipv6: {ipv6}"),
        format!("    private-key: {private}"),
        format!("    public-key: {public}"),
        "    mtu: 1280".into(),
        "    udp: true".into(),
        "    amnezia-wg-option:".into(),
        format!("      jc: {}", profile.jc),
        format!("      jmin: {}", profile.jmin),
        format!("      jmax: {}", profile.jmax),
    ];
    if bytes.len() == 3 {
        lines.push(format!(
            "    reserved: [{}, {}, {}]",
            bytes[0], bytes[1], bytes[2]
        ));
    }
    lines.push(String::new());
    fs::create_dir_all(root.join("data/mihomo"))?;
    write_private(
        &root.join("data/mihomo/warp.yaml"),
        lines.join("\n").as_bytes(),
    )?;
    Ok(true)
}

/// Значение ключа из wgcf-account.toml: `key = 'value'`.
#[cfg(unix)]
fn toml_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| value.trim().trim_matches(['\'', '"']).to_owned())
    })
}

/// 3 байта client_id (reserved) из API Cloudflare: с ними WARP отвечает надёжнее.
#[cfg(unix)]
fn fetch_reserved(account: &str) -> Result<String> {
    use base64::Engine;
    let device = toml_value(account, "device_id").context("Account is missing device_id")?;
    let token = toml_value(account, "access_token").context("Account is missing access_token")?;
    let value: serde_json::Value = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()?
        .get(format!(
            "https://api.cloudflareclient.com/v0a1922/reg/{device}"
        ))
        .header("Authorization", format!("Bearer {token}"))
        .header("CF-Client-Version", "a-6.3-1922")
        .header("User-Agent", "okhttp/3.12.1")
        .send()?
        .error_for_status()?
        .json()?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(
        value["config"]["client_id"]
            .as_str()
            .context("Missing client_id")?,
    )?;
    if bytes.len() < 3 {
        bail!("client_id is shorter than 3 bytes");
    }
    Ok(format!("[{}, {}, {}]", bytes[0], bytes[1], bytes[2]))
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    pub strategy: usize,
    pub custom_args: String,
    pub custom: bool,
    /// Запускать вместе с Windows: тихо, в трей, с автоподключением.
    #[serde(default)]
    pub autostart: bool,
    /// Крестик сворачивает в трей, а не закрывает приложение.
    #[serde(default = "yes")]
    pub close_to_tray: bool,
    /// «Ренат мод»: радужная кнопка и картинка на фоне (data/renat.png).
    #[serde(default)]
    pub renat: bool,
    /// Проверять обновления при запуске и предлагать установку.
    #[serde(default = "yes")]
    pub check_updates: bool,
    /// Версия, которую пользователь попросил не предлагать.
    #[serde(default)]
    pub skip_version: String,
    /// Тема интерфейса: system, light или dark.
    #[serde(default = "system_theme")]
    pub theme: String,
    /// WARP перестал отвечать — подобрать другой профиль и переподключиться самому.
    #[serde(default = "yes")]
    pub auto_switch: bool,
    /// Рабочий адрес WARP из пула каталога («ip:порт»), найденный подбором.
    #[serde(default)]
    pub endpoint: String,
    /// VLESS URI for services restricted by the user's region.
    #[serde(default)]
    pub ai_vless: String,
    /// User-facing names for newline-separated VLESS sources.
    #[serde(default)]
    pub ai_vless_names: String,
    /// First-run acknowledgement for the regional restriction warning.
    #[serde(default)]
    pub disclaimer_ack: bool,
    /// Pending first connection and starting offset for the next endpoint sweep.
    /// Older settings do not opt into an automatic rescan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_pick_offset: Option<usize>,
}
fn system_theme() -> String {
    "system".into()
}
fn yes() -> bool {
    true
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            strategy: 0,
            custom_args: String::new(),
            custom: false,
            autostart: false,
            close_to_tray: true,
            renat: false,
            check_updates: true,
            skip_version: String::new(),
            theme: system_theme(),
            auto_switch: true,
            endpoint: String::new(),
            ai_vless: String::new(),
            ai_vless_names: String::new(),
            disclaimer_ack: false,
            first_pick_offset: None,
        }
    }
}
impl Settings {
    pub fn load(root: &Path) -> Self {
        fs::read(root.join("data/settings.json"))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, root: &Path) -> Result<()> {
        fs::create_dir_all(root.join("data"))?;
        let path = root.join("data/settings.json");
        write_private(&path, &serde_json::to_vec_pretty(self)?)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Search {
    FirstWorking,
    Best,
    FirstConnection,
}

pub enum Command {
    Start(Settings),
    Test(Settings),
    Auto(Settings),
    Best(Settings),
    Check,
    Stop,
    Shutdown,
}
pub enum Event {
    ProfileTest(usize, Option<u64>),
    FirstPickOffset(usize),
    Log(String),
    VlessWarning(Option<String>),
    State {
        busy: bool,
        running: bool,
        status: String,
    },
    Check(usize, String, bool),
    /// Подбор выбрал профиль и адрес из пула.
    Selected(usize, String),
    /// Этап одной проверки/подключения: (сделано, всего, название).
    Stage(usize, usize, String),
    /// Автоподбор: (пройдено, всего, не прошло). None — подбор не идёт.
    Batch(Option<(usize, usize, usize)>),
}

pub struct Worker {
    pub tx: mpsc::Sender<Command>,
    pub rx: mpsc::Receiver<Event>,
    pub cancel: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}
impl Worker {
    pub fn new(root: PathBuf) -> Self {
        let (tx, commands) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let handle = thread::spawn(move || {
            let mut engine = Engine {
                root,
                events,
                cancel: stop,
                job: None,
                children: Vec::new(),
                profile_prepared: false,
                vless: None,
                running: false,
            };
            let mut last_health = Instant::now();
            // Сколько проверок подряд WARP не ответил.
            let mut failures = 0u32;
            loop {
                engine.poll_vless_check();
                match commands.recv_timeout(Duration::from_secs(1)) {
                    Ok(Command::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Ok(Command::Stop) => {
                        engine.stop();
                        // A queued search must not clear a Stop sent just after it.
                        engine.cancel.store(false, Ordering::Relaxed);
                        engine.state(false, "Отключено");
                    }
                    Ok(Command::Start(settings))
                    | Ok(Command::Test(settings))
                    | Ok(Command::Auto(settings))
                    | Ok(Command::Best(settings))
                        if engine.running
                            || crate::features::FILES_BUSY.load(Ordering::Acquire) =>
                    {
                        let _ = settings;
                        engine.log("[engine] Busy. Stop the active connection first.");
                    }
                    Ok(command) => {
                        if engine.cancelled().is_err() {
                            continue;
                        }
                        engine.profile_prepared = false;
                        engine.state(true, "Проверяю…");
                        let result = match command {
                            Command::Start(settings) => engine.start(settings, false),
                            Command::Test(settings) => engine.start(settings, true),
                            Command::Auto(settings) => engine.auto_select(settings, false),
                            Command::Best(settings) => engine.auto_select(settings, true),
                            Command::Check => engine.check(),
                            _ => unreachable!(),
                        };
                        last_health = Instant::now();
                        failures = 0;
                        if let Err(error) = result {
                            engine.log(&format!("[engine] {}", error_reason(&error)));
                            // A failed health check must not tear down a working TUN.
                            if engine.cancel.load(Ordering::Relaxed) {
                                engine.stop();
                            }
                            engine.state(
                                false,
                                if engine.running {
                                    "Требуется внимание"
                                } else if let Some(failure) = error.downcast_ref::<TunFailure>() {
                                    match failure {
                                        TunFailure::AddressInUse => {
                                            "Адрес TUN занят. Проверьте другие VPN"
                                        }
                                        TunFailure::Other => {
                                            "Не удалось запустить TUN · см. журнал"
                                        }
                                    }
                                } else if error.is::<WarpTimeout>() {
                                    "Не удалось подтвердить связь с WARP"
                                } else {
                                    "Отключено · см. журнал"
                                },
                            );
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if engine.running
                            && engine
                                .children
                                .iter()
                                .any(|child| !matches!(child.exit_code(), Ok(None)))
                        {
                            engine.log("[engine] Component exited. Connection stopped.");
                            engine.stop();
                            engine.state(false, "Компонент завершился");
                        } else if engine.running && last_health.elapsed() >= Duration::from_secs(30)
                        {
                            last_health = Instant::now();
                            if engine.refresh_health() {
                                failures = 0;
                            } else {
                                failures += 1;
                                // Один промах бывает от сети; второй проверяем уже через 10 с.
                                last_health -= Duration::from_secs(20);
                                let settings = Settings::load(&engine.root);
                                if failures >= 2 && settings.auto_switch && !settings.custom {
                                    failures = 0;
                                    if let Err(error) = engine.switch_profile(settings) {
                                        engine.log(&format!(
                                            "[warp] Auto-switch failed: {}",
                                            error_reason(&error)
                                        ));
                                        engine.stop();
                                        engine.state(false, "Отключено · см. журнал");
                                    }
                                    last_health = Instant::now();
                                }
                            }
                        }
                    }
                }
            }
            engine.stop();
        });
        Self {
            tx,
            rx,
            cancel,
            handle: Some(handle),
        }
    }
    pub fn send(&self, command: Command) {
        self.handle().send(command);
    }
    /// Дешёвая копия для потоков трея: отправка команд без владения воркером.
    pub fn handle(&self) -> Handle {
        Handle {
            tx: self.tx.clone(),
            cancel: self.cancel.clone(),
        }
    }
}
#[derive(Clone)]
pub struct Handle {
    tx: mpsc::Sender<Command>,
    cancel: Arc<AtomicBool>,
}
impl Handle {
    pub fn send(&self, command: Command) {
        if matches!(&command, Command::Start(settings) if !settings.disclaimer_ack) {
            // A tray click cannot bypass first-run consent.
            platform::show_main_window(true);
            return;
        }
        if crate::features::FILES_BUSY.load(Ordering::Acquire)
            && matches!(
                command,
                Command::Start(_) | Command::Test(_) | Command::Auto(_) | Command::Best(_)
            )
        {
            return;
        }
        if matches!(command, Command::Stop | Command::Shutdown) {
            self.cancel.store(true, Ordering::Relaxed);
        }
        let _ = self.tx.send(command);
    }
}
// Keep all process ownership inside the worker, including shutdown.
impl Drop for Worker {
    fn drop(&mut self) {
        self.send(Command::Shutdown);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[derive(Default)]
struct VlessHealth {
    skipped: usize,
    online: Option<bool>,
    check: Option<mpsc::Receiver<Option<u64>>>,
}

struct Engine {
    root: PathBuf,
    events: mpsc::Sender<Event>,
    cancel: Arc<AtomicBool>,
    job: Option<Job>,
    children: Vec<Process>,
    profile_prepared: bool,
    vless: Option<VlessHealth>,
    running: bool,
}

pub(crate) fn append_log(root: &Path, text: &str) {
    let dir = root.join("data/logs");
    if fs::create_dir_all(&dir).is_ok() {
        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("launcher.log"))
        {
            // Write a complete record at once, including its line terminator.
            let mut line = text.replace(['\n', '\r'], " ");
            line.push('\n');
            let _ = file.write_all(line.as_bytes());
        }
    }
}

impl Engine {
    fn log(&self, text: &str) {
        append_log(&self.root, text);
        let _ = self
            .events
            .send(Event::Log(text.replace(['\n', '\r'], " ")));
    }
    fn state(&self, busy: bool, status: &str) {
        let _ = self.events.send(Event::State {
            busy,
            running: self.running,
            status: status.to_owned(),
        });
    }
    fn stage(&self, done: usize, text: &str) {
        let _ = self
            .events
            .send(Event::Stage(done, STAGES, text.to_owned()));
    }
    fn item(&self, index: usize, text: &str, ok: bool) {
        let _ = self.events.send(Event::Check(index, text.to_owned(), ok));
    }
    fn cancelled(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            bail!("Cancelled");
        }
        Ok(())
    }
    fn pause(&self, duration: Duration) -> Result<()> {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            self.cancelled()?;
            thread::sleep(
                Duration::from_millis(100).min(deadline.saturating_duration_since(Instant::now())),
            );
        }
        self.cancelled()
    }
    fn job(&mut self) -> Result<&Job> {
        if self.job.is_none() {
            self.job = Some(Job::new().context("Failed to create process group")?);
        }
        Ok(self.job.as_ref().unwrap())
    }
    fn launch(&mut self, relative: &str, args: &[String], log_name: &str) -> Result<Process> {
        let cwd = self.root.clone();
        self.launch_at(relative, args, &cwd, log_name)
    }
    fn launch_at(
        &mut self,
        relative: &str,
        args: &[String],
        cwd: &Path,
        log_name: &str,
    ) -> Result<Process> {
        self.job()?;
        Process::spawn(
            self.job.as_ref().unwrap(),
            &self.root.join(relative),
            args,
            cwd,
            &self.root.join(format!("data/logs/{log_name}")),
            &self.root.join("app/config/lists"),
            needs_root(relative, args),
        )
        .with_context(|| format!("Failed to start {relative}"))
    }
    fn wait(&self, process: Process, timeout: Duration) -> Result<()> {
        let start = Instant::now();
        loop {
            self.cancelled()?;
            if let Some(code) = process.exit_code()? {
                if code != 0 {
                    bail!("Component exited with code {code}. See data/logs.");
                }
                return Ok(());
            }
            if start.elapsed() > timeout {
                bail!("Component timed out");
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    #[cfg(windows)]
    fn script(&mut self, script: &str, extra: &[&str], log: &str, timeout: Duration) -> Result<()> {
        self.log(&format!("[setup] Running {script}"));
        self.job()?;
        let args = [
            "-NoProfile".to_string(),
            "-NonInteractive".into(),
            "-ExecutionPolicy".into(),
            "Bypass".into(),
            "-File".into(),
            self.root
                .join(format!("app/scripts/{script}"))
                .display()
                .to_string(),
        ]
        .into_iter()
        .chain(extra.iter().map(|s| s.to_string()))
        .collect::<Vec<_>>();
        let process = Process::spawn(
            self.job.as_ref().unwrap(),
            &platform::powershell(),
            &args,
            &self.root,
            &self.root.join(format!("data/logs/{log}")),
            &self.root.join("app/config/lists"),
            false,
        )
        .with_context(|| format!("Failed to run {script}"))?;
        self.wait(process, timeout)
    }
    fn prepare(&mut self) -> Result<()> {
        self.cancelled()?;
        fs::create_dir_all(self.root.join("data/logs"))?;
        fs::create_dir_all(self.root.join("data/mihomo"))?;
        self.job()?;
        let required = platform::required_files();
        #[cfg(windows)]
        if required.iter().any(|p| !self.root.join(p).is_file()) {
            self.log("[setup] Downloading missing components");
            self.script("setup.ps1", &[], "setup.log", Duration::from_secs(600))?;
        }
        for file in required {
            if !self.root.join(file).is_file() {
                bail!("Missing {file}. Reinstall the app.");
            }
        }
        self.item(0, "Все компоненты на месте", true);
        Ok(())
    }
    fn start(&mut self, mut settings: Settings, test: bool) -> Result<()> {
        if !platform::is_admin() {
            bail!("Administrator access required");
        }
        let first = !test && !settings.custom && settings.first_pick_offset.is_some();
        if first {
            let result = self.search_profile(&mut settings, Search::FirstConnection);
            let _ = self.events.send(Event::Batch(None));
            if let Err(error) = result {
                self.stop();
                return Err(error);
            }
            self.cancelled()?;
            settings.first_pick_offset = None;
            self.state(true, "Подключаю лучший профиль…");
        }
        let mut result = self.start_inner(&settings, test, STARTUP_BUDGET, true);
        if first && result.is_ok() {
            let _ = self.events.send(Event::Selected(
                settings.strategy,
                settings.endpoint.clone(),
            ));
        }
        // A stale or provider-blocked anycast endpoint should not make the first
        // connection fail when automatic switching is enabled. Reuse the same
        // bounded catalog search as the explicit auto-select action, then retry
        // once with the selected pair. Configuration and permission errors are
        // returned immediately and are not hidden behind a long search.
        if !test
            && !self.cancel.load(Ordering::Relaxed)
            && settings.auto_switch
            && !settings.custom
            && result
                .as_ref()
                .err()
                .is_some_and(|error| error.is::<WarpTimeout>())
        {
            self.stop();
            self.log("[warp] Endpoint timed out. Starting quick recovery.");
            result = self.quick_recovery(settings.clone()).and_then(|selected| {
                self.cancelled()?;
                let delay = self.start_inner(&selected, false, STARTUP_BUDGET, true)?;
                let _ = self
                    .events
                    .send(Event::Selected(selected.strategy, selected.endpoint));
                Ok(delay)
            });
        }
        if test
            && !settings.custom
            && !self.cancel.load(Ordering::Relaxed)
            && result
                .as_ref()
                .err()
                .is_none_or(|error| error.is::<WarpTimeout>())
        {
            let delay = result.as_ref().ok().copied();
            let _ = crate::features::record(&self.root, settings.strategy, delay);
            let _ = self
                .events
                .send(Event::ProfileTest(settings.strategy, delay));
        }
        if result.is_err() || test {
            self.stop();
        }
        if result.is_ok() {
            self.state(
                false,
                if test {
                    "Проверка стратегии завершена"
                } else {
                    "Подключено"
                },
            );
        }
        result.map(|_| ())
    }
    /// `budget` — сколько ждать ответа WARP; `validate` — прогнать `mihomo -t` (при подборе
    /// конфиг не меняется между профилями, достаточно проверить его один раз).
    fn start_inner(
        &mut self,
        settings: &Settings,
        test: bool,
        budget: Duration,
        validate: bool,
    ) -> Result<u64> {
        if !test {
            for port in [9090, 5630, 17892] {
                let _probe = TcpListener::bind(("127.0.0.1", port))
                    .with_context(|| format!("Port {port} is in use"))?;
            }
        }
        self.stage(0, "Подготовка компонентов");
        self.prepare()?;
        let catalog = strategies::load(&self.root).context("Failed to load the WARP catalog")?;
        if settings.strategy >= catalog.len() {
            bail!("Unknown WARP profile");
        }
        let profile = catalog.resolve(
            settings.strategy,
            catalog.endpoint_index(&settings.endpoint),
        );
        self.start_pair(settings, &profile, test, budget, validate)
    }

    fn start_pair(
        &mut self,
        settings: &Settings,
        profile: &strategies::Strategy,
        test: bool,
        budget: Duration,
        validate: bool,
    ) -> Result<u64> {
        self.cancelled()?;
        self.log(&format!(
            "[warp] Profile #{} at {}:{}",
            settings.strategy + 1,
            profile.endpoint,
            profile.port
        ));
        let args = strategy_args(settings, profile, &self.root)?;
        self.stage(1, "Запуск zapret");
        if !args.is_empty() {
            self.log("[zapret] Starting");
            let process = self.launch(platform::ZAPRET, &args, "zapret.log")?;
            self.pause(Duration::from_secs(1))?;
            if let Some(code) = process.exit_code()? {
                bail!("zapret exited with code {code}. See zapret.log.");
            }
            self.children.push(process);
        } else {
            self.log("[zapret] Disabled");
        }
        self.stage(2, "Настройка профиля WARP");
        self.ensure_profile(profile)?;
        self.item(1, "Профиль WARP готов", true);
        self.finish_start(test, budget, validate, settings)
    }

    /// Нет аккаунта или профиля WireGuard — получаем их у API Cloudflare с теми же обходами DPI,
    /// что и при регистрации: у части провайдеров API без них не отвечает (TLS-таймаут).
    fn ensure_profile(&mut self, profile: &strategies::Strategy) -> Result<()> {
        // An optional reserved lookup can fail even after wgcf has registered
        // a usable account. Never repeat registration for every test pair.
        if self.profile_prepared && write_profile_with(&self.root, profile, false)? {
            return Ok(());
        }
        if !write_profile(&self.root, profile)? {
            self.register_account(profile)?;
        }
        self.profile_prepared = true;
        Ok(())
    }

    /// Регистрация аккаунта и получение профиля WireGuard: сначала напрямую, затем по очереди
    /// способами обхода DPI из общего `registration.json`. TCP-обход действует только на это время.
    fn register_account(&mut self, profile: &strategies::Strategy) -> Result<()> {
        let methods =
            crate::registration::load(&self.root).context("Failed to load registration methods")?;
        let attempts: Vec<(String, Option<Vec<String>>)> =
            std::iter::once(("напрямую".to_string(), None))
                .chain(
                    methods
                        .into_iter()
                        .filter_map(|m| m.winws.map(|args| (m.name, Some(args)))),
                )
                .collect();
        let total = attempts.len();
        for (index, (name, method)) in attempts.into_iter().enumerate() {
            self.cancelled()?;
            self.state(
                true,
                &format!("Получаю профиль WARP · {}/{total} · {name}", index + 1),
            );
            let bypass = match &method {
                Some(args) => {
                    let args = crate::registration::winws_args(args, &self.root);
                    let process = self.launch(platform::ZAPRET, &args, "registration.log")?;
                    self.pause(Duration::from_millis(500))?;
                    if let Some(code) = process.exit_code()? {
                        self.log(&format!(
                            "[registration] Method {index}/{total} exited ({code}), skipping"
                        ));
                        continue;
                    }
                    Some(process)
                }
                None => None,
            };
            let timeout = if method.is_none() { 30 } else { 15 };
            let result = self.profile_script(profile, Duration::from_secs(timeout));
            drop(bypass);
            if result.is_ok()
                && self.root.join("data/warp/wgcf-account.toml").is_file()
                && self.root.join("data/warp/wgcf-profile.conf").is_file()
            {
                self.log(&format!(
                    "[registration] Profile ready on attempt {}/{total}",
                    index + 1
                ));
                return Ok(());
            }
            self.log(&format!(
                "[registration] Attempt {}/{total} failed",
                index + 1
            ));
        }
        bail!("WARP registration failed. Import an account backup or profile.")
    }

    #[cfg(windows)]
    fn profile_script(&mut self, profile: &strategies::Strategy, timeout: Duration) -> Result<()> {
        let parameters = [
            "-Action".to_string(),
            "register".into(),
            "-EndpointIp".into(),
            profile.endpoint.clone(),
            "-EndpointPort".into(),
            profile.port.to_string(),
            "-Jc".into(),
            profile.jc.to_string(),
            "-Jmin".into(),
            profile.jmin.to_string(),
            "-Jmax".into(),
            profile.jmax.to_string(),
        ];
        self.script(
            "warp.ps1",
            &parameters.iter().map(String::as_str).collect::<Vec<_>>(),
            "profile.log",
            timeout,
        )
    }

    /// Linux: wgcf и запрос reserved делаем сами, вместо PowerShell-скрипта.
    #[cfg(unix)]
    fn profile_script(&mut self, profile: &strategies::Strategy, timeout: Duration) -> Result<()> {
        let warp = self.root.join("data/warp");
        fs::create_dir_all(&warp)?;
        let steps: [(&str, &[&str]); 2] = [
            ("wgcf-account.toml", &["register", "--accept-tos"]),
            ("wgcf-profile.conf", &["generate"]),
        ];
        for (file, args) in steps {
            if warp.join(file).is_file() {
                continue;
            }
            self.log(&format!("[wgcf] Running {}", args[0]));
            let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
            let process = self.launch_at(platform::WGCF, &args, &warp, "profile.log")?;
            self.wait(process, timeout)?;
            if !warp.join(file).is_file() {
                bail!("wgcf did not create {file}. See profile.log.");
            }
        }
        if !warp.join("reserved.txt").is_file() {
            let account = fs::read_to_string(warp.join("wgcf-account.toml")).unwrap_or_default();
            match fetch_reserved(&account) {
                Ok(reserved) => fs::write(warp.join("reserved.txt"), reserved)?,
                Err(error) => self.log(&format!(
                    "[wgcf] No reserved bytes: {}. Continuing.",
                    error_reason(&error)
                )),
            }
        }
        if !write_profile_with(&self.root, profile, false)? {
            bail!("Invalid wgcf-profile.conf");
        }
        Ok(())
    }

    fn finish_start(
        &mut self,
        test: bool,
        budget: Duration,
        validate: bool,
        settings: &Settings,
    ) -> Result<u64> {
        let mut args = vec![
            "-d".into(),
            self.root.join("data/mihomo").display().to_string(),
            "-f".into(),
            self.root
                .join(if test {
                    "app/config/warp-test.yaml"
                } else {
                    "app/config/config.yaml"
                })
                .display()
                .to_string(),
        ];
        // Each test uses only the REST controller. Reserve its ephemeral address
        // through validation so a stale controller cannot answer for a new pair.
        let controller = if test {
            let socket = TcpListener::bind(("127.0.0.1", 0))?;
            args.extend(["-ext-ctl".into(), socket.local_addr()?.to_string()]);
            Some(socket)
        } else {
            None
        };
        if !test {
            if let Err(error) = crate::features::seed_rule_cache(&self.root) {
                self.log(&format!("[rules] Could not seed the rule cache: {error}"));
            }
        }
        self.stage(3, "Проверка конфигурации");
        if !test && !settings.ai_vless.trim().is_empty() {
            match self.prepare_vless(settings, &args) {
                Ok((path, skipped)) => {
                    args[3] = path.display().to_string();
                    self.vless = Some(VlessHealth {
                        skipped,
                        ..Default::default()
                    });
                    if skipped != 0 {
                        self.log(&format!("[vless] Skipped {skipped} unavailable source(s)"));
                    }
                }
                Err(error) => {
                    self.cancelled()?;
                    self.log(&format!("[vless] {}. Using WARP.", error_reason(&error)));
                }
            }
        }
        // The optional configuration was already validated in prepare_vless.
        if validate && self.vless.is_none() {
            self.log("[mihomo] Validating configuration");
            self.validate_config(&args)?;
        }
        self.cancelled()?;
        self.log(if test {
            "[mihomo] Testing without TUN"
        } else {
            "[mihomo] Starting TUN"
        });
        self.stage(4, "Запуск mihomo");
        let port = match controller {
            Some(socket) => socket.local_addr()?.port(),
            None => 9090,
        };
        let log = self.root.join("data/logs/mihomo.log");
        let mut retry = false;
        let delay = loop {
            self.cancelled()?;
            let offset = fs::metadata(&log).map_or(0, |m| m.len());
            let process = self.launch(platform::MIHOMO, &args, "mihomo.log")?;
            self.children.push(process);
            self.running = !test;
            if !test {
                self.state(true, "Проверяю тоннель WARP…");
            }
            self.stage(4, "Проверка тоннеля WARP");
            let attempt = if retry { CONNECT_BUDGET } else { budget };
            let mut result = self.delay(port, STARTUP_READY_TIMEOUT, attempt);
            self.cancelled()?;
            if !test {
                if let Some(failure) = tun_failure_since(&log, offset) {
                    result = Err(failure.into());
                }
            }
            match result {
                Err(error) if !test && !retry && retryable_startup_error(&error) => {
                    // Only replace the core we just launched. Keep zapret, the validated
                    // config and the exact same strategy/endpoint for this one retry.
                    self.cancelled()?;
                    self.log(&format!(
                        "[warp] {}. Retrying the same endpoint with a fresh mihomo instance.",
                        error_reason(&error)
                    ));
                    self.state(true, "Повторяю подключение WARP…");
                    self.children.pop();
                    self.pause(Duration::from_secs(1))?;
                    retry = true;
                }
                result => break result?,
            }
        };
        self.cancelled()?;
        self.stage(STAGES, "Готово");
        self.item(2, &format!("WARP отвечает · {delay} мс"), true);
        self.log(&format!("[warp] Connected in {delay} ms"));
        // Probes may use a draft profile. Only persist an actual connection or the final selected pair.
        if !test {
            settings.save(&self.root)?;
        }
        if !test && !settings.ai_vless.trim().is_empty() {
            if self.vless.is_some() {
                self.begin_vless_check();
            } else {
                let _ = self.events.send(Event::VlessWarning(Some(
                    "Не удалось загрузить VLESS. Для региональных сервисов используется WARP."
                        .into(),
                )));
            }
        }
        Ok(delay)
    }

    fn validate_config(&mut self, args: &[String]) -> Result<()> {
        let mut validation = vec!["-t".to_owned()];
        validation.extend_from_slice(args);
        let process = self.launch(platform::MIHOMO, &validation, "validation.log")?;
        self.wait(process, Duration::from_secs(5))
    }

    fn prepare_vless(&mut self, settings: &Settings, base: &[String]) -> Result<(PathBuf, usize)> {
        self.log("[vless] Loading sources");
        let (nodes, skipped) = Vless::resolve_sources(&settings.ai_vless)
            .map_err(|_| anyhow::anyhow!("No usable servers"))?;
        self.cancelled()?;
        let source = fs::read_to_string(&base[3])?;
        let config = vless_config(&source, &nodes)?;
        let path = self.root.join("data/mihomo/config.yaml");
        write_private(&path, config.as_bytes())?;
        let mut args = base.to_owned();
        args[3] = path.display().to_string();
        self.validate_config(&args)
            .context("mihomo rejected the VLESS configuration")?;
        Ok((path, skipped))
    }

    // Only the engine thread publishes results. Dropping the receiver on stop
    // also invalidates a late result from a previous connection.
    fn begin_vless_check(&mut self) {
        let Some(health) = self.vless.as_mut() else {
            return;
        };
        if health.check.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        health.check = Some(rx);
        thread::spawn(move || {
            let result = vless_delay(9090, None);
            let _ = tx.send(result);
        });
    }

    fn poll_vless_check(&mut self) {
        let Some(health) = self.vless.as_mut() else {
            return;
        };
        let Some(rx) = &health.check else { return };
        let delay = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => None,
            Ok(delay) => delay,
        };
        health.check = None;
        if health.online.replace(delay.is_some()) == Some(delay.is_some()) {
            return;
        }
        let skipped = health.skipped;
        let warning = if let Some(ms) = delay {
            self.log(&format!("[vless] Route available, {ms} ms"));
            (skipped > 0).then(|| {
                format!("Часть источников VLESS недоступна ({skipped}). Остальные работают.")
            })
        } else {
            self.log("[vless] Route unavailable. WARP remains connected.");
            Some(
                "VLESS не отвечает. WARP продолжает работать. Проверьте сервер в настройках."
                    .into(),
            )
        };
        let _ = self.events.send(Event::VlessWarning(warning));
    }

    /// Short recovery used by the normal connect button. It checks a small
    /// anycast shortlist for the most likely profiles and stops at the first
    /// success. The full 168-pair catalog search remains available from the
    /// Profiles page.
    fn quick_recovery(&mut self, mut settings: Settings) -> Result<Settings> {
        self.prepare()?;
        let catalog = strategies::load(&self.root).context("Failed to load the WARP catalog")?;
        let mut profiles: Vec<usize> = (0..catalog.len()).collect();
        let stats = crate::features::stats(&self.root);
        profiles.sort_by_key(|index| {
            let stat = stats.get(index).cloned().unwrap_or_default();
            if stat.successes == 0 {
                (1u8, u64::MAX)
            } else {
                (0u8, stat.total_ms / stat.successes)
            }
        });
        if let Some(position) = profiles
            .iter()
            .position(|index| *index == settings.strategy)
        {
            let current = profiles.remove(position);
            profiles.insert(0, current);
        }
        profiles.truncate(4);
        let first_endpoint = catalog.endpoint_index(&settings.endpoint);
        let endpoints: Vec<usize> = std::iter::once(first_endpoint)
            .chain(0..catalog.endpoints.len())
            .fold(Vec::new(), |mut values, endpoint| {
                if !values.contains(&endpoint) && values.len() < 3 {
                    values.push(endpoint);
                }
                values
            });
        let pairs: Vec<(usize, usize)> = profiles
            .iter()
            .flat_map(|profile| endpoints.iter().map(move |endpoint| (*profile, *endpoint)))
            .filter(|pair| *pair != (settings.strategy, first_endpoint))
            .collect();
        let total = pairs.len();
        let budget = pick_budget(&self.root);
        self.log(&format!(
            "[warp] Quick recovery: {} profiles, {} endpoints, {:.1} s per attempt",
            profiles.len(),
            endpoints.len(),
            budget.as_secs_f32()
        ));
        for (attempt, (index, endpoint)) in pairs.into_iter().enumerate() {
            self.cancelled()?;
            settings.strategy = index;
            settings.endpoint = catalog.endpoints[endpoint].clone();
            self.state(
                true,
                &format!("Быстрый подбор WARP · {}/{}", attempt + 1, total),
            );
            let profile = catalog.resolve(index, endpoint);
            let result = self.start_pair(&settings, &profile, true, budget, attempt == 0);
            self.stop();
            self.cancelled()?;
            let delay = measured_delay(result)?;
            crate::features::record(&self.root, index, delay)?;
            if let Some(delay) = delay {
                self.log(&format!(
                    "[warp] Selected profile #{} at {} ({} ms)",
                    index + 1,
                    settings.endpoint,
                    delay
                ));
                return Ok(settings);
            }
        }
        bail!("Quick recovery failed. Run the full profile search.")
    }

    /// Compare profiles in endpoint rounds for Best. FirstWorking keeps
    /// the current profile while trying other endpoints first.
    fn auto_select(&mut self, mut settings: Settings, best: bool) -> Result<()> {
        self.search_profile(
            &mut settings,
            if best {
                Search::Best
            } else {
                Search::FirstWorking
            },
        )?;
        self.cancelled()?;
        settings.first_pick_offset = None;
        settings.save(&self.root)?;
        let _ = self.events.send(Event::Selected(
            settings.strategy,
            settings.endpoint.clone(),
        ));
        self.state(
            false,
            if best {
                "Лучший профиль сохранён"
            } else {
                "Профиль WARP подобран"
            },
        );
        Ok(())
    }

    fn search_profile(&mut self, settings: &mut Settings, mode: Search) -> Result<()> {
        if !platform::is_admin() {
            bail!("Administrator access required for profile search");
        }
        self.prepare()?;
        let catalog = strategies::load(&self.root).context("Failed to load the WARP catalog")?;
        let first = mode == Search::FirstConnection;
        let best = mode != Search::FirstWorking;
        let rounds = if first {
            catalog.endpoints.len().min(3)
        } else {
            catalog.endpoints.len()
        };
        let order = if first {
            let offset = settings.first_pick_offset.unwrap_or(0) % catalog.endpoints.len();
            let next = (offset + 1) % catalog.endpoints.len();
            settings.first_pick_offset = Some(next);
            settings.save(&self.root)?;
            let _ = self.events.send(Event::FirstPickOffset(next));
            strategies::comparison_order(&catalog, settings.strategy, offset, rounds)
        } else if best {
            strategies::comparison_order(
                &catalog,
                settings.strategy,
                catalog.endpoint_index(&settings.endpoint),
                rounds,
            )
        } else {
            strategies::search_order(
                &catalog,
                settings.strategy,
                catalog.endpoint_index(&settings.endpoint),
            )
        };
        let total = if best { catalog.len() } else { order.len() };
        // Аккаунт и профиль — один раз до перебора: без них не пройдёт ни одна пара, а повторять
        // регистрацию со всеми обходами на каждой паре — это часы.
        self.ensure_profile(&catalog.resolve(order[0].0, order[0].1))?;
        let mut results = Vec::new();
        let mut failed = 0usize;
        let mut candidates = Vec::new();
        let mut found = std::collections::BTreeMap::new();
        settings.custom = false;
        let budget = pick_budget(&self.root);
        self.log(&format!(
            "[warp] Searching {} profiles, {} endpoints, {:.1} s per attempt",
            catalog.len(),
            rounds,
            budget.as_secs_f32()
        ));
        for (attempt, (index, endpoint)) in order.into_iter().enumerate() {
            self.cancelled()?;
            // В режиме «лучший» у профиля достаточно одного рабочего адреса.
            if best && found.contains_key(&index) {
                continue;
            }
            settings.strategy = index;
            settings.endpoint = catalog.endpoints[endpoint].clone();
            let done = found.len() + failed;
            let _ = self.events.send(Event::Batch(Some((done, total, failed))));
            let round = attempt / catalog.len() + 1;
            let name = format!("{} · {}", catalog.profiles[index].name, settings.endpoint);
            let title = if first {
                format!(
                    "Подбираю профиль · {round}/{rounds} · {}",
                    catalog.profiles[index].name
                )
            } else {
                format!("Подбор WARP · {}/{} · {name}", done + 1, total)
            };
            self.state(true, &title);
            let profile = catalog.resolve(index, endpoint);
            let result = self.start_pair(settings, &profile, true, budget, attempt == 0);
            // A fresh WireGuard instance for each trial avoids testing an old handshake.
            self.stop();
            self.cancelled()?;
            let error = result.as_ref().err().map(ToString::to_string);
            let delay = measured_delay(result)?;
            crate::features::record(&self.root, index, delay)?;
            if let Some(ms) = delay {
                candidates.push((index, ms));
                found.insert(index, settings.endpoint.clone());
            }
            results.push(serde_json::json!({"name": catalog.profiles[index].name, "index": index, "endpoint": settings.endpoint, "delay_ms": delay, "error": error}));
            fs::write(
                self.root.join("data/strategy-results.json"),
                serde_json::to_vec_pretty(&results)?,
            )?;
            if delay.is_none() && (!best || round == rounds) {
                failed += 1;
            }
            let _ = self
                .events
                .send(Event::Batch(Some((found.len() + failed, total, failed))));
            if delay.is_some() && !best {
                return Ok(());
            }
            self.log(&format!(
                "[warp] Profile #{} at {}: {}",
                index + 1,
                settings.endpoint,
                error.as_deref().unwrap_or("passed")
            ));
            self.cancelled()?;
        }
        if best {
            if let Some(index) = crate::features::best(&self.root, &candidates) {
                settings.strategy = index;
                settings.endpoint = found[&index].clone();
                self.log(&format!(
                    "[warp] Best profile #{} at {}",
                    index + 1,
                    settings.endpoint
                ));
                return Ok(());
            }
        }
        bail!("No profile passed. See data/strategy-results.json.")
    }
    fn delay(&self, port: u16, ready: Duration, timeout: Duration) -> Result<u64> {
        probe_delay(port, ready, timeout, || {
            self.cancelled()?;
            if self
                .children
                .iter()
                .any(|p| !matches!(p.exit_code(), Ok(None)))
            {
                bail!("Component exited during the connection test");
            }
            Ok(())
        })
    }
    fn check(&mut self) -> Result<()> {
        if !self.running {
            for (index, (label, ok)) in [
                (
                    "Компоненты на месте",
                    platform::required_files()
                        .iter()
                        .all(|p| self.root.join(p).is_file()),
                ),
                (
                    "Профиль WARP сохранён",
                    self.root.join("data/mihomo/warp.yaml").is_file(),
                ),
                ("Тоннель выключен", false),
            ]
            .iter()
            .enumerate()
            {
                self.item(index, label, *ok);
            }
            self.state(false, "Отключено");
            return Ok(());
        }
        let delay = self.delay(9090, READY_TIMEOUT, CONNECT_BUDGET)?;
        self.begin_vless_check();
        self.item(2, &format!("WARP отвечает · {delay} мс"), true);
        self.log(&format!("[warp] Check passed in {delay} ms"));
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .proxy(reqwest::Proxy::all("http://127.0.0.1:5630")?)
            .timeout(Duration::from_secs(12))
            .build()?;
        let response = client
            .get("https://discord.com/api/v10/gateway")
            .send()?
            .error_for_status()?;
        let value: serde_json::Value = response.json()?;
        if value["url"].as_str().is_none() {
            bail!("Unexpected Discord API response");
        }
        self.log("[services] Discord API reachable");
        self.state(false, "Подключено · проверка пройдена");
        Ok(())
    }
    fn stop(&mut self) {
        while let Some(mut child) = self.children.pop() {
            child.stop();
        }
        self.job.take();
        self.vless = None;
        if self.running {
            let _ = self.events.send(Event::VlessWarning(None));
            self.log("[warp] Disconnected");
        }
        self.running = false;
        self.item(2, "Тоннель выключен", false);
    }

    /// WARP перестал отвечать: подбор с того же профиля на следующем адресе пула (сломанный адрес —
    /// последним), затем другие профили, и подключение с найденной парой. Провайдер обычно режет
    /// конкретный адрес, а маскировка продолжает работать на соседнем.
    fn switch_profile(&mut self, mut settings: Settings) -> Result<()> {
        let catalog = strategies::load(&self.root).context("Failed to load the WARP catalog")?;
        let broken = catalog.endpoint_index(&settings.endpoint);
        self.log(&format!(
            "[warp] Profile #{} at {} timed out. Trying another endpoint.",
            settings.strategy + 1,
            catalog.endpoints[broken]
        ));
        self.state(true, "WARP пропал · ищу другой адрес…");
        self.stop();
        settings.endpoint = catalog.endpoints[(broken + 1) % catalog.endpoints.len()].clone();
        self.auto_select(settings, false)?;
        let settings = Settings::load(&self.root);
        self.log(&format!(
            "[warp] Switching to profile #{} at {}",
            settings.strategy + 1,
            settings.endpoint
        ));
        self.start(settings, false)
    }

    /// Проверка живого подключения; `true`, если WARP ответил.
    fn refresh_health(&mut self) -> bool {
        match self.delay(9090, READY_TIMEOUT, CONNECT_BUDGET) {
            Ok(delay) => {
                self.item(2, &format!("WARP отвечает · {delay} мс"), true);
                self.state(false, "Подключено");
                self.begin_vless_check();
                true
            }
            Err(error) if !self.cancel.load(Ordering::Relaxed) => {
                self.log(&format!("[warp] Check failed: {}", error_reason(&error)));
                if !error.is::<WarpTimeout>() {
                    self.state(false, "Не удалось проверить WARP");
                    return true;
                }
                self.item(2, "WARP не отвечает", false);
                self.state(false, "Нет связи с WARP");
                false
            }
            // Отмена (пользователь остановил подключение) — не повод переключать профиль.
            Err(_) => true,
        }
    }
}

fn write_private(path: &Path, contents: &[u8]) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(contents)?;
    Ok(())
}

fn vless_config(template: &str, nodes: &[Vless]) -> Result<String> {
    let mut config = template.replace("\r\n", "\n");
    if nodes.is_empty() || !config.contains("\nproxies:\n") || !config.contains("\nproxy-groups:\n")
    {
        bail!("Invalid VLESS template");
    }
    let mut entries = String::new();
    let mut group = String::from(
        "  - name: AI-VLESS\n    type: fallback\n    url: https://www.gstatic.com/generate_204\n    interval: 60\n    proxies:\n",
    );
    for (index, node) in nodes.iter().enumerate() {
        let name = format!("AI-VLESS-{}", index + 1);
        entries.push_str(&node.yaml_named(&name));
        entries.push('\n');
        group.push_str(&format!("      - {name}\n"));
    }
    config = config.replacen("\nproxies:\n", &format!("\nproxies:\n{entries}"), 1);
    config = config.replacen("\nproxy-groups:\n", &format!("\nproxy-groups:\n{group}"), 1);
    for rule in [
        "региональные-домены",
        "локальные-нейросети",
        "нейросети",
        "региональные-itdog",
    ] {
        config = config.replace(
            &format!("RULE-SET,{rule},WARP"),
            &format!("RULE-SET,{rule},AI-VLESS"),
        );
    }
    // Route only the regional resolvers through the selected exit. Keep bootstrap
    // DNS for the proxy host and the WARP-only update listener independent.
    config = config.replace("#WARP # regional", "#AI-VLESS # regional");
    config = config.replace(
        "  - PROCESS-NAME,agy.exe,WARP\n",
        "  - PROCESS-NAME,agy.exe,AI-VLESS\n",
    );
    Ok(config)
}

/// Only the disposable checker uses the group endpoint. That endpoint clears
/// manual selections, so a live connection checks its current route instead.
fn vless_delay(port: u16, draft_secret: Option<&str>) -> Option<u64> {
    let mode = if draft_secret.is_some() {
        "group"
    } else {
        "proxies"
    };
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(4))
        .build()
        .ok()?;
    let mut request = client
        .get(format!("http://127.0.0.1:{port}/{mode}/AI-VLESS/delay"))
        .query(&[
            ("url", "https://www.gstatic.com/generate_204"),
            ("timeout", "3200"),
            ("expected", "204"),
        ]);
    if let Some(secret) = draft_secret {
        request = request.bearer_auth(secret);
    }
    let body = request
        .send()
        .ok()?
        .error_for_status()
        .ok()?
        .json::<serde_json::Value>()
        .ok()?;
    if draft_secret.is_some() {
        body.as_object()?
            .values()
            .filter_map(|v| v.as_u64())
            .filter(|ms| *ms > 0)
            .min()
    } else {
        body["delay"].as_u64().filter(|ms| *ms > 0)
    }
}

/// Probe the submitted draft in an independent, loopback-only mihomo process.
/// Its config contains no TUN, WARP credentials, or system proxy listeners.
pub fn check_source(root: &Path, value: &str) -> Result<u64> {
    let nodes = Vless::load_sources(value)?;
    let socket =
        TcpListener::bind(("127.0.0.1", 0)).context("Не удалось открыть локальный порт")?;
    let port = socket.local_addr()?.port();
    use ring::rand::{SecureRandom, SystemRandom};
    let mut bytes = [0u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow::anyhow!("Не удалось подготовить проверку"))?;
    let secret = u128::from_le_bytes(bytes);
    let home = std::env::temp_dir().join(format!("warp-check-{}-{port}", std::process::id()));
    let mut builder = fs::DirBuilder::new();
    builder.recursive(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(&home)
        .context("Не удалось создать временную папку")?;
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _scratch = Scratch(home.clone());
    let secret = format!("{secret:032x}");
    let config = vless_config(
        &format!("log-level: silent\nexternal-controller: 127.0.0.1:{port}\nsecret: \"{secret}\"\nproxies:\nproxy-groups:\nrules:\n  - MATCH,REJECT\n"),
        &nodes,
    )?;
    let path = home.join("config.yaml");
    write_private(&path, config.as_bytes())
        .context("Не удалось записать временную конфигурацию")?;
    let job = Job::new().context("Не удалось создать задание для проверки")?;
    drop(socket);
    let process = Process::spawn(
        &job,
        &root.join(platform::MIHOMO),
        &[
            "-d".into(),
            home.display().to_string(),
            "-f".into(),
            path.display().to_string(),
        ],
        &home,
        &home.join("test.log"),
        &home,
        false,
    )
    .context("Не удалось запустить mihomo для проверки")?;
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(300))
        .build()?;
    let deadline = Instant::now() + READY_TIMEOUT;
    loop {
        if process.exit_code()?.is_some() {
            bail!("mihomo отклонил параметры сервера. Проверьте ключ.");
        }
        if client
            .get(format!("http://127.0.0.1:{port}/version"))
            .bearer_auth(&secret)
            .send()
            .is_ok_and(|response| response.status().is_success())
        {
            break;
        }
        if Instant::now() >= deadline {
            bail!("Ядро проверки не ответило");
        }
        thread::sleep(Duration::from_millis(50));
    }
    vless_delay(port, Some(&secret))
        .context("Серверы VLESS не ответили. Проверьте ключ и подключение к интернету.")
}

/// Правам root нужны mihomo с TUN и nfqws; проверка конфигурации и пробный запуск без TUN — нет.
/// На Windows весь процесс уже запущен с правами администратора, там флаг не используется.
fn needs_root(relative: &str, args: &[String]) -> bool {
    relative == platform::ZAPRET
        || (relative == platform::MIHOMO
            && args.first().is_none_or(|arg| arg != "-t")
            && !args.iter().any(|arg| arg.ends_with("warp-test.yaml")))
}

fn strategy_args(
    settings: &Settings,
    profile: &strategies::Strategy,
    root: &Path,
) -> Result<Vec<String>> {
    if settings.custom {
        return parse_args(&settings.custom_args);
    }
    Ok(strategies::args(profile, root))
}
// Only split arguments; never execute a shell or interpolate custom input.
fn parse_args(input: &str) -> Result<Vec<String>> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for c in input.chars() {
        if c == '"' {
            quoted = !quoted;
        } else if c.is_whitespace() && !quoted {
            if !current.is_empty() {
                result.push(std::mem::take(&mut current));
            }
        } else {
            current.push(c);
        }
    }
    if quoted {
        bail!("Unclosed quote in custom arguments");
    }
    if !current.is_empty() {
        result.push(current);
    }
    if result.is_empty() {
        bail!("Missing custom strategy arguments");
    }
    Ok(result)
}

pub fn self_test(root: &Path) -> Result<()> {
    fs::create_dir_all(root.join("data/logs"))?;
    let result = (|| -> Result<()> {
        for file in platform::required_files() {
            if !root.join(file).is_file() {
                bail!("Missing {file}");
            }
        }
        let config = fs::read_to_string(root.join("app/config/config.yaml"))?;
        if !config.contains("  - MATCH,DIRECT") || config.contains("path: ../lists/") {
            bail!("Config paths/default route invalid");
        }
        let job = Job::new()?;
        // Профили WARP и способы регистрации: winws должен принять каждый набор аргументов.
        let catalog = strategies::load(root)?;
        let profiles = (0..catalog.len()).map(|i| {
            let p = catalog.resolve(i, 0);
            (p.name.clone(), strategies::args(&p, root))
        });
        let methods = crate::registration::load(root)?
            .into_iter()
            .filter_map(|m| {
                let args = crate::registration::winws_args(m.winws.as_deref()?, root);
                Some((format!("регистрация: {}", m.name), args))
            });
        for (name, mut args) in profiles.chain(methods) {
            if args.is_empty() {
                continue;
            }
            args.insert(0, "--dry-run".into());
            let process = Process::spawn(
                &job,
                &root.join(platform::ZAPRET),
                &args,
                root,
                &root.join("data/logs/self-test.log"),
                &root.join("app/config/lists"),
                false,
            )?;
            let deadline = Instant::now() + Duration::from_secs(5);
            while process.exit_code()?.is_none() {
                if Instant::now() > deadline {
                    bail!("winws dry-run timed out: {name}");
                }
                thread::sleep(Duration::from_millis(50));
            }
            if process.exit_code()? != Some(0) {
                bail!("winws rejected profile: {name}");
            }
        }
        let process = Process::spawn(
            &job,
            &root.join(platform::MIHOMO),
            &[
                "-t".into(),
                "-d".into(),
                root.join("data/mihomo").display().to_string(),
                "-f".into(),
                root.join("app/config/config.yaml").display().to_string(),
            ],
            root,
            &root.join("data/logs/self-test.log"),
            &root.join("app/config/lists"),
            false,
        )?;
        let deadline = Instant::now() + Duration::from_secs(30);
        while process.exit_code()?.is_none() {
            if Instant::now() > deadline {
                bail!("Config validation timed out");
            }
            thread::sleep(Duration::from_millis(100));
        }
        if process.exit_code()? != Some(0) {
            bail!("mihomo config validation failed");
        }
        let (sleeper_exe, sleeper_args) = platform::sleeper();
        let sleeper = Process::spawn(
            &job,
            &sleeper_exe,
            &sleeper_args,
            root,
            &root.join("data/logs/self-test.log"),
            &root.join("app/config/lists"),
            false,
        )?;
        drop(job);
        let deadline = Instant::now() + Duration::from_secs(5);
        while sleeper.exit_code()?.is_none() {
            if Instant::now() > deadline {
                bail!("Child survived job shutdown");
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    })();
    fs::write(
        root.join("data/logs/self-test-result.txt"),
        match &result {
            Ok(()) => "PASS: components, all WARP strategy arguments (zapret dry-run), config validation, process isolation and job cleanup\n"
                .to_string(),
            Err(error) => format!("FAIL: {error:#}\n"),
        },
    )?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn application_log_preserves_complete_single_line_records() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-journal-writer");
        let _ = fs::remove_dir_all(&root);
        append_log(&root, "[ui] Ready");
        append_log(&root, "[engine] Starting\ncomponent");
        assert_eq!(
            fs::read_to_string(root.join("data/logs/launcher.log")).unwrap(),
            "[ui] Ready\n[engine] Starting component\n",
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn vless_probes_check_real_delay_and_preserve_live_selection() {
        use std::io::{BufRead, BufReader};
        for (secret, response, expected) in [
            (None, r#"{"delay":42}"#, Some(42)),
            (None, r#"{"delay":0}"#, None),
            (None, r#"{"server":{"delay":85}}"#, None),
            (
                Some("token"),
                r#"{"AI-VLESS-1":0,"AI-VLESS-2":68}"#,
                Some(68),
            ),
            (Some("token"), r#"{"AI-VLESS-1":0}"#, None),
        ] {
            let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = server.local_addr().unwrap().port();
            let worker = thread::spawn(move || {
                let (mut socket, _) = server.accept().unwrap();
                let headers = BufReader::new(&socket)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|line| !line.is_empty())
                    .collect::<Vec<_>>();
                let path = if secret.is_some() { "group" } else { "proxies" };
                assert!(headers[0].starts_with(&format!("GET /{path}/AI-VLESS/delay?")));
                assert!(headers[0].contains("expected=204"));
                assert_eq!(
                    headers
                        .iter()
                        .any(|header| header.eq_ignore_ascii_case("authorization: Bearer token")),
                    secret.is_some()
                );
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                    response.len()
                )
                .unwrap();
            });
            assert_eq!(vless_delay(port, secret), expected);
            worker.join().unwrap();
        }
    }

    #[test]
    fn vless_failure_warns_without_stopping_warp_and_recovery_clears_it() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-vless-warning");
        let (events, rx) = mpsc::channel();
        let mut engine = Engine {
            root: root.clone(),
            events,
            cancel: Arc::new(AtomicBool::new(false)),
            job: None,
            children: Vec::new(),
            profile_prepared: false,
            vless: Some(VlessHealth::default()),
            running: true,
        };
        for delay in [None, None, Some(41)] {
            let (tx, probe) = mpsc::channel();
            engine.vless.as_mut().unwrap().check = Some(probe);
            tx.send(delay).unwrap();
            engine.poll_vless_check();
            assert!(engine.running);
        }
        let warnings: Vec<_> = rx
            .try_iter()
            .filter_map(|event| match event {
                Event::VlessWarning(warning) => Some(warning),
                _ => None,
            })
            .collect();
        assert!(matches!(warnings.as_slice(), [Some(_), None]));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn vless_config_routes_only_regional_rules() {
        let template = include_str!("../../app/config/config.yaml")
            .replace("\r\n", "\n")
            .replace('\n', "\r\n");
        let nodes = [
            Vless::parse("vless://id@one.example:443").unwrap(),
            Vless::parse("vless://id@two.example:443").unwrap(),
        ];
        let config = vless_config(&template, &nodes).unwrap();
        assert_eq!(config.matches("    type: vless\n").count(), 2);
        assert_eq!(config.matches(",AI-VLESS\n").count(), 5);
        assert!(config.contains("  - RULE-SET,региональные-itdog,AI-VLESS\n"));
        assert!(config.contains("  - RULE-SET,заблокированные-itdog,WARP\n"));
        assert!(config.contains("  - PROCESS-NAME,agy.exe,AI-VLESS\n"));
        assert_eq!(config.matches("#AI-VLESS # regional").count(), 2);
        assert!(config.contains("  - RULE-SET,youtube,WARP\n"));
        assert!(config.contains("  - RULE-SET,telegram-адреса-доп,WARP,no-resolve\n"));
        assert!(config.contains("      - AI-VLESS-1\n      - AI-VLESS-2\n"));
        assert!(config.contains("  - MATCH,DIRECT\n"));
        for line in template.lines().filter(|line| line.ends_with(",WARP")) {
            let regional = [
                "региональные-домены",
                "локальные-нейросети",
                "нейросети",
                "региональные-itdog",
            ]
            .iter()
            .any(|rule| line.contains(&format!("RULE-SET,{rule},")));
            if !regional && !line.contains("PROCESS-NAME,agy.exe,") {
                assert!(config.contains(line), "{line}");
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn isolated_mihomo_rejects_an_unresponsive_vless_server() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let uri = format!("vless://61031d05-d80d-4c10-ac7e-f58a741c62a0@127.0.0.1:{port}");
        let error = check_source(root, &uri).unwrap_err().to_string();
        assert!(error.contains("Серверы VLESS не ответили"), "{error}");
        assert!(!error.contains(&uri));
    }

    #[test]
    fn only_current_tun_conflicts_and_warp_timeouts_allow_one_fresh_core() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-tun-startup.log");
        fs::write(&path, "Start TUN listening error: previous failure\n").unwrap();
        let offset = fs::metadata(&path).unwrap().len();
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "[TUN] Tun adapter listening at: Meta").unwrap();
        assert_eq!(tun_failure_since(&path, offset), None);
        writeln!(file, "Start TUN listening error: configure tun interface: set ipv4 address: The object already exists.").unwrap();
        let conflict = tun_failure_since(&path, offset).unwrap();
        assert_eq!(conflict, TunFailure::AddressInUse);
        assert!(retryable_startup_error(&conflict.into()));
        let linux_offset = file.metadata().unwrap().len();
        writeln!(file, "Start TUN listening error: add route: file exists").unwrap();
        assert_eq!(
            tun_failure_since(&path, linux_offset),
            Some(TunFailure::AddressInUse)
        );
        assert!(retryable_startup_error(&WarpTimeout(STARTUP_BUDGET).into()));
        writeln!(file, "Start TUN listening error: permission denied").unwrap();
        let fatal = tun_failure_since(&path, offset).unwrap();
        assert_eq!(fatal, TunFailure::Other);
        assert!(!retryable_startup_error(&fatal.into()));
        assert!(!retryable_startup_error(&anyhow::anyhow!("Cancelled")));
        drop(file);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn only_a_warp_timeout_counts_as_an_unresponsive_profile() {
        assert_eq!(measured_delay(Ok(123)).unwrap(), Some(123));
        assert_eq!(
            measured_delay(Err(WarpTimeout(PICK_BUDGET_MIN).into())).unwrap(),
            None
        );
        for message in ["Port in use", "Component exited", "Cancelled"] {
            let error = measured_delay(Err(anyhow::anyhow!("{message}"))).unwrap_err();
            assert_eq!(error.to_string(), message);
        }
    }

    #[test]
    fn stalled_probe_obeys_total_budget() {
        use std::io::Read;
        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let worker = thread::spawn(move || {
            let (mut socket, _) = server.accept().unwrap();
            let _ = socket.read(&mut [0; 2048]);
            thread::sleep(Duration::from_secs(1));
        });
        let started = Instant::now();
        let budget = Duration::from_millis(250);
        let error = probe_delay(port, budget, budget, || Ok(())).unwrap_err();
        assert!(!error.is::<WarpTimeout>());
        assert!(started.elapsed() < Duration::from_millis(750));
        worker.join().unwrap();
    }
    fn respond(server: &TcpListener, expected: &str, body: &str) {
        use std::io::{BufRead, BufReader};
        let (mut socket, _) = server.accept().unwrap();
        let mut reader = BufReader::new(&socket);
        let mut request = String::new();
        reader.read_line(&mut request).unwrap();
        assert!(request.contains(expected), "{request}");
        for line in reader.lines() {
            if line.unwrap().is_empty() {
                break;
            }
        }
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    }

    const GROUP: &str = "GET /proxies/WARP HTTP";
    const READY: &str = r#"{"all":["WARP-WG"]}"#;

    #[test]
    fn available_probe_returns_immediately() {
        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let worker = thread::spawn(move || {
            respond(&server, GROUP, READY);
            respond(&server, "GET /proxies/WARP/delay?", r#"{"delay":42}"#);
        });
        let second = Duration::from_secs(1);
        assert_eq!(probe_delay(port, second, second, || Ok(())).unwrap(), 42);
        worker.join().unwrap();
    }

    #[test]
    fn empty_provider_waits_then_stalled_target_leaves_time_for_another() {
        use std::io::Read;
        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let worker = thread::spawn(move || {
            respond(&server, GROUP, r#"{"all":["COMPATIBLE"]}"#);
            respond(&server, GROUP, READY);
            let (mut first, _) = server.accept().unwrap();
            let mut request = [0; 2048];
            let n = first.read(&mut request).unwrap();
            assert!(String::from_utf8_lossy(&request[..n]).contains("www.gstatic.com"));
            // Keep the first socket open while the second target succeeds.
            respond(&server, "1.1.1.1", r#"{"delay":75}"#);
        });
        let second = Duration::from_secs(1);
        assert_eq!(probe_delay(port, second, second, || Ok(())).unwrap(), 75);
        worker.join().unwrap();
    }

    #[test]
    fn cancellation_during_probe_does_not_trigger_recovery() {
        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let worker = thread::spawn(move || {
            respond(&server, GROUP, READY);
            let (socket, _) = server.accept().unwrap();
            flag.store(true, Ordering::Relaxed);
            drop(socket);
        });
        let second = Duration::from_secs(1);
        let error = probe_delay(port, second, second, || {
            if cancel.load(Ordering::Relaxed) {
                bail!("Cancelled");
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "Cancelled");
        worker.join().unwrap();
    }

    #[test]
    fn tunnel_budget_starts_after_core_is_ready() {
        use std::io::Read;
        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let worker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            respond(&server, GROUP, READY);
            let (mut socket, _) = server.accept().unwrap();
            let _ = socket.read(&mut [0; 2048]);
            thread::sleep(Duration::from_secs(1));
        });
        let started = Instant::now();
        let error = probe_delay(
            port,
            Duration::from_secs(1),
            Duration::from_millis(300),
            || Ok(()),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("WARP не ответил"), "{error}");
        assert!(started.elapsed() >= Duration::from_millis(430));
        assert!(started.elapsed() < Duration::from_millis(900));
        worker.join().unwrap();
    }
    #[test]
    fn pick_budget_follows_history() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-pick-budget");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        assert_eq!(pick_budget(&root), PICK_BUDGET_MIN);
        crate::features::record(&root, 0, Some(300)).unwrap();
        assert_eq!(pick_budget(&root), PICK_BUDGET_MIN);
        crate::features::record(&root, 1, Some(1200)).unwrap();
        assert_eq!(
            pick_budget(&root),
            PICK_BUDGET_MIN,
            "берётся лучший профиль"
        );
        let slow = root.join("slow");
        fs::create_dir_all(&slow).unwrap();
        crate::features::record(&slow, 0, Some(1400)).unwrap();
        assert_eq!(pick_budget(&slow), Duration::from_millis(3500));
        crate::features::record(&slow, 1, Some(9000)).unwrap();
        assert_eq!(pick_budget(&slow), Duration::from_millis(3500));
        let very = root.join("very");
        fs::create_dir_all(&very).unwrap();
        crate::features::record(&very, 0, Some(4000)).unwrap();
        assert_eq!(pick_budget(&very), CONNECT_BUDGET);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn profile_without_powershell() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-write-profile");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("data/warp")).unwrap();
        let profile = strategies::Strategy {
            name: "t".into(),
            endpoint: "162.159.192.1".into(),
            port: 2408,
            jc: 4,
            jmin: 40,
            jmax: 70,
            zapret: None,
        };
        assert!(
            !write_profile(&root, &profile).unwrap(),
            "без аккаунта нужна регистрация"
        );
        let key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        fs::write(root.join("data/warp/wgcf-account.toml"), "device_id = 'x'").unwrap();
        fs::write(
            root.join("data/warp/wgcf-profile.conf"),
            format!("[Interface]\nPrivateKey = {key}\nAddress = 172.16.0.2/32, 2606:4700:110::1/128\n[Peer]\nPublicKey = {key}\n"),
        )
        .unwrap();
        assert!(
            !write_profile(&root, &profile).unwrap(),
            "без reserved нужно его получить"
        );
        fs::write(root.join("data/warp/reserved.txt"), "[1, 2, 3]\n").unwrap();
        assert!(write_profile(&root, &profile).unwrap());
        let yaml = fs::read_to_string(root.join("data/mihomo/warp.yaml")).unwrap();
        for part in [
            "
  - name: WARP-WG
",
            "
    server: 162.159.192.1
",
            "
    port: 2408
",
            "
    ip: 172.16.0.2
",
            "
    ipv6: 2606:4700:110::1
",
            "
    private-key: AAAA",
            "
    amnezia-wg-option:
      jc: 4
      jmin: 40
      jmax: 70
",
            "
    reserved: [1, 2, 3]
",
        ] {
            assert!(yaml.contains(part), "{part}\n{yaml}");
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn custom_arguments_are_data_not_shell_commands() {
        assert_eq!(
            parse_args("--hostlist=\"D:\\my lists\\domains.txt\" --wf-tcp=443").unwrap(),
            vec!["--hostlist=D:\\my lists\\domains.txt", "--wf-tcp=443"]
        );
        assert!(parse_args("\"unfinished").is_err());
        assert!(parse_args("").is_err());
        assert!(strategy_args(
            &Settings {
                strategy: 0,
                ..Default::default()
            },
            &strategies::load(Path::new("missing-root"))
                .unwrap()
                .resolve(0, 0),
            Path::new(".")
        )
        .unwrap()
        .is_empty());
    }
}
