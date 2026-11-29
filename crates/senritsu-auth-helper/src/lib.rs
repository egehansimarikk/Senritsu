use directories::ProjectDirs;
use senritsu_innertube::AuthCookies;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use thiserror::Error;
use tracing::{info, warn};

/// Exit code used by `senritsu-auth` when the user manually closes the login window
/// before authentication finishes.
pub const EXIT_CODE_USER_CLOSED: i32 = 2;

/// Structured JSON line emitted by `senritsu-auth` on stdout/stderr so the parent app
/// can report exact cookie/domain diagnostics instead of generic cancellation errors.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginDiagnosticReport {
    pub status: String,
    pub last_url: String,
    pub captured_cookie_names: Vec<String>,
    pub missing_cookie_names: Vec<String>,
    pub detail: Option<String>,
}

/// Returns the platform-appropriate filename for the isolated login helper binary.
pub const fn auth_helper_binary_name() -> &'static str {
    if cfg!(windows) {
        "senritsu-auth.exe"
    } else {
        "senritsu-auth"
    }
}

/// Computes which critical YouTube Music auth cookie groups are missing from `auth`.
pub fn diagnose_missing_cookies(auth: &AuthCookies) -> Vec<String> {
    let mut missing = Vec::new();
    if auth.sapisid().is_none() {
        missing.push("SAPISID (veya __Secure-3PAPISID)".to_string());
    }
    if !auth.cookies.contains_key("SID")
        && !auth.cookies.contains_key("__Secure-3PSID")
        && !auth.cookies.contains_key("__Secure-1PSID")
    {
        missing.push("SID (veya __Secure-3PSID)".to_string());
    }
    for optional_core in ["HSID", "SSID", "APISID", "CONSENT"] {
        if !auth.cookies.contains_key(optional_core) {
            missing.push(optional_core.to_string());
        }
    }
    missing
}

#[derive(Debug, Error)]
pub enum AuthHelperError {
    #[error(
        "Giriş yardımcısı '{binary}' bulunamadı (aranan konumlar: {searched_exe_dir} ve PATH). \
         Lütfen workspace kökünde `cargo build` veya `cargo build --bin senritsu-auth` \
         (yayın için `cargo build --release`) komutunu çalıştırıp tekrar deneyin."
    )]
    HelperNotFound {
        binary: String,
        searched_exe_dir: String,
    },
    #[error("Failed to launch isolated login helper binary '{0}': {1}")]
    SpawnFailed(String, std::io::Error),
    #[error("WebKit initialization error: {0}")]
    WebKitInit(String),
    #[error(
        "Giriş penceresi oturum tamamlanmadan kapatıldı (son URL: {last_url}; yakalanan çerezler: {captured}; eksik çerezler: {missing})"
    )]
    Cancelled {
        last_url: String,
        captured: String,
        missing: String,
    },
    #[error("Giriş tamamlandı ancak oturum dosyası okunamadı ({path}): {reason}")]
    VaultReloadFailed { path: String, reason: String },
    #[error("Giriş başarısız: {0}")]
    LoginFailed(String),
    #[error("Credential storage error: {0}")]
    Storage(String),
    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

/// Persistent local credential vault storing captured YouTube Music cookies atomically
/// with owner-only permissions (`0600` on Unix) so child (`senritsu-auth`) and parent
/// (`senritsu`) processes reliably share the exact same persisted session.
pub struct CredentialVault;

impl CredentialVault {
    pub fn vault_path() -> Option<PathBuf> {
        ProjectDirs::from("io", "senritsu", "Senritsu")
            .map(|d| d.data_local_dir().join("session_vault.json"))
    }

    /// Writes `cookies` atomically (temp file -> `sync_all` -> `chmod 0600` -> rename)
    /// and immediately verifies the persisted file can be read back as authenticated.
    pub fn save(cookies: &AuthCookies) -> Result<PathBuf, AuthHelperError> {
        let Some(path) = Self::vault_path() else {
            return Err(AuthHelperError::Storage(
                "Yerel veri dizini çözümlenemedi".into(),
            ));
        };
        Self::save_to_path(&path, cookies)?;
        Ok(path)
    }

    pub fn save_to_path(path: &Path, cookies: &AuthCookies) -> Result<(), AuthHelperError> {
        if !cookies.is_authenticated() {
            let missing = diagnose_missing_cookies(cookies).join(", ");
            return Err(AuthHelperError::Storage(format!(
                "Eksik kimlik doğrulama çerezleri nedeniyle oturum kaydedilemedi: {missing}"
            )));
        }

        let json = serde_json::to_string_pretty(cookies)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| AuthHelperError::Storage(e.to_string()))?;
        }

        let tmp_path = path.with_extension(format!("json.tmp.{}", std::process::id()));
        {
            let mut file = File::create(&tmp_path)
                .map_err(|e| AuthHelperError::Storage(format!("tmp create: {e}")))?;
            file.write_all(json.as_bytes())
                .map_err(|e| AuthHelperError::Storage(format!("tmp write: {e}")))?;
            file.sync_all()
                .map_err(|e| AuthHelperError::Storage(format!("tmp fsync: {e}")))?;
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
        }

        fs::rename(&tmp_path, path)
            .map_err(|e| AuthHelperError::Storage(format!("atomic rename: {e}")))?;

        // Read-back verification guarantees the parent process will immediately see valid cookies.
        Self::load_from_path(path).map_err(|reason| AuthHelperError::VaultReloadFailed {
            path: path.display().to_string(),
            reason,
        })?;

        info!(
            path = %path.display(),
            cookie_count = cookies.cookies.len(),
            "Saved and verified YouTube Music session cookies in local vault"
        );
        Ok(())
    }

    pub fn load() -> Option<AuthCookies> {
        let path = Self::vault_path()?;
        Self::load_from_path(&path).ok()
    }

    pub fn load_detailed() -> Result<AuthCookies, AuthHelperError> {
        let Some(path) = Self::vault_path() else {
            return Err(AuthHelperError::VaultReloadFailed {
                path: "<bilinmiyor>".into(),
                reason: "Yerel veri dizini çözümlenemedi".into(),
            });
        };

        Self::load_from_path(&path).map_err(|reason| AuthHelperError::VaultReloadFailed {
            path: path.display().to_string(),
            reason,
        })
    }

    pub fn load_from_path(path: &Path) -> Result<AuthCookies, String> {
        let raw = fs::read_to_string(path).map_err(|e| format!("dosya okunamadı: {e}"))?;
        let parsed: AuthCookies =
            serde_json::from_str(&raw).map_err(|e| format!("JSON ayrıştırma hatası: {e}"))?;
        if parsed.is_authenticated() {
            Ok(parsed)
        } else {
            let missing = diagnose_missing_cookies(&parsed).join(", ");
            Err(format!("oturum geçersiz, eksik çerezler: {missing}"))
        }
    }

    pub fn clear() {
        if let Some(path) = Self::vault_path() {
            let _ = fs::remove_file(path);
        }
    }
}

/// Resolves the path to the isolated login helper binary (`senritsu-auth` / `senritsu-auth.exe`):
/// 1. First checks the directory containing the currently running executable (`current_exe()?.parent()`).
/// 2. If not found there, searches every directory in `PATH`.
/// 3. If still missing, returns `AuthHelperError::HelperNotFound` with clear build instructions.
pub fn resolve_auth_helper_path() -> Result<PathBuf, AuthHelperError> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let path_env = std::env::var_os("PATH");

    resolve_helper_with_inputs(
        auth_helper_binary_name(),
        exe_dir.as_deref(),
        path_env.as_ref(),
    )
}

fn resolve_helper_with_inputs(
    bin_name: &str,
    exe_dir: Option<&Path>,
    path_env: Option<&OsString>,
) -> Result<PathBuf, AuthHelperError> {
    if let Some(dir) = exe_dir {
        let sibling = dir.join(bin_name);
        if sibling.is_file() {
            return Ok(sibling);
        }
    }

    if let Some(paths) = path_env {
        for dir in std::env::split_paths(paths) {
            let candidate = dir.join(bin_name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }

    let searched_exe_dir = exe_dir
        .map(|d| d.display().to_string())
        .unwrap_or_else(|| "<bilinmeyen uygulama dizini>".to_string());

    Err(AuthHelperError::HelperNotFound {
        binary: bin_name.to_string(),
        searched_exe_dir,
    })
}

fn parse_diagnostic_report(stdout: &str, stderr: &str) -> Option<LoginDiagnosticReport> {
    for line in stdout.lines().rev().chain(stderr.lines().rev()) {
        let trimmed = line.trim();
        if trimmed.starts_with('{')
            && let Ok(report) = serde_json::from_str::<LoginDiagnosticReport>(trimmed)
        {
            return Some(report);
        }
    }
    None
}

/// Spawns the isolated one-shot `senritsu-auth` WebKit/WebView login process, waits for it to
/// capture & persist cookies and exit cleanly, and reloads the stored `AuthCookies` from the vault.
pub fn run_isolated_login_flow() -> Result<AuthCookies, AuthHelperError> {
    let helper_bin = resolve_auth_helper_path()?;
    info!(bin = %helper_bin.display(), "Spawning isolated one-shot login helper");

    let output = Command::new(&helper_bin)
        .output()
        .map_err(|e| AuthHelperError::SpawnFailed(helper_bin.display().to_string(), e))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let report = parse_diagnostic_report(&stdout, &stderr);

    if output.status.success() {
        return CredentialVault::load_detailed().map_err(|err| {
            warn!(%err, %stdout, %stderr, "Helper exited 0 but vault reload failed");
            err
        });
    }

    let code = output.status.code().unwrap_or(-1);
    warn!(code, %stderr, "Login helper exited without completing sign-in");

    if code == EXIT_CODE_USER_CLOSED {
        if let Some(rep) = report {
            return Err(AuthHelperError::Cancelled {
                last_url: if rep.last_url.is_empty() {
                    "<bilinmiyor>".into()
                } else {
                    rep.last_url
                },
                captured: if rep.captured_cookie_names.is_empty() {
                    "yok".into()
                } else {
                    rep.captured_cookie_names.join(", ")
                },
                missing: if rep.missing_cookie_names.is_empty() {
                    "yok".into()
                } else {
                    rep.missing_cookie_names.join(", ")
                },
            });
        }
        return Err(AuthHelperError::Cancelled {
            last_url: "<bilinmiyor>".into(),
            captured: "yok".into(),
            missing: "SAPISID, SID".into(),
        });
    }

    if let Some(rep) = report {
        let detail = rep
            .detail
            .unwrap_or_else(|| format!("eksik çerezler: {}", rep.missing_cookie_names.join(", ")));
        return Err(AuthHelperError::LoginFailed(format!(
            "{detail} (son URL: {}; yakalanan: {})",
            rep.last_url,
            if rep.captured_cookie_names.is_empty() {
                "yok".to_string()
            } else {
                rep.captured_cookie_names.join(", ")
            }
        )));
    }

    let raw_err = stderr.trim();
    Err(AuthHelperError::LoginFailed(if raw_err.is_empty() {
        format!("senritsu-auth çıkış kodu {code} ile sonlandı")
    } else {
        raw_err.to_string()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "senritsu_auth_test_{label}_{}_{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn vault_saves_atomically_and_reloads_cleanly() {
        let dir = unique_temp_dir("vault_roundtrip");
        let path = dir.join("session_vault.json");

        let mut map = BTreeMap::new();
        map.insert("SAPISID".into(), "test_sapisid".into());
        map.insert("SID".into(), "test_sid".into());
        map.insert("HSID".into(), "test_hsid".into());
        map.insert("SSID".into(), "test_ssid".into());
        map.insert("APISID".into(), "test_apisid".into());
        map.insert("CONSENT".into(), "YES+cb".into());
        let auth = AuthCookies::new(map);

        CredentialVault::save_to_path(&path, &auth).expect("atomic save should succeed");
        let loaded = CredentialVault::load_from_path(&path).expect("reload should succeed");
        assert_eq!(loaded, auth);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn diagnoses_missing_critical_cookies() {
        let mut map = BTreeMap::new();
        map.insert("CONSENT".into(), "YES+cb".into());
        let auth = AuthCookies::new(map);
        let missing = diagnose_missing_cookies(&auth);
        assert!(missing.iter().any(|m| m.contains("SAPISID")));
        assert!(missing.iter().any(|m| m.contains("SID")));
    }

    #[test]
    fn prefers_sibling_binary_next_to_current_exe() {
        let exe_dir = unique_temp_dir("sibling_exe");
        let path_dir = unique_temp_dir("sibling_path");
        let bin = auth_helper_binary_name();

        let expected = exe_dir.join(bin);
        fs::write(&expected, b"stub-exe").unwrap();
        fs::write(path_dir.join(bin), b"stub-path").unwrap();

        let path_env = std::env::join_paths([&path_dir]).unwrap();
        let resolved =
            resolve_helper_with_inputs(bin, Some(&exe_dir), Some(&path_env)).expect("resolved");
        assert_eq!(resolved, expected);

        let _ = fs::remove_dir_all(&exe_dir);
        let _ = fs::remove_dir_all(&path_dir);
    }

    #[test]
    fn falls_back_to_path_when_not_in_exe_dir() {
        let exe_dir = unique_temp_dir("fallback_exe");
        let path_dir = unique_temp_dir("fallback_path");
        let bin = auth_helper_binary_name();

        let expected = path_dir.join(bin);
        fs::write(&expected, b"stub-path").unwrap();

        let path_env = std::env::join_paths([&path_dir]).unwrap();
        let resolved =
            resolve_helper_with_inputs(bin, Some(&exe_dir), Some(&path_env)).expect("resolved");
        assert_eq!(resolved, expected);

        let _ = fs::remove_dir_all(&exe_dir);
        let _ = fs::remove_dir_all(&path_dir);
    }

    #[test]
    fn returns_friendly_build_instruction_error_when_missing() {
        let exe_dir = unique_temp_dir("missing_exe");
        let empty_path_dir = unique_temp_dir("missing_path");
        let path_env = std::env::join_paths([&empty_path_dir]).unwrap();

        let err = resolve_helper_with_inputs("senritsu-auth.exe", Some(&exe_dir), Some(&path_env))
            .expect_err("should fail cleanly");

        let msg = err.to_string();
        assert!(msg.contains("senritsu-auth.exe"));
        assert!(msg.contains("cargo build"));
        assert!(!msg.contains("os error 2"));

        let _ = fs::remove_dir_all(&exe_dir);
        let _ = fs::remove_dir_all(&empty_path_dir);
    }
}
