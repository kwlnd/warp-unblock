#![windows_subsystem = "windows"]

mod engine;
mod features;
mod mog;
mod platform;
mod registration;
mod strategies;
mod tray;
mod ui;
mod update;
mod vless;

fn main() {
    if let Err(error) = run() {
        if !std::env::args().any(|arg| arg == "--self-test") {
            platform::error_box(&format!("{error:#}"));
        }
        std::process::exit(1);
    }
}

fn run() -> anyhow::Result<()> {
    if std::env::args().any(|arg| arg == "--version") {
        println!("{}", update::VERSION);
        return Ok(());
    }
    // Linux: root-хелпер для mihomo (TUN) и nfqws; его поднимает само приложение через pkexec.
    #[cfg(unix)]
    if std::env::args().any(|arg| arg == "--helper") {
        return platform::run_helper();
    }
    let root = platform::root()?;
    // Self-test is deliberately unprivileged and never changes system routes.
    if std::env::args().any(|arg| arg == "--self-test") {
        return engine::self_test(&root);
    }
    // Windows: окно работает с правами администратора. На Linux окно обычное, права берёт хелпер.
    #[cfg(windows)]
    if !platform::is_admin() && !std::env::args().any(|arg| arg == "--preview") {
        platform::elevate()?;
        return Ok(());
    }
    let tray_start = std::env::args().any(|arg| arg == "--tray");
    let preview = std::env::args().any(|arg| arg == "--preview");
    let after_update = std::env::args().any(|arg| arg == "--after-update");
    let _instance = if preview {
        None
    } else {
        Some(acquire_instance(after_update)?)
    };
    if !preview {
        update::cleanup(&root);
        if let Err(error) = features::refresh_default_lists(&root) {
            engine::append_log(
                &root,
                &format!("[lists] Could not update bundled lists: {error}"),
            );
        }
    }
    ui::run(root, tray_start, preview);
    Ok(())
}

fn acquire_instance(after_update: bool) -> anyhow::Result<platform::Instance> {
    // После обновления старый экземпляр ещё закрывается: ждём, пока он отпустит mutex.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        match platform::Instance::acquire() {
            Ok(instance) => return Ok(instance),
            Err(_) if after_update && std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            Err(_) => {
                // Уже запущено (возможно, в трее): просто показываем существующее окно.
                if platform::show_main_window(true) {
                    std::process::exit(0);
                }
                anyhow::bail!("WARP Unblock уже запущен");
            }
        }
    }
}
