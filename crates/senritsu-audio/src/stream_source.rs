use reqwest::StatusCode;
use reqwest::header::{
    ACCEPT, ACCEPT_ENCODING, CONNECTION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE,
    USER_AGENT,
};
use std::io::{self, Read, Seek, SeekFrom};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use symphonia::core::io::MediaSource;
use tracing::{debug, warn};

/// Minimum bytes buffered before handing the stream to Symphonia to begin playback.
/// 64 KiB covers MP4 `ftyp`+`moov` headers plus initial audio frames for snappier startup
/// while the remainder downloads continuously over the same single HTTP connection.
pub const INITIAL_PREBUFFER_BYTES: usize = 64 * 1024;

/// Shared pooled blocking HTTP client so `googlevideo.com` TLS/TCP connections are reused
/// across track switches and background prefetches instead of paying handshake cost each track.
fn shared_stream_http_client() -> Result<reqwest::blocking::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::blocking::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::blocking::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .tcp_nodelay(true)
                .tcp_keepalive(Duration::from_secs(30))
                .pool_max_idle_per_host(4)
                .build()
                .map_err(|e| format!("HTTP istemcisi başlatılamadı: {e}"))
        })
        .clone()
}

/// Custom URL prefix that directs `ProgressiveHttpSource` to stream audio bytes from
/// `yt-dlp -o -` stdout when direct `googlevideo.com` HTTP streaming returns 403 or fails.
const YTDLP_PIPE_PREFIX: &str = "ytdlp-pipe://";

/// Incremental read slice size on each HTTP body so bytes become immediately
/// readable by Symphonia as they arrive.
const STREAM_READ_SLICE: usize = 32 * 1024;

/// Chunk size used when YouTube's GVS server requires bounded `Range: bytes=start-end`
/// requests (e.g. `ANDROID_VR` `itag=18` streams, which reject open-ended `bytes=0-` with 403
/// but serve full tracks cleanly across 1 MiB bounded `Range` chunks).
const BOUNDED_CHUNK_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone)]
pub struct HttpStreamSpec {
    pub url: String,
    pub mime_type: String,
    pub user_agent: String,
    pub extra_headers: Vec<(String, String)>,
    pub content_length: Option<u64>,
}

struct BufferState {
    data: Vec<u8>,
    total_len: Option<u64>,
    finished: bool,
    error: Option<String>,
}

struct SharedStreamBuffer {
    state: Mutex<BufferState>,
    cv: Condvar,
    /// Command-level cancellation flag owned by the caller (read-only; NEVER mutated on Drop).
    external_cancel: Arc<AtomicBool>,
    /// Optional playback cancellation flag bound when a prefetched source is promoted to playback.
    claimed_cancel: OnceLock<Arc<AtomicBool>>,
    /// Per-source cancellation flag triggered when this `ProgressiveHttpSource` is dropped.
    local_cancel: AtomicBool,
}

impl SharedStreamBuffer {
    fn is_cancelled(&self) -> bool {
        self.local_cancel.load(Ordering::Acquire)
            || self.external_cancel.load(Ordering::Acquire)
            || self
                .claimed_cancel
                .get()
                .is_some_and(|c| c.load(Ordering::Acquire))
    }
}

/// Progressive, seekable HTTP `MediaSource` for `symphonia` backed by a **single continuous
/// HTTP GET (`Range: bytes=0-`)** streaming into an in-memory buffer on a background thread.
///
/// Avoiding repeated small `Range` requests prevents `googlevideo.com` from returning
/// `HTTP 403 Forbidden` during MP4 atom probing or user seeking, while still starting playback
/// as soon as the initial prebuffer fills and serving all seeks directly from local RAM.
pub struct ProgressiveHttpSource {
    shared: Arc<SharedStreamBuffer>,
    pos: u64,
}

impl ProgressiveHttpSource {
    /// Starts single-connection background streaming for `spec` and waits only until the
    /// initial prebuffer (`min(INITIAL_PREBUFFER_BYTES, stream_len)`) is ready — or fails fast
    /// if the server returns an HTTP error (e.g. 403) or invalid `Content-Type`.
    pub fn open(spec: HttpStreamSpec, cancelled: Arc<AtomicBool>) -> Result<Self, String> {
        Self::open_with_prebuffer(spec, cancelled, INITIAL_PREBUFFER_BYTES)
    }

    pub fn open_with_prebuffer(
        spec: HttpStreamSpec,
        cancelled: Arc<AtomicBool>,
        prebuffer_bytes: usize,
    ) -> Result<Self, String> {
        let source = Self::start_background(spec, cancelled)?;
        source.wait_prebuffered(prebuffer_bytes)?;
        Ok(source)
    }

    /// Starts background downloading immediately WITHOUT blocking the caller.
    /// Ideal for prefetching the next track in the queue so playback handoff is instant.
    pub fn start_background(
        spec: HttpStreamSpec,
        cancelled: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let initial_cap = spec
            .content_length
            .map(|len| (len as usize).min(16 * 1024 * 1024))
            .unwrap_or(256 * 1024);

        let shared = Arc::new(SharedStreamBuffer {
            state: Mutex::new(BufferState {
                data: Vec::with_capacity(initial_cap),
                total_len: spec.content_length,
                finished: false,
                error: None,
            }),
            cv: Condvar::new(),
            external_cancel: Arc::clone(&cancelled),
            claimed_cancel: OnceLock::new(),
            local_cancel: AtomicBool::new(false),
        });

        let bg_shared = Arc::clone(&shared);
        if let Some(video_id) = spec.url.strip_prefix(YTDLP_PIPE_PREFIX).map(str::to_string) {
            let ytdlp_bin = if spec.user_agent.is_empty() {
                resolve_fallback_ytdlp_bin()
            } else {
                spec.user_agent.clone()
            };
            let format_selector = spec
                .extra_headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("x-senritsu-ytdlp-format"))
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| {
                    "bestaudio[ext=m4a][acodec^=mp4a.40.2]/bestaudio[ext=m4a]/bestaudio"
                        .to_string()
                });

            thread::Builder::new()
                .name("senritsu-ytdlp-pipe".into())
                .spawn(move || {
                    run_ytdlp_pipe_downloader(ytdlp_bin, video_id, format_selector, bg_shared);
                })
                .map_err(|e| format!("yt-dlp pipe iş parçacığı başlatılamadı: {e}"))?;
        } else {
            let http = shared_stream_http_client()?;

            thread::Builder::new()
                .name("senritsu-stream-dl".into())
                .spawn(move || {
                    run_single_stream_downloader(http, spec, bg_shared);
                })
                .map_err(|e| format!("Akış indirme iş parçacığı başlatılamadı: {e}"))?;
        }

        Ok(Self { shared, pos: 0 })
    }

    /// Binds a live playback cancellation flag when promoting a prefetched source to active playback.
    pub fn bind_playback_cancel(&self, cancel: Arc<AtomicBool>) {
        let _ = self.shared.claimed_cancel.set(cancel);
    }

    /// Waits until at least `prebuffer_bytes` (with known length) or EOF has arrived,
    /// returning immediately (0 ms) if background prefetch already filled the buffer.
    pub fn wait_prebuffered(&self, prebuffer_bytes: usize) -> Result<(), String> {
        let mut guard = self
            .shared
            .state
            .lock()
            .map_err(|_| "Akış tampon kilidi bozuldu".to_string())?;
        loop {
            if self.shared.is_cancelled() {
                self.shared.local_cancel.store(true, Ordering::Release);
                return Err("Akış iptal edildi".to_string());
            }
            if let Some(ref err) = guard.error {
                self.shared.local_cancel.store(true, Ordering::Release);
                return Err(err.clone());
            }
            // For containers like MP4/M4A (`isomp4`), Symphonia requires `byte_len() == Some(_)`
            // when `is_seekable() == true`; if total length is unknown, wait for EOF so `byte_len`
            // is exact and `isomp4` never fails with `SeekError(Unseekable)`.
            let has_known_len = guard.total_len.is_some();
            if (guard.data.len() >= prebuffer_bytes && has_known_len) || guard.finished {
                if guard.data.is_empty() {
                    self.shared.local_cancel.store(true, Ordering::Release);
                    return Err("Boş ses akışı yanıtı alındı".to_string());
                }
                break;
            }
            let (next_guard, _) = self
                .shared
                .cv
                .wait_timeout(guard, Duration::from_millis(40))
                .map_err(|_| "Akış tampon bekleme hatası".to_string())?;
            guard = next_guard;
        }
        Ok(())
    }
}

impl Drop for ProgressiveHttpSource {
    fn drop(&mut self) {
        // Cancel ONLY this source's background downloader; NEVER mutate external_cancel
        // so AudioEngine can seamlessly fall back to the next candidate on decode error.
        self.shared.local_cancel.store(true, Ordering::Release);
        self.shared.cv.notify_all();
    }
}

impl Read for ProgressiveHttpSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }

        loop {
            if self.shared.is_cancelled() {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "Stream cancelled"));
            }

            let guard = self
                .shared
                .state
                .lock()
                .map_err(|_| io::Error::other("Stream buffer mutex poisoned"))?;

            // Serve directly from our local contiguous buffer — zero extra HTTP requests!
            let buffered_len = guard.data.len() as u64;
            if self.pos < buffered_len {
                let start = self.pos as usize;
                let avail = &guard.data[start..];
                let to_copy = avail.len().min(buf.len());
                buf[..to_copy].copy_from_slice(&avail[..to_copy]);
                self.pos += to_copy as u64;
                return Ok(to_copy);
            }

            if guard.finished || guard.total_len.is_some_and(|t| self.pos >= t) {
                return Ok(0);
            }

            if let Some(ref err) = guard.error {
                return Err(io::Error::other(err.clone()));
            }

            let (next_guard, _) = self
                .shared
                .cv
                .wait_timeout(guard, Duration::from_millis(60))
                .map_err(|_| io::Error::other("Stream condvar poisoned"))?;
            drop(next_guard);
        }
    }
}

impl Seek for ProgressiveHttpSource {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let new_pos: i128 = match pos {
            SeekFrom::Start(n) => n as i128,
            SeekFrom::Current(delta) => self.pos as i128 + delta as i128,
            SeekFrom::End(delta) => {
                let total = {
                    let mut guard = self
                        .shared
                        .state
                        .lock()
                        .map_err(|_| io::Error::other("Stream buffer mutex poisoned"))?;
                    loop {
                        if let Some(total) = guard.total_len {
                            break total;
                        }
                        if guard.finished {
                            break guard.data.len() as u64;
                        }
                        if self.shared.is_cancelled() {
                            return Err(io::Error::new(
                                io::ErrorKind::Interrupted,
                                "Stream cancelled",
                            ));
                        }
                        if let Some(ref err) = guard.error {
                            return Err(io::Error::other(err.clone()));
                        }
                        let (next_guard, _) = self
                            .shared
                            .cv
                            .wait_timeout(guard, Duration::from_millis(60))
                            .map_err(|_| io::Error::other("Stream condvar poisoned"))?;
                        guard = next_guard;
                    }
                };
                total as i128 + delta as i128
            }
        };

        if new_pos < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Cannot seek before start of stream",
            ));
        }

        self.pos = new_pos as u64;
        Ok(self.pos)
    }
}

impl MediaSource for ProgressiveHttpSource {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        self.shared.state.lock().ok().and_then(|g| {
            g.total_len.or_else(|| {
                if g.finished {
                    Some(g.data.len() as u64)
                } else {
                    None
                }
            })
        })
    }
}

fn is_rejected_media_content_type(headers: &reqwest::header::HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| {
            let lower = ct.to_ascii_lowercase();
            lower.starts_with("text/") || lower.starts_with("application/json")
        })
}

/// Resolves the fallback `yt-dlp` executable path following priority order:
/// 1. App-managed data directory (`bin/yt-dlp` or `bin/yt-dlp.exe`)
/// 2. Bundled binary next to the running executable
/// 3. System `PATH`
fn resolve_fallback_ytdlp_bin() -> String {
    if let Some(managed) = senritsu_core::AppConfig::managed_ytdlp_path().filter(|p| p.is_file()) {
        return managed.to_string_lossy().into_owned();
    }
    let bin_name = if cfg!(windows) {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    };
    if let Some(bundled) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join(bin_name)))
        .filter(|p| p.is_file())
    {
        return bundled.to_string_lossy().into_owned();
    }
    bin_name.to_string()
}

/// Fallback audio downloader that pipes `yt-dlp -f <format> -o -` stdout directly into
/// `SharedStreamBuffer` so Symphonia decodes & plays seamlessly even if direct HTTP fails.
fn run_ytdlp_pipe_downloader(
    ytdlp_bin: String,
    video_id: String,
    format_selector: String,
    shared: Arc<SharedStreamBuffer>,
) {
    let watch_url = format!("https://music.youtube.com/watch?v={video_id}");
    let mut cmd = Command::new(&ytdlp_bin);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .arg("--no-playlist")
        .arg("--no-part")
        .arg("--quiet")
        .arg("--no-warnings")
        .arg("--no-call-home")
        .arg("-f")
        .arg(&format_selector)
        .arg("-o")
        .arg("-")
        .arg(&watch_url);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    debug!(bin = %ytdlp_bin, %watch_url, "Spawning yt-dlp stdout pipe fallback");
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            mark_error(&shared, format!("yt-dlp pipe başlatılamadı: {err}"));
            return;
        }
    };

    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        mark_error(&shared, "yt-dlp stdout yakalanamadı".into());
        return;
    };

    let mut tmp = vec![0u8; STREAM_READ_SLICE];
    let mut total_received = 0u64;

    loop {
        if shared.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            debug!("yt-dlp pipe downloader cancelled cleanly");
            return;
        }

        match stdout.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                total_received += n as u64;
                if let Ok(mut g) = shared.state.lock() {
                    g.data.extend_from_slice(&tmp[..n]);
                }
                shared.cv.notify_all();
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                mark_error(&shared, format!("yt-dlp pipe okuma hatası: {err}"));
                return;
            }
        }
    }

    let status = child.wait();
    if total_received == 0 {
        let mut stderr_msg = String::new();
        if let Some(mut se) = child.stderr.take() {
            let _ = se.read_to_string(&mut stderr_msg);
        }
        let detail = stderr_msg.trim();
        let err_msg = if detail.is_empty() {
            format!("yt-dlp pipe boş akış döndürdü ({status:?})")
        } else {
            format!("yt-dlp pipe hatası: {detail}")
        };
        mark_error(&shared, err_msg);
        return;
    }

    if let Ok(mut g) = shared.state.lock() {
        g.total_len = Some(g.data.len() as u64);
        g.finished = true;
    }
    shared.cv.notify_all();
}

/// Streams the audio track into `SharedStreamBuffer`:
/// - For adaptive `audio/*` streams: uses a **single continuous HTTP GET (`Range: bytes=0-`)**.
///   If byte 0 returns `403`, automatically switches to bounded 1 MiB `Range` chunks.
/// - For muxed `video/mp4` (`itag=18`, which `ANDROID_VR` GVS servers reject on `bytes=0-`):
///   uses **bounded 1 MiB `Range` chunks** (`bytes=0-1048575`, `bytes=1048576-2097151`, ...)
///   directly into the local buffer so all Symphonia reads/seeks stay local with zero 403s.
fn run_single_stream_downloader(
    client: reqwest::blocking::Client,
    spec: HttpStreamSpec,
    shared: Arc<SharedStreamBuffer>,
) {
    let mut offset: u64 = 0;
    let mut total_len: Option<u64> = spec.content_length;
    let mut use_bounded_chunks = spec.mime_type.starts_with("video/");
    let mut retries: u8 = 0;
    let mut tmp = vec![0u8; STREAM_READ_SLICE];

    loop {
        if shared.is_cancelled() {
            debug!("Stream downloader cancelled");
            return;
        }

        if let Some(total) = total_len
            && offset >= total
        {
            mark_finished(&shared);
            return;
        }

        let range_header = if use_bounded_chunks {
            let end = match total_len {
                Some(total) => (offset + BOUNDED_CHUNK_BYTES - 1).min(total.saturating_sub(1)),
                None => offset + BOUNDED_CHUNK_BYTES - 1,
            };
            format!("bytes={offset}-{end}")
        } else {
            format!("bytes={offset}-")
        };

        let mut req = client
            .get(&spec.url)
            .header(USER_AGENT, spec.user_agent.as_str())
            .header(ACCEPT, "*/*")
            .header(CONNECTION, "keep-alive")
            .header(ACCEPT_ENCODING, "identity")
            .header(RANGE, range_header.as_str());

        for (k, v) in &spec.extra_headers {
            req = req.header(k.as_str(), v.as_str());
        }

        let mut resp = match req.send() {
            Ok(r) => r,
            Err(err) => {
                if offset > 0 && retries < 1 && !shared.is_cancelled() {
                    retries += 1;
                    warn!(%err, offset, "Transient stream disconnect; resuming once");
                    thread::sleep(Duration::from_millis(250));
                    continue;
                }
                mark_error(&shared, err.to_string());
                return;
            }
        };

        let status = resp.status();
        if status == StatusCode::RANGE_NOT_SATISFIABLE && offset > 0 {
            mark_finished(&shared);
            return;
        }
        if status == StatusCode::FORBIDDEN && offset == 0 && !use_bounded_chunks {
            // Some googlevideo.com streams reject open-ended `bytes=0-` with 403 but accept
            // bounded 1 MiB `Range` requests — fall back automatically once!
            warn!("Open-ended Range: bytes=0- returned 403; retrying with 1 MiB bounded Range chunks");
            use_bounded_chunks = true;
            continue;
        }
        if !status.is_success() {
            let reason = status.canonical_reason().unwrap_or("Error");
            mark_error(&shared, format!("HTTP {} ({reason})", status.as_u16()));
            return;
        }
        if is_rejected_media_content_type(resp.headers()) {
            mark_error(&shared, "HTTP 403 (Invalid media Content-Type)".to_string());
            return;
        }

        retries = 0;

        // Record total length from Content-Range or Content-Length for accurate SeekFrom::End
        let discovered_total = resp
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_range_total)
            .or_else(|| {
                if status == StatusCode::OK && offset == 0 {
                    resp.headers()
                        .get(CONTENT_LENGTH)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.parse::<u64>().ok())
                } else {
                    None
                }
            });

        if let Some(total) = discovered_total {
            total_len = Some(total);
            if let Ok(mut g) = shared.state.lock() {
                g.total_len = Some(total);
                if g.data.capacity() < total as usize && total <= 64 * 1024 * 1024 {
                    let needed = (total as usize).saturating_sub(g.data.len());
                    g.data.reserve(needed);
                }
            }
        }

        // If a resume got 200 OK instead of 206 Partial Content, skip the already-buffered prefix
        let mut to_skip: u64 = if status == StatusCode::OK && offset > 0 {
            offset
        } else {
            0
        };

        let mut received_this_req: u64 = 0;
        let mut interrupted = false;
        loop {
            if shared.is_cancelled() {
                return;
            }
            match resp.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => {
                    let slice = if to_skip > 0 {
                        let skip_now = (n as u64).min(to_skip) as usize;
                        to_skip -= skip_now as u64;
                        &tmp[skip_now..n]
                    } else {
                        &tmp[..n]
                    };
                    if slice.is_empty() {
                        continue;
                    }
                    offset += slice.len() as u64;
                    received_this_req += slice.len() as u64;
                    if let Ok(mut g) = shared.state.lock() {
                        g.data.extend_from_slice(slice);
                    }
                    shared.cv.notify_all();
                }
                Err(err) => {
                    if offset > 0 && retries < 1 && !shared.is_cancelled() {
                        retries += 1;
                        interrupted = true;
                        warn!(%err, offset, "Stream read interrupted; resuming once");
                        break;
                    }
                    mark_error(&shared, err.to_string());
                    return;
                }
            }
        }

        if interrupted {
            thread::sleep(Duration::from_millis(250));
            continue;
        }

        // If we are in bounded-chunk mode and received 206 Partial Content, continue next chunk
        // until offset reaches total_len (or EOF).
        if use_bounded_chunks && status == StatusCode::PARTIAL_CONTENT {
            if received_this_req == 0 {
                mark_finished(&shared);
                return;
            }
            if let Some(total) = total_len
                && offset >= total
            {
                mark_finished(&shared);
                return;
            }
            continue;
        }

        if let Ok(mut g) = shared.state.lock() {
            if g.total_len.is_none() {
                g.total_len = Some(g.data.len() as u64);
            }
            g.finished = true;
        }
        shared.cv.notify_all();
        return;
    }
}

fn mark_finished(shared: &Arc<SharedStreamBuffer>) {
    if let Ok(mut g) = shared.state.lock() {
        g.finished = true;
    }
    shared.cv.notify_all();
}

fn mark_error(shared: &Arc<SharedStreamBuffer>, err: String) {
    if let Ok(mut g) = shared.state.lock() {
        g.error = Some(err);
    }
    shared.cv.notify_all();
}

/// Parses total byte length from an HTTP `Content-Range` header like `bytes 0-2097151/4182016`.
pub fn parse_content_range_total(header: &str) -> Option<u64> {
    let slash = header.rfind('/')?;
    header[slash + 1..].trim().parse::<u64>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc;

    #[test]
    fn streams_over_single_get_even_when_second_request_returns_403() {
        let payload: Vec<u8> = (0..(512 * 1024)).map(|i| (i % 251) as u8).collect();
        let total = payload.len();
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let request_count = Arc::new(AtomicUsize::new(0));
        let request_count_srv = Arc::clone(&request_count);

        let server_done = Arc::new(AtomicBool::new(false));
        let server_done_c = Arc::clone(&server_done);
        let payload_srv = payload.clone();
        listener.set_nonblocking(true).expect("nonblocking");
        let server = thread::spawn(move || {
            while !server_done_c.load(Ordering::Acquire) {
                let (mut sock, _) = match listener.accept() {
                    Ok(pair) => pair,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(_) => break,
                };
                let _ = sock.set_nonblocking(false);
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let lower = req.to_ascii_lowercase();
                assert!(lower.contains("user-agent: senritsu-test-ua/1.0"));
                assert!(lower.contains("accept: */*"));
                assert!(lower.contains("connection: keep-alive"));
                assert!(lower.contains("range: bytes=0-"));

                let count = request_count_srv.fetch_add(1, Ordering::SeqCst);
                if count > 0 {
                    // Simulate googlevideo.com rejecting any 2nd Range request with 403!
                    let _ = sock.write_all(
                        b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    continue;
                }

                let header = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/mp4\r\nContent-Range: bytes 0-{}/{total}\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n",
                    total - 1
                );
                let _ = sock.write_all(header.as_bytes());
                // Send first 128 KiB immediately, then wait until reader proves progressive startup
                let _ = sock.write_all(&payload_srv[..128 * 1024]);
                let _ = sock.flush();
                let _ = release_rx.recv_timeout(Duration::from_secs(3));
                let _ = sock.write_all(&payload_srv[128 * 1024..]);
                let _ = sock.flush();
            }
        });

        let spec = HttpStreamSpec {
            url: format!("http://{addr}/videoplayback"),
            mime_type: "audio/mp4; codecs=\"mp4a.40.2\"".into(),
            user_agent: "senritsu-test-ua/1.0".into(),
            extra_headers: Vec::new(),
            content_length: None,
        };

        let cancelled = Arc::new(AtomicBool::new(false));
        let mut source =
            ProgressiveHttpSource::open_with_prebuffer(spec, cancelled, 64 * 1024).expect("open");

        // Verify progressive startup BEFORE the rest of the body is even sent!
        let mut head = vec![0u8; 1024];
        source.read_exact(&mut head).expect("read head immediately");
        assert_eq!(head, payload[..1024]);
        assert_eq!(source.byte_len(), Some(total as u64));

        // Release remaining bytes on the SAME single connection, then tail-seek & full read
        let _ = release_tx.send(());
        source.seek(SeekFrom::End(-256)).expect("seek to tail");
        let mut tail = vec![0u8; 256];
        source.read_exact(&mut tail).expect("read tail from local buffer");
        assert_eq!(tail, payload[total - 256..]);

        source.seek(SeekFrom::Start(0)).expect("seek start");
        let mut full = Vec::new();
        source.read_to_end(&mut full).expect("read full");
        assert_eq!(full, payload);

        // Guarantee ONLY ONE HTTP request was ever sent!
        assert_eq!(request_count.load(Ordering::SeqCst), 1);

        drop(source);
        server_done.store(true, Ordering::Release);
        let _ = server.join();
    }

    #[test]
    fn fails_fast_on_403_forbidden() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            // Serve 403 for both the initial open-ended Range and the automatic bounded retry
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().expect("accept");
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf);
                let _ = sock.write_all(
                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });

        let spec = HttpStreamSpec {
            url: format!("http://{addr}/forbidden"),
            mime_type: "audio/mp4".into(),
            user_agent: "TestUA/1.0".into(),
            extra_headers: Vec::new(),
            content_length: None,
        };

        let err = ProgressiveHttpSource::open(spec, Arc::new(AtomicBool::new(false)))
            .err()
            .expect("should fail with 403");
        assert!(err.contains("403"), "expected 403 error, got: {err}");

        server.join().expect("server");
    }

    #[test]
    fn switches_to_bounded_range_chunks_when_open_range_returns_403() {
        let payload: Vec<u8> = (0..(150 * 1024)).map(|i| (i % 199) as u8).collect();
        let total = payload.len();
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let payload_srv = payload.clone();

        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().expect("accept");
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                if req.contains("range: bytes=0-\r\n") {
                    // Reject open-ended Range like googlevideo.com on VR itag=18
                    let _ = sock.write_all(
                        b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                } else {
                    let header = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nContent-Range: bytes 0-{}/{total}\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n",
                        total - 1
                    );
                    let _ = sock.write_all(header.as_bytes());
                    let _ = sock.write_all(&payload_srv);
                    break;
                }
            }
        });

        let spec = HttpStreamSpec {
            url: format!("http://{addr}/bounded"),
            mime_type: "audio/mp4; codecs=\"mp4a.40.2\"".into(),
            user_agent: "TestUA/1.0".into(),
            extra_headers: Vec::new(),
            content_length: None,
        };

        let mut source = ProgressiveHttpSource::open_with_prebuffer(
            spec,
            Arc::new(AtomicBool::new(false)),
            32 * 1024,
        )
        .expect("should recover via bounded Range");
        let mut out = Vec::new();
        source.read_to_end(&mut out).expect("read bounded");
        assert_eq!(out, payload);

        let _ = server.join();
    }

    #[test]
    fn rejects_html_200_ok_error_page_as_403() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf);
            let body = b"<html><body>Sign in</body></html>";
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = sock.write_all(header.as_bytes());
            let _ = sock.write_all(body);
        });

        let spec = HttpStreamSpec {
            url: format!("http://{addr}/html-page"),
            mime_type: "audio/mp4".into(),
            user_agent: "TestUA/1.0".into(),
            extra_headers: Vec::new(),
            content_length: None,
        };

        let err = ProgressiveHttpSource::open(spec, Arc::new(AtomicBool::new(false)))
            .err()
            .expect("HTML 200 OK must be rejected");
        assert!(err.contains("403"), "expected 403 error, got: {err}");

        server.join().expect("server");
    }

    #[test]
    fn dropping_source_does_not_cancel_shared_external_flag() {
        let payload = vec![0xABu8; 128 * 1024];
        let total = payload.len();
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: audio/mp4\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
            );
            let _ = sock.write_all(header.as_bytes());
            let _ = sock.write_all(&payload);
        });

        let external_cancel = Arc::new(AtomicBool::new(false));
        let spec = HttpStreamSpec {
            url: format!("http://{addr}/single"),
            mime_type: "audio/mp4".into(),
            user_agent: "TestUA/1.0".into(),
            extra_headers: Vec::new(),
            content_length: None,
        };
        let source =
            ProgressiveHttpSource::open_with_prebuffer(spec, Arc::clone(&external_cancel), 32 * 1024)
                .expect("open");
        drop(source);

        assert!(
            !external_cancel.load(Ordering::Acquire),
            "Dropping ProgressiveHttpSource must NEVER mutate caller's shared external_cancel flag"
        );
        let _ = server.join();
    }

    #[test]
    fn parses_http_content_range_total_length() {
        assert_eq!(
            parse_content_range_total("bytes 0-2097151/4182016"),
            Some(4_182_016)
        );
        assert_eq!(parse_content_range_total("bytes 0-1023/*"), None);
    }

    fn build_test_wav(sample_rate: u32, frames: usize) -> Vec<u8> {
        let channels: u16 = 2;
        let bits_per_sample: u16 = 16;
        let data_bytes = (frames * channels as usize * (bits_per_sample as usize / 8)) as u32;
        let riff_size = 36 + data_bytes;
        let byte_rate = sample_rate * channels as u32 * (bits_per_sample as u32 / 8);
        let block_align = channels * (bits_per_sample / 8);

        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_size.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&bits_per_sample.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..frames {
            let sample = (((i as f32 * 0.05).sin()) * 12000.0) as i16;
            out.extend_from_slice(&sample.to_le_bytes());
            out.extend_from_slice(&sample.to_le_bytes());
        }
        out
    }

    #[test]
    fn symphonia_decodes_and_seeks_single_stream_audio_locally() {
        let wav = build_test_wav(44_100, 44_100);
        let total = wav.len();
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let request_count = Arc::new(AtomicUsize::new(0));
        let request_count_srv = Arc::clone(&request_count);

        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf);
            request_count_srv.fetch_add(1, Ordering::SeqCst);
            let header = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/wav\r\nContent-Range: bytes 0-{}/{total}\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n",
                total - 1
            );
            let _ = sock.write_all(header.as_bytes());
            let _ = sock.write_all(&wav);
        });

        let spec = HttpStreamSpec {
            url: format!("http://{addr}/track.wav"),
            mime_type: "audio/wav".into(),
            user_agent: "TestUA/1.0".into(),
            extra_headers: Vec::new(),
            content_length: None,
        };

        let source = ProgressiveHttpSource::open_with_prebuffer(
            spec,
            Arc::new(AtomicBool::new(false)),
            32 * 1024,
        )
        .expect("open progressive wav");

        let mut decoder =
            crate::decoder::StreamDecoder::from_media_source(Box::new(source), Some("audio/wav"))
                .expect("symphonia should decode single-stream WAV");
        assert_eq!(decoder.info.sample_rate, 44_100);

        let first_pcm = decoder
            .next_stereo_pcm()
            .expect("decode packet")
            .expect("non-empty pcm");
        assert!(!first_pcm.is_empty());

        decoder.seek_seconds(0.5).expect("seek to 0.5s locally");
        let seeked_pcm = decoder
            .next_stereo_pcm()
            .expect("decode after seek")
            .expect("pcm after seek");
        assert!(!seeked_pcm.is_empty());
        assert_eq!(request_count.load(Ordering::SeqCst), 1);

        let _ = server.join();
    }

    #[cfg(unix)]
    #[test]
    fn streams_from_ytdlp_pipe_stdout_into_symphonia() {
        use std::os::unix::fs::PermissionsExt;

        let wav = build_test_wav(44_100, 22_050);
        let dir = std::env::temp_dir().join(format!(
            "senritsu_ytdlp_pipe_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let wav_path = dir.join("sample.wav");
        std::fs::write(&wav_path, &wav).expect("write wav");

        let fake_ytdlp = dir.join("fake-yt-dlp.sh");
        let script = format!("#!/bin/sh\ncat \"{}\"\n", wav_path.display());
        std::fs::write(&fake_ytdlp, script).expect("write mock yt-dlp");
        std::fs::set_permissions(&fake_ytdlp, std::fs::Permissions::from_mode(0o755))
            .expect("chmod +x");

        let spec = HttpStreamSpec {
            url: "ytdlp-pipe://EJRnE1M97wk".into(),
            mime_type: "audio/wav".into(),
            user_agent: fake_ytdlp.display().to_string(),
            extra_headers: vec![(
                "X-Senritsu-Ytdlp-Format".into(),
                "bestaudio[ext=m4a]/bestaudio".into(),
            )],
            content_length: None,
        };

        let source = ProgressiveHttpSource::open_with_prebuffer(
            spec,
            Arc::new(AtomicBool::new(false)),
            16 * 1024,
        )
        .expect("open ytdlp-pipe");

        let mut decoder =
            crate::decoder::StreamDecoder::from_media_source(Box::new(source), Some("audio/wav"))
                .expect("symphonia decodes ytdlp stdout pipe");
        assert_eq!(decoder.info.sample_rate, 44_100);
        let pcm = decoder
            .next_stereo_pcm()
            .expect("decode")
            .expect("non-empty pcm");
        assert!(!pcm.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Live end-to-end test: streams `EJRnE1M97wk` via `ytdlp-pipe://` into `ProgressiveHttpSource`
    /// and verifies Symphonia decodes real stereo AAC-LC PCM frames!
    #[test]
    #[ignore]
    fn live_decodes_ejrne1m97wk_via_ytdlp_pipe_and_symphonia() {
        let ytdlp_bin =
            std::env::var("SENRITSU_YTDLP_PATH").unwrap_or_else(|_| "yt-dlp".to_string());
        let spec = HttpStreamSpec {
            url: "ytdlp-pipe://EJRnE1M97wk".into(),
            mime_type: "audio/mp4; codecs=\"mp4a.40.2\"".into(),
            user_agent: ytdlp_bin,
            extra_headers: vec![(
                "X-Senritsu-Ytdlp-Format".into(),
                "bestaudio[ext=m4a][acodec^=mp4a.40.2]/bestaudio[ext=m4a]/bestaudio".into(),
            )],
            content_length: None,
        };

        let source = ProgressiveHttpSource::open(spec, Arc::new(AtomicBool::new(false)))
            .expect("open live ytdlp-pipe for EJRnE1M97wk");
        let mut decoder = crate::decoder::StreamDecoder::from_media_source(
            Box::new(source),
            Some("audio/mp4; codecs=\"mp4a.40.2\""),
        )
        .expect("symphonia decodes live EJRnE1M97wk m4a stream");

        println!(
            "SYMPHONIA DECODED EJRnE1M97wk: sample_rate={}Hz channels={} duration={:?}s",
            decoder.info.sample_rate, decoder.info.channels, decoder.info.duration_secs
        );
        let mut total_samples = 0usize;
        for _ in 0..10 {
            if let Some(pcm) = decoder.next_stereo_pcm().expect("decode packet") {
                total_samples += pcm.len();
            }
        }
        println!("DECODED LIVE STEREO PCM SAMPLES: {total_samples}");
        assert!(total_samples > 4096);
    }
}
