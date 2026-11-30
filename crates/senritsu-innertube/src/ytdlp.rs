use crate::auth::AuthCookies;
use crate::client::InnerTubeError;
use crate::stream::classify_stream_tier;
use senritsu_core::{
    AccountSubscription, AppConfig, AudioQuality, AudioStream, PremiumMode, QualityFallbackReason,
    StreamFallbackCandidate, StreamTier,
};
use serde_json::Value;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::process::Command;
use tracing::{debug, info, warn};
use url::Url;

/// Custom URL scheme understood by `senritsu-audio::ProgressiveHttpSource` to stream audio
/// directly from `yt-dlp -o -` stdout when a direct `googlevideo.com` URL returns 403 or drops.
pub const YTDLP_PIPE_SCHEME: &str = "ytdlp-pipe://";

pub const fn ytdlp_binary_name() -> &'static str {
    if cfg!(windows) {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    }
}

/// Where the active `yt-dlp` binary was resolved from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YtDlpSource {
    EnvOverride,
    ManagedDataDir,
    Bundled,
    SystemPath,
    NotFound,
}

impl YtDlpSource {
    pub const fn i18n_key(self) -> &'static str {
        match self {
            YtDlpSource::EnvOverride => "settings.ytdlp.source.env",
            YtDlpSource::ManagedDataDir => "settings.ytdlp.source.managed",
            YtDlpSource::Bundled => "settings.ytdlp.source.bundled",
            YtDlpSource::SystemPath => "settings.ytdlp.source.system",
            YtDlpSource::NotFound => "settings.ytdlp.source.not_found",
        }
    }
}

/// Snapshot of the currently active `yt-dlp` binary, its origin, and its reported version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YtDlpStatus {
    pub source: YtDlpSource,
    pub path: Option<PathBuf>,
    pub version: Option<String>,
}

/// Locates the `yt-dlp` binary along with its origin, following priority order:
/// 1. `SENRITSU_YTDLP_PATH` override (if set and exists)
/// 2. Managed app data directory (`bin/yt-dlp` or `bin/yt-dlp.exe`)
/// 3. Bundled binary next to the running executable
/// 4. System `PATH` (and standard Unix user/system bin dirs)
pub fn find_ytdlp_with_source() -> (YtDlpSource, Option<PathBuf>) {
    if let Some(custom) = std::env::var_os("SENRITSU_YTDLP_PATH") {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return (YtDlpSource::EnvOverride, Some(p));
        }
    }

    let managed_path = AppConfig::managed_ytdlp_path();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let path_env = std::env::var_os("PATH");
    find_ytdlp_with_inputs(
        ytdlp_binary_name(),
        managed_path.as_deref(),
        exe_dir.as_deref(),
        path_env.as_ref(),
    )
}

/// Locates the `yt-dlp` binary path using `find_ytdlp_with_source()`.
pub fn find_ytdlp_binary() -> Option<PathBuf> {
    find_ytdlp_with_source().1
}

fn find_ytdlp_with_inputs(
    bin_name: &str,
    managed_path: Option<&Path>,
    exe_dir: Option<&Path>,
    path_env: Option<&OsString>,
) -> (YtDlpSource, Option<PathBuf>) {
    // 1. Managed app data directory (`bin/yt-dlp(.exe)`)
    if let Some(managed) = managed_path
        && managed.is_file()
    {
        return (YtDlpSource::ManagedDataDir, Some(managed.to_path_buf()));
    }

    // 2. Bundled next to the running executable
    if let Some(dir) = exe_dir {
        let candidate = dir.join(bin_name);
        if candidate.is_file() {
            return (YtDlpSource::Bundled, Some(candidate));
        }
    }

    // 3. System PATH
    if let Some(paths) = path_env {
        for dir in std::env::split_paths(paths) {
            let candidate = dir.join(bin_name);
            if candidate.is_file() {
                return (YtDlpSource::SystemPath, Some(candidate));
            }
        }
    }

    #[cfg(unix)]
    {
        if let Some(home) = std::env::var_os("HOME") {
            let local_bin = PathBuf::from(home).join(".local/bin").join(bin_name);
            if local_bin.is_file() {
                return (YtDlpSource::SystemPath, Some(local_bin));
            }
        }
        for sys_dir in ["/usr/local/bin", "/usr/bin"] {
            let candidate = Path::new(sys_dir).join(bin_name);
            if candidate.is_file() {
                return (YtDlpSource::SystemPath, Some(candidate));
            }
        }
    }

    (YtDlpSource::NotFound, None)
}

/// Returns the official GitHub Releases download URL for the current OS and CPU architecture.
pub fn ytdlp_download_url() -> &'static str {
    ytdlp_download_url_for(std::env::consts::OS, std::env::consts::ARCH)
}

fn ytdlp_download_url_for(os: &str, arch: &str) -> &'static str {
    match (os, arch) {
        ("windows", _) => "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe",
        ("linux", "aarch64") => {
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_linux_aarch64"
        }
        ("linux", "x86_64") => {
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_linux"
        }
        _ => "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp",
    }
}

/// Detects the active `yt-dlp` source, path, and version (`yt-dlp --version`).
pub async fn detect_ytdlp_status() -> YtDlpStatus {
    let (source, path) = find_ytdlp_with_source();
    let version = if let Some(ref bin) = path {
        query_ytdlp_version(bin).await
    } else {
        None
    };

    YtDlpStatus {
        source,
        path,
        version,
    }
}

async fn query_ytdlp_version(bin: &Path) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .arg("--version");

    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = tokio::time::timeout(Duration::from_secs(6), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let ver = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if ver.is_empty() { None } else { Some(ver) }
}

/// Downloads or updates the official `yt-dlp` binary into the app's managed `bin/` directory.
/// Writes atomically via a `.tmp` file, applies `0o755` permissions on Unix, and returns the
/// refreshed `YtDlpStatus`.
pub async fn download_or_update_ytdlp() -> Result<YtDlpStatus, String> {
    let target_path = AppConfig::managed_ytdlp_path()
        .ok_or_else(|| "Uygulama veri dizini çözümlenemedi".to_string())?;
    let bin_dir = target_path
        .parent()
        .ok_or_else(|| "yt-dlp hedef klasörü geçersiz".to_string())?;

    tokio::fs::create_dir_all(bin_dir)
        .await
        .map_err(|e| format!("bin klasörü oluşturulamadı: {e}"))?;

    let url = ytdlp_download_url();
    info!(%url, dest = %target_path.display(), "Downloading latest yt-dlp binary");

    let client = reqwest::Client::builder()
        .user_agent("Senritsu-YtDlp-Manager")
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|e| format!("HTTP istemcisi oluşturulamadı: {e}"))?;

    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("yt-dlp indirilemedi: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("GitHub HTTP {}", resp.status().as_u16()));
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("yt-dlp verisi okunamadı: {e}"))?;

    // Official yt-dlp standalone binaries are well over 1 MB; reject tiny HTML/error responses.
    if bytes.len() < 512 * 1024 {
        return Err(format!(
            "İndirilen yt-dlp dosyası beklenenden küçük ({} bayt)",
            bytes.len()
        ));
    }

    let tmp_path = target_path.with_extension("tmp");
    tokio::fs::write(&tmp_path, &bytes)
        .await
        .map_err(|e| format!("Geçici yt-dlp dosyası yazılamadı: {e}"))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o755);
        tokio::fs::set_permissions(&tmp_path, perms)
            .await
            .map_err(|e| format!("yt-dlp çalıştırma izni ayarlanamadı: {e}"))?;
    }

    // On Windows, `rename` can fail if the destination already exists; replace cleanly.
    if let Err(rename_err) = tokio::fs::rename(&tmp_path, &target_path).await {
        if target_path.exists() {
            let _ = tokio::fs::remove_file(&target_path).await;
            tokio::fs::rename(&tmp_path, &target_path)
                .await
                .map_err(|e| format!("yt-dlp dosyası güncellenemedi: {e}"))?;
        } else {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(format!("yt-dlp dosyası taşınamadı: {rename_err}"));
        }
    }

    let status = detect_ytdlp_status().await;
    info!(
        source = ?status.source,
        version = ?status.version,
        "Managed yt-dlp binary ready"
    );
    Ok(status)
}

/// Builds an augmented `PATH` string ensuring `/usr/local/bin` and `~/.deno/bin` are included
/// so `yt-dlp` can always locate the `deno` JS runtime even when launched from a desktop shortcut.
pub fn build_augmented_path() -> OsString {
    let mut paths: Vec<PathBuf> = Vec::new();
    #[cfg(unix)]
    {
        if let Some(home) = std::env::var_os("HOME") {
            let deno_bin = PathBuf::from(home).join(".deno/bin");
            paths.push(deno_bin);
        }
        paths.push(PathBuf::from("/usr/local/bin"));
    }
    if let Some(existing) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&existing) {
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
    }
    std::env::join_paths(paths).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

/// Returns a `yt-dlp -f` format selector prioritizing YouTube Music Premium 258 kbps AAC-LC
/// (`itag=141`) and 272 kbps Opus (`itag=774`) when `allow_premium` is enabled, followed by
/// Symphonia-compatible AAC-LC (`mp4a.40.2`, `ext=m4a`) and excluding incompatible HE-AAC.
pub fn build_format_selector(quality: AudioQuality, allow_premium: bool) -> &'static str {
    let effective = if quality == AudioQuality::High && !allow_premium {
        AudioQuality::Medium
    } else {
        quality
    };

    match effective {
        AudioQuality::High => {
            "141/774/bestaudio[abr>=250]/bestaudio[ext=m4a][acodec^=mp4a.40.2]/bestaudio[ext=m4a][acodec!=mp4a.40.5]/bestaudio[ext=m4a]/bestaudio"
        }
        AudioQuality::Medium => {
            "bestaudio[ext=m4a][acodec^=mp4a.40.2][abr<=160]/bestaudio[ext=m4a][acodec^=mp4a.40.2]/bestaudio[ext=m4a][acodec!=mp4a.40.5]/best[ext=mp4][acodec^=mp4a.40.2]/bestaudio[ext=webm]/bestaudio"
        }
        AudioQuality::Low => {
            "bestaudio[ext=m4a][acodec^=mp4a.40.2][abr<=128]/bestaudio[ext=m4a][acodec!=mp4a.40.5]/best[ext=mp4][acodec^=mp4a.40.2]/bestaudio[ext=webm]/bestaudio"
        }
    }
}

/// Formats `AuthCookies` as a standard Netscape HTTP Cookie File for `yt-dlp --cookies`.
pub fn format_netscape_cookies(auth: &AuthCookies, expiry_secs: u64) -> String {
    let mut content = String::from("# Netscape HTTP Cookie File\n");
    for (name, value) in &auth.cookies {
        let clean_name = name.trim();
        let clean_val = value.trim();
        if clean_name.is_empty()
            || clean_val.is_empty()
            || clean_name.contains(['\t', '\r', '\n'])
            || clean_val.contains(['\t', '\r', '\n'])
        {
            continue;
        }
        // `.youtube.com` with include_subdomains=TRUE covers both `music.youtube.com` and `www.youtube.com`.
        content.push_str(&format!(
            ".youtube.com\tTRUE\t/\tTRUE\t{expiry_secs}\t{clean_name}\t{clean_val}\n"
        ));
    }
    content
}

/// RAII temporary Netscape cookie file for passing authenticated YouTube Music cookies to `yt-dlp`.
/// Automatically deleted on Drop so no cookie file ever lingers on disk.
struct TempCookieFile {
    path: PathBuf,
}

impl TempCookieFile {
    fn create(auth: &AuthCookies) -> std::io::Result<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "senritsu-ytdlp-cookies-{}-{nanos}.txt",
            std::process::id()
        ));

        let expiry = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            + 86_400 * 30;
        let content = format_netscape_cookies(auth, expiry);

        {
            let mut file = File::create(&path)?;
            file.write_all(content.as_bytes())?;
            file.sync_all()?;
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        }

        Ok(Self { path })
    }
}

impl Drop for TempCookieFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Checks whether an authenticated `yt-dlp -j` response exposes any YouTube Music Premium
/// audio format (`format_id == "141"`, `format_id == "774"`, or `abr >= 250.0`).
pub fn ytdlp_json_has_premium_format(root: &Value) -> bool {
    fn is_premium_fmt(obj: &Value) -> bool {
        let vcodec = obj.get("vcodec").and_then(Value::as_str).unwrap_or("none");
        let is_audio_only = vcodec == "none" || vcodec.is_empty();
        if !is_audio_only {
            return false;
        }
        if let Some(fid) = obj.get("format_id").and_then(Value::as_str) {
            let base = fid.split('-').next().unwrap_or(fid);
            if base == "141" || base == "774" {
                return true;
            }
        }
        if let Some(abr) = obj.get("abr").and_then(Value::as_f64)
            && abr >= 250.0
        {
            return true;
        }
        false
    }

    if is_premium_fmt(root) {
        return true;
    }
    if let Some(req) = root.get("requested_formats").and_then(Value::as_array)
        && req.iter().any(is_premium_fmt)
    {
        return true;
    }
    if let Some(fmts) = root.get("formats").and_then(Value::as_array)
        && fmts.iter().any(is_premium_fmt)
    {
        return true;
    }
    false
}

/// Resolves a playable audio stream for `video_id` by invoking `yt-dlp -j` silently in the
/// background and also attaching a `ytdlp-pipe://` fallback candidate for direct `stdout`
/// streaming into Senritsu's native Rust audio engine if the direct HTTP URL ever returns 403.
///
/// Returns `(AudioStream, confirmed_premium)` where `confirmed_premium` is `true` when the
/// authenticated `yt-dlp` response contained a 250+ kbps Premium format (`141`, `774`, or `abr >= 250`).
pub async fn resolve_via_ytdlp(
    video_id: &str,
    quality: AudioQuality,
    premium_mode: PremiumMode,
    _detected_sub: AccountSubscription,
    auth: Option<&AuthCookies>,
) -> Result<(AudioStream, bool), InnerTubeError> {
    let ytdlp_path = find_ytdlp_binary().ok_or(InnerTubeError::YtDlpNotFound)?;

    let auth_cookies = auth.filter(|c| c.is_authenticated());
    let is_signed_in = auth_cookies.is_some();
    let wants_premium = quality == AudioQuality::High;
    // Whenever the user is signed in and wants High quality (unless explicitly forced to Free),
    // always request `itag=141` (256 kbps Premium AAC) with the user's real cookies via
    // `web_remix`/`web` clients — never downgrade prematurely based on heuristic browse detection!
    let allow_premium_attempt =
        is_signed_in && wants_premium && premium_mode != PremiumMode::ForceFree;
    let format_selector = build_format_selector(quality, allow_premium_attempt);
    let watch_url = format!("https://music.youtube.com/watch?v={video_id}");

    let (raw_json, used_cookies) = if allow_premium_attempt {
        if let Some(cookies) = auth_cookies {
            match run_ytdlp_json(&ytdlp_path, &watch_url, format_selector, Some(cookies)).await {
                Ok(json) => (json, true),
                Err(cookie_err) => {
                    warn!(
                        video_id,
                        error = %cookie_err,
                        "Authenticated yt-dlp (web_remix/web) failed; retrying in guest mode"
                    );
                    (
                        run_ytdlp_json(&ytdlp_path, &watch_url, format_selector, None).await?,
                        false,
                    )
                }
            }
        } else {
            (
                run_ytdlp_json(&ytdlp_path, &watch_url, format_selector, None).await?,
                false,
            )
        }
    } else {
        match run_ytdlp_json(&ytdlp_path, &watch_url, format_selector, None).await {
            Ok(json) => (json, false),
            Err(guest_err) => {
                if let Some(cookies) = auth_cookies {
                    warn!(
                        video_id,
                        error = %guest_err,
                        "Guest yt-dlp failed; retrying with signed-in cookies"
                    );
                    (
                        run_ytdlp_json(&ytdlp_path, &watch_url, format_selector, Some(cookies))
                            .await?,
                        true,
                    )
                } else {
                    return Err(guest_err);
                }
            }
        }
    };

    let mut stream = parse_ytdlp_json(video_id, &raw_json, &ytdlp_path, format_selector)?;

    // Recognize 250+ kbps Premium streams authoritatively (`itag=141` 258k AAC or `itag=774` 272k Opus).
    let stream_is_premium =
        stream.itag == Some(141) || stream.itag == Some(774) || stream.bitrate_bps >= 250_000;
    let confirmed_premium =
        used_cookies && (stream_is_premium || ytdlp_json_has_premium_format(&raw_json));

    if stream_is_premium {
        stream.tier = StreamTier::PremiumHigh;
        stream.fallback_reason = None;
    } else if wants_premium && (!is_signed_in || premium_mode == PremiumMode::ForceFree) {
        // Only warn about Premium requirement when guest or explicitly forced to Free;
        // for signed-in users whose track genuinely lacks 256k, fall back silently.
        stream.fallback_reason = Some(QualityFallbackReason::RequiresPremiumAccount);
    } else {
        stream.fallback_reason = None;
    }

    info!(
        video_id,
        itag = ?stream.itag,
        codec = %stream.codec,
        bitrate = stream.bitrate_bps,
        tier = ?stream.tier,
        authenticated = used_cookies,
        confirmed_premium,
        "Resolved playable audio stream via yt-dlp"
    );

    Ok((stream, confirmed_premium))
}

async fn run_ytdlp_json(
    ytdlp_path: &Path,
    watch_url: &str,
    format_selector: &str,
    auth: Option<&AuthCookies>,
) -> Result<Value, InnerTubeError> {
    let temp_cookies = match auth {
        Some(c) => TempCookieFile::create(c).ok(),
        None => None,
    };

    let mut cmd = Command::new(ytdlp_path);
    cmd.env("PATH", build_augmented_path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .arg("-j")
        .arg("--skip-download")
        .arg("--no-playlist")
        .arg("--no-warnings")
        .arg("--no-call-home")
        .arg("--no-check-formats")
        .arg("--ignore-config");

    if let Some(ref cookie_file) = temp_cookies {
        // Use cookie-capable YouTube Music (`web_remix`) and `web` clients so Premium-only
        // 258 kbps AAC (`itag=141`) and 272 kbps Opus (`itag=774`) formats are returned.
        cmd.arg("--cookies")
            .arg(&cookie_file.path)
            .arg("--extractor-args")
            .arg("youtube:player_client=web_remix,web;skip=hls,dash,translated_subs");
    } else {
        cmd.arg("--extractor-args")
            .arg("youtube:skip=hls,dash,translated_subs");
    }

    cmd.arg("-f").arg(format_selector);

    cmd.arg(watch_url);

    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    debug!(bin = %ytdlp_path.display(), %watch_url, format = format_selector, "Spawning yt-dlp -j");
    let output = cmd.output().await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            InnerTubeError::YtDlpNotFound
        } else {
            InnerTubeError::NoPlayableStream {
                video_id: watch_url.to_string(),
                reason: format!("yt-dlp başlatılamadı: {e}"),
            }
        }
    })?;

    // Explicitly drop temp cookie file immediately after command exits
    drop(temp_cookies);

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let reason = if stderr.is_empty() {
            format!("yt-dlp çıkış kodu {:?} ile başarısız oldu", output.status.code())
        } else {
            stderr
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or(&stderr)
                .to_string()
        };
        return Err(InnerTubeError::NoPlayableStream {
            video_id: watch_url.to_string(),
            reason,
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let json_line = stdout
        .lines()
        .find(|l| l.trim().starts_with('{'))
        .ok_or_else(|| InnerTubeError::Parse("yt-dlp JSON çıktısı boş döndü".into()))?;

    serde_json::from_str::<Value>(json_line)
        .map_err(|e| InnerTubeError::Parse(format!("yt-dlp JSON ayrıştırılamadı: {e}")))
}

/// Extracts the direct playable `url`, matching `http_headers`, codec/bitrate metadata, and
/// attaches a `ytdlp-pipe://` fallback candidate for direct `yt-dlp -o -` stdout piping.
pub fn parse_ytdlp_json(
    video_id: &str,
    root: &Value,
    ytdlp_path: &Path,
    format_selector: &str,
) -> Result<AudioStream, InnerTubeError> {
    // When `yt-dlp -j` selects a single format, `url` is at root; for merged formats check `requested_formats[0]`.
    let fmt_obj = if root.get("url").and_then(Value::as_str).is_some() {
        root
    } else if let Some(first) = root
        .pointer("/requested_formats/0")
        .filter(|v| v.get("url").and_then(Value::as_str).is_some())
    {
        first
    } else {
        return Err(InnerTubeError::NoPlayableStream {
            video_id: video_id.to_string(),
            reason: "yt-dlp yanıtında oynatılabilir ses URL'si bulunamadı".into(),
        });
    };

    let url = fmt_obj
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| InnerTubeError::Parse("yt-dlp url alanı eksik".into()))?
        .to_string();

    let ext = fmt_obj
        .get("ext")
        .and_then(Value::as_str)
        .unwrap_or("m4a");
    let acodec = fmt_obj
        .get("acodec")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && *s != "none")
        .unwrap_or("mp4a.40.2")
        .to_string();
    let vcodec = fmt_obj
        .get("vcodec")
        .and_then(Value::as_str)
        .unwrap_or("none");
    let is_audio_only = vcodec == "none" || vcodec.is_empty();

    let mime_type = match ext {
        "m4a" | "mp4" => {
            if is_audio_only {
                format!("audio/mp4; codecs=\"{acodec}\"")
            } else {
                format!("video/mp4; codecs=\"{vcodec}, {acodec}\"")
            }
        }
        "webm" => format!("audio/webm; codecs=\"{acodec}\""),
        "ogg" | "opus" => format!("audio/ogg; codecs=\"{acodec}\""),
        "mp3" => "audio/mpeg".to_string(),
        "flac" => "audio/flac".to_string(),
        _ => format!("audio/{ext}; codecs=\"{acodec}\""),
    };

    let itag = fmt_obj
        .get("format_id")
        .and_then(Value::as_str)
        .and_then(|s| s.split('-').next())
        .and_then(|s| s.parse::<u32>().ok());

    let abr_kbps = fmt_obj
        .get("abr")
        .or_else(|| fmt_obj.get("tbr"))
        .and_then(Value::as_f64)
        .unwrap_or(128.0);
    let bitrate_bps = (abr_kbps * 1000.0).round().max(0.0) as u32;

    let sample_rate = fmt_obj
        .get("asr")
        .and_then(Value::as_u64)
        .map(|v| v as u32);

    let content_length = fmt_obj
        .get("filesize")
        .or_else(|| fmt_obj.get("filesize_approx"))
        .and_then(Value::as_u64);

    let duration_ms = root
        .get("duration")
        .and_then(Value::as_f64)
        .map(|secs| (secs * 1000.0).round() as u64);

    let mut user_agent = String::from(
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
    );
    let mut request_headers = Vec::new();

    if let Some(hdrs) = fmt_obj
        .get("http_headers")
        .or_else(|| root.get("http_headers"))
        .and_then(Value::as_object)
    {
        for (k, v) in hdrs {
            let Some(val) = v.as_str() else {
                continue;
            };
            if k.eq_ignore_ascii_case("user-agent") {
                user_agent = val.to_string();
            } else if k.eq_ignore_ascii_case("cookie")
                || k.eq_ignore_ascii_case("accept-encoding")
                || k.eq_ignore_ascii_case("range")
                || k.eq_ignore_ascii_case("connection")
            {
                // Never forward web cookies or conflicting compression/range headers to googlevideo
                continue;
            } else {
                request_headers.push((k.clone(), val.to_string()));
            }
        }
    }

    let tier = classify_stream_tier(itag, None, bitrate_bps, is_audio_only);

    // Always attach a `ytdlp-pipe://` fallback candidate so if direct HTTP download hits 403 or
    // drops mid-stream, `senritsu-audio` pipes `yt-dlp -f <selector> -o -` straight into Symphonia!
    let pipe_candidate = StreamFallbackCandidate {
        url: format!("{YTDLP_PIPE_SCHEME}{video_id}"),
        mime_type: mime_type.clone(),
        codec: acodec.clone(),
        bitrate_bps,
        content_length,
        user_agent: ytdlp_path.display().to_string(),
        request_headers: vec![("X-Senritsu-Ytdlp-Format".to_string(), format_selector.to_string())],
        tier,
        itag,
    };

    Ok(AudioStream {
        video_id: video_id.to_string(),
        url,
        mime_type,
        codec: acodec,
        bitrate_bps,
        sample_rate,
        content_length,
        duration_ms,
        user_agent,
        itag,
        audio_quality: None,
        tier,
        client_name: "YT_DLP".to_string(),
        client_version: "external".to_string(),
        request_headers,
        fallback_reason: None,
        fallback_candidates: vec![pipe_candidate],
    })
}

/// Computes a safe cache TTL for a resolved `googlevideo.com` URL by respecting its
/// `expire=<unix_ts>` query parameter (with a 5-minute safety margin) and capping at `default_ttl`.
pub fn compute_stream_cache_ttl(url: &str, default_ttl: Duration) -> Duration {
    let Ok(parsed) = Url::parse(url) else {
        return default_ttl;
    };
    let Some(expire_secs) = parsed
        .query_pairs()
        .find(|(k, _)| k == "expire")
        .and_then(|(_, v)| v.parse::<u64>().ok())
    else {
        return default_ttl;
    };

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let safety_margin_secs = 300;
    let remaining = expire_secs
        .saturating_sub(now_secs)
        .saturating_sub(safety_margin_secs);
    if remaining < 60 {
        Duration::from_secs(60)
    } else {
        Duration::from_secs(remaining).min(default_ttl)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_ytdlp_json_with_headers_and_pipe_fallback() {
        let mock = json!({
            "id": "EJRnE1M97wk",
            "duration": 215.4,
            "format_id": "140",
            "ext": "m4a",
            "acodec": "mp4a.40.2",
            "vcodec": "none",
            "abr": 129.5,
            "asr": 44100,
            "filesize": 3489012,
            "url": "https://rr1---sn.googlevideo.com/videoplayback?itag=140",
            "http_headers": {
                "User-Agent": "Mozilla/5.0 CustomYtDlpUA",
                "Accept": "text/html,application/xhtml+xml,*/*",
                "Accept-Language": "en-us,en;q=0.5",
                "Cookie": "SAPISID=should_never_forward"
            }
        });

        let stream = parse_ytdlp_json(
            "EJRnE1M97wk",
            &mock,
            Path::new("/usr/bin/yt-dlp"),
            build_format_selector(AudioQuality::Medium, false),
        )
        .expect("parse yt-dlp json");

        assert_eq!(stream.itag, Some(140));
        assert_eq!(stream.codec, "mp4a.40.2");
        assert_eq!(stream.mime_type, "audio/mp4; codecs=\"mp4a.40.2\"");
        assert_eq!(stream.bitrate_bps, 129_500);
        assert_eq!(stream.sample_rate, Some(44_100));
        assert_eq!(stream.content_length, Some(3_489_012));
        assert_eq!(stream.duration_ms, Some(215_400));
        assert_eq!(stream.user_agent, "Mozilla/5.0 CustomYtDlpUA");
        assert!(
            stream
                .request_headers
                .iter()
                .all(|(k, _)| !k.eq_ignore_ascii_case("cookie"))
        );
        assert_eq!(stream.fallback_candidates.len(), 1);
        assert_eq!(stream.fallback_candidates[0].url, "ytdlp-pipe://EJRnE1M97wk");
    }

    #[test]
    fn format_selector_prefers_mp4a_40_2_over_he_aac() {
        let sel_std = build_format_selector(AudioQuality::High, false);
        assert!(sel_std.contains("mp4a.40.2"));
        assert!(sel_std.contains("acodec!=mp4a.40.5"));

        let sel_prem = build_format_selector(AudioQuality::High, true);
        assert!(sel_prem.starts_with("141/774/bestaudio[abr>=250]/"));

        #[cfg(unix)]
        {
            let aug = build_augmented_path();
            let paths: Vec<PathBuf> = std::env::split_paths(&aug).collect();
            assert!(paths.iter().any(|p| p == Path::new("/usr/local/bin")));
        }
    }

    #[test]
    fn parses_premium_itag_141_as_premium_high_and_formats_netscape_cookies() {
        let mock = json!({
            "id": "EJRnE1M97wk",
            "duration": 180.0,
            "format_id": "141",
            "ext": "m4a",
            "acodec": "mp4a.40.2",
            "vcodec": "none",
            "abr": 256.2,
            "asr": 44100,
            "filesize": 5_800_000,
            "url": "https://rr1---sn.googlevideo.com/videoplayback?itag=141",
            "http_headers": { "User-Agent": "Mozilla/5.0" }
        });

        let stream = parse_ytdlp_json(
            "EJRnE1M97wk",
            &mock,
            Path::new("/usr/bin/yt-dlp"),
            build_format_selector(AudioQuality::High, true),
        )
        .expect("parse itag 141");
        assert_eq!(stream.itag, Some(141));
        assert_eq!(stream.tier, StreamTier::PremiumHigh);
        assert!(stream.bitrate_bps >= 256_000);

        let mut cookies = AuthCookies::default();
        cookies.cookies.insert("SAPISID".into(), "sapi_val".into());
        cookies
            .cookies
            .insert("__Secure-3PAPISID".into(), "sec3p_val".into());
        let netscape = format_netscape_cookies(&cookies, 1_999_999_999);
        assert!(netscape.starts_with("# Netscape HTTP Cookie File\n"));
        assert!(netscape.contains(".youtube.com\tTRUE\t/\tTRUE\t1999999999\tSAPISID\tsapi_val\n"));
        assert!(
            netscape.contains(
                ".youtube.com\tTRUE\t/\tTRUE\t1999999999\t__Secure-3PAPISID\tsec3p_val\n"
            )
        );

        assert!(ytdlp_json_has_premium_format(&mock));
        let formats_with_774 = json!({
            "format_id": "140",
            "vcodec": "none",
            "abr": 129.0,
            "formats": [
                { "format_id": "140", "vcodec": "none", "abr": 129.0 },
                { "format_id": "774", "vcodec": "none", "abr": 272.4 }
            ]
        });
        assert!(ytdlp_json_has_premium_format(&formats_with_774));
        let standard_only = json!({
            "format_id": "140",
            "vcodec": "none",
            "abr": 129.0,
            "formats": [
                { "format_id": "140", "vcodec": "none", "abr": 129.0 },
                { "format_id": "251", "vcodec": "none", "abr": 136.0 }
            ]
        });
        assert!(!ytdlp_json_has_premium_format(&standard_only));
    }

    #[test]
    fn resolves_ytdlp_with_managed_bundled_system_priority_and_urls() {
        let base = std::env::temp_dir().join(format!(
            "senritsu-ytdlp-resolve-test-{}",
            std::process::id()
        ));
        let managed_dir = base.join("data/bin");
        let exe_dir = base.join("app");
        let path_dir = base.join("sys");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&managed_dir).unwrap();
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(&path_dir).unwrap();

        let managed = managed_dir.join("yt-dlp.exe");
        let bundled = exe_dir.join("yt-dlp.exe");
        let system = path_dir.join("yt-dlp.exe");
        let path_env = OsString::from(path_dir.as_os_str());

        // 1. Only system PATH exists
        fs::write(&system, b"sys").unwrap();
        let (src, found) = find_ytdlp_with_inputs(
            "yt-dlp.exe",
            Some(&managed),
            Some(&exe_dir),
            Some(&path_env),
        );
        assert_eq!(src, YtDlpSource::SystemPath);
        assert_eq!(found.as_deref(), Some(system.as_path()));

        // 2. Bundled next to senritsu.exe outranks PATH
        fs::write(&bundled, b"bundled").unwrap();
        let (src, found) = find_ytdlp_with_inputs(
            "yt-dlp.exe",
            Some(&managed),
            Some(&exe_dir),
            Some(&path_env),
        );
        assert_eq!(src, YtDlpSource::Bundled);
        assert_eq!(found.as_deref(), Some(bundled.as_path()));

        // 3. Managed app data dir outranks both bundled and PATH
        fs::write(&managed, b"managed").unwrap();
        let (src, found) = find_ytdlp_with_inputs(
            "yt-dlp.exe",
            Some(&managed),
            Some(&exe_dir),
            Some(&path_env),
        );
        assert_eq!(src, YtDlpSource::ManagedDataDir);
        assert_eq!(found.as_deref(), Some(managed.as_path()));

        // Verify platform download URLs
        assert!(ytdlp_download_url_for("windows", "x86_64").ends_with("/yt-dlp.exe"));
        assert!(ytdlp_download_url_for("linux", "x86_64").ends_with("/yt-dlp_linux"));
        assert!(ytdlp_download_url_for("linux", "aarch64").ends_with("/yt-dlp_linux_aarch64"));

        let _ = fs::remove_dir_all(&base);
    }
}
