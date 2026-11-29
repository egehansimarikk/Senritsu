//! Isolated one-shot Login helper binary (`senritsu-auth`).
//!
//! Architectural guarantee:
//! - Built automatically by `cargo build` and `cargo build --release` as a dedicated workspace
//!   binary, keeping `senritsu` (`senritsu-app`) 100% free of WebKitGTK / WebView2 linkage.
//! - On **Linux** (`#[cfg(target_os = "linux")]`), opens a single native GTK + WebKitGTK window
//!   titled **"Senritsu — YouTube Music Giriş"** via `linux_webkit`.
//! - On **Windows** (`#[cfg(target_os = "windows")]`), opens a single WebView2 window via `tao`/`wry`.
//! - Emits a single-line JSON `LoginDiagnosticReport` on stdout/stderr so the parent app always
//!   knows whether authentication succeeded, which cookies were captured/missing, or whether the
//!   user closed the window manually (`EXIT_CODE_USER_CLOSED = 2`).

#[cfg(target_os = "linux")]
mod linux_webkit;

#[cfg(target_os = "linux")]
fn main() {
    use linux_webkit::LinuxLoginOutcome;
    use senritsu_auth_helper::EXIT_CODE_USER_CLOSED;

    match linux_webkit::open_linux_webkit_login() {
        LinuxLoginOutcome::Authenticated { report } => {
            if let Ok(line) = serde_json::to_string(&report) {
                println!("{line}");
            }
            std::process::exit(0);
        }
        LinuxLoginOutcome::UserClosed { report } => {
            if let Ok(line) = serde_json::to_string(&report) {
                eprintln!("{line}");
            }
            std::process::exit(EXIT_CODE_USER_CLOSED);
        }
        LinuxLoginOutcome::Failed { report } => {
            if let Ok(line) = serde_json::to_string(&report) {
                eprintln!("{line}");
            }
            std::process::exit(1);
        }
    }
}

#[cfg(target_os = "windows")]
fn main() {
    use senritsu_auth_helper::{
        CredentialVault, EXIT_CODE_USER_CLOSED, LoginDiagnosticReport, diagnose_missing_cookies,
    };
    use senritsu_innertube::{AuthCookies, REQUIRED_AUTH_COOKIES, YTM_ORIGIN};
    use std::collections::BTreeMap;
    use std::time::{Duration, Instant};
    use tao::dpi::LogicalSize;
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoop};
    use tao::window::WindowBuilder;
    use wry::WebViewBuilder;

    const LOGIN_URL: &str = "https://accounts.google.com/ServiceLogin?service=youtube&uilel=3&passive=true&continue=https%3A%2F%2Fmusic.youtube.com%2F";
    const COOKIE_ORIGINS: &[&str] = &[
        "https://www.google.com/",
        "https://accounts.google.com/",
        "https://www.youtube.com/",
        "https://music.youtube.com/",
    ];

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("Senritsu — YouTube Music Giriş")
        .with_inner_size(LogicalSize::new(520.0, 740.0))
        .with_resizable(true)
        .build(&event_loop)
        .expect("failed to create isolated login window");

    let webview = WebViewBuilder::new()
        .with_url(LOGIN_URL)
        .build(&window)
        .expect("failed to initialize Windows WebView2");

    let mut last_poll = Instant::now();
    let mut last_cookies = AuthCookies::default();
    let mut last_url = LOGIN_URL.to_string();
    let mut captured_success = false;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(600));

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if !captured_success {
                    let report = LoginDiagnosticReport {
                        status: "cancelled".into(),
                        last_url: last_url.clone(),
                        captured_cookie_names: last_cookies.cookies.keys().cloned().collect(),
                        missing_cookie_names: diagnose_missing_cookies(&last_cookies),
                        detail: Some("Kullanıcı giriş tamamlanmadan pencereyi kapattı".into()),
                    };
                    if let Ok(line) = serde_json::to_string(&report) {
                        eprintln!("{line}");
                    }
                    *control_flow = ControlFlow::ExitWithCode(EXIT_CODE_USER_CLOSED);
                } else {
                    *control_flow = ControlFlow::ExitWithCode(0);
                }
            }
            Event::MainEventsCleared => {
                if last_poll.elapsed() >= Duration::from_millis(750) {
                    last_poll = Instant::now();
                    if let Ok(url) = webview.url() {
                        last_url = url;
                    }

                    let mut map = BTreeMap::new();
                    for origin in COOKIE_ORIGINS {
                        if let Ok(cookies) = webview.cookies_for_url(origin) {
                            for cookie in cookies {
                                let name = cookie.name();
                                let val = cookie.value();
                                if REQUIRED_AUTH_COOKIES.contains(&name) && !val.is_empty() {
                                    map.insert(name.to_string(), val.to_string());
                                }
                            }
                        }
                    }

                    let mut auth = AuthCookies::new(map);
                    last_cookies = auth.clone();

                    if last_url.starts_with(YTM_ORIGIN) && auth.is_authenticated() {
                        auth.account_label = Some("YouTube Music Account".to_string());
                        match CredentialVault::save(&auth) {
                            Ok(vault_path) => {
                                captured_success = true;
                                let report = LoginDiagnosticReport {
                                    status: "authenticated".into(),
                                    last_url: last_url.clone(),
                                    captured_cookie_names: auth.cookies.keys().cloned().collect(),
                                    missing_cookie_names: diagnose_missing_cookies(&auth),
                                    detail: Some(format!("Kaydedildi: {}", vault_path.display())),
                                };
                                if let Ok(line) = serde_json::to_string(&report) {
                                    println!("{line}");
                                }
                                *control_flow = ControlFlow::ExitWithCode(0);
                            }
                            Err(err) => {
                                let report = LoginDiagnosticReport {
                                    status: "error".into(),
                                    last_url: last_url.clone(),
                                    captured_cookie_names: auth.cookies.keys().cloned().collect(),
                                    missing_cookie_names: diagnose_missing_cookies(&auth),
                                    detail: Some(err.to_string()),
                                };
                                if let Ok(line) = serde_json::to_string(&report) {
                                    eprintln!("{line}");
                                }
                                *control_flow = ControlFlow::ExitWithCode(1);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    });
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn main() {
    eprintln!("Senritsu login helper is supported on Linux (WebKitGTK) and Windows (WebView2).");
    std::process::exit(1);
}
