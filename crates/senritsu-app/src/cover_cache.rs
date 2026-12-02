use crate::app::Message;
use crate::style;
use directories::ProjectDirs;
use iced::widget::{container, image};
use iced::{Color, ContentFit, Element};
use reqwest::header::{ACCEPT, CONTENT_TYPE, REFERER, USER_AGENT};
use senritsu_core::{Rgb, Track};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tracing::debug;

const MAX_MEMORY_ENTRIES: usize = 1024;
const MAX_DISK_FILES: usize = 500;
const MAX_DISK_BYTES: u64 = 64 * 1024 * 1024;
const MAX_COVER_BYTES: usize = 8 * 1024 * 1024;
const MAX_CONCURRENT_DOWNLOADS: usize = 8;
const COVER_USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Verifies the downloaded/cached bytes begin with a format `iced`/`image` decodes natively
/// (JPEG, PNG, WebP, or GIF) so corrupt or unsupported AVIF/HTML payloads are never cached.
fn is_decodable_image_bytes(bytes: &[u8]) -> bool {
    if bytes.len() < 12 {
        return false;
    }
    // JPEG: FF D8 FF
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return true;
    }
    // PNG: 89 50 4E 47 0D 0A 1A 0A
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return true;
    }
    // WebP: RIFF....WEBP
    if bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return true;
    }
    // GIF: GIF87a / GIF89a
    if bytes.starts_with(b"GIF8") {
        return true;
    }
    false
}

struct CachedCover {
    handle: image::Handle,
    accent: Option<Rgb>,
    last_used: u64,
}

/// Asynchronous album/playlist cover image manager with an in-memory LRU cache,
/// persistent disk cache, in-flight deduplication, and bounded concurrency so UI
/// rendering and audio streaming are never blocked.
pub struct CoverCache {
    entries: HashMap<String, CachedCover>,
    clock: u64,
    in_flight: HashSet<String>,
    failed: HashSet<String>,
    http: reqwest::Client,
    disk_dir: Option<PathBuf>,
    semaphore: Arc<Semaphore>,
}

impl CoverCache {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(6))
            .timeout(Duration::from_secs(12))
            .pool_max_idle_per_host(MAX_CONCURRENT_DOWNLOADS)
            .build()
            .expect("cover cache reqwest client");

        let disk_dir = ProjectDirs::from("io", "senritsu", "Senritsu")
            .map(|dirs| dirs.cache_dir().join("covers"));

        Self {
            entries: HashMap::with_capacity(64),
            clock: 0,
            in_flight: HashSet::new(),
            failed: HashSet::new(),
            http,
            disk_dir,
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_DOWNLOADS)),
        }
    }

    /// Resolves the best cover URL for a `Track`, falling back to YouTube's standard
    /// `hqdefault.jpg` thumbnail if `thumbnail_url` is absent.
    pub fn track_cover_url(track: &Track) -> Option<String> {
        if let Some(url) = track.thumbnail_url.as_deref() {
            let trimmed = url.trim();
            if !trimmed.is_empty() {
                return Some(if trimmed.starts_with("//") {
                    format!("https:{trimmed}")
                } else {
                    trimmed.to_string()
                });
            }
        }
        let id = track.video_id.trim();
        if id.len() == 11 {
            Some(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"))
        } else {
            None
        }
    }

    pub fn get(&self, url: &str) -> Option<image::Handle> {
        self.entries.get(url).map(|c| c.handle.clone())
    }

    pub fn get_for_track(&self, track: &Track) -> Option<image::Handle> {
        let url = Self::track_cover_url(track)?;
        self.get(&url)
    }

    pub fn get_accent(&self, url: &str) -> Option<Rgb> {
        self.entries.get(url).and_then(|c| c.accent)
    }

    pub fn get_accent_for_track(&self, track: &Track) -> Option<Rgb> {
        let url = Self::track_cover_url(track)?;
        self.get_accent(&url)
    }

    pub fn http_client(&self) -> reqwest::Client {
        self.http.clone()
    }

    pub fn disk_dir(&self) -> Option<PathBuf> {
        self.disk_dir.clone()
    }

    pub fn semaphore(&self) -> Arc<Semaphore> {
        Arc::clone(&self.semaphore)
    }

    /// Filters `urls` down to those not yet cached, in-flight, or failed, marks them
    /// in-flight, and returns the deduplicated list to fetch asynchronously.
    pub fn reserve_missing(&mut self, urls: impl IntoIterator<Item = String>) -> Vec<String> {
        let mut to_fetch = Vec::new();
        for raw in urls {
            let url = if raw.starts_with("//") {
                format!("https:{raw}")
            } else {
                raw
            };
            if url.is_empty()
                || self.entries.contains_key(&url)
                || self.in_flight.contains(&url)
                || self.failed.contains(&url)
            {
                continue;
            }
            self.in_flight.insert(url.clone());
            to_fetch.push(url);
        }
        to_fetch
    }

    /// Stores a completed download (or marks failure) and enforces the LRU entry limit.
    pub fn finish_fetch(&mut self, url: String, bytes: Option<Vec<u8>>) {
        self.in_flight.remove(&url);
        let Some(data) = bytes.filter(|b| !b.is_empty()) else {
            self.failed.insert(url);
            return;
        };

        self.clock = self.clock.wrapping_add(1);
        let accent = extract_cover_dominant_color(&data);
        let handle = image::Handle::from_bytes(data);
        self.entries.insert(
            url,
            CachedCover {
                handle,
                accent,
                last_used: self.clock,
            },
        );

        while self.entries.len() > MAX_MEMORY_ENTRIES {
            if let Some(lru_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&lru_key);
            } else {
                break;
            }
        }
    }
}

/// Fetches cover image bytes from the local disk cache or asynchronously over HTTPS
/// with proper YouTube Music `User-Agent` & `Referer` headers.
pub async fn fetch_cover_bytes(
    http: reqwest::Client,
    disk_dir: Option<PathBuf>,
    semaphore: Arc<Semaphore>,
    url: String,
) -> Option<Vec<u8>> {
    let cache_path = disk_dir
        .as_ref()
        .map(|dir| dir.join(format!("{:016x}.img", fnv1a_64(url.as_bytes()))));

    // 1. Instant local disk cache hit (only if valid decodable JPEG/PNG/WebP/GIF)
    if let Some(ref path) = cache_path
        && let Ok(bytes) = tokio::fs::read(path).await
        && is_decodable_image_bytes(&bytes)
    {
        // Touch file mtime so true disk LRU retains recently viewed covers
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
            let _ = file.set_modified(std::time::SystemTime::now());
        }
        return Some(bytes);
    }

    // 2. Bounded concurrent network fetch (request JPEG/PNG/WebP — avoid AVIF)
    let _permit = semaphore.acquire_owned().await.ok()?;
    let resp = http
        .get(&url)
        .header(USER_AGENT, COVER_USER_AGENT)
        .header(REFERER, "https://music.youtube.com/")
        .header(ACCEPT, "image/jpeg,image/png,image/webp,*/*;q=0.8")
        .send()
        .await
        .ok()?;

    if !resp.status().is_success() {
        debug!(%url, status = %resp.status(), "Cover image HTTP error");
        return None;
    }

    if let Some(ct) = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        && ct.to_ascii_lowercase().starts_with("text/")
    {
        return None;
    }

    let bytes = resp.bytes().await.ok()?;
    if bytes.is_empty() || bytes.len() > MAX_COVER_BYTES || !is_decodable_image_bytes(&bytes) {
        return None;
    }
    let vec = bytes.to_vec();

    // 3. Persist to disk cache asynchronously for instant startup on next launch
    if let Some(path) = cache_path {
        if let Some(parent) = path.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        let _ = tokio::fs::write(&path, &vec).await;
    }

    Some(vec)
}

/// Renders a crisp rounded album/playlist cover image when loaded, or a styled vector SVG
/// placeholder box while loading or if download failed.
pub fn cover_thumbnail<'a>(
    handle: Option<image::Handle>,
    fallback_icon: crate::icons::Icon,
    icon_size: f32,
    box_size: f32,
    radius: f32,
    fallback_bg: Rgb,
    border_color: Rgb,
) -> Element<'a, Message> {
    if let Some(img_handle) = handle {
        container(
            image(img_handle)
                .width(box_size)
                .height(box_size)
                .content_fit(ContentFit::Cover)
                .border_radius(radius),
        )
        .width(box_size)
        .height(box_size)
        .style(move |_| container::Style {
            border: iced::Border {
                radius: radius.into(),
                color: style::rgba(border_color, 0.35),
                width: 1.0,
            },
            ..Default::default()
        })
        .into()
    } else {
        container(crate::icons::icon(fallback_icon, icon_size, Color::WHITE))
            .width(box_size)
            .height(box_size)
            .center_x(box_size)
            .center_y(box_size)
            .style(move |_| container::Style {
                background: Some(iced::Background::Color(style::rgba(fallback_bg, 0.84))),
                border: iced::Border {
                    radius: radius.into(),
                    color: style::rgba(border_color, 0.45),
                    width: 1.0,
                },
                ..Default::default()
            })
            .into()
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Extracts a vibrant dominant RGB accent color from encoded album cover bytes (JPEG/PNG/WebP/GIF).
pub fn extract_cover_dominant_color(bytes: &[u8]) -> Option<Rgb> {
    if !is_decodable_image_bytes(bytes) {
        return None;
    }
    let img = ::image::load_from_memory(bytes).ok()?;
    let small = img
        .resize_exact(24, 24, ::image::imageops::FilterType::Triangle)
        .to_rgb8();
    senritsu_core::theme::extract_dominant_accent(small.as_raw())
}

/// Enforces bounded disk LRU limits (`MAX_DISK_FILES` and `MAX_DISK_BYTES`) on the cover cache
/// directory by evicting the least-recently-used `.img` files first.
pub fn prune_disk_cache(dir: PathBuf) {
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total_bytes: u64 = 0;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("img") {
            continue;
        }
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
        {
            let size = meta.len();
            let modified = meta
                .modified()
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            total_bytes = total_bytes.saturating_add(size);
            files.push((path, size, modified));
        }
    }

    if files.len() <= MAX_DISK_FILES && total_bytes <= MAX_DISK_BYTES {
        return;
    }

    // Oldest first
    files.sort_by_key(|(_, _, mtime)| *mtime);
    let mut remaining_files = files.len();
    for (path, size, _) in files {
        if remaining_files <= MAX_DISK_FILES && total_bytes <= MAX_DISK_BYTES {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            remaining_files = remaining_files.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(size);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deduplicates_in_flight_and_evicts_lru_entries() {
        let mut cache = CoverCache::new();
        let batch1 = cache.reserve_missing(vec![
            "https://example.com/a.jpg".into(),
            "https://example.com/a.jpg".into(),
            "//example.com/b.jpg".into(),
        ]);
        assert_eq!(batch1.len(), 2);
        assert_eq!(batch1[1], "https://example.com/b.jpg");

        // Second reserve while still in-flight returns empty
        assert!(cache
            .reserve_missing(vec!["https://example.com/a.jpg".into()])
            .is_empty());

        // Finishing with None marks failed and prevents retry storms
        cache.finish_fetch("https://example.com/b.jpg".into(), None);
        assert!(cache
            .reserve_missing(vec!["https://example.com/b.jpg".into()])
            .is_empty());

        // Fill beyond MAX_MEMORY_ENTRIES and verify cap is enforced
        for i in 0..(MAX_MEMORY_ENTRIES + 10) {
            cache.finish_fetch(format!("https://example.com/{i}.jpg"), Some(vec![1, 2, 3, 4]));
        }
        assert_eq!(cache.entries.len(), MAX_MEMORY_ENTRIES);
        assert!(cache.get("https://example.com/0.jpg").is_none());
        assert!(cache
            .get(&format!("https://example.com/{}.jpg", MAX_MEMORY_ENTRIES + 9))
            .is_some());
    }

    #[test]
    fn track_cover_url_falls_back_to_ytimg_hqdefault() {
        let track = Track {
            video_id: "EJRnE1M97wk".into(),
            title: "Test".into(),
            artists: vec![],
            album: None,
            duration_secs: None,
            thumbnail_url: None,
            accent_hint: None,
            is_explicit: false,
            set_video_id: None,
        };
        assert_eq!(
            CoverCache::track_cover_url(&track).as_deref(),
            Some("https://i.ytimg.com/vi/EJRnE1M97wk/hqdefault.jpg")
        );
    }
}
