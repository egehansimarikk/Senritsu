use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Track {
    pub video_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub duration_secs: Option<u64>,
    pub thumbnail_url: Option<String>,
    /// Optional accent RGB hint (derived from album cover or curated fallback)
    pub accent_hint: Option<[u8; 3]>,
    pub is_explicit: bool,
    /// Per-playlist item identifier (`playlistSetVideoId`) used for removing/reordering in user playlists.
    #[serde(default)]
    pub set_video_id: Option<String>,
}

impl Track {
    pub fn artists_display(&self) -> String {
        if self.artists.is_empty() {
            "Unknown Artist".to_string()
        } else {
            self.artists.join(", ")
        }
    }

    pub fn duration_formatted(&self) -> String {
        match self.duration_secs {
            Some(secs) if secs > 0 => format_seconds(secs),
            _ => String::new(),
        }
    }
}

pub fn format_seconds(secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    format!("{mins}:{rem:02}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PlaylistPrivacy {
    #[default]
    Private,
    Unlisted,
    Public,
}

impl PlaylistPrivacy {
    pub const ALL: [PlaylistPrivacy; 3] = [
        PlaylistPrivacy::Private,
        PlaylistPrivacy::Unlisted,
        PlaylistPrivacy::Public,
    ];

    pub fn as_innertube_str(self) -> &'static str {
        match self {
            PlaylistPrivacy::Private => "PRIVATE",
            PlaylistPrivacy::Unlisted => "UNLISTED",
            PlaylistPrivacy::Public => "PUBLIC",
        }
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            PlaylistPrivacy::Private => "playlist.privacy.private",
            PlaylistPrivacy::Unlisted => "playlist.privacy.unlisted",
            PlaylistPrivacy::Public => "playlist.privacy.public",
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            PlaylistPrivacy::Private => "Özel",
            PlaylistPrivacy::Unlisted => "Liste Dışı",
            PlaylistPrivacy::Public => "Herkese Açık",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AlbumSummary {
    pub browse_id: String,
    pub title: String,
    pub artist: String,
    pub year: Option<String>,
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArtistSummary {
    pub browse_id: String,
    pub name: String,
    pub subscribers: Option<String>,
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaylistSummary {
    pub browse_id: String,
    pub title: String,
    pub subtitle: String,
    pub track_count: Option<u32>,
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub is_owned: bool,
}

/// Detailed playlist, album, or artist page loaded via InnerTube `youtubei/v1/browse`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CollectionDetail {
    pub browse_id: String,
    pub title: String,
    pub subtitle: String,
    pub description: Option<String>,
    pub thumbnail_url: Option<String>,
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub related_albums: Vec<AlbumSummary>,
    #[serde(default)]
    pub is_editable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomeSection {
    pub title: String,
    pub subtitle: Option<String>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HomeFeed {
    pub sections: Vec<HomeSection>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum SearchFilter {
    #[default]
    All,
    Songs,
    Albums,
    Artists,
    Playlists,
}

impl SearchFilter {
    pub const ALL: [SearchFilter; 5] = [
        SearchFilter::All,
        SearchFilter::Songs,
        SearchFilter::Albums,
        SearchFilter::Artists,
        SearchFilter::Playlists,
    ];

    /// InnerTube search `params` token for YouTube Music category filtering.
    pub fn innertube_params(&self) -> Option<&'static str> {
        match self {
            SearchFilter::All => None,
            SearchFilter::Songs => Some("EgWKAQIIAWoKEAMQBBAJEAoQBQ%3D%3D"),
            SearchFilter::Albums => Some("EgWKAQIYAWoKEAMQBBAJEAoQBQ%3D%3D"),
            SearchFilter::Artists => Some("EgWKAQIgAWoKEAMQBBAJEAoQBQ%3D%3D"),
            SearchFilter::Playlists => Some("EgWKAQIoAWoKEAMQBBAJEAoQBQ%3D%3D"),
        }
    }

    pub fn i18n_key(&self) -> &'static str {
        match self {
            SearchFilter::All => "search.filter.all",
            SearchFilter::Songs => "search.filter.songs",
            SearchFilter::Albums => "search.filter.albums",
            SearchFilter::Artists => "search.filter.artists",
            SearchFilter::Playlists => "search.filter.playlists",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SearchResultItem {
    Song(Track),
    Album(AlbumSummary),
    Artist(ArtistSummary),
    Playlist(PlaylistSummary),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchResults {
    pub query: String,
    pub filter: SearchFilter,
    pub items: Vec<SearchResultItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LibraryData {
    pub liked_songs: Vec<Track>,
    pub playlists: Vec<PlaylistSummary>,
    pub subscriptions: Vec<ArtistSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LyricLine {
    pub start_ms: Option<u64>,
    pub text: String,
    /// Optional automatic Latin transliteration / Hepburn Romaji reading for non-Latin lyrics.
    #[serde(default)]
    pub reading: Option<String>,
}

impl LyricLine {
    pub fn new(start_ms: Option<u64>, text: impl Into<String>) -> Self {
        let text = text.into();
        let reading = crate::transliterate::transliterate_line(&text);
        Self {
            start_ms,
            text,
            reading,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Lyrics {
    pub synced: bool,
    pub source: Option<String>,
    pub lines: Vec<LyricLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AudioQuality {
    Low,
    #[default]
    Medium,
    High,
}

impl AudioQuality {
    pub const ALL: [AudioQuality; 3] = [
        AudioQuality::Low,
        AudioQuality::Medium,
        AudioQuality::High,
    ];

    pub fn i18n_key(&self) -> &'static str {
        match self {
            AudioQuality::Low => "settings.quality.low",
            AudioQuality::Medium => "settings.quality.medium",
            AudioQuality::High => "settings.quality.high",
        }
    }
}

/// Real-time pure-Rust stereo playback DSP effect modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum PlaybackEffect {
    #[default]
    Normal,
    Nightcore,
    SlowedReverb,
}

impl PlaybackEffect {
    pub const ALL: [PlaybackEffect; 3] = [
        PlaybackEffect::Normal,
        PlaybackEffect::Nightcore,
        PlaybackEffect::SlowedReverb,
    ];

    /// Target playback speed & pitch multiplier.
    pub const fn speed_ratio(self) -> f64 {
        match self {
            PlaybackEffect::Normal => 1.0,
            PlaybackEffect::Nightcore => 1.20,
            PlaybackEffect::SlowedReverb => 0.84,
        }
    }

    /// Target stereo room reverb wet mix (`0.0` = bypassed).
    pub const fn reverb_wet(self) -> f32 {
        match self {
            PlaybackEffect::Normal | PlaybackEffect::Nightcore => 0.0,
            PlaybackEffect::SlowedReverb => 0.34,
        }
    }

    pub const fn to_u8(self) -> u8 {
        match self {
            PlaybackEffect::Normal => 0,
            PlaybackEffect::Nightcore => 1,
            PlaybackEffect::SlowedReverb => 2,
        }
    }

    pub const fn from_u8(value: u8) -> Self {
        match value {
            1 => PlaybackEffect::Nightcore,
            2 => PlaybackEffect::SlowedReverb,
            _ => PlaybackEffect::Normal,
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        match self {
            PlaybackEffect::Normal => "effect.normal",
            PlaybackEffect::Nightcore => "effect.nightcore",
            PlaybackEffect::SlowedReverb => "effect.slowed_reverb",
        }
    }
}

/// Real-time GPU-accelerated audio visualizer style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum VisualizerMode {
    Off,
    #[default]
    SpectrumBars,
    AmbientWave,
}

impl VisualizerMode {
    pub const ALL: [VisualizerMode; 3] = [
        VisualizerMode::Off,
        VisualizerMode::SpectrumBars,
        VisualizerMode::AmbientWave,
    ];

    pub const fn is_enabled(self) -> bool {
        !matches!(self, VisualizerMode::Off)
    }

    pub const fn i18n_key(self) -> &'static str {
        match self {
            VisualizerMode::Off => "visualizer.off",
            VisualizerMode::SpectrumBars => "visualizer.spectrum_bars",
            VisualizerMode::AmbientWave => "visualizer.ambient_wave",
        }
    }
}

/// Authenticated YouTube Music user profile metadata (display name, `@handle`, avatar URL).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccountProfile {
    pub display_name: String,
    #[serde(default)]
    pub handle: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

/// Detected YouTube / YouTube Music subscription state from InnerTube responses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AccountSubscription {
    #[default]
    Unknown,
    Free,
    Premium,
}

/// User preference for how Senritsu determines YouTube Music Premium eligibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PremiumMode {
    #[default]
    Auto,
    ForceFree,
    ForcePremium,
}

impl PremiumMode {
    pub const ALL: [PremiumMode; 3] = [
        PremiumMode::Auto,
        PremiumMode::ForceFree,
        PremiumMode::ForcePremium,
    ];

    pub fn i18n_key(&self) -> &'static str {
        match self {
            PremiumMode::Auto => "settings.premium_mode.auto",
            PremiumMode::ForceFree => "settings.premium_mode.free",
            PremiumMode::ForcePremium => "settings.premium_mode.premium",
        }
    }

    pub fn effective_is_premium(self, detected: AccountSubscription, is_signed_in: bool) -> bool {
        if !is_signed_in {
            return false;
        }
        match self {
            PremiumMode::ForceFree => false,
            PremiumMode::ForcePremium => true,
            PremiumMode::Auto => detected == AccountSubscription::Premium,
        }
    }
}

/// Actual quality tier of a resolved YouTube Music audio stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StreamTier {
    Low,
    #[default]
    Standard,
    PremiumHigh,
}

impl StreamTier {
    pub fn i18n_key(&self) -> &'static str {
        match self {
            StreamTier::Low => "player.tier.low",
            StreamTier::Standard => "player.tier.standard",
            StreamTier::PremiumHigh => "player.tier.premium",
        }
    }
}

/// Explains why a requested Premium High stream gracefully fell back to a standard stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QualityFallbackReason {
    RequiresPremiumAccount,
    PremiumStreamBlocked,
    TrackHasNoPremiumFormat,
}

/// Backup playable stream candidate used for seamless 403/network fallback during playback.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamFallbackCandidate {
    pub url: String,
    pub mime_type: String,
    pub codec: String,
    pub bitrate_bps: u32,
    pub content_length: Option<u64>,
    pub user_agent: String,
    #[serde(default)]
    pub request_headers: Vec<(String, String)>,
    #[serde(default)]
    pub tier: StreamTier,
    #[serde(default)]
    pub itag: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioStream {
    pub video_id: String,
    pub url: String,
    pub mime_type: String,
    pub codec: String,
    pub bitrate_bps: u32,
    pub sample_rate: Option<u32>,
    pub content_length: Option<u64>,
    pub duration_ms: Option<u64>,
    /// User-Agent matching the InnerTube client identity that resolved this stream URL.
    pub user_agent: String,
    #[serde(default)]
    pub itag: Option<u32>,
    #[serde(default)]
    pub audio_quality: Option<String>,
    #[serde(default)]
    pub tier: StreamTier,
    #[serde(default)]
    pub client_name: String,
    #[serde(default)]
    pub client_version: String,
    #[serde(default)]
    pub request_headers: Vec<(String, String)>,
    #[serde(default)]
    pub fallback_reason: Option<QualityFallbackReason>,
    #[serde(default)]
    pub fallback_candidates: Vec<StreamFallbackCandidate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn cycle(self) -> Self {
        match self {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PlaybackState {
    pub current_track: Option<Track>,
    pub is_playing: bool,
    pub position: Duration,
    pub duration: Duration,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub stream_codec: Option<String>,
    pub stream_bitrate_kbps: Option<u32>,
    pub stream_tier: Option<StreamTier>,
    pub stream_client: Option<String>,
    pub quality_notice: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AuthState {
    #[default]
    Guest,
    Authenticating,
    SignedIn {
        account_label: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_is_premium_requires_signed_in_session() {
        assert!(!PremiumMode::ForcePremium.effective_is_premium(AccountSubscription::Premium, false));
        assert!(!PremiumMode::Auto.effective_is_premium(AccountSubscription::Premium, false));
        assert!(PremiumMode::ForcePremium.effective_is_premium(AccountSubscription::Free, true));
        assert!(!PremiumMode::ForceFree.effective_is_premium(AccountSubscription::Premium, true));
        assert!(PremiumMode::Auto.effective_is_premium(AccountSubscription::Premium, true));
        assert!(!PremiumMode::Auto.effective_is_premium(AccountSubscription::Free, true));
        assert!(!PremiumMode::Auto.effective_is_premium(AccountSubscription::Unknown, true));
    }
}
