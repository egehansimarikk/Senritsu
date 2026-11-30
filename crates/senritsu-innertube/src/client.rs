use crate::auth::{AuthCookies, YTM_ORIGIN};
use crate::parser;
use crate::stream::StreamClientContext;
use crate::ytdlp;
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, ORIGIN, REFERER, USER_AGENT};
use senritsu_core::{
    AccountProfile, AccountSubscription, AudioQuality, AudioStream, CollectionDetail, HomeFeed,
    LibraryData, Lyrics, PlaylistPrivacy, PremiumMode, SearchFilter, SearchResults, Track,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::sync::Notify;
use tracing::{debug, info};

const YTM_INNERTUBE_BASE_URL: &str = "https://music.youtube.com/youtubei/v1";
/// Default in-memory TTL for resolved `videoId -> AudioStream` entries (35 minutes).
const DEFAULT_STREAM_CACHE_TTL: Duration = Duration::from_secs(35 * 60);
/// Upper bound on cached stream entries so memory remains tiny.
/// Upper bound on cached stream entries so memory remains tiny.
const MAX_STREAM_CACHE_ENTRIES: usize = 128;
/// Maximum continuation pages fetched per playlist / Liked Songs list (~5,000 tracks)
/// to prevent runaway or infinite continuation loops.
pub const MAX_CONTINUATION_PAGES: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct StreamCacheKey {
    video_id: String,
    quality_tier: u8,
    effective_premium: bool,
}

fn quality_tier_code(quality: AudioQuality) -> u8 {
    match quality {
        AudioQuality::Low => 0,
        AudioQuality::Medium => 1,
        AudioQuality::High => 2,
    }
}

#[derive(Debug, Clone)]
struct CachedAudioStream {
    stream: AudioStream,
    expires_at: Instant,
}

/// Cancel-safe RAII guard ensuring waiters are always woken and the in-flight entry is removed
/// even if a resolving/prefetching task is cancelled mid-flight.
struct InFlightGuard {
    map: Arc<Mutex<HashMap<StreamCacheKey, Arc<Notify>>>>,
    key: StreamCacheKey,
    notify: Arc<Notify>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.map.lock() {
            guard.remove(&self.key);
        }
        self.notify.notify_waiters();
    }
}

#[derive(Debug, Error)]
pub enum InnerTubeError {
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("API returned non-success status {status}: {body}")]
    ApiStatus { status: u16, body: String },
    #[error(
        "'yt-dlp' sistemde bulunamadı. Şarkı çalmak için yt-dlp kurulu olmalıdır: \
         Linux (PikaOS/Debian/Ubuntu): `sudo apt install yt-dlp` veya `pipx install yt-dlp` | \
         Windows: `winget install yt-dlp`"
    )]
    YtDlpNotFound,
    #[error("'{video_id}' için oynatılabilir ses akışı alınamadı: {reason}")]
    NoPlayableStream { video_id: String, reason: String },
    #[error("Authentication required to access personal library")]
    AuthRequired,
    #[error("Failed to parse response: {0}")]
    Parse(String),
}

/// InnerTube client identity used for YouTube Music catalog browsing, search, library, and lyrics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientIdentity {
    WebRemix,
}

impl ClientIdentity {
    pub fn client_name(&self) -> &'static str {
        match self {
            ClientIdentity::WebRemix => "WEB_REMIX",
        }
    }

    pub fn client_id(&self) -> &'static str {
        match self {
            ClientIdentity::WebRemix => "67",
        }
    }

    pub fn client_version(&self) -> &'static str {
        match self {
            ClientIdentity::WebRemix => "1.20251101.01.00",
        }
    }

    pub fn base_url(&self) -> &'static str {
        YTM_INNERTUBE_BASE_URL
    }

    pub fn uses_web_cookie_auth(&self) -> bool {
        true
    }

    pub fn stream_request_headers(&self) -> Vec<(String, String)> {
        vec![
            ("Origin".to_string(), YTM_ORIGIN.to_string()),
            ("Referer".to_string(), format!("{YTM_ORIGIN}/")),
        ]
    }

    pub fn stream_client_context(&self) -> StreamClientContext<'static> {
        StreamClientContext {
            client_name: self.client_name(),
            client_version: self.client_version(),
            user_agent: self.user_agent(),
            request_headers: self.stream_request_headers(),
        }
    }

    pub fn user_agent(&self) -> &'static str {
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
    }

    pub fn build_context(&self, hl: &str, gl: &str, visitor_data: Option<&str>) -> Value {
        let mut client = json!({
            "clientName": self.client_name(),
            "clientVersion": self.client_version(),
            "userAgent": self.user_agent(),
            "platform": "DESKTOP",
            "originalUrl": YTM_ORIGIN,
            "hl": hl,
            "gl": gl,
        });

        if let Some(vd) = visitor_data
            && !vd.is_empty()
        {
            client["visitorData"] = json!(vd);
        }

        json!({ "client": client })
    }
}

/// Validates that `id` is a genuine 11-character YouTube `videoId` (and not a `browseId`
/// like `VL...`, `MPREb_...`, `FEmusic_...`, or a `playlistId` like `PL...`).
pub fn is_valid_video_id(id: &str) -> bool {
    let trimmed = id.trim();
    trimmed.len() == 11
        && !trimmed.starts_with("MPREb_")
        && !trimmed.starts_with("FEmusic_")
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Strips any leading `VL` browse prefix from a playlist ID (e.g. `VLPLabc` -> `PLabc`)
/// for InnerTube `playlist/delete` and `browse/edit_playlist` write endpoints.
pub fn strip_playlist_id_prefix(raw_id: &str) -> &str {
    let trimmed = raw_id.trim();
    trimmed.strip_prefix("VL").unwrap_or(trimmed)
}

/// Normalizes a playlist or album ID for InnerTube `youtubei/v1/browse`.
pub fn normalize_browse_id(raw_id: &str) -> String {
    let id = raw_id.trim();
    if id.starts_with("VL")
        || id.starts_with("MPREb_")
        || id.starts_with("FEmusic_")
        || id.starts_with("UC")
    {
        id.to_string()
    } else if id.starts_with("PL")
        || id.starts_with("OLAK")
        || id.starts_with("RD")
        || id == "LM"
    {
        format!("VL{id}")
    } else {
        id.to_string()
    }
}

/// Async YouTube Music InnerTube API client supporting Guest and Cookie-authenticated browsing,
/// with fast `yt-dlp` audio stream resolution, TTL caching, and in-flight deduplication.
#[derive(Clone)]
pub struct InnerTubeClient {
    http: reqwest::Client,
    auth: Arc<RwLock<AuthCookies>>,
    locale_hl: Arc<RwLock<String>>,
    locale_gl: Arc<RwLock<String>>,
    web_visitor_data: Arc<RwLock<Option<String>>>,
    detected_subscription: Arc<RwLock<AccountSubscription>>,
    search_chip_params: Arc<RwLock<HashMap<SearchFilter, String>>>,
    stream_cache: Arc<RwLock<HashMap<StreamCacheKey, CachedAudioStream>>>,
    in_flight_streams: Arc<Mutex<HashMap<StreamCacheKey, Arc<Notify>>>>,
}

impl InnerTubeClient {
    pub fn new(auth: AuthCookies, hl: impl Into<String>, gl: impl Into<String>) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(15))
            .build()
            .expect("reqwest client initialization");

        let initial_sub = if !auth.is_authenticated() {
            AccountSubscription::Free
        } else if auth.is_premium == Some(true) {
            AccountSubscription::Premium
        } else {
            AccountSubscription::Unknown
        };

        Self {
            http,
            auth: Arc::new(RwLock::new(auth)),
            locale_hl: Arc::new(RwLock::new(hl.into())),
            locale_gl: Arc::new(RwLock::new(gl.into())),
            web_visitor_data: Arc::new(RwLock::new(None)),
            detected_subscription: Arc::new(RwLock::new(initial_sub)),
            search_chip_params: Arc::new(RwLock::new(HashMap::new())),
            stream_cache: Arc::new(RwLock::new(HashMap::new())),
            in_flight_streams: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn http_client(&self) -> &reqwest::Client {
        &self.http
    }

    pub fn set_auth(&self, mut auth: AuthCookies) {
        let is_authed = auth.is_authenticated();
        // Always start a fresh session with an uncached tier so stale Standart/Premium flags never linger.
        auth.is_premium = None;
        if let Ok(mut guard) = self.auth.write() {
            *guard = auth;
        }
        if let Ok(mut vd) = self.web_visitor_data.write() {
            *vd = None;
        }
        if let Ok(mut cache) = self.stream_cache.write() {
            cache.clear();
        }
        self.set_detected_subscription(if is_authed {
            AccountSubscription::Unknown
        } else {
            AccountSubscription::Free
        });
    }

    pub fn set_locale(&self, hl: impl Into<String>) {
        if let Ok(mut guard) = self.locale_hl.write() {
            *guard = hl.into();
        }
    }

    pub fn is_authenticated(&self) -> bool {
        self.auth
            .read()
            .map(|a| a.is_authenticated())
            .unwrap_or(false)
    }

    pub fn detected_subscription(&self) -> AccountSubscription {
        self.detected_subscription
            .read()
            .map(|g| *g)
            .unwrap_or(AccountSubscription::Unknown)
    }

    pub fn set_detected_subscription(&self, sub: AccountSubscription) {
        if let Ok(mut guard) = self.detected_subscription.write() {
            *guard = sub;
        }
    }

    fn update_subscription_from_response(&self, resp: &Value) {
        if !self.is_authenticated() {
            self.set_detected_subscription(AccountSubscription::Free);
            return;
        }
        // Never downgrade an already-confirmed Premium account from an ambiguous or partial response.
        if self.detected_subscription() == AccountSubscription::Premium {
            return;
        }
        let detected = parser::detect_account_subscription(resp);
        if detected != AccountSubscription::Unknown {
            debug!(?detected, "Detected YouTube Music account subscription tier");
            self.set_detected_subscription(detected);
            if detected == AccountSubscription::Premium
                && let Ok(mut auth) = self.auth.write()
            {
                auth.is_premium = Some(true);
            }
        }
    }

    fn cache_web_visitor_data(&self, resp: &Value) {
        if let Some(vd) = resp
            .pointer("/responseContext/visitorData")
            .and_then(Value::as_str)
            && !vd.is_empty()
            && let Ok(mut guard) = self.web_visitor_data.write()
        {
            *guard = Some(vd.to_string());
        }
    }

    async fn post_endpoint(
        &self,
        endpoint: &str,
        identity: ClientIdentity,
        mut body: Value,
    ) -> Result<Value, InnerTubeError> {
        let hl = self
            .locale_hl
            .read()
            .map(|s| s.clone())
            .unwrap_or_else(|_| "en".to_string());
        let gl = self
            .locale_gl
            .read()
            .map(|s| s.clone())
            .unwrap_or_else(|_| "US".to_string());
        let vd = self.web_visitor_data.read().ok().and_then(|g| g.clone());

        if let Some(obj) = body.as_object_mut() {
            obj.insert(
                "context".into(),
                identity.build_context(&hl, &gl, vd.as_deref()),
            );
        }

        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(USER_AGENT, HeaderValue::from_static(identity.user_agent()));
        headers.insert(
            HeaderName::from_static("x-youtube-client-name"),
            HeaderValue::from_static(identity.client_id()),
        );
        headers.insert(
            HeaderName::from_static("x-youtube-client-version"),
            HeaderValue::from_static(identity.client_version()),
        );

        if let Some(ref visitor) = vd
            && let Ok(hv) = HeaderValue::from_str(visitor)
        {
            headers.insert(HeaderName::from_static("x-goog-visitor-id"), hv);
        }

        headers.insert(ORIGIN, HeaderValue::from_static(YTM_ORIGIN));
        headers.insert(REFERER, HeaderValue::from_static("https://music.youtube.com/"));
        if let Ok(auth) = self.auth.read() {
            auth.apply_headers(&mut headers);
        }

        let url = format!("{}/{endpoint}?prettyPrint=false", identity.base_url());
        debug!(%url, client = identity.client_name(), "InnerTube POST");

        let resp = self
            .http
            .post(&url)
            .timeout(Duration::from_secs(12))
            .headers(headers)
            .json(&body)
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(InnerTubeError::ApiStatus {
                status: status.as_u16(),
                body: text.chars().take(300).collect(),
            });
        }

        let parsed = resp.json::<Value>().await?;
        self.cache_web_visitor_data(&parsed);
        Ok(parsed)
    }

    pub async fn fetch_home(&self) -> Result<HomeFeed, InnerTubeError> {
        let json = self
            .post_endpoint(
                "browse",
                ClientIdentity::WebRemix,
                json!({ "browseId": "FEmusic_home" }),
            )
            .await?;
        self.update_subscription_from_response(&json);
        Ok(parser::parse_home_feed(&json))
    }

    /// Fetches the signed-in user's real profile (`AccountProfile`: display name, `@handle`,
    /// avatar URL) together with their `AccountSubscription` tier via `account/account_menu`
    /// with a 5-second timeout.
    pub async fn fetch_account_profile(&self) -> Option<(AccountProfile, AccountSubscription)> {
        if !self.is_authenticated() {
            self.set_detected_subscription(AccountSubscription::Free);
            return None;
        }

        let fut = self.post_endpoint("account/account_menu", ClientIdentity::WebRemix, json!({}));
        let Ok(Ok(json)) = tokio::time::timeout(Duration::from_secs(5), fut).await else {
            return None;
        };

        self.update_subscription_from_response(&json);
        let sub = self.detected_subscription();

        let profile = parser::parse_account_profile(&json)?;
        if let Ok(mut auth) = self.auth.write() {
            auth.account_label = Some(profile.display_name.clone());
            auth.account_handle = profile.handle.clone();
            auth.account_avatar_url = profile.avatar_url.clone();
            if sub == AccountSubscription::Premium {
                auth.is_premium = Some(true);
            }
        }
        Some((profile, sub))
    }

    pub fn auth_snapshot(&self) -> Option<AuthCookies> {
        self.auth.read().ok().map(|g| g.clone())
    }

    /// Checks YouTube Music account subscription tier with a strict 5-second timeout so the
    /// Settings UI never gets stuck on "Checking session...". If an earlier 250+ kbps stream
    /// already proved Premium, returns `Premium` immediately; otherwise resolves to `Premium`
    /// or `Free` (never leaving `Unknown`).
    pub async fn fetch_account_subscription(&self) -> AccountSubscription {
        if !self.is_authenticated() {
            self.set_detected_subscription(AccountSubscription::Free);
            return AccountSubscription::Free;
        }
        if self.detected_subscription() == AccountSubscription::Premium {
            return AccountSubscription::Premium;
        }

        let fut = self.post_endpoint("account/account_menu", ClientIdentity::WebRemix, json!({}));
        match tokio::time::timeout(Duration::from_secs(5), fut).await {
            Ok(Ok(json)) => {
                self.update_subscription_from_response(&json);
                let detected = self.detected_subscription();
                if detected == AccountSubscription::Unknown {
                    // Never remain stuck in Unknown; first 250k+ stream will still upgrade to Premium.
                    self.set_detected_subscription(AccountSubscription::Free);
                    AccountSubscription::Free
                } else {
                    detected
                }
            }
            Ok(Err(err)) => {
                debug!(%err, "account_menu subscription check failed");
                let cur = self.detected_subscription();
                if cur == AccountSubscription::Unknown {
                    self.set_detected_subscription(AccountSubscription::Free);
                    AccountSubscription::Free
                } else {
                    cur
                }
            }
            Err(_) => {
                debug!("account_menu subscription check timed out after 5s");
                let cur = self.detected_subscription();
                if cur == AccountSubscription::Unknown {
                    self.set_detected_subscription(AccountSubscription::Free);
                    AccountSubscription::Free
                } else {
                    cur
                }
            }
        }
    }

    pub async fn fetch_explore(&self) -> Result<HomeFeed, InnerTubeError> {
        let json = self
            .post_endpoint(
                "browse",
                ClientIdentity::WebRemix,
                json!({ "browseId": "FEmusic_explore" }),
            )
            .await?;
        Ok(parser::parse_home_feed(&json))
    }

    /// Fetches page 1 of a playlist or album and returns `(CollectionDetail, next_continuation_token)`
    /// so the UI can display the first 100 tracks immediately while streaming subsequent pages.
    pub async fn fetch_collection_page(
        &self,
        browse_id: &str,
    ) -> Result<(CollectionDetail, Option<String>), InnerTubeError> {
        let normalized = normalize_browse_id(browse_id);
        let json = self
            .post_endpoint(
                "browse",
                ClientIdentity::WebRemix,
                json!({ "browseId": normalized }),
            )
            .await?;
        Ok(parser::parse_collection_detail_page(&normalized, &json))
    }

    /// Fetches a single `youtubei/v1/browse` continuation page using the given `continuation` token,
    /// returning `(appended_tracks, next_continuation_token)`.
    pub async fn fetch_browse_continuation(
        &self,
        continuation: &str,
    ) -> Result<(Vec<Track>, Option<String>), InnerTubeError> {
        let json = self
            .post_endpoint(
                "browse",
                ClientIdentity::WebRemix,
                json!({ "continuation": continuation }),
            )
            .await?;
        Ok(parser::parse_continuation_tracks(&json))
    }

    /// Fetches all pages of a playlist or album (capped at `MAX_CONTINUATION_PAGES` with
    /// seen-token deduplication to guarantee termination).
    pub async fn fetch_collection(&self, browse_id: &str) -> Result<CollectionDetail, InnerTubeError> {
        let (mut detail, mut next_token) = self.fetch_collection_page(browse_id).await?;
        let mut seen = HashSet::new();
        let mut pages = 1usize;

        while let Some(token) = next_token {
            if pages >= MAX_CONTINUATION_PAGES || !seen.insert(token.clone()) {
                break;
            }
            match self.fetch_browse_continuation(&token).await {
                Ok((more_tracks, next)) => {
                    if more_tracks.is_empty() {
                        break;
                    }
                    detail.tracks.extend(more_tracks);
                    next_token = next;
                    pages += 1;
                }
                Err(err) => {
                    debug!(%err, pages, "Collection continuation stopped early");
                    break;
                }
            }
        }
        Ok(detail)
    }

    pub async fn search(
        &self,
        query: &str,
        filter: SearchFilter,
    ) -> Result<SearchResults, InnerTubeError> {
        let mut payload = json!({ "query": query });
        if filter != SearchFilter::All {
            let dynamic_param = self
                .search_chip_params
                .read()
                .ok()
                .and_then(|map| map.get(&filter).cloned());
            if let Some(params) = dynamic_param.or_else(|| filter.innertube_params().map(String::from))
            {
                payload["params"] = json!(params);
            }
        }

        let json = self
            .post_endpoint("search", ClientIdentity::WebRemix, payload)
            .await?;

        // Capture live `chipCloudRenderer.chips` filter params so subsequent filter tab switches
        // use the exact server-provided `params` tokens.
        let chips = parser::extract_search_chip_params(&json);
        if !chips.is_empty()
            && let Ok(mut guard) = self.search_chip_params.write()
        {
            for (k, v) in chips {
                guard.insert(k, v);
            }
        }

        Ok(parser::parse_search_results(query, filter, &json))
    }

    /// Fetches page 1 of the user's Library (Liked Songs via `VLLM` playlist endpoint first —
    /// which returns 100 tracks per page + full continuation tokens — with `FEmusic_liked_videos`
    /// fallback, plus playlists) and returns `(LibraryData, next_liked_continuation_token)` so the
    /// UI renders the first page immediately while streaming all remaining pages in the background.
    pub async fn fetch_library_first_page(
        &self,
    ) -> Result<(LibraryData, Option<String>), InnerTubeError> {
        if !self.is_authenticated() {
            return Err(InnerTubeError::AuthRequired);
        }

        let mut liked_json = match self
            .post_endpoint(
                "browse",
                ClientIdentity::WebRemix,
                json!({ "browseId": "VLLM" }),
            )
            .await
        {
            Ok(val) => val,
            Err(_) => {
                self.post_endpoint(
                    "browse",
                    ClientIdentity::WebRemix,
                    json!({ "browseId": "FEmusic_liked_videos" }),
                )
                .await?
            }
        };
        self.update_subscription_from_response(&liked_json);

        let playlists_json = self
            .post_endpoint(
                "browse",
                ClientIdentity::WebRemix,
                json!({ "browseId": "FEmusic_liked_playlists" }),
            )
            .await?;
        self.update_subscription_from_response(&playlists_json);

        let (lib, next_tok) = parser::parse_library_first_page(&liked_json, &playlists_json);
        // If `VLLM` returned 0 liked tracks, fall back once to `FEmusic_liked_videos`
        if lib.liked_songs.is_empty()
            && let Ok(fe_json) = self
                .post_endpoint(
                    "browse",
                    ClientIdentity::WebRemix,
                    json!({ "browseId": "FEmusic_liked_videos" }),
                )
                .await
        {
            liked_json = fe_json;
            self.update_subscription_from_response(&liked_json);
            return Ok(parser::parse_library_first_page(&liked_json, &playlists_json));
        }

        Ok((lib, next_tok))
    }

    pub async fn fetch_library(&self) -> Result<LibraryData, InnerTubeError> {
        let (mut lib, mut next_token) = self.fetch_library_first_page().await?;
        let mut seen = HashSet::new();
        let mut pages = 1usize;

        while let Some(token) = next_token {
            if pages >= MAX_CONTINUATION_PAGES || !seen.insert(token.clone()) {
                break;
            }
            match self.fetch_browse_continuation(&token).await {
                Ok((more_tracks, next)) => {
                    if more_tracks.is_empty() {
                        break;
                    }
                    lib.liked_songs.extend(more_tracks);
                    next_token = next;
                    pages += 1;
                }
                Err(err) => {
                    debug!(%err, pages, "Liked songs continuation stopped early");
                    break;
                }
            }
        }
        Ok(lib)
    }

    pub async fn fetch_lyrics(&self, video_id: &str) -> Result<Option<Lyrics>, InnerTubeError> {
        let next_json = self
            .post_endpoint(
                "next",
                ClientIdentity::WebRemix,
                json!({
                    "videoId": video_id,
                    "isAudioOnly": true,
                }),
            )
            .await?;

        let Some(lyrics_browse_id) = parser::extract_lyrics_browse_id(&next_json) else {
            return Ok(None);
        };

        let lyrics_json = self
            .post_endpoint(
                "browse",
                ClientIdentity::WebRemix,
                json!({ "browseId": lyrics_browse_id }),
            )
            .await?;

        Ok(parser::parse_lyrics(&lyrics_json))
    }

    /// Queries the free, open LRCLIB API for time-synchronized karaoke lyrics (`[mm:ss.xx]`).
    pub async fn fetch_lrclib_lyrics(
        &self,
        title: &str,
        artist: &str,
        duration_secs: Option<u64>,
    ) -> Option<Lyrics> {
        let track_name = title.trim();
        let artist_name = artist.trim();
        if track_name.is_empty() {
            return None;
        }

        let mut get_url = url::Url::parse("https://lrclib.net/api/get").ok()?;
        {
            let mut qp = get_url.query_pairs_mut();
            qp.append_pair("track_name", track_name);
            if !artist_name.is_empty() && artist_name != "Unknown Artist" {
                qp.append_pair("artist_name", artist_name);
            }
            if let Some(d) = duration_secs.filter(|&d| d > 0) {
                qp.append_pair("duration", &d.to_string());
            }
        }

        let req = self
            .http
            .get(get_url)
            .timeout(Duration::from_secs(6))
            .header(
                USER_AGENT,
                concat!(
                    "Senritsu/",
                    env!("CARGO_PKG_VERSION"),
                    " (Native YouTube Music Client)"
                ),
            );
        if let Ok(resp) = req.send().await
            && resp.status().is_success()
            && let Ok(val) = resp.json::<Value>().await
            && let Some(synced) = val.get("syncedLyrics").and_then(Value::as_str)
            && let Some(parsed) = parser::parse_lrc_lyrics(synced, Some("LRCLIB".into()))
        {
            return Some(parsed);
        }

        // Secondary fallback: LRCLIB fuzzy search endpoint
        let mut search_url = url::Url::parse("https://lrclib.net/api/search").ok()?;
        {
            let mut qp = search_url.query_pairs_mut();
            qp.append_pair("track_name", track_name);
            if !artist_name.is_empty() && artist_name != "Unknown Artist" {
                qp.append_pair("artist_name", artist_name);
            }
        }
        let resp = self
            .http
            .get(search_url)
            .timeout(Duration::from_secs(6))
            .header(
                USER_AGENT,
                concat!(
                    "Senritsu/",
                    env!("CARGO_PKG_VERSION"),
                    " (Native YouTube Music Client)"
                ),
            )
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let arr = resp.json::<Value>().await.ok()?;
        let items = arr.as_array()?;
        let best = items
            .iter()
            .filter(|it| {
                it.get("syncedLyrics")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
            })
            .min_by_key(|it| match duration_secs {
                Some(target) => {
                    let d = it
                        .get("duration")
                        .and_then(Value::as_f64)
                        .unwrap_or(target as f64)
                        .round() as i64;
                    (d - target as i64).unsigned_abs()
                }
                None => 0,
            })?;

        let synced = best.get("syncedLyrics").and_then(Value::as_str)?;
        parser::parse_lrc_lyrics(synced, Some("LRCLIB".into()))
    }

    /// Resolves the best available lyrics for a track: tries LRCLIB time-synchronized lyrics
    /// first, and seamlessly falls back to InnerTube static lyrics if unavailable.
    pub async fn fetch_best_lyrics(
        &self,
        video_id: &str,
        title: &str,
        artist: &str,
        duration_secs: Option<u64>,
    ) -> Option<Lyrics> {
        if let Some(synced) = self.fetch_lrclib_lyrics(title, artist, duration_secs).await {
            return Some(synced);
        }
        self.fetch_lyrics(video_id).await.ok().flatten()
    }

    // -------------------------------------------------------------------------
    // Authenticated Write Endpoints (Likes & Full Playlist Management)
    // -------------------------------------------------------------------------

    /// Likes a track (`youtubei/v1/like/like`), adding it to the user's Liked Songs.
    pub async fn like_track(&self, video_id: &str) -> Result<(), InnerTubeError> {
        if !self.is_authenticated() {
            return Err(InnerTubeError::AuthRequired);
        }
        self.post_endpoint(
            "like/like",
            ClientIdentity::WebRemix,
            json!({
                "target": { "videoId": video_id.trim() }
            }),
        )
        .await?;
        Ok(())
    }

    /// Removes a like from a track (`youtubei/v1/like/removelike`).
    pub async fn unlike_track(&self, video_id: &str) -> Result<(), InnerTubeError> {
        if !self.is_authenticated() {
            return Err(InnerTubeError::AuthRequired);
        }
        self.post_endpoint(
            "like/removelike",
            ClientIdentity::WebRemix,
            json!({
                "target": { "videoId": video_id.trim() }
            }),
        )
        .await?;
        Ok(())
    }

    /// Creates a new YouTube Music playlist (`youtubei/v1/playlist/create`) and returns its `playlistId`.
    pub async fn create_playlist(
        &self,
        title: &str,
        description: &str,
        privacy: PlaylistPrivacy,
    ) -> Result<String, InnerTubeError> {
        if !self.is_authenticated() {
            return Err(InnerTubeError::AuthRequired);
        }
        let resp = self
            .post_endpoint(
                "playlist/create",
                ClientIdentity::WebRemix,
                json!({
                    "title": title.trim(),
                    "description": description.trim(),
                    "privacyStatus": privacy.as_innertube_str(),
                }),
            )
            .await?;

        let playlist_id = resp
            .get("playlistId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| InnerTubeError::Parse("playlist/create yanıtında playlistId yok".into()))?;
        Ok(playlist_id.to_string())
    }

    /// Permanently deletes a user-owned playlist (`youtubei/v1/playlist/delete`).
    pub async fn delete_playlist(&self, playlist_id: &str) -> Result<(), InnerTubeError> {
        if !self.is_authenticated() {
            return Err(InnerTubeError::AuthRequired);
        }
        let clean_id = strip_playlist_id_prefix(playlist_id);
        self.post_endpoint(
            "playlist/delete",
            ClientIdentity::WebRemix,
            json!({ "playlistId": clean_id }),
        )
        .await?;
        Ok(())
    }

    /// Adds a track to a playlist (`youtubei/v1/browse/edit_playlist` with `ACTION_ADD_VIDEO`).
    pub async fn add_track_to_playlist(
        &self,
        playlist_id: &str,
        video_id: &str,
    ) -> Result<(), InnerTubeError> {
        if !self.is_authenticated() {
            return Err(InnerTubeError::AuthRequired);
        }
        let clean_id = strip_playlist_id_prefix(playlist_id);
        self.post_endpoint(
            "browse/edit_playlist",
            ClientIdentity::WebRemix,
            json!({
                "playlistId": clean_id,
                "actions": [{
                    "action": "ACTION_ADD_VIDEO",
                    "addedVideoId": video_id.trim(),
                }]
            }),
        )
        .await?;
        Ok(())
    }

    /// Removes a track from a user playlist using its `setVideoId`
    /// (`youtubei/v1/browse/edit_playlist` with `ACTION_REMOVE_VIDEO`).
    pub async fn remove_track_from_playlist(
        &self,
        playlist_id: &str,
        video_id: &str,
        set_video_id: &str,
    ) -> Result<(), InnerTubeError> {
        if !self.is_authenticated() {
            return Err(InnerTubeError::AuthRequired);
        }
        let clean_id = strip_playlist_id_prefix(playlist_id);
        self.post_endpoint(
            "browse/edit_playlist",
            ClientIdentity::WebRemix,
            json!({
                "playlistId": clean_id,
                "actions": [{
                    "action": "ACTION_REMOVE_VIDEO",
                    "removedVideoId": video_id.trim(),
                    "setVideoId": set_video_id.trim(),
                }]
            }),
        )
        .await?;
        Ok(())
    }

    /// Reorders a track inside a user playlist by moving `set_video_id` before
    /// `successor_set_video_id` (or to the end when `None`) via `ACTION_MOVE_VIDEO_BEFORE`.
    pub async fn move_track_before_in_playlist(
        &self,
        playlist_id: &str,
        set_video_id: &str,
        successor_set_video_id: Option<&str>,
    ) -> Result<(), InnerTubeError> {
        if !self.is_authenticated() {
            return Err(InnerTubeError::AuthRequired);
        }
        let clean_id = strip_playlist_id_prefix(playlist_id);
        let action = match successor_set_video_id.filter(|s| !s.trim().is_empty()) {
            Some(succ) => json!({
                "action": "ACTION_MOVE_VIDEO_BEFORE",
                "setVideoId": set_video_id.trim(),
                "movedSetVideoIdSuccessor": succ.trim(),
            }),
            None => json!({
                "action": "ACTION_MOVE_VIDEO_BEFORE",
                "setVideoId": set_video_id.trim(),
            }),
        };
        self.post_endpoint(
            "browse/edit_playlist",
            ClientIdentity::WebRemix,
            json!({
                "playlistId": clean_id,
                "actions": [action]
            }),
        )
        .await?;
        Ok(())
    }

    fn cache_key(
        &self,
        video_id: &str,
        quality: AudioQuality,
        premium_mode: PremiumMode,
    ) -> StreamCacheKey {
        let effective_premium = premium_mode
            .effective_is_premium(self.detected_subscription(), self.is_authenticated());
        StreamCacheKey {
            video_id: video_id.to_string(),
            quality_tier: quality_tier_code(quality),
            effective_premium,
        }
    }

    fn get_cached_stream_by_key(&self, key: &StreamCacheKey) -> Option<AudioStream> {
        let now = Instant::now();
        let guard = self.stream_cache.read().ok()?;
        guard
            .get(key)
            .filter(|entry| entry.expires_at > now)
            .map(|entry| entry.stream.clone())
    }

    fn put_cached_stream(&self, key: StreamCacheKey, stream: AudioStream, ttl: Duration) {
        let now = Instant::now();
        if let Ok(mut cache) = self.stream_cache.write() {
            if cache.len() >= MAX_STREAM_CACHE_ENTRIES {
                cache.retain(|_, v| v.expires_at > now);
                if cache.len() >= MAX_STREAM_CACHE_ENTRIES
                    && let Some(oldest_key) = cache
                        .iter()
                        .min_by_key(|(_, v)| v.expires_at)
                        .map(|(k, _)| k.clone())
                {
                    cache.remove(&oldest_key);
                }
            }
            cache.insert(
                key,
                CachedAudioStream {
                    stream,
                    expires_at: now + ttl,
                },
            );
        }
    }

    /// Returns an already-cached, non-expired stream for `video_id` with zero network/subprocess cost.
    pub fn peek_cached_stream(
        &self,
        video_id: &str,
        quality: AudioQuality,
        premium_mode: PremiumMode,
    ) -> Option<AudioStream> {
        let video_id = video_id.trim();
        let key = self.cache_key(video_id, quality, premium_mode);
        self.get_cached_stream_by_key(&key)
    }

    /// Clears the entire in-memory stream URL TTL cache (e.g. when audio quality,
    /// Premium mode, or account authentication changes).
    pub fn clear_stream_cache(&self) {
        if let Ok(mut cache) = self.stream_cache.write() {
            cache.clear();
        }
    }

    /// Removes any cached stream entries for `video_id` (e.g. if a remote URL expired early).
    pub fn invalidate_cached_stream(&self, video_id: &str) {
        let video_id = video_id.trim();
        if let Ok(mut cache) = self.stream_cache.write() {
            cache.retain(|k, _| k.video_id != video_id);
        }
    }

    /// Silently resolves and caches `video_id` in the background for upcoming queue playback.
    pub async fn prefetch_audio_stream(
        &self,
        video_id: &str,
        quality: AudioQuality,
        premium_mode: PremiumMode,
    ) -> Result<AudioStream, InnerTubeError> {
        self.resolve_audio_stream(video_id, quality, premium_mode).await
    }

    /// Resolves a playable audio stream for `video_id` using the in-memory TTL cache first,
    /// deduplicating against any in-flight prefetch, and falling back to fast `yt-dlp` extraction.
    pub async fn resolve_audio_stream(
        &self,
        video_id: &str,
        quality: AudioQuality,
        premium_mode: PremiumMode,
    ) -> Result<AudioStream, InnerTubeError> {
        let video_id = video_id.trim();
        if !is_valid_video_id(video_id) {
            return Err(InnerTubeError::NoPlayableStream {
                video_id: video_id.to_string(),
                reason: format!(
                    "Geçersiz videoId ('{video_id}'): 11 karakterlik YouTube video kimliği bekleniyor"
                ),
            });
        }

        let key = self.cache_key(video_id, quality, premium_mode);
        if let Some(cached) = self.get_cached_stream_by_key(&key) {
            info!(video_id, "Audio stream cache HIT (0ms)");
            return Ok(cached);
        }

        // Deduplicate concurrent resolves (e.g. user clicked Next while prefetch was still running)
        let existing_notify = {
            let mut map = self
                .in_flight_streams
                .lock()
                .expect("in_flight_streams mutex");
            if let Some(notify) = map.get(&key) {
                Some(Arc::clone(notify))
            } else {
                map.insert(key.clone(), Arc::new(Notify::new()));
                None
            }
        };

        if let Some(notify) = existing_notify {
            debug!(video_id, "Awaiting in-flight stream resolution");
            notify.notified().await;
            if let Some(cached) = self.get_cached_stream_by_key(&key) {
                info!(video_id, "Audio stream joined in-flight prefetch HIT");
                return Ok(cached);
            }
            // Previous in-flight attempt failed or was cancelled; acquire leadership and try once.
            let fresh_notify = Arc::new(Notify::new());
            if let Ok(mut map) = self.in_flight_streams.lock() {
                map.insert(key.clone(), Arc::clone(&fresh_notify));
            }
            let _guard = InFlightGuard {
                map: Arc::clone(&self.in_flight_streams),
                key: key.clone(),
                notify: fresh_notify,
            };
            return self
                .resolve_and_cache_uncached(video_id, quality, premium_mode, key)
                .await;
        }

        let notify = self
            .in_flight_streams
            .lock()
            .ok()
            .and_then(|m| m.get(&key).cloned())
            .unwrap_or_else(|| Arc::new(Notify::new()));
        let _guard = InFlightGuard {
            map: Arc::clone(&self.in_flight_streams),
            key: key.clone(),
            notify,
        };

        self.resolve_and_cache_uncached(video_id, quality, premium_mode, key)
            .await
    }

    async fn resolve_and_cache_uncached(
        &self,
        video_id: &str,
        quality: AudioQuality,
        premium_mode: PremiumMode,
        key: StreamCacheKey,
    ) -> Result<AudioStream, InnerTubeError> {
        let auth_snapshot = self.auth.read().ok().map(|g| g.clone());
        let detected = self.detected_subscription();

        let (stream, confirmed_premium) = ytdlp::resolve_via_ytdlp(
            video_id,
            quality,
            premium_mode,
            detected,
            auth_snapshot.as_ref(),
        )
        .await?;

        // Authoritative Premium detection: if YouTube Music returned `itag=141` (258k AAC),
        // `itag=774` (272k Opus), or >= 250 kbps audio (either selected or present in `formats`)
        // for this signed-in account, mark subscription as Premium Active immediately, persist
        // it in `auth.is_premium`, and clear any stale non-Premium entries.
        if (confirmed_premium
            || stream.itag == Some(141)
            || stream.itag == Some(774)
            || stream.bitrate_bps >= 250_000
            || stream.tier == senritsu_core::StreamTier::PremiumHigh)
            && self.is_authenticated()
        {
            if self.detected_subscription() != AccountSubscription::Premium {
                info!(
                    video_id,
                    itag = ?stream.itag,
                    bitrate = stream.bitrate_bps,
                    confirmed_premium,
                    "Detected active YouTube Music Premium from 250+ kbps yt-dlp format"
                );
                self.set_detected_subscription(AccountSubscription::Premium);
                self.clear_stream_cache();
            }
            if let Ok(mut auth) = self.auth.write() {
                auth.is_premium = Some(true);
            }
        } else if self.detected_subscription() == AccountSubscription::Unknown {
            // Ensure first resolved track always clears the "Checking session..." state
            self.set_detected_subscription(AccountSubscription::Free);
        }

        let updated_key = self.cache_key(video_id, quality, premium_mode);
        let key_changed = updated_key != key;
        let ttl = ytdlp::compute_stream_cache_ttl(&stream.url, DEFAULT_STREAM_CACHE_TTL);
        self.put_cached_stream(updated_key, stream.clone(), ttl);
        if key_changed {
            self.put_cached_stream(key, stream.clone(), ttl);
        }
        Ok(stream)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use senritsu_core::StreamTier;

    fn mock_stream(video_id: &str, url: &str) -> AudioStream {
        AudioStream {
            video_id: video_id.to_string(),
            url: url.to_string(),
            mime_type: "audio/mp4; codecs=\"mp4a.40.2\"".into(),
            codec: "mp4a.40.2".into(),
            bitrate_bps: 129_600,
            sample_rate: Some(44_100),
            content_length: Some(2_400_000),
            duration_ms: Some(144_000),
            user_agent: "TestUA/1.0".into(),
            itag: Some(140),
            audio_quality: None,
            tier: StreamTier::Standard,
            client_name: "YT_DLP".into(),
            client_version: "external".into(),
            request_headers: Vec::new(),
            fallback_reason: None,
            fallback_candidates: Vec::new(),
        }
    }

    #[tokio::test]
    async fn stream_cache_serves_instant_hit_and_clears_on_auth_change() {
        let client = InnerTubeClient::new(AuthCookies::default(), "tr", "TR");
        let key = client.cache_key("EJRnE1M97wk", AudioQuality::High, PremiumMode::Auto);
        client.put_cached_stream(
            key,
            mock_stream("EJRnE1M97wk", "https://rr1.googlevideo.com/videoplayback?itag=140"),
            Duration::from_secs(1800),
        );

        let resolved = client
            .resolve_audio_stream("EJRnE1M97wk", AudioQuality::High, PremiumMode::Auto)
            .await
            .expect("should hit in-memory TTL cache without spawning yt-dlp");
        assert_eq!(resolved.itag, Some(140));
        assert!(client
            .peek_cached_stream("EJRnE1M97wk", AudioQuality::High, PremiumMode::Auto)
            .is_some());

        // Changing auth clears cached streams
        client.set_auth(AuthCookies::default());
        assert!(client
            .peek_cached_stream("EJRnE1M97wk", AudioQuality::High, PremiumMode::Auto)
            .is_none());
    }

    #[test]
    fn stream_cache_ignores_expired_entries() {
        let client = InnerTubeClient::new(AuthCookies::default(), "tr", "TR");
        let key = client.cache_key("EJRnE1M97wk", AudioQuality::Medium, PremiumMode::Auto);
        client.put_cached_stream(
            key,
            mock_stream("EJRnE1M97wk", "https://rr1.googlevideo.com/videoplayback"),
            Duration::ZERO,
        );
        assert!(client
            .peek_cached_stream("EJRnE1M97wk", AudioQuality::Medium, PremiumMode::Auto)
            .is_none());
    }

    #[test]
    fn validates_11_char_video_ids_and_rejects_browse_ids() {
        assert!(is_valid_video_id("EJRnE1M97wk"));
        assert!(is_valid_video_id("dQw4w9WgXcQ"));
        assert!(!is_valid_video_id("VLPL1234567890"));
        assert!(!is_valid_video_id("MPREb_12345"));
        assert!(!is_valid_video_id(""));
        assert_eq!(strip_playlist_id_prefix("VLPLabc123"), "PLabc123");
        assert_eq!(strip_playlist_id_prefix("PLabc123"), "PLabc123");
    }

    #[tokio::test]
    async fn write_endpoints_require_authentication_in_guest_mode() {
        let client = InnerTubeClient::new(AuthCookies::default(), "tr", "TR");
        assert!(matches!(
            client.like_track("EJRnE1M97wk").await,
            Err(InnerTubeError::AuthRequired)
        ));
        assert!(matches!(
            client
                .create_playlist("Test", "", PlaylistPrivacy::Private)
                .await,
            Err(InnerTubeError::AuthRequired)
        ));
        assert!(matches!(
            client.delete_playlist("VLPL123").await,
            Err(InnerTubeError::AuthRequired)
        ));
    }

    #[test]
    fn ytdlp_not_found_error_contains_linux_and_windows_install_commands() {
        let msg = InnerTubeError::YtDlpNotFound.to_string();
        assert!(msg.contains("sudo apt install yt-dlp"));
        assert!(msg.contains("pipx install yt-dlp"));
        assert!(msg.contains("winget install yt-dlp"));
    }

    /// Live verification test (run with `--ignored --nocapture`): resolves `EJRnE1M97wk` via `yt-dlp`.
    #[tokio::test]
    #[ignore]
    async fn live_ytdlp_resolves_target_track_without_deobf_error() {
        let client = InnerTubeClient::new(AuthCookies::default(), "tr", "TR");
        let stream = client
            .resolve_audio_stream("EJRnE1M97wk", AudioQuality::High, PremiumMode::Auto)
            .await
            .expect("yt-dlp must resolve EJRnE1M97wk");

        println!(
            "YT-DLP RESOLVED: itag={:?} codec={} bitrate={} mime={} ua={} fallback={:?}",
            stream.itag,
            stream.codec,
            stream.bitrate_bps,
            stream.mime_type,
            stream.user_agent,
            stream.fallback_candidates.first().map(|c| &c.url)
        );
        assert!(stream.url.starts_with("https://"));
        assert!(!stream.fallback_candidates.is_empty());
    }
}
