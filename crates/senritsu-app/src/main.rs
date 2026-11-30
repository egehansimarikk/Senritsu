#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod cover_cache;
mod icons;
mod style;
mod updater;
mod views;

use app::SenritsuApp;
use iced::{Size, window};
use senritsu_core::brand;
use std::backtrace::Backtrace;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use tracing_subscriber::EnvFilter;

fn crash_log_path() -> PathBuf {
    if let Some(dirs) = directories::ProjectDirs::from("io", "senritsu", "Senritsu") {
        let dir = dirs.data_local_dir().to_path_buf();
        let _ = fs::create_dir_all(&dir);
        dir.join("crash.log")
    } else {
        std::env::temp_dir().join("senritsu-crash.log")
    }
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("<unnamed>");
        let location = info
            .location()
            .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
            .unwrap_or_else(|| "<unknown>".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "<non-string panic payload>".to_string()
        };
        let backtrace = Backtrace::force_capture();

        let path = crash_log_path();
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(
                file,
                "================================================================\n\
                 Senritsu v{} ({}/{}) | unix_ts={}\n\
                 Thread: {}\n\
                 Location: {}\n\
                 Panic: {}\n\
                 Backtrace:\n{}\n",
                brand::APP_VERSION,
                std::env::consts::OS,
                std::env::consts::ARCH,
                timestamp,
                thread_name,
                location,
                payload,
                backtrace,
            );
            let _ = file.flush();
        }

        default_hook(info);
    }));
}

#[cfg(target_os = "windows")]
fn set_windows_app_user_model_id() {
    const APP_USER_MODEL_ID: &str = "com.egehansimarikk.senritsu";
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
    }

    let wide: Vec<u16> = APP_USER_MODEL_ID
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hr = unsafe { SetCurrentProcessExplicitAppUserModelID(wide.as_ptr()) };
    if hr != 0 {
        tracing::warn!(
            hresult = format_args!("0x{:08X}", hr as u32),
            "SetCurrentProcessExplicitAppUserModelID failed"
        );
    }
}

fn main() -> iced::Result {
    install_panic_hook();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    #[cfg(target_os = "windows")]
    set_windows_app_user_model_id();

    let icon_rgba = brand::generate_window_icon_rgba(64);
    let icon = window::icon::from_rgba(icon_rgba, 64, 64).ok();

    iced::application(SenritsuApp::new, SenritsuApp::update, SenritsuApp::view)
        .title(SenritsuApp::title)
        .theme(SenritsuApp::theme)
        .subscription(SenritsuApp::subscription)
        .window(window::Settings {
            size: Size::new(1280.0, 820.0),
            min_size: Some(Size::new(940.0, 620.0)),
            icon,
            ..Default::default()
        })
        .run()
}
