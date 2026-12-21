//! Интерфейс на GPUI: нижняя навигация, главный экран со статусом и кнопкой подключения,
//! страницы профилей, списков доменов, настроек и журнала, модальные окна поверх.
use crate::{
    engine::{Command, Event, Settings, Worker},
    features, platform, strategies, tray, update,
    vless::Vless,
};
mod home;
mod journal;
mod lists;
mod motion;
mod navigation;
mod profiles;
mod settings;
mod sources;
use navigation::segment;

use motion::{toggle, HoverFeedback};

use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::{
    collections::{HashMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

// Нейтральный тёмный фон и оранжевый акцент Cloudflare WARP.
const BACKGROUND: u32 = 0x101010;
const SIDEBAR: u32 = 0x161616;
const SURFACE: u32 = 0x1c1c1c;
const SURFACE_HOVER: u32 = 0x252524;
const BORDER: u32 = 0x383735;
const TEXT: u32 = 0xf5f5f4;
const MUTED: u32 = 0xafafad;
const ACCENT: u32 = 0xf59a4c;
const ACCENT_HOVER: u32 = 0xff9840;
const ON_ACCENT: u32 = 0x1c1004;
const OK: u32 = 0x4cc38a;
const WARN: u32 = 0xf0b429;
const ERROR: u32 = 0xf2666d;
const FONT: &str = "Golos Text";
const MONO: &str = "JetBrains Mono";
const FONT_FILES: &[&[u8]] = &[
    // GPUI's Linux renderer only recognizes Noto Color Emoji as a color font.
    #[cfg(windows)]
    include_bytes!("../assets/fonts/WarpEmoji.ttf"),
    include_bytes!("../assets/fonts/GolosText-Regular.ttf"),
    include_bytes!("../assets/fonts/GolosText-Medium.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
];

/// Светлая тема активна (системная светлая или выбранная вручную).
static LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn light() -> bool {
    LIGHT.load(std::sync::atomic::Ordering::Relaxed)
}

// Иконки Lucide, которых нет в базовом наборе gpui-kit.
gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        Power,
        Route,
        LayoutGrid,
        ListChecks,
        SlidersHorizontal,
        FileClock,
        Info,
        Check,
        ChevronLeft,
        ChevronUp,
        ChevronDown,
        ChevronRight,
        Expand,
        Shrink,
        FolderOpen,
        RotateCcw,
        RotateCw,
        LockKeyhole,
        ArrowRightLeft,
        ArrowUpDown,
        Search,
        Save,
        ListPlus,
        Plus,
        List,
        Monitor,
        Moon,
        Sun,
        PanelLeft,
        Settings2,
        RefreshCw,
        Sparkles,
        Archive,
        FileDown,
        FileUp,
        QrCode,
        ArrowUpRight,
        Lock,
        Link,
        CircleDashed,
        Package,
        BadgeCheck,
        Trophy,
        WandSparkles,
        CircleStop,
        CircleAlert,
        Loader,
        Ellipsis,
        Signal,
        ChevronsUpDown,
        Timer,
        ShieldCheck,
        Download,
        Clock,
        Activity,
        Tag,
        KeyRound,
        Clipboard,
        Minus,
        Square,
        Copy,
        X,
        TriangleAlert,
        Terminal,
        Globe,
        CircleCheck,
        Server,
        Pencil,
        Trash
    ]
);

struct AppAssets;
impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        // Знак «!W» (tools/make-icons.py): красится, как иконки Lucide, в цвет текста.
        if path == "icons/warp-mark.svg" {
            return Ok(Some(std::borrow::Cow::Borrowed(include_bytes!(
                "../assets/icons/warp-mark.svg"
            ))));
        }
        let service: Option<&'static [u8]> = match path {
            "icons/service-discord.svg" => {
                Some(include_bytes!("../assets/icons/service-discord.svg"))
            }
            "icons/service-youtube.svg" => {
                Some(include_bytes!("../assets/icons/service-youtube.svg"))
            }
            "icons/service-telegram.svg" => {
                Some(include_bytes!("../assets/icons/service-telegram.svg"))
            }
            "icons/service-meta.svg" => Some(include_bytes!("../assets/icons/service-meta.svg")),
            _ => None,
        };
        if let Some(bytes) = service {
            return Ok(Some(std::borrow::Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

/// Иконка Lucide из набора gpui-kit.
fn icon(name: &str, size: f32, color: Hsla) -> Icon {
    Icon::default()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size(px(size))
        .text_color(color)
}

/// Фон Ренат-мода при подключении / без подключения. Свои файлы в data/ главнее встроенных.
const RENAT_ON: [&str; 6] = [
    "data/renat-on.png",
    "data/renat-on.jpg",
    "data/renat.png",
    "data/renat.jpg",
    "app/assets/renat-on.jpg",
    "app/assets/renat-on.png",
];
const RENAT_OFF: [&str; 3] = [
    "data/renat-off.png",
    "data/renat-off.jpg",
    "app/assets/renat-off.jpg",
];

/// Радуга Ренат мода: оттенок бежит по кругу раз в 4 с, `shift` сдвигает его.
fn rainbow(shift: f32) -> Hsla {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let t = START.get_or_init(Instant::now).elapsed().as_secs_f32();
    hsla((t * 0.25 + shift).rem_euclid(1.0), 0.95, 0.6, 1.0)
}

/// Цвет палитры: константы заданы для тёмной темы, светлая подставляет пару.
/// В Ренат моде фон полупрозрачный (сквозь него видно фото), а акцент и рамки — радуга.
fn c(hex: u32) -> Hsla {
    if crate::mog::on() {
        match hex {
            BACKGROUND => return hsla(0., 0., 0.03, 0.25),
            SIDEBAR => return hsla(0.8, 0.6, 0.06, 0.55),
            SURFACE => return hsla(0., 0., 0.04, 0.45),
            SURFACE_HOVER => return hsla(0.75, 0.5, 0.1, 0.6),
            BORDER => return rainbow(0.5),
            TEXT => return hsla(0., 0., 1., 1.),
            MUTED => return rainbow(0.25).opacity(0.95),
            ACCENT => return rainbow(0.),
            ACCENT_HOVER => return rainbow(0.1),
            ON_ACCENT => return hsla(0., 0., 0.04, 1.),
            _ => {}
        }
    }
    let hex = if light() {
        match hex {
            BACKGROUND => 0xf4f4f2,
            SIDEBAR => 0xfafaf9,
            SURFACE => 0xffffff,
            SURFACE_HOVER => 0xf1f1ef,
            BORDER => 0xdededb,
            TEXT => 0x222220,
            MUTED => 0x61615f,
            ACCENT => 0xe87d26,
            ACCENT_HOVER => 0xf6821f,
            ON_ACCENT => 0x221106,
            OK => 0x1a9a5e,
            WARN => 0xb7791f,
            ERROR => 0xd4343d,
            other => other,
        }
    } else {
        hex
    };
    rgb(hex).into()
}

pub fn run(root: PathBuf, tray_start: bool, preview: bool) {
    gpui_kit::application()
        .with_assets(AppAssets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            let _ = cx.text_system().add_fonts(
                FONT_FILES
                    .iter()
                    .map(|f| std::borrow::Cow::Borrowed(*f))
                    .collect(),
            );
            let bounds = Bounds::centered(None, size(px(980.), px(760.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // Своя плашка: системный заголовок прозрачный, кнопки окна рисуем сами.
                titlebar: Some(TitlebarOptions {
                    title: Some("WARP Unblock".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_min_size: Some(size(px(720.), px(540.))),
                // Linux: рамку и кнопки окна рисуем сами (на GNOME серверных заголовков нет).
                app_id: cfg!(unix).then(|| "warp-unblock".to_owned()),
                window_decorations: cfg!(unix).then_some(WindowDecorations::Client),
                icon: image::load_from_memory(include_bytes!("../assets/icons/app.png"))
                    .ok()
                    .map(|icon| std::sync::Arc::new(icon.to_rgba8())),
                show: !tray_start || preview,
                focus: !tray_start || preview,
                ..Default::default()
            };
            let opened = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Main::new(root.clone(), tray_start, preview, window, cx))
            });
            match opened {
                Ok((_, view)) => {
                    let weak = view.downgrade();
                    let window = cx.windows().first().cloned();
                    if let Some(window) = window {
                        let _ = window.update(cx, |_, window, cx| {
                            window.on_window_should_close(cx, move |window, cx| {
                                weak.update(cx, |this, cx| this.should_close(window, cx))
                                    .unwrap_or(true)
                            });
                        });
                    }
                }
                Err(error) => {
                    platform::error_box(&format!("Не удалось открыть окно: {error:#}"));
                    cx.quit();
                }
            }
            cx.on_window_closed(|cx, _| cx.quit()).detach();
        });
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Home,
    Lists,
    Settings,
    Journal,
}

const PAGES: [(Page, &str, &str); 3] = [
    (Page::Home, "Связь", "globe"),
    (Page::Lists, "Списки", "list-checks"),
    (Page::Settings, "Настройки", "sliders-horizontal"),
];

enum Modal {
    Close,
    Onboarding,
    Update(update::Release),
    Installing(String, f32),
    Qr(qrcode::QrCode),
    Profiles,
    About,
}

enum UpdateMsg {
    Checked(Result<Option<update::Release>, String>, bool),
    Progress(String, f32),
    Done(Result<usize, String>),
}

struct Main {
    root: PathBuf,
    preview: bool,
    worker: Worker,
    settings: Settings,
    catalog: strategies::Catalog,
    page: Page,
    narrow: bool,
    viewport_height: f32,
    settings_tab: usize,
    list_tools: lists::ListTools,
    chooser: profiles::Chooser,
    services_checked: Option<Instant>,
    wave: home::WaveMotion,
    wave_tick: Instant,
    busy: bool,
    stage: Option<(usize, usize, String)>,
    batch: Option<(usize, usize, usize)>,
    stopping: bool,
    running: bool,
    status: String,
    checks: [(String, bool); 3],
    journal: journal::Journal,
    vless_warning: Option<String>,
    results: HashMap<usize, Option<u64>>,
    last_tail: Instant,
    /// Когда окно последний раз перерисовывалось по таймеру (в фоне — не чаще раза в секунду).
    last_frame: Instant,
    tray: Option<tray::Tray>,
    modal: Option<Modal>,
    allow_close: bool,
    started: Instant,
    // Списки доменов: три редактора и сообщение о сохранении.
    lists: Option<[Entity<TextareaState>; 3]>,
    list_tab: usize,
    list_message: String,
    custom_args: Entity<TextareaState>,
    sources: sources::Sources,
    // Фоновые задачи настроек.
    task_rx: Option<mpsc::Receiver<anyhow::Result<String>>>,
    task_message: String,
    services_rx: Option<mpsc::Receiver<Vec<features::Service>>>,
    services: Vec<features::Service>,
    update_rx: Option<mpsc::Receiver<UpdateMsg>>,
    update_message: String,
    pending_update: Option<update::Release>,
    install_after_stop: Option<update::Release>,
    theme_applied: bool,
    connected_since: Option<Instant>,
    /// Какую команду ждём от движка — для всплывашки с итогом.
    pending: Option<&'static str>,
    toasts: Vec<Toast>,
    toast_seq: usize,
}

struct Toast {
    id: usize,
    text: String,
    color: u32,
    born: Instant,
}

impl Main {
    fn new(
        root: PathBuf,
        tray_start: bool,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut settings = Settings::load(&root);
        let catalog = strategies::load(&root).unwrap_or_else(|_| {
            strategies::parse(include_str!("../../app/config/strategies.json"))
                .expect("built-in catalog")
        });
        settings.strategy = settings.strategy.min(catalog.len() - 1);
        let catalog_changed = !preview && features::sync_catalog(&root, &catalog, &mut settings);
        let worker = Worker::new(root.clone());
        worker.send(Command::Check);
        let tray = if preview {
            None
        } else {
            tray::Tray::new(worker.handle(), root.clone())
        };
        if tray_start && !preview {
            if tray.is_some() && settings.disclaimer_ack {
                // Тихий старт из автозапуска: окно скрыто, подключаемся сразу.
                worker.send(Command::Start(settings.clone()));
            } else {
                // Без иконки в трее скрытое окно не вернуть — показываем его.
                platform::show_main_window(true);
            }
        }
        if settings.autostart && !preview {
            // Обновить путь в задаче, если папку с программой перенесли.
            let root = root.clone();
            std::thread::spawn(move || {
                let _ = platform::set_autostart(true, &root);
            });
        }
        let custom_args = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_value(settings.custom_args.clone(), window, cx);
            state
        });
        cx.subscribe(&custom_args, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        let sources = sources::Sources::new(&settings, window, cx);
        let results = load_results(&root);
        let mut this = Self {
            root,
            preview,
            worker,
            settings,
            catalog,
            page: Page::Home,
            narrow: false,
            viewport_height: 760.,
            settings_tab: 0,
            list_tools: lists::ListTools::new(window, cx),
            chooser: profiles::Chooser::new(window, cx),
            services_checked: None,
            wave: home::WaveMotion::default(),
            wave_tick: Instant::now(),
            busy: true,
            stage: None,
            batch: None,
            stopping: false,
            running: false,
            status: "Проверяю файлы…".into(),
            checks: [
                ("Ожидание проверки".into(), false),
                ("Ожидание проверки".into(), false),
                ("Тоннель выключен".into(), false),
            ],
            journal: journal::Journal::new(window, cx),
            vless_warning: None,
            results,
            last_tail: Instant::now(),
            last_frame: Instant::now(),
            tray,
            modal: None,
            allow_close: false,
            started: Instant::now(),
            lists: None,
            list_tab: 0,
            list_message: String::new(),
            custom_args,
            sources,
            task_rx: None,
            task_message: String::new(),
            services_rx: None,
            services: Vec::new(),
            update_rx: None,
            update_message: String::new(),
            pending_update: None,
            install_after_stop: None,
            theme_applied: false,
            connected_since: None,
            pending: None,
            toasts: Vec::new(),
            toast_seq: 0,
        };
        if catalog_changed {
            this.log("[warp] Profile catalog updated. Selection and stats reset.".into());
        }
        if (!preview && !this.settings.disclaimer_ack)
            || (preview && std::env::var("WARP_PREVIEW_STATE").as_deref() == Ok("onboarding"))
        {
            this.modal = Some(Modal::Onboarding);
        }
        if this.settings.check_updates
            && (!preview || std::env::var_os("WARP_PREVIEW_UPDATE").is_some())
        {
            this.check_updates(false);
        }
        // Опрос движка и анимация: таймер на главном потоке, живёт и при скрытом окне.
        cx.spawn_in(window, async move |this, cx| loop {
            let renat = this
                .update_in(cx, |this, window, cx| {
                    this.tick(window, cx);
                    window.is_window_active()
                        && (this.settings.renat
                            || (this.page == Page::Home
                                && this.modal.is_none()
                                && !cx.reduce_motion()
                                && (this.busy || this.running || this.wave.active > 0.)))
                })
                .unwrap_or(false);
            if this.upgrade().is_none() {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(if renat { 33 } else { 120 }))
                .await;
        })
        .detach();
        this
    }

    // ---------- состояние ----------

    fn action(&mut self, command: Command, status: &str) {
        self.pending = Some(match command {
            Command::Start(_) => "start",
            Command::Stop | Command::Shutdown => "stop",
            Command::Test(_) => "test",
            Command::Auto(_) | Command::Best(_) => "pick",
            Command::Check => "check",
        });
        if matches!(
            command,
            Command::Best(_) | Command::Auto(_) | Command::Test(_)
        ) {
            self.chooser.test_result = None;
        }
        self.stopping = matches!(command, Command::Stop);
        self.busy = true;
        self.stage = None;
        self.batch = None;
        self.status = status.into();
        self.worker.send(command);
    }

    fn connect_settings(&mut self) -> Settings {
        let _ = self.settings.save(&self.root);
        self.settings.clone()
    }

    fn toast(&mut self, text: impl Into<String>, color: u32) {
        self.toast_seq += 1;
        self.toasts.push(Toast {
            id: self.toast_seq,
            text: text.into(),
            color,
            born: Instant::now(),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    fn log(&mut self, text: String) {
        crate::engine::append_log(&self.root, &text);
        self.journal.record(text);
    }

    fn healthy(&self) -> bool {
        self.running && self.checks.iter().all(|(_, ok)| *ok)
    }

    fn locked(&self) -> bool {
        self.task_rx.is_some()
    }

    fn title(&self) -> String {
        if self.busy {
            self.status.clone()
        } else if self.running && self.healthy() {
            "Подключено".into()
        } else if self.running {
            "Нет связи с WARP".into()
        } else {
            self.status.clone()
        }
    }

    fn hue(&self) -> f32 {
        (self.started.elapsed().as_secs_f32() * 0.25).rem_euclid(1.0)
    }

    fn accent(&self) -> Hsla {
        if self.settings.renat {
            hsla(self.hue(), 0.9, 0.55, 1.0)
        } else {
            c(ACCENT)
        }
    }

    /// Тема: «system» следует за системой, «light»/«dark» — выбор пользователя.
    fn sync_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let want = match self.settings.theme.as_str() {
            "light" => true,
            "dark" => false,
            _ => matches!(
                window.appearance(),
                WindowAppearance::Light | WindowAppearance::VibrantLight
            ),
        };
        if want != light() || !self.theme_applied {
            LIGHT.store(want, std::sync::atomic::Ordering::Relaxed);
            let mode = if want {
                gpui_kit::component::ThemeMode::Light
            } else {
                gpui_kit::component::ThemeMode::Dark
            };
            gpui_kit::component::Theme::change(mode, Some(window), cx);
            gpui_kit::component::Theme::update(cx, |theme| {
                theme.font_family = FONT.into();
                theme.mono_font_family = MONO.into();
                theme.mono_font_size = px(13.);
                theme.radius = px(10.);
                theme.focus_ring = false;
                theme.scrollbar_mode = gpui_kit::base::ScrollbarMode::Always;
                theme.colors.foreground = c(TEXT);
                theme.colors.muted_foreground = c(MUTED);
                theme.colors.border = c(BORDER);
                theme.colors.input = c(BORDER);
                theme.colors.ring = c(ACCENT);
                theme.colors.caret = c(ACCENT);
                theme.colors.selection = c(ACCENT).opacity(if want { 0.26 } else { 0.36 });
                theme.colors.scrollbar_thumb = c(MUTED).opacity(0.52);
                theme.colors.scrollbar_thumb_hover = c(ACCENT).opacity(0.85);
                theme.colors.popover = c(SURFACE);
                theme.colors.popover_foreground = c(TEXT);
            });
            self.theme_applied = true;
        }
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_theme(window, cx);
        let animate = self.page == Page::Home
            && self.modal.is_none()
            && window.is_window_active()
            && !cx.reduce_motion();
        self.wave.advance(
            self.wave_tick.elapsed().as_secs_f32().min(0.1),
            self.busy && !self.stopping,
            self.running && !self.stopping,
            self.healthy(),
            animate,
        );
        self.wave_tick = Instant::now();
        // Linux: трей и второй запуск просят показать/спрятать окно через platform.
        if let Some(show) = platform::take_window_request() {
            if show {
                window.activate_window();
            } else {
                window.minimize_window();
            }
        }
        let mut changed = false;
        while let Ok(event) = self.worker.rx.try_recv() {
            changed = true;
            match event {
                Event::Log(text) => self.journal.record(text),
                Event::VlessWarning(warning) => {
                    if self.vless_warning != warning {
                        if let Some(message) = &warning {
                            self.toast(message.clone(), WARN);
                        }
                        self.vless_warning = warning;
                    }
                }
                Event::State {
                    busy,
                    running,
                    status,
                } => {
                    if running && !self.running {
                        self.connected_since = Some(Instant::now());
                    }
                    if !running {
                        self.services.clear();
                        self.services_rx = None;
                        self.services_checked = None;
                        self.connected_since = None;
                        if !busy {
                            self.vless_warning = None;
                        }
                    }
                    self.busy = busy;
                    self.running = running;
                    if !busy {
                        self.stage = None;
                        self.batch = None;
                        self.stopping = false;
                        if matches!(self.modal, Some(Modal::Profiles)) {
                            self.reload_results();
                        }
                        match self.pending.take() {
                            Some("start") if running => {
                                self.toast(format!("Подключено · {}", self.profile_name()), OK)
                            }
                            Some("start") => self.toast(status.clone(), ERROR),
                            Some("stop") => self.toast("Отключено", MUTED),
                            Some("test") | Some("pick") => self.toast(status.clone(), ACCENT),
                            _ => {}
                        }
                    }
                    self.status = status;
                }
                Event::Check(index, text, ok) => {
                    if index == 2 && !ok && self.checks[2].1 && self.running && !self.busy {
                        self.toast("Связь с WARP пропала", ERROR);
                    }
                    if let Some(check) = self.checks.get_mut(index) {
                        *check = (text, ok);
                    }
                }
                Event::Stage(done, total, text) => self.stage = Some((done, total, text)),
                Event::Batch(batch) => self.batch = batch,
                Event::ProfileTest(index, delay) => {
                    self.chooser.test_result = Some((index, delay));
                }
                Event::FirstPickOffset(offset) => {
                    // The worker has already persisted the offset before starting its sweep.
                    self.settings.first_pick_offset = Some(offset);
                }
                Event::Selected(index, endpoint) => {
                    self.chooser.test_result = None;
                    self.chooser.index = index;
                    self.chooser.endpoint = self.catalog.endpoint_index(&endpoint);
                    self.chooser.custom = false;
                    self.settings.strategy = index;
                    self.settings.endpoint = endpoint;
                    self.settings.first_pick_offset = None;
                    self.settings.custom = false;
                }
            }
        }
        self.poll_source_check(cx);
        if let Some(result) = self.task_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.task_rx = None;
            let (message, color) = match result {
                Ok(text) => {
                    if text.starts_with("Импортировано.") {
                        self.settings = Settings::load(&self.root);
                        self.lists = None;
                        self.list_message.clear();
                        self.settings.strategy = self.settings.strategy.min(self.catalog.len() - 1);
                        self.custom_args.update(cx, |s, cx| {
                            s.set_value(self.settings.custom_args.clone(), window, cx)
                        });
                        self.sources.reload(&self.settings, window, cx);
                    }
                    (text, OK)
                }
                Err(error) => (format!("Ошибка: {error:#}"), ERROR),
            };
            self.toast(message.clone(), color);
            self.task_message = message;
        }
        if let Some(result) = self.services_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            let ok = result.iter().filter(|s| s.ok).count();
            let total = result.len();
            self.toast(
                format!("Сервисы через WARP: доступно {ok} из {total}"),
                if ok == total { OK } else { WARN },
            );
            self.services_checked = Some(Instant::now());
            self.services = result;
            self.services_rx = None;
        }
        self.toasts
            .retain(|toast| toast.born.elapsed() < Duration::from_millis(4500));
        while let Some(message) = self.update_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.on_update(message);
        }
        if let Some(release) = self.install_after_stop.take() {
            if self.running || self.busy {
                self.install_after_stop = Some(release);
            } else {
                self.start_install(release);
            }
        }
        // Результаты профилей и хвост лога mihomo нужны только на своих страницах.
        if self.last_tail.elapsed() > Duration::from_secs(1) {
            if self.page == Page::Journal {
                self.journal.refresh(&self.root, window, cx);
            }
            if self.busy && matches!(self.modal, Some(Modal::Profiles)) {
                self.reload_results();
            }
            self.last_tail = Instant::now();
        }
        if tray::QUIT.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.quit(cx);
            return;
        }
        // Только предпросмотр: WARP_PREVIEW_STATE=busy|on|error показывает интерфейс в этом состоянии,
        // cycle — по кругу отключено → подключаю → работает → ошибка, по 3 с (для переходов).
        if self.preview {
            if let Ok(mut state) = std::env::var("WARP_PREVIEW_STATE") {
                if state == "cycle" {
                    let step = self.started.elapsed().as_secs() / 3 % 4;
                    state = ["idle", "busy", "on", "error"][step as usize].into();
                }
                let all = |ok| std::array::from_fn(|i| (format!("Проверка {i}"), ok));
                match state.as_str() {
                    "idle" => {
                        self.status = "Отключено".into();
                        self.checks[2] = ("Тоннель выключен".into(), false);
                        (self.busy, self.running) = (false, false);
                        (self.batch, self.stage) = (None, None);
                    }
                    "busy" => {
                        (self.busy, self.running, self.status) = (true, false, "Подключаю…".into());
                        self.batch = Some((3, 12, 1));
                        self.stage = Some((2, 6, "Поднимаю TUN".into()));
                    }
                    "on" => {
                        (self.busy, self.running) = (false, true);
                        (self.batch, self.stage) = (None, None);
                        self.checks = all(true);
                        self.checks[2].0 = "WARP отвечает · 42 мс".into();
                    }
                    "error" => {
                        (self.busy, self.running) = (false, true);
                        (self.batch, self.stage) = (None, None);
                        self.checks = all(false);
                    }
                    _ => {}
                }
            }
        }
        if self.page == Page::Lists && self.lists.is_none() && self.list_message.is_empty() {
            self.load_lists(window, cx);
        }
        let healthy = self.healthy();
        if let Some(tray) = &mut self.tray {
            let look = if self.busy {
                tray::Look::Busy
            } else if healthy {
                tray::Look::Ok
            } else if self.running {
                tray::Look::Error
            } else {
                tray::Look::Off
            };
            let tip = if self.busy {
                self.status.as_str()
            } else if self.running && healthy {
                "Обход работает"
            } else if self.running {
                "Нет связи с WARP"
            } else {
                "Отключено"
            };
            tray.update(look, tip);
        }
        // Активное окно перерисовываем каждый тик (анимации), в фоне — при событиях движка
        // и раз в секунду для таймера работы: так свёрнутое окно почти не ест CPU.
        if changed
            || window.is_window_active()
            || self.last_frame.elapsed() >= Duration::from_secs(1)
        {
            self.last_frame = Instant::now();
            cx.notify();
        }
    }

    fn should_close(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.allow_close {
            return true;
        }
        if self.settings.close_to_tray && self.tray.is_some() {
            platform::show_main_window(false);
            return false;
        }
        if self.running || self.busy {
            self.modal = Some(Modal::Close);
            cx.notify();
            return false;
        }
        self.worker.send(Command::Shutdown);
        true
    }

    fn quit(&mut self, cx: &mut Context<Self>) {
        self.allow_close = true;
        self.worker.send(Command::Shutdown);
        // Дать движку остановить дочерние процессы; Job Object всё равно завершит их при выходе.
        std::thread::sleep(Duration::from_millis(300));
        cx.quit();
    }

    // ---------- обновления ----------

    fn check_updates(&mut self, manual: bool) {
        if self.update_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        if manual {
            self.update_message = "Проверяю обновления…".into();
        }
        std::thread::spawn(move || {
            let result = update::check().map_err(|e| format!("{e:#}"));
            let _ = tx.send(UpdateMsg::Checked(result, manual));
        });
    }

    fn on_update(&mut self, message: UpdateMsg) {
        match message {
            UpdateMsg::Checked(result, manual) => {
                self.update_rx = None;
                match result {
                    Ok(Some(release)) => {
                        self.update_message = format!("Доступна {}", release.tag);
                        self.pending_update = Some(release.clone());
                        let skipped = !manual && self.settings.skip_version == release.tag;
                        if !skipped && self.modal.is_none() {
                            self.modal = Some(Modal::Update(release));
                        }
                    }
                    Ok(None) => {
                        self.update_message = format!("Версия {} актуальна", update::VERSION);
                        if manual {
                            self.toast(self.update_message.clone(), OK);
                        }
                    }
                    Err(error) if manual => {
                        self.update_message = format!("Не удалось проверить: {error}");
                        self.toast(self.update_message.clone(), ERROR);
                    }
                    Err(_) => {}
                }
            }
            UpdateMsg::Progress(text, fraction) => {
                self.modal = Some(Modal::Installing(text, fraction));
            }
            UpdateMsg::Done(result) => {
                self.update_rx = None;
                match result {
                    Ok(_) => match update::restart() {
                        Ok(()) => {
                            self.allow_close = true;
                            self.worker.send(Command::Shutdown);
                            std::process::exit(0);
                        }
                        Err(error) => {
                            self.modal = None;
                            self.update_message =
                                format!("Обновление установлено, перезапустите вручную: {error:#}");
                        }
                    },
                    Err(error) => {
                        self.modal = None;
                        self.update_message = format!("Обновление не установлено: {error}");
                        self.log("[update] Installation failed.".into());
                    }
                }
            }
        }
    }

    fn begin_install(&mut self, release: update::Release) {
        self.modal = Some(Modal::Installing("Останавливаю соединение…".into(), 0.0));
        if self.running || self.busy {
            self.action(Command::Stop, "Отключаю для обновления…");
            self.install_after_stop = Some(release);
        } else {
            self.start_install(release);
        }
    }

    fn start_install(&mut self, release: update::Release) {
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        let root = self.root.clone();
        std::thread::spawn(move || {
            let progress = |step: update::Step| {
                let message = match step {
                    update::Step::Download(done, total) => UpdateMsg::Progress(
                        format!(
                            "Скачиваю {:.1} из {:.1} МБ",
                            done as f64 / 1048576.0,
                            total as f64 / 1048576.0
                        ),
                        if total > 0 {
                            done as f32 / total as f32 * 0.85
                        } else {
                            0.0
                        },
                    ),
                    update::Step::Verify => UpdateMsg::Progress("Проверяю SHA-256…".into(), 0.9),
                    update::Step::Install => {
                        UpdateMsg::Progress("Устанавливаю файлы…".into(), 0.95)
                    }
                };
                let _ = tx.send(message);
            };
            let result = features::guarded(|| {
                update::install(&root, &release, &progress).map(|n| n.to_string())
            });
            let _ = tx.send(UpdateMsg::Done(
                result
                    .map(|n| n.parse().unwrap_or(0))
                    .map_err(|e| format!("{e:#}")),
            ));
        });
    }

    // ---------- настройки ----------

    fn task(&mut self, task: impl FnOnce() -> anyhow::Result<String> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.task_rx = Some(rx);
        self.task_message = "Выполняю…".into();
        std::thread::spawn(move || {
            let _ = tx.send(features::guarded(task));
        });
    }

    fn save_settings(&mut self) {
        let _ = self.settings.save(&self.root);
    }

    fn load_lists(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match features::read_lists(&self.root) {
            Ok(values) => {
                self.list_tools.original = values.clone();
                let editors = values.map(|text| {
                    cx.new(|cx| {
                        let mut state = TextareaState::new(window, cx).soft_wrap(false);
                        state.set_value(text, window, cx);
                        state
                    })
                });
                self.lists = Some(editors);
            }
            Err(error) => self.list_message = format!("Не удалось прочитать списки: {error}"),
        }
    }

    fn save_lists(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editors) = &self.lists else { return };
        let values: [String; 3] = std::array::from_fn(|i| editors[i].read(cx).value().to_string());
        match features::save_lists(&self.root, &values) {
            Ok(saved) => {
                self.list_tools.original = saved.clone();
                for (editor, text) in editors.iter().zip(saved) {
                    editor.update(cx, |state, cx| state.set_value(text, window, cx));
                }
                self.list_message =
                    "Списки сохранены. Применятся при следующем подключении.".into();
                self.toast("Списки доменов сохранены", OK);
            }
            Err(error) => {
                self.list_message = format!("Не сохранено: {error:#}");
                self.toast(self.list_message.clone(), ERROR);
            }
        }
    }
}

// ---------- элементы ----------

fn text(value: impl Into<SharedString>, size: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .text_color(c(color))
        .child(crate::mog::mog(value.into()))
}

fn tile_fill() -> Background {
    let edge = if crate::mog::on() {
        c(SURFACE)
    } else {
        rgb(if light() { 0xfffcf9 } else { 0x262421 }).into()
    };
    linear_gradient(
        135.,
        linear_color_stop(edge, 0.),
        linear_color_stop(c(SURFACE), 0.82),
    )
}

// Two soft pools of warm light stay anchored to the window as pages scroll.
fn ambient_light() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let width = bounds.size.width;
            let height = bounds.size.height;
            let radius = width.min(height) * 0.32;
            for (x, y, opacity) in [(0.95, 0.04, 0.15), (0.17, 1.10, 0.075)] {
                let area = Bounds::centered_at(
                    bounds.origin + point(width * x, height * y),
                    size(radius * 2., radius * 2.),
                );
                let glow = BoxShadow::new(px(0.), px(0.), c(ACCENT).opacity(opacity))
                    .blur_radius(radius * 1.15);
                window.paint_drop_shadows(area, radius.into(), &[glow]);
            }
        },
    )
    .absolute()
    .inset_0()
}

fn card() -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p(px(18.))
        .rounded(px(14.))
        .bg(tile_fill())
        .border_1()
        .border_color(c(BORDER))
        .shadow(vec![BoxShadow {
            color: hsla(0.07, 0.10, 0.06, if light() { 0.065 } else { 0.22 }),
            offset: point(px(0.), px(4.)),
            blur_radius: px(16.),
            spread_radius: px(0.),
            inset: false,
        }])
}

fn dot(color: Hsla, size: f32) -> Div {
    div().size(px(size)).rounded_full().bg(color).flex_none()
}

/// Обычная кнопка: `primary` — с акцентной заливкой.
fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
    accent: Hsla,
) -> Stateful<Div> {
    let base = div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_center()
        .px(px(16.))
        .h(px(36.))
        .rounded(px(10.))
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .border_1();
    let base = if primary {
        base.bg(accent)
            .border_color(accent)
            .text_color(c(ON_ACCENT))
    } else {
        base.bg(c(SURFACE_HOVER))
            .border_color(c(BORDER))
            .text_color(c(TEXT))
    };
    let base = if enabled {
        if primary {
            base.cursor_pointer()
                .tinted_hover(9., hsla(0., 0., 1., 0.14))
        } else {
            base.cursor_pointer().soft_hover(9.)
        }
    } else {
        base.bg(transparent_black())
            .border_color(c(BORDER))
            .text_color(c(MUTED))
    };
    let label = label.into();
    base.when(!label.is_empty(), |s| s.child(crate::mog::mog(label)))
}

/// Подсказка при наведении на неактивный элемент: почему он недоступен.
fn why(element: Stateful<Div>, reason: Option<&'static str>) -> Stateful<Div> {
    match reason {
        Some(reason) => element.tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(crate::mog::mog(reason.into()))
                .build(window, cx)
        }),
        None => element,
    }
}

fn progress_bar(fraction: f32, height: f32, color: Hsla) -> Div {
    div()
        .w_full()
        .h(px(height))
        .rounded_full()
        .bg(c(SURFACE_HOVER))
        .child(
            div()
                .h_full()
                .rounded_full()
                .bg(color)
                .w(relative(fraction.clamp(0.0, 1.0))),
        )
}

// ---------- страницы ----------

impl Main {
    /// Почему кнопка подключения сейчас недоступна; None — доступна.
    fn power_blocked(&self) -> Option<&'static str> {
        if self.preview {
            Some("В предпросмотре подключение недоступно")
        } else if self.stopping {
            Some("Идёт отключение")
        } else if self.locked() || self.install_after_stop.is_some() {
            Some("Дождитесь окончания текущей операции")
        } else {
            None
        }
    }

    fn profile_name(&self) -> String {
        if self.settings.custom {
            "свои аргументы winws".into()
        } else {
            let address = if self.settings.endpoint.is_empty() {
                self.catalog.endpoints[0].as_str()
            } else {
                self.settings.endpoint.as_str()
            };
            format!(
                "{} · {address}",
                self.catalog.profiles[self.settings.strategy].name
            )
        }
    }

    fn modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let accent = self.accent();
        let modal = self.modal.as_ref()?;
        let body = match modal {
            Modal::Profiles => self.profiles(cx),
            Modal::About => return Some(self.about(cx)),
            Modal::Onboarding => self.onboarding(cx),
            Modal::Close => card()
                .w(px(420.))
                .child(text("Закрыть приложение?", 20., TEXT).font_weight(FontWeight::MEDIUM))
                .child(text("Подключение будет остановлено.", 14., MUTED))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(button("stay", "Остаться", false, true, accent).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ))
                        .child(
                            button("close", "Остановить и закрыть", true, true, accent)
                                .on_click(cx.listener(|this, _, _, cx| this.quit(cx))),
                        ),
                ),
            Modal::Update(release) => {
                let notes = if release.notes.is_empty() {
                    "Описание изменений не указано.".to_owned()
                } else {
                    plain_notes(&release.notes)
                };
                let mb = release.zip.size as f64 / 1048576.0;
                let install = release.clone();
                let skip = release.tag.clone();
                let page = release.page.clone();
                card()
                    .w(px(560.))
                    .max_h(px(560.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(dot(accent, 10.))
                            .child(
                                text(format!("Доступна версия {}", release.tag), 20., TEXT)
                                    .font_weight(FontWeight::MEDIUM),
                            ),
                    )
                    .child(text(
                        format!(
                            "У вас {}. Архив {:.1} МБ, проверяется по SHA-256. Ваши настройки, аккаунт и списки доменов сохранятся.",
                            update::VERSION,
                            mb
                        ),
                        13.,
                        MUTED,
                    ))
                    .child(
                        div()
                            .id("notes")
                            .flex_1()
                            .min_h(px(80.))
                            .max_h(px(300.))
                            .overflow_y_scroll()
                            .p(px(12.))
                            .rounded(px(10.))
                            .bg(c(BACKGROUND))
                            .text_size(px(13.))
                            .text_color(c(TEXT))
                            .child(notes),
                    )
                    .when(self.running || self.busy, |s| {
                        s.child(text(
                            "Соединение будет отключено на время установки, затем программа перезапустится.",
                            13.,
                            WARN,
                        ))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_end()
                            .gap_2()
                            .child(button("skip", "Пропустить версию", false, true, accent).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.settings.skip_version = skip.clone();
                                    this.save_settings();
                                    this.modal = None;
                                    cx.notify();
                                }),
                            ))
                            .child(button("page", "Что нового", false, true, accent).on_click(
                                move |_, _, _| {
                                    let _ = platform::open_url(&page);
                                },
                            ))
                            .child(button("later", "Позже", false, true, accent).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.modal = None;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                why(button("update-now", "Обновить", true, !self.preview, accent), self.preview.then_some("В предпросмотре установка недоступна"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.preview {
                                            this.begin_install(install.clone());
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
            }
            Modal::Installing(label, fraction) => card()
                .w(px(440.))
                .child(text("Обновление", 20., TEXT).font_weight(FontWeight::MEDIUM))
                .child(text(label.clone(), 14., MUTED))
                .child(progress_bar(*fraction, 10., accent))
                .child(text(
                    "Не закрывайте программу — она перезапустится сама.",
                    13.,
                    MUTED,
                )),
            Modal::Qr(code) => {
                let n = code.width();
                let cell = (320.0 / (n + 8) as f32).floor().max(2.0);
                let mut grid = div()
                    .flex()
                    .flex_col()
                    .p(px(cell * 4.))
                    .bg(gpui_kit::white());
                for y in 0..n {
                    let mut row = div().flex();
                    for x in 0..n {
                        let dark = code[(x, y)] == qrcode::Color::Dark;
                        row =
                            row.child(div().size(px(cell)).when(dark, |s| s.bg(gpui_kit::black())));
                    }
                    grid = grid.child(row);
                }
                card()
                    .items_center()
                    .child(
                        text("Профиль WARP для телефона", 20., TEXT)
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(text(
                        "Содержит приватный ключ. Импортируйте в приложении Android: Настройки → Данные → QR.",
                        13.,
                        MUTED,
                    ))
                    .child(grid)
                    .child(button("qr-close", "Закрыть", false, true, accent).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.modal = None;
                            cx.notify();
                        }),
                    ))
            }
        };
        Some(
            div()
                .id("modal-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(0., 0., 0., if light() { 0.35 } else { 0.6 }))
                .occlude()
                .child(
                    body.shadow_lg().with_animation(
                        "modal-in",
                        Animation::new(Duration::from_millis(230))
                            .with_easing(|t| 1. - (1. - t).powi(3)),
                        |el, t| el.opacity(t).mt(px((1.0 - t) * 12.)),
                    ),
                )
                .into_any_element(),
        )
    }

    fn toasts_view(&self) -> Option<AnyElement> {
        if self.toasts.is_empty() {
            return None;
        }
        let mut column = div()
            .absolute()
            .bottom(px(76.))
            .right(px(18.))
            .w(px(340.))
            .flex()
            .flex_col()
            .gap_2();
        for toast in &self.toasts {
            column = column.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px(px(14.))
                    .py(px(12.))
                    .rounded(px(12.))
                    .bg(c(SURFACE))
                    .border_1()
                    .border_color(c(BORDER))
                    .shadow_lg()
                    .child(dot(c(toast.color), 9.))
                    .child(text(toast.text.clone(), 13., TEXT).flex_1().min_w_0())
                    .with_animation(
                        ("toast", toast.id),
                        Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()),
                        |el, t| el.opacity(t).ml(px((1.0 - t) * 24.)),
                    ),
            );
        }
        Some(column.into_any_element())
    }

    /// Фото Ренат мода: своё из data/ или встроенное, своё для подключения и простоя.
    fn renat_photo(&self) -> Option<PathBuf> {
        if !self.settings.renat {
            return None;
        }
        let candidates: &[&str] = if self.running { &RENAT_ON } else { &RENAT_OFF };
        candidates
            .iter()
            .map(|name| self.root.join(name))
            .find(|path| path.is_file())
    }

    fn backdrop(&self) -> Option<AnyElement> {
        let path = self.renat_photo()?;
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    img(path)
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .opacity(0.9),
                )
                .into_any_element(),
        )
    }
}

/// Linux: перетаскивание плашки и двойной клик (на Windows это зоны `WindowControlArea`).
fn linux_drag(element: Stateful<Div>) -> Stateful<Div> {
    #[cfg(unix)]
    let element = element.on_mouse_down(MouseButton::Left, |event, window, _| {
        if event.click_count == 2 {
            window.zoom_window();
        } else {
            window.start_window_move();
        }
    });
    element
}

/// Кнопки окна: на Windows их обрабатывает система по зонам, на Linux — обычные клики.
fn linux_buttons(
    minimize: Stateful<Div>,
    maximize: Stateful<Div>,
    close: Stateful<Div>,
    cx: &mut Context<Main>,
) -> impl IntoElement {
    #[cfg(unix)]
    let (minimize, maximize, close) = (
        minimize
            .cursor_pointer()
            .on_click(cx.listener(|_, _, window, _| window.minimize_window())),
        maximize
            .cursor_pointer()
            .on_click(cx.listener(|_, _, window, _| window.zoom_window())),
        close
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                if this.should_close(window, cx) {
                    window.remove_window();
                }
            })),
    );
    #[cfg(not(unix))]
    let _ = cx;
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_1()
        .pr_2()
        .child(minimize)
        .child(maximize)
        .child(close)
}

/// Linux: невидимые края окна для изменения размера (рамки без серверных заголовков нет).
fn resize_handles() -> Vec<AnyElement> {
    #[cfg(unix)]
    {
        const EDGE: f32 = 5.;
        const CORNER: f32 = 12.;
        let handle = |id: &'static str, edge: ResizeEdge, cursor: CursorStyle| {
            div()
                .id(id)
                .absolute()
                .cursor(cursor)
                .on_mouse_down(MouseButton::Left, move |_, window, _| {
                    window.start_window_resize(edge)
                })
        };
        vec![
            handle("rz-top", ResizeEdge::Top, CursorStyle::ResizeUpDown)
                .top_0()
                .left(px(CORNER))
                .right(px(CORNER))
                .h(px(EDGE))
                .into_any_element(),
            handle("rz-bottom", ResizeEdge::Bottom, CursorStyle::ResizeUpDown)
                .bottom_0()
                .left(px(CORNER))
                .right(px(CORNER))
                .h(px(EDGE))
                .into_any_element(),
            handle("rz-left", ResizeEdge::Left, CursorStyle::ResizeLeftRight)
                .left_0()
                .top(px(CORNER))
                .bottom(px(CORNER))
                .w(px(EDGE))
                .into_any_element(),
            handle("rz-right", ResizeEdge::Right, CursorStyle::ResizeLeftRight)
                .right_0()
                .top(px(CORNER))
                .bottom(px(CORNER))
                .w(px(EDGE))
                .into_any_element(),
            handle(
                "rz-tl",
                ResizeEdge::TopLeft,
                CursorStyle::ResizeUpLeftDownRight,
            )
            .top_0()
            .left_0()
            .size(px(CORNER))
            .into_any_element(),
            handle(
                "rz-tr",
                ResizeEdge::TopRight,
                CursorStyle::ResizeUpRightDownLeft,
            )
            .top_0()
            .right_0()
            .size(px(CORNER))
            .into_any_element(),
            handle(
                "rz-bl",
                ResizeEdge::BottomLeft,
                CursorStyle::ResizeUpRightDownLeft,
            )
            .bottom_0()
            .left_0()
            .size(px(CORNER))
            .into_any_element(),
            handle(
                "rz-br",
                ResizeEdge::BottomRight,
                CursorStyle::ResizeUpLeftDownRight,
            )
            .bottom_0()
            .right_0()
            .size(px(CORNER))
            .into_any_element(),
        ]
    }
    #[cfg(not(unix))]
    Vec::new()
}

impl Render for Main {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::mog::ON.store(self.settings.renat, std::sync::atomic::Ordering::Relaxed);
        self.viewport_height = window.viewport_size().height.as_f32();
        self.narrow = window.viewport_size().width < px(840.) || self.viewport_height < 685.;
        let page = match self.page {
            Page::Home => self.home(cx),
            Page::Lists => self.lists_page(cx),
            Page::Settings => self.settings_page(cx),
            Page::Journal => self.journal_page(cx),
        };
        let page = page.with_animation(
            SharedString::from(format!("page-{:?}", self.page)),
            Animation::new(Duration::from_millis(if cx.reduce_motion() {
                0
            } else {
                180
            }))
            .with_easing(ease_out_quint()),
            |el, t| el.opacity(t),
        );
        let modal = self.modal(cx);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape"
                    && matches!(this.modal, Some(Modal::Profiles | Modal::About))
                {
                    if this.chooser.addresses {
                        this.chooser.addresses = false;
                    } else {
                        this.modal = None;
                    }
                    cx.notify();
                }
            }))
            .font_family(FONT)
            .text_color(c(TEXT))
            .bg(c(BACKGROUND))
            .when(!self.settings.renat, |s| s.child(ambient_light()))
            .children(self.backdrop())
            .child(self.title_bar(window, cx))
            .children(resize_handles())
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(page),
            )
            .child(self.dock(cx))
            .children(modal)
            .children(self.toasts_view())
    }
}

/// Markdown релиза в простой текст: без решёток заголовков и звёздочек выделения.
fn plain_notes(markdown: &str) -> String {
    markdown
        .lines()
        .map(|line| {
            line.trim_start_matches('#')
                .trim_start()
                .replace("**", "")
                .replace('`', "")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn load_results(root: &Path) -> HashMap<usize, Option<u64>> {
    let Ok(data) = fs::read(root.join("data/strategy-results.json")) else {
        return HashMap::new();
    };
    let Ok(items) = serde_json::from_slice::<Vec<serde_json::Value>>(&data) else {
        return HashMap::new();
    };
    // У профиля может быть несколько попыток на разных адресах: важна хоть одна удачная.
    let mut results = HashMap::new();
    for item in &items {
        let Some(index) = item["index"].as_u64() else {
            continue;
        };
        let delay = item["delay_ms"].as_u64();
        let entry = results.entry(index as usize).or_insert(delay);
        if entry.is_none() {
            *entry = delay;
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::{AppAssets, AssetSource, PAGES};
    #[test]
    fn embedded_lucide_icons_load() {
        for name in PAGES.iter().map(|(_, _, glyph)| *glyph).chain([
            "power",
            "service-discord",
            "service-youtube",
            "service-telegram",
            "service-meta",
            "signal",
            "chevrons-up-down",
            "timer",
            "file-clock",
            "layout-grid",
            "route",
            "tag",
            "key-round",
            "clipboard",
            "minus",
            "square",
            "x",
            "copy",
            "triangle-alert",
            "terminal",
            "globe",
            "circle-check",
            "server",
            "pencil",
            "trash",
            "activity",
            "download",
            "clock",
            "shield-check",
        ]) {
            let path = format!("icons/{name}.svg");
            let svg = AppAssets
                .load(&path)
                .unwrap()
                .unwrap_or_else(|| panic!("missing {path}"));
            assert!(String::from_utf8_lossy(&svg).contains("<svg"), "{path}");
        }
    }
}
