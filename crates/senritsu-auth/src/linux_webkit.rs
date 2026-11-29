//! Linux-only WebKitGTK login window module (`#[cfg(target_os = "linux")]`).
//!
//! Architectural guarantees:
//! - Runs strictly on Linux and opens ONLY for one-shot YouTube Music authentication.
//! - Uses a dedicated temporary `WebsiteDataManager` + SQLite `CookieManager` jar so cross-domain
//!   Google/YouTube cookies (`.google.com` + `.youtube.com` + `music.youtube.com`) are stored and
//!   read reliably without ephemeral-mode cookie-jar quirks, and deletes the temporary WebKit
//!   directory completely upon exit.
//! - Opens a SINGLE GTK window titled **"Senritsu — YouTube Music Giriş"**; popup requests are
//!   intercepted via `connect_create` so no second window or auxiliary bridge can spawn.
//! - Waits until redirect onto `music.youtube.com` AND critical cookies (`SAPISID`/`SID` etc.)
//!   are flushed and verified on disk via `CredentialVault::save` before closing the window.

#![cfg(target_os = "linux")]

use gtk::prelude::*;
use senritsu_auth_helper::{
    CredentialVault, LoginDiagnosticReport, diagnose_missing_cookies,
};
use senritsu_innertube::{AuthCookies, REQUIRED_AUTH_COOKIES, YTM_ORIGIN};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::{debug, info, warn};
use webkit2gtk::{
    CookieAcceptPolicy, CookieManager, CookieManagerExt, CookiePersistentStorage, LoadEvent,
    SettingsExt, URIRequestExt, WebContext, WebContextExt, WebView, WebViewExt, WebsiteDataManager,
    WebsiteDataManagerExtManual, WebsiteDataTypes,
};

/// Exact single-window title shown to the user during login.
pub const LOGIN_WINDOW_TITLE: &str = "Senritsu — YouTube Music Giriş";

/// YouTube Music Google Sign-In entry URL.
pub const YTM_LOGIN_URL: &str = "https://accounts.google.com/ServiceLogin?service=youtube&uilel=3&passive=true&continue=https%3A%2F%2Fmusic.youtube.com%2F&hl=tr";

/// Ordered cookie origins queried from WebKitGTK's CookieManager.
/// `.google.com` origins are merged first so `.youtube.com` / `music.youtube.com` take precedence
/// when a cookie name exists on both domains.
pub const COOKIE_QUERY_ORIGINS: &[&str] = &[
    "https://www.google.com/",
    "https://accounts.google.com/",
    "https://www.youtube.com/",
    "https://music.youtube.com/",
];

const LOGIN_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug)]
pub enum LinuxLoginOutcome {
    Authenticated {
        report: LoginDiagnosticReport,
    },
    UserClosed {
        report: LoginDiagnosticReport,
    },
    Failed {
        report: LoginDiagnosticReport,
    },
}

/// Launches the isolated Linux WebKitGTK login window, captures multi-domain Google/YouTube Music
/// cookies, persists & verifies them via `CredentialVault`, tears down WebKit, deletes the temp
/// WebKit profile directory, and returns a detailed `LinuxLoginOutcome`.
pub fn open_linux_webkit_login() -> LinuxLoginOutcome {
    if let Err(err) = gtk::init() {
        return LinuxLoginOutcome::Failed {
            report: LoginDiagnosticReport {
                status: "error".into(),
                last_url: String::new(),
                captured_cookie_names: Vec::new(),
                missing_cookie_names: vec!["SAPISID".into(), "SID".into()],
                detail: Some(format!("GTK başlatılamadı: {err}")),
            },
        };
    }

    let temp_root = match create_temp_webkit_profile_dir() {
        Ok(dir) => dir,
        Err(err) => {
            return LinuxLoginOutcome::Failed {
                report: LoginDiagnosticReport {
                    status: "error".into(),
                    last_url: String::new(),
                    captured_cookie_names: Vec::new(),
                    missing_cookie_names: vec!["SAPISID".into(), "SID".into()],
                    detail: Some(format!("Geçici WebKit dizini oluşturulamadı: {err}")),
                },
            };
        }
    };

    let data_dir = temp_root.join("data");
    let cache_dir = temp_root.join("cache");
    let cookie_db_path = data_dir.join("cookies.sqlite");
    let _ = fs::create_dir_all(&data_dir);
    let _ = fs::create_dir_all(&cache_dir);

    let data_manager = WebsiteDataManager::builder()
        .base_data_directory(data_dir.to_string_lossy().as_ref())
        .base_cache_directory(cache_dir.to_string_lossy().as_ref())
        .build();
    let web_context = WebContext::with_website_data_manager(&data_manager);

    let Some(cookie_manager) = web_context.cookie_manager() else {
        let _ = fs::remove_dir_all(&temp_root);
        return LinuxLoginOutcome::Failed {
            report: LoginDiagnosticReport {
                status: "error".into(),
                last_url: String::new(),
                captured_cookie_names: Vec::new(),
                missing_cookie_names: vec!["SAPISID".into(), "SID".into()],
                detail: Some("WebKit CookieManager kullanılamıyor".into()),
            },
        };
    };

    cookie_manager.set_accept_policy(CookieAcceptPolicy::Always);
    cookie_manager.set_persistent_storage(
        cookie_db_path.to_string_lossy().as_ref(),
        CookiePersistentStorage::Sqlite,
    );

    let webview = WebView::with_context(&web_context);
    if let Some(settings) = WebViewExt::settings(&webview) {
        settings.set_enable_javascript(true);
        settings.set_enable_developer_extras(false);
        settings.set_javascript_can_open_windows_automatically(false);
        settings.set_user_agent(Some(LOGIN_USER_AGENT));
    }

    // Single top-level window only — no secondary or API Bridge window.
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title(LOGIN_WINDOW_TITLE);
    window.set_default_size(520, 740);
    window.set_position(gtk::WindowPosition::Center);
    window.add(&webview);

    // Keep OAuth popups inside the single login window.
    webview.connect_create(|view, nav_action| {
        if let Some(uri) = nav_action.request().and_then(|req| req.uri()) {
            debug!(uri = %uri, "Redirecting popup navigation into single login window");
            view.load_uri(uri.as_str());
        }
        None
    });

    let outcome: Rc<RefCell<Option<LinuxLoginOutcome>>> = Rc::new(RefCell::new(None));
    let finishing = Rc::new(Cell::new(false));
    let inspect_in_flight = Rc::new(Cell::new(false));
    let settle_scheduled = Rc::new(Cell::new(false));
    let last_uri = Rc::new(RefCell::new(YTM_LOGIN_URL.to_string()));
    let last_cookies = Rc::new(RefCell::new(AuthCookies::default()));

    // Shared multi-domain cookie inspection pipeline.
    let inspect_cookies: Rc<dyn Fn(bool)> = {
        let cookie_manager = cookie_manager.clone();
        let web_context = web_context.clone();
        let webview = webview.clone();
        let window = window.clone();
        let outcome = Rc::clone(&outcome);
        let finishing = Rc::clone(&finishing);
        let inspect_in_flight = Rc::clone(&inspect_in_flight);
        let settle_scheduled = Rc::clone(&settle_scheduled);
        let last_uri = Rc::clone(&last_uri);
        let last_cookies = Rc::clone(&last_cookies);

        Rc::new(move |force_commit_after_settle: bool| {
            if finishing.get() || inspect_in_flight.get() {
                return;
            }
            inspect_in_flight.set(true);

            let current_uri = webview
                .uri()
                .map(|u| u.to_string())
                .unwrap_or_else(|| last_uri.borrow().clone());
            *last_uri.borrow_mut() = current_uri.clone();

            let web_context = web_context.clone();
            let window = window.clone();
            let outcome = Rc::clone(&outcome);
            let finishing = Rc::clone(&finishing);
            let inspect_in_flight_done = Rc::clone(&inspect_in_flight);
            let settle_scheduled = Rc::clone(&settle_scheduled);
            let last_cookies = Rc::clone(&last_cookies);
            let cm_for_settle = cookie_manager.clone();
            let wv_for_settle = webview.clone();

            fetch_cookies_across_origins(
                cookie_manager.clone(),
                0,
                BTreeMap::new(),
                Box::new(move |merged_map| {
                    inspect_in_flight_done.set(false);
                    if finishing.get() {
                        return;
                    }

                    let auth = build_filtered_auth_cookies(&merged_map);
                    *last_cookies.borrow_mut() = auth.clone();

                    let decision = evaluate_login_readiness(
                        &auth,
                        &current_uri,
                        force_commit_after_settle,
                    );

                    match decision {
                        Readiness::NotReady => {
                            debug!(
                                uri = %current_uri,
                                captured = ?auth.cookies.keys().collect::<Vec<_>>(),
                                "Login not ready yet"
                            );
                        }
                        Readiness::NeedsBriefSettle => {
                            if !settle_scheduled.get() {
                                settle_scheduled.set(true);
                                debug!(
                                    uri = %current_uri,
                                    "Authenticated cookies seen; waiting 600ms for remaining cookies to flush"
                                );
                                let web_context = web_context.clone();
                                let window = window.clone();
                                let outcome = Rc::clone(&outcome);
                                let finishing = Rc::clone(&finishing);
                                let last_cookies = Rc::clone(&last_cookies);
                                let cm = cm_for_settle.clone();
                                let wv = wv_for_settle.clone();

                                glib::timeout_add_local_once(Duration::from_millis(600), move || {
                                    if finishing.get() {
                                        return;
                                    }
                                    let uri_now = wv
                                        .uri()
                                        .map(|u| u.to_string())
                                        .unwrap_or_else(|| current_uri.clone());
                                    fetch_cookies_across_origins(
                                        cm,
                                        0,
                                        BTreeMap::new(),
                                        Box::new(move |final_map| {
                                            if finishing.get() {
                                                return;
                                            }
                                            let final_auth = build_filtered_auth_cookies(&final_map);
                                            *last_cookies.borrow_mut() = final_auth.clone();
                                            if final_auth.is_authenticated() {
                                                persist_and_finish(
                                                    final_auth,
                                                    &uri_now,
                                                    &finishing,
                                                    &outcome,
                                                    &web_context,
                                                    &window,
                                                );
                                            }
                                        }),
                                    );
                                });
                            }
                        }
                        Readiness::ReadyToPersist => {
                            persist_and_finish(
                                auth,
                                &current_uri,
                                &finishing,
                                &outcome,
                                &web_context,
                                &window,
                            );
                        }
                    }
                }),
            );
        })
    };

    // 1. Reactive check whenever WebKit modifies cookies.
    {
        let inspect = Rc::clone(&inspect_cookies);
        cookie_manager.connect_changed(move |_| {
            inspect(false);
        });
    }

    // 2. Check whenever navigation commits or finishes (e.g., redirect onto music.youtube.com).
    {
        let inspect = Rc::clone(&inspect_cookies);
        let last_uri_nav = Rc::clone(&last_uri);
        webview.connect_load_changed(move |view, event| {
            if let Some(uri) = view.uri() {
                *last_uri_nav.borrow_mut() = uri.to_string();
            }
            if matches!(event, LoadEvent::Committed | LoadEvent::Finished) {
                inspect(false);
            }
        });
    }

    // 3. Periodic fallback poll (every 750ms) in case cookies arrive via background XHR/Fetch.
    {
        let inspect = Rc::clone(&inspect_cookies);
        let finishing_timer = Rc::clone(&finishing);
        glib::timeout_add_local(Duration::from_millis(750), move || {
            if finishing_timer.get() {
                return glib::ControlFlow::Break;
            }
            inspect(false);
            glib::ControlFlow::Continue
        });
    }

    // Handle user manually closing the window before login completes.
    {
        let web_context = web_context.clone();
        let finishing = Rc::clone(&finishing);
        let outcome = Rc::clone(&outcome);
        let last_uri = Rc::clone(&last_uri);
        let last_cookies = Rc::clone(&last_cookies);
        window.connect_delete_event(move |win, _| {
            if !finishing.get() {
                finishing.set(true);
                let snapshot = last_cookies.borrow().clone();
                let uri_snapshot = last_uri.borrow().clone();
                let captured_names: Vec<String> = snapshot.cookies.keys().cloned().collect();
                let missing_names = diagnose_missing_cookies(&snapshot);

                *outcome.borrow_mut() = Some(LinuxLoginOutcome::UserClosed {
                    report: LoginDiagnosticReport {
                        status: "cancelled".into(),
                        last_url: uri_snapshot,
                        captured_cookie_names: captured_names,
                        missing_cookie_names: missing_names,
                        detail: Some(
                            "Kullanıcı giriş tamamlanmadan pencereyi kapattı".into(),
                        ),
                    },
                });
                cleanup_and_close(&web_context, win);
            }
            glib::Propagation::Stop
        });
    }

    webview.load_uri(YTM_LOGIN_URL);
    window.show_all();
    gtk::main();

    // Explicit teardown on GTK main thread: terminate WebKit WebProcess, destroy WebView,
    // close window, drop handles, and wipe temporary WebKit profile directory from disk.
    webview.stop_loading();
    webview.terminate_web_process();
    window.remove(&webview);
    unsafe {
        webview.destroy();
    }
    window.close();

    drop(inspect_cookies);
    drop(webview);
    drop(window);
    drop(web_context);
    drop(data_manager);

    if let Err(err) = fs::remove_dir_all(&temp_root) {
        warn!(%err, path = %temp_root.display(), "Failed to remove temporary WebKit profile dir");
    }

    outcome
        .borrow_mut()
        .take()
        .unwrap_or_else(|| LinuxLoginOutcome::UserClosed {
            report: LoginDiagnosticReport {
                status: "cancelled".into(),
                last_url: last_uri.borrow().clone(),
                captured_cookie_names: last_cookies.borrow().cookies.keys().cloned().collect(),
                missing_cookie_names: diagnose_missing_cookies(&last_cookies.borrow()),
                detail: Some("Giriş akışı oturum tamamlanmadan sonlandı".into()),
            },
        })
}

/// Persists `auth` via `CredentialVault::save` (atomic write + fsync + read-back verification)
/// and ONLY THEN closes and cleans up the login window.
fn persist_and_finish(
    mut auth: AuthCookies,
    current_uri: &str,
    finishing: &Rc<Cell<bool>>,
    outcome: &Rc<RefCell<Option<LinuxLoginOutcome>>>,
    web_context: &WebContext,
    window: &gtk::Window,
) {
    if finishing.get() {
        return;
    }
    finishing.set(true);

    auth.account_label = Some("YouTube Music Account".to_string());
    let captured_names: Vec<String> = auth.cookies.keys().cloned().collect();
    let missing_names = diagnose_missing_cookies(&auth);

    match CredentialVault::save(&auth) {
        Ok(vault_path) => {
            info!(
                path = %vault_path.display(),
                cookie_count = auth.cookies.len(),
                "Persisted YouTube Music cookies; closing login window"
            );
            *outcome.borrow_mut() = Some(LinuxLoginOutcome::Authenticated {
                report: LoginDiagnosticReport {
                    status: "authenticated".into(),
                    last_url: current_uri.to_string(),
                    captured_cookie_names: captured_names,
                    missing_cookie_names: missing_names,
                    detail: Some(format!("Kaydedildi: {}", vault_path.display())),
                },
            });
        }
        Err(err) => {
            warn!(%err, "Failed to persist captured YouTube Music cookies");
            *outcome.borrow_mut() = Some(LinuxLoginOutcome::Failed {
                report: LoginDiagnosticReport {
                    status: "error".into(),
                    last_url: current_uri.to_string(),
                    captured_cookie_names: captured_names,
                    missing_cookie_names: missing_names,
                    detail: Some(err.to_string()),
                },
            });
        }
    }

    cleanup_and_close(web_context, window);
}

/// Recursively queries all origins in `COOKIE_QUERY_ORIGINS` and merges returned cookies.
fn fetch_cookies_across_origins(
    cookie_manager: CookieManager,
    origin_idx: usize,
    mut acc: BTreeMap<String, String>,
    on_complete: Box<dyn FnOnce(BTreeMap<String, String>)>,
) {
    if origin_idx >= COOKIE_QUERY_ORIGINS.len() {
        on_complete(acc);
        return;
    }

    let uri = COOKIE_QUERY_ORIGINS[origin_idx];
    let cm_next = cookie_manager.clone();
    cookie_manager.cookies(uri, gio::Cancellable::NONE, move |res| {
        if let Ok(mut cookies) = res {
            for cookie in &mut cookies {
                if let (Some(name), Some(value)) = (cookie.name(), cookie.value()) {
                    let name_str = name.to_string();
                    let val_str = value.to_string();
                    if !val_str.is_empty() {
                        acc.insert(name_str, val_str);
                    }
                }
            }
        }
        fetch_cookies_across_origins(cm_next, origin_idx + 1, acc, on_complete);
    });
}

fn cleanup_and_close(web_context: &WebContext, window: &gtk::Window) {
    window.hide();
    web_context.clear_cache();

    if let Some(data_manager) = web_context.website_data_manager() {
        data_manager.clear(
            WebsiteDataTypes::ALL,
            glib::TimeSpan::from_seconds(0),
            gio::Cancellable::NONE,
            |_| {
                glib::idle_add_once(|| {
                    if gtk::main_level() > 0 {
                        gtk::main_quit();
                    }
                });
            },
        );
        glib::timeout_add_local_once(Duration::from_millis(300), || {
            if gtk::main_level() > 0 {
                gtk::main_quit();
            }
        });
    } else if gtk::main_level() > 0 {
        gtk::main_quit();
    }
}

fn create_temp_webkit_profile_dir() -> std::io::Result<PathBuf> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "senritsu-webkit-login-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    NotReady,
    NeedsBriefSettle,
    ReadyToPersist,
}

/// Filters a merged multi-domain cookie map down to YouTube Music auth cookies.
pub fn build_filtered_auth_cookies(all_cookies: &BTreeMap<String, String>) -> AuthCookies {
    let mut filtered = BTreeMap::new();
    for (name, value) in all_cookies {
        if REQUIRED_AUTH_COOKIES.contains(&name.as_str()) && !value.is_empty() {
            filtered.insert(name.clone(), value.clone());
        }
    }
    AuthCookies::new(filtered)
}

/// Determines whether the login flow has settled on YouTube Music with enough auth cookies
/// to safely persist and close the window without cutting off an in-flight Google redirect.
pub fn evaluate_login_readiness(
    auth: &AuthCookies,
    current_uri: &str,
    after_settle: bool,
) -> Readiness {
    if !auth.is_authenticated() {
        return Readiness::NotReady;
    }

    let on_ytm = current_uri.starts_with(YTM_ORIGIN);
    let has_full_core_set = auth.cookies.contains_key("HSID")
        && auth.cookies.contains_key("SSID")
        && auth.cookies.contains_key("APISID");

    if on_ytm && (has_full_core_set || after_settle) {
        Readiness::ReadyToPersist
    } else if on_ytm {
        Readiness::NeedsBriefSettle
    } else {
        // Still on accounts.google.com redirect chain — wait for redirect onto music.youtube.com
        // so YouTube Music sets its own domain-scoped cookies before closing.
        Readiness::NotReady
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_matches_exact_specification() {
        assert_eq!(LOGIN_WINDOW_TITLE, "Senritsu — YouTube Music Giriş");
    }

    #[test]
    fn waits_for_ytm_redirect_before_closing() {
        let mut raw = BTreeMap::new();
        raw.insert("SAPISID".into(), "sapisid_abc".into());
        raw.insert("SID".into(), "sid_123".into());
        raw.insert("HSID".into(), "hsid_456".into());
        raw.insert("SSID".into(), "ssid_789".into());
        raw.insert("APISID".into(), "apisid_xyz".into());
        let auth = build_filtered_auth_cookies(&raw);

        // Still on accounts.google.com — should NOT close prematurely
        assert_eq!(
            evaluate_login_readiness(&auth, "https://accounts.google.com/CheckCookie", false),
            Readiness::NotReady
        );
        // Redirected onto music.youtube.com with full core cookie set — ready to persist!
        assert_eq!(
            evaluate_login_readiness(&auth, "https://music.youtube.com/", false),
            Readiness::ReadyToPersist
        );
    }

    #[test]
    fn briefly_settles_when_on_ytm_with_partial_secondary_cookies() {
        let mut raw = BTreeMap::new();
        raw.insert("__Secure-3PAPISID".into(), "papisid_abc".into());
        raw.insert("__Secure-3PSID".into(), "psid_123".into());
        let auth = build_filtered_auth_cookies(&raw);

        assert_eq!(
            evaluate_login_readiness(&auth, "https://music.youtube.com/", false),
            Readiness::NeedsBriefSettle
        );
        assert_eq!(
            evaluate_login_readiness(&auth, "https://music.youtube.com/", true),
            Readiness::ReadyToPersist
        );
    }

    #[test]
    fn filters_only_known_auth_cookies() {
        let mut raw = BTreeMap::new();
        raw.insert("SAPISID".into(), "sapisid_abc".into());
        raw.insert("SID".into(), "sid_123".into());
        raw.insert("CONSENT".into(), "YES+cb".into());
        raw.insert("TRACKING_NOISE".into(), "ignore_me".into());

        let auth = build_filtered_auth_cookies(&raw);
        assert!(auth.is_authenticated());
        assert_eq!(auth.cookies.get("CONSENT").map(String::as_str), Some("YES+cb"));
        assert!(!auth.cookies.contains_key("TRACKING_NOISE"));
    }
}
