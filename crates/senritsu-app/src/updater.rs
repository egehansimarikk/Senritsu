use iced::futures::StreamExt;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tracing::{debug, info};

pub const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/egehansimarikk/Senritsu/releases/latest";
pub const UPDATER_USER_AGENT: &str = "Senritsu-Updater";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Detected OS and installation packaging format for smart release asset matching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum InstallKind {
    LinuxDeb,
    LinuxRpm,
    LinuxAppImage,
    LinuxTarGz,
    WindowsInstaller,
    WindowsPortable,
}

impl InstallKind {
    pub fn detect() -> Self {
        #[cfg(target_os = "windows")]
        {
            if let Ok(exe) = std::env::current_exe()
                && let Some(dir) = exe.parent()
                && dir.join("unins000.exe").is_file()
            {
                return InstallKind::WindowsInstaller;
            }
            InstallKind::WindowsPortable
        }

        #[cfg(not(target_os = "windows"))]
        {
            if std::env::var_os("APPIMAGE").is_some_and(|v| !v.is_empty()) {
                return InstallKind::LinuxAppImage;
            }
            if Command::new("dpkg")
                .args(["-s", "senritsu"])
                .output()
                .is_ok_and(|o| o.status.success())
            {
                return InstallKind::LinuxDeb;
            }
            if Command::new("rpm")
                .args(["-q", "senritsu"])
                .output()
                .is_ok_and(|o| o.status.success())
            {
                return InstallKind::LinuxRpm;
            }
            InstallKind::LinuxTarGz
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            InstallKind::LinuxDeb => "Linux (.deb)",
            InstallKind::LinuxRpm => "Linux (.rpm)",
            InstallKind::LinuxAppImage => "Linux (AppImage)",
            InstallKind::LinuxTarGz => "Linux (.tar.gz)",
            InstallKind::WindowsInstaller => "Windows (Setup)",
            InstallKind::WindowsPortable => "Windows (Portable)",
        }
    }
}

/// Lifecycle state of the built-in GitHub Releases updater.
#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    UpdateAvailable {
        version: String,
        notes: String,
        asset_url: String,
        asset_name: String,
    },
    Downloading {
        version: String,
        progress: f32,
    },
    Installing {
        version: String,
    },
    Error(String),
}

#[derive(Debug, Clone)]
pub enum DownloadProgress {
    Percent(f32),
    Finished(Result<PathBuf, String>),
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

/// Parses a semantic version tag like `"v0.2.1"`, `"0.2.1"`, or `"v1.0.0-rc.1"` into `(major, minor, patch)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let cleaned = raw
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V');
    let core = cleaned.split(['-', '+']).next().unwrap_or(cleaned);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

/// Returns `true` if `latest_tag` is strictly newer than `current_version`.
pub fn is_newer_version(current_version: &str, latest_tag: &str) -> bool {
    match (parse_semver(current_version), parse_semver(latest_tag)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Chooses the best release asset matching the user's OS and installation method.
pub fn select_best_asset(assets: &[ReleaseAsset], kind: InstallKind) -> Option<&ReleaseAsset> {
    let find_matching = |pred: fn(&str) -> bool| -> Option<&ReleaseAsset> {
        assets.iter().find(|a| pred(&a.name.to_lowercase()))
    };

    match kind {
        InstallKind::LinuxDeb => find_matching(|n| n.ends_with("-linux-amd64.deb"))
            .or_else(|| find_matching(|n| n.ends_with(".deb")))
            .or_else(|| find_matching(|n| n.ends_with(".tar.gz") || n.ends_with(".tgz"))),
        InstallKind::LinuxRpm => find_matching(|n| n.ends_with("-linux-x86_64.rpm"))
            .or_else(|| find_matching(|n| n.ends_with(".rpm")))
            .or_else(|| find_matching(|n| n.ends_with(".tar.gz") || n.ends_with(".tgz"))),
        InstallKind::LinuxAppImage => find_matching(|n| n.ends_with(".appimage"))
            .or_else(|| find_matching(|n| n.ends_with(".tar.gz") || n.ends_with(".tgz")))
            .or_else(|| find_matching(|n| n.ends_with(".deb"))),
        InstallKind::LinuxTarGz => find_matching(|n| n.ends_with("-linux-x86_64.tar.gz"))
            .or_else(|| find_matching(|n| n.ends_with(".tar.gz") || n.ends_with(".tgz")))
            .or_else(|| find_matching(|n| n.ends_with(".appimage")))
            .or_else(|| find_matching(|n| n.ends_with(".deb"))),
        InstallKind::WindowsInstaller => find_matching(|n| {
            n.starts_with("senritsu-setup-") && n.ends_with("-windows-x64.exe")
        })
        .or_else(|| find_matching(|n| n.ends_with(".exe") && (n.contains("setup") || n.contains("install"))))
        .or_else(|| find_matching(|n| n.ends_with(".exe")))
        .or_else(|| find_matching(|n| n.ends_with(".zip"))),
        InstallKind::WindowsPortable => find_matching(|n| n.ends_with(".zip"))
            .or_else(|| find_matching(|n| n.ends_with(".exe") && n.contains("portable")))
            .or_else(|| {
                find_matching(|n| {
                    n.starts_with("senritsu-setup-") && n.ends_with("-windows-x64.exe")
                })
            })
            .or_else(|| find_matching(|n| n.ends_with(".exe"))),
    }
}

/// Queries GitHub Releases API for the latest Senritsu release with a strict 5-second timeout.
/// Treats `404 Not Found` (empty repo / no releases yet) silently as `UpdateState::UpToDate`.
pub async fn check_latest_release(current_version: &str, kind: InstallKind) -> UpdateState {
    let client = match reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(5))
        .build()
    {
        Ok(c) => c,
        Err(e) => return UpdateState::Error(e.to_string()),
    };

    let resp = match client
        .get(GITHUB_LATEST_RELEASE_URL)
        .header(reqwest::header::USER_AGENT, UPDATER_USER_AGENT)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            debug!(error = %e, "GitHub release check skipped");
            return UpdateState::Error(e.to_string());
        }
    };

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        debug!("No GitHub releases published yet (404); treating as up-to-date");
        return UpdateState::UpToDate;
    }

    if !resp.status().is_success() {
        return UpdateState::Error(format!("GitHub API HTTP {}", resp.status().as_u16()));
    }

    let release: GithubRelease = match resp.json().await {
        Ok(r) => r,
        Err(e) => return UpdateState::Error(e.to_string()),
    };

    if !is_newer_version(current_version, &release.tag_name) {
        return UpdateState::UpToDate;
    }

    let Some(asset) = select_best_asset(&release.assets, kind) else {
        debug!(tag = %release.tag_name, ?kind, "New release found but no matching asset for this platform");
        return UpdateState::UpToDate;
    };

    let clean_ver = release
        .tag_name
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .to_string();

    info!(version = %clean_ver, asset = %asset.name, "New Senritsu update available");
    UpdateState::UpdateAvailable {
        version: clean_ver,
        notes: release.body,
        asset_url: asset.browser_download_url.clone(),
        asset_name: asset.name.clone(),
    }
}

/// Streams a release asset into the OS temporary directory while emitting live `0.0..=1.0` progress.
pub fn download_asset_stream(
    url: String,
    asset_name: String,
) -> impl iced::futures::Stream<Item = DownloadProgress> {
    iced::stream::channel(32, async move |mut tx| {
        let result = download_to_temp(&url, &asset_name, &mut tx).await;
        let _ = tx.try_send(DownloadProgress::Finished(result));
    })
}

async fn download_to_temp(
    url: &str,
    asset_name: &str,
    tx: &mut iced::futures::channel::mpsc::Sender<DownloadProgress>,
) -> Result<PathBuf, String> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|e| e.to_string())?;

    let resp = client
        .get(url)
        .header(reqwest::header::USER_AGENT, UPDATER_USER_AGENT)
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }

    let total = resp.content_length().unwrap_or(0);
    let safe_name: String = asset_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect();
    let dest = std::env::temp_dir().join(format!("senritsu-update-{safe_name}"));

    let mut file = tokio::fs::File::create(&dest)
        .await
        .map_err(|e| e.to_string())?;

    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    let mut last_pct: i32 = -1;

    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| e.to_string())?;
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        downloaded = downloaded.saturating_add(chunk.len() as u64);

        if total > 0 {
            let ratio = (downloaded as f32 / total as f32).clamp(0.0, 1.0);
            let pct = (ratio * 100.0).round() as i32;
            if pct != last_pct {
                last_pct = pct;
                let _ = tx.try_send(DownloadProgress::Percent(ratio));
            }
        }
    }

    file.flush().await.map_err(|e| e.to_string())?;
    let _ = tx.try_send(DownloadProgress::Percent(1.0));
    Ok(dest)
}

/// Launches the platform-appropriate installer or replaces the binary in-place, then signals
/// the caller to exit the current process cleanly.
pub fn install_and_restart(downloaded_path: &Path, kind: InstallKind) -> Result<(), String> {
    let lower = downloaded_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_lowercase();

    #[cfg(target_os = "windows")]
    {
        let _ = kind;
        if lower.ends_with(".exe") {
            Command::new(downloaded_path)
                .arg("/SILENT")
                .spawn()
                .map_err(|e| format!("Kurulum başlatılamadı: {e}"))?;
            return Ok(());
        }
        // Portable .zip fallback: open containing directory for extraction
        Command::new("explorer")
            .arg("/select,")
            .arg(downloaded_path)
            .spawn()
            .map_err(|e| format!("Arşiv açılamadı: {e}"))?;
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        if lower.ends_with(".deb") || (kind == InstallKind::LinuxDeb && lower.ends_with(".deb")) {
            return install_linux_package_with_pkexec(downloaded_path, LinuxPackageKind::Deb);
        }

        if lower.ends_with(".rpm") || (kind == InstallKind::LinuxRpm && lower.ends_with(".rpm")) {
            return install_linux_package_with_pkexec(downloaded_path, LinuxPackageKind::Rpm);
        }

        if lower.ends_with(".pkg.tar.zst") || lower.ends_with(".pkg.tar.xz") {
            return install_linux_package_with_pkexec(downloaded_path, LinuxPackageKind::Pacman);
        }

        if lower.ends_with(".appimage") {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(downloaded_path, std::fs::Permissions::from_mode(0o755));
            if let Ok(target) = std::env::var("APPIMAGE")
                && !target.is_empty()
            {
                let target_path = PathBuf::from(&target);
                std::fs::copy(downloaded_path, &target_path)
                    .map_err(|e| format!("AppImage güncellenemedi: {e}"))?;
                let _ = std::fs::set_permissions(&target_path, std::fs::Permissions::from_mode(0o755));
                Command::new(&target_path)
                    .spawn()
                    .map_err(|e| format!("Yeni AppImage başlatılamadı: {e}"))?;
                return Ok(());
            }
            Command::new(downloaded_path)
                .spawn()
                .map_err(|e| format!("AppImage başlatılamadı: {e}"))?;
            return Ok(());
        }

        if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
            let extract_dir = std::env::temp_dir().join("senritsu-update-extract");
            let _ = std::fs::remove_dir_all(&extract_dir);
            std::fs::create_dir_all(&extract_dir).map_err(|e| e.to_string())?;

            let out = Command::new("tar")
                .args(["-xzf"])
                .arg(downloaded_path)
                .arg("-C")
                .arg(&extract_dir)
                .status()
                .map_err(|e| format!("tar çalıştırılamadı: {e}"))?;
            if !out.success() {
                return Err("Arşiv çıkartılamadı (.tar.gz)".to_string());
            }

            // Prefer the bundled smart `install.sh` script (system-wide via pkexec if installed
            // under `/opt/` or `/usr/`, otherwise user-local via `bash install.sh`).
            if let Some(install_sh) = find_extracted_binary(&extract_dir, "install.sh") {
                let current_exe = std::env::current_exe().ok();
                let is_system_install = current_exe.as_ref().is_some_and(|p| {
                    let s = p.to_string_lossy();
                    s.starts_with("/opt/") || s.starts_with("/usr/")
                });
                let output = if is_system_install {
                    Command::new("pkexec")
                        .arg("bash")
                        .arg(&install_sh)
                        .output()
                        .map_err(|e| format!("pkexec install.sh çalıştırılamadı: {e}"))?
                } else {
                    Command::new("bash")
                        .arg(&install_sh)
                        .output()
                        .map_err(|e| format!("install.sh çalıştırılamadı: {e}"))?
                };

                if !output.status.success() {
                    if matches!(output.status.code(), Some(126 | 127)) {
                        return Err("Yönetici yetkilendirmesi iptal edildi (Polkit).".to_string());
                    }
                    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                    return Err(if stderr.is_empty() {
                        format!("install.sh başarısız oldu (kod: {:?})", output.status.code())
                    } else {
                        format!("Kurulum hatası: {stderr}")
                    });
                }

                let relaunch_bin = if is_system_install {
                    PathBuf::from("/usr/local/bin/senritsu")
                } else if let Some(home) = std::env::var_os("HOME") {
                    PathBuf::from(home).join(".local/bin/senritsu")
                } else {
                    PathBuf::from("senritsu")
                };
                spawn_detached_linux_relaunch(&relaunch_bin);
                return Ok(());
            }

            let new_bin = find_extracted_binary(&extract_dir, "senritsu")
                .ok_or_else(|| "Arşiv içinde 'senritsu' ikilisi bulunamadı".to_string())?;
            let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let backup_exe = current_exe.with_extension("old");
            let _ = std::fs::remove_file(&backup_exe);
            let _ = std::fs::rename(&current_exe, &backup_exe);
            std::fs::copy(&new_bin, &current_exe).map_err(|e| {
                let _ = std::fs::rename(&backup_exe, &current_exe);
                format!("İkili değiştirilemedi: {e}")
            })?;

            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&current_exe, std::fs::Permissions::from_mode(0o755));
            let _ = std::fs::remove_file(&backup_exe);
            Command::new(&current_exe)
                .spawn()
                .map_err(|e| format!("Yeni sürüm başlatılamadı: {e}"))?;
            return Ok(());
        }

        tracing::warn!(path = %downloaded_path.display(), "Unsupported update package format");
        Err("Desteklenmeyen güncelleme paketi biçimi".to_string())
    }
}

#[cfg(not(target_os = "windows"))]
#[derive(Debug, Clone, Copy)]
enum LinuxPackageKind {
    Deb,
    Rpm,
    Pacman,
}

/// Runs a Linux package update (`.deb`, `.rpm`, or `.pkg.tar.zst`) through a temporary helper
/// script invoked via `pkexec` and waits for completion.
///
/// Waiting for `pkexec` ensures the parent `senritsu` process stays alive while the user enters
/// their Polkit password. If the user cancels Polkit (exit code 126/127) or the package manager
/// fails, an error is returned without closing the application. Once installation succeeds, a
/// detached user-session launcher restarts the newly installed `senritsu` binary.
#[cfg(not(target_os = "windows"))]
fn install_linux_package_with_pkexec(
    downloaded_path: &Path,
    pkg_kind: LinuxPackageKind,
) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let script_path = PathBuf::from("/tmp/senritsu-update.sh");
    let pkg_escaped = downloaded_path
        .to_string_lossy()
        .replace('\'', "'\\''");

    let install_cmd = match pkg_kind {
        LinuxPackageKind::Deb => format!(
            "if command -v apt-get >/dev/null 2>&1; then\n\
               DEBIAN_FRONTEND=noninteractive apt-get install -y --reinstall '{pkg_escaped}'\n\
             else\n\
               dpkg -i '{pkg_escaped}'\n\
             fi"
        ),
        LinuxPackageKind::Rpm => format!(
            "if command -v dnf >/dev/null 2>&1; then\n\
               dnf install -y '{pkg_escaped}'\n\
             else\n\
               rpm -Uvh --force '{pkg_escaped}'\n\
             fi"
        ),
        LinuxPackageKind::Pacman => format!("pacman -U --noconfirm '{pkg_escaped}'"),
    };

    let script_contents = format!(
        "#!/usr/bin/env bash\n\
         set -euo pipefail\n\
         {install_cmd}\n\
         rm -f '{pkg_escaped}'\n"
    );

    std::fs::write(&script_path, script_contents)
        .map_err(|e| format!("Güncelleme betiği oluşturulamadı: {e}"))?;
    std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("Güncelleme betiği izinleri ayarlanamadı: {e}"))?;

    let output = Command::new("pkexec")
        .arg(&script_path)
        .output()
        .map_err(|e| {
            let _ = std::fs::remove_file(&script_path);
            format!("pkexec kurulumu başlatılamadı: {e}")
        })?;

    let _ = std::fs::remove_file(&script_path);

    if !output.status.success() {
        if matches!(output.status.code(), Some(126 | 127)) {
            return Err("Yönetici yetkilendirmesi iptal edildi (Polkit).".to_string());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim();
        return Err(if detail.is_empty() {
            format!(
                "Paket kurulumu başarısız oldu (çıkış kodu: {:?})",
                output.status.code()
            )
        } else {
            format!("Paket kurulumu başarısız oldu: {detail}")
        });
    }

    let relaunch_bin = if Path::new("/usr/bin/senritsu").is_file() {
        PathBuf::from("/usr/bin/senritsu")
    } else {
        std::env::current_exe().unwrap_or_else(|_| PathBuf::from("senritsu"))
    };
    spawn_detached_linux_relaunch(&relaunch_bin);
    Ok(())
}

/// Spawns a detached background shell (`setsid`/`nohup`) in the current user session that waits
/// briefly for the old `senritsu` process to exit, then launches the newly installed binary.
#[cfg(not(target_os = "windows"))]
fn spawn_detached_linux_relaunch(bin_path: &Path) {
    let bin_escaped = bin_path.to_string_lossy().replace('\'', "'\\''");
    let pid = std::process::id();
    let cmd = format!(
        "for _ in $(seq 1 25); do kill -0 {pid} 2>/dev/null || break; sleep 0.1; done; \
         nohup '{bin_escaped}' </dev/null >/dev/null 2>&1 &"
    );

    if Command::new("setsid")
        .args(["-f", "bash", "-c", &cmd])
        .spawn()
        .is_err()
    {
        let _ = Command::new("bash").args(["-c", &cmd]).spawn();
    }
}

#[cfg(not(target_os = "windows"))]
fn find_extracted_binary(dir: &Path, name: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && path.file_name().and_then(|s| s.to_str()) == Some(name) {
            return Some(path);
        }
        if path.is_dir()
            && let Some(found) = find_extracted_binary(&path, name)
        {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_tags_accurately() {
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.9.5", "1.0.0"));
        assert!(!is_newer_version("0.1.0", "v0.1.0"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
        assert!(is_newer_version("0.1.0", "v0.2.0-beta.1"));
    }

    #[test]
    fn selects_matching_asset_for_every_install_kind() {
        let assets = vec![
            ReleaseAsset {
                name: "senritsu-v0.2.0-linux-amd64.deb".into(),
                browser_download_url: "https://example.com/senritsu.deb".into(),
            },
            ReleaseAsset {
                name: "senritsu-v0.2.0-linux-x86_64.rpm".into(),
                browser_download_url: "https://example.com/senritsu.rpm".into(),
            },
            ReleaseAsset {
                name: "Senritsu-v0.2.0-x86_64.AppImage".into(),
                browser_download_url: "https://example.com/senritsu.AppImage".into(),
            },
            ReleaseAsset {
                name: "senritsu-v0.2.0-linux-x86_64.tar.gz".into(),
                browser_download_url: "https://example.com/senritsu.tar.gz".into(),
            },
            ReleaseAsset {
                name: "Senritsu-Setup-v0.2.0-windows-x64.exe".into(),
                browser_download_url: "https://example.com/setup.exe".into(),
            },
        ];

        assert_eq!(
            select_best_asset(&assets, InstallKind::LinuxDeb).map(|a| a.name.as_str()),
            Some("senritsu-v0.2.0-linux-amd64.deb")
        );
        assert_eq!(
            select_best_asset(&assets, InstallKind::LinuxRpm).map(|a| a.name.as_str()),
            Some("senritsu-v0.2.0-linux-x86_64.rpm")
        );
        assert_eq!(
            select_best_asset(&assets, InstallKind::LinuxAppImage).map(|a| a.name.as_str()),
            Some("Senritsu-v0.2.0-x86_64.AppImage")
        );
        assert_eq!(
            select_best_asset(&assets, InstallKind::LinuxTarGz).map(|a| a.name.as_str()),
            Some("senritsu-v0.2.0-linux-x86_64.tar.gz")
        );
        assert_eq!(
            select_best_asset(&assets, InstallKind::WindowsInstaller).map(|a| a.name.as_str()),
            Some("Senritsu-Setup-v0.2.0-windows-x64.exe")
        );
        assert_eq!(
            select_best_asset(&assets, InstallKind::WindowsPortable).map(|a| a.name.as_str()),
            Some("Senritsu-Setup-v0.2.0-windows-x64.exe")
        );
    }
}
