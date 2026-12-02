use crate::cover_cache::{self, CoverCache};
use crate::icons::{Icon, icon};
use crate::style;
use crate::updater::{self, DownloadProgress, InstallKind, UpdateState};
use crate::views;
use iced::widget::scrollable::{AbsoluteOffset, RelativeOffset};
use iced::widget::{Id, button, canvas, column, container, progress_bar, row, space, stack, text};
use iced::{Alignment, Color, Element, Length, Size, Subscription, Task, Theme, keyboard};
use senritsu_audio::{
    AudioClock, AudioEngine, EngineStatus, HttpStreamSpec, OutputDeviceInfo, list_output_devices,
};
use senritsu_auth_helper::CredentialVault;
use senritsu_core::{
    AccountProfile, AccountSubscription, AppConfig, AudioQuality, AudioStream, AuthState,
    CollectionDetail, EqPreset, HomeFeed, HomeSection, I18n, Language, LibraryData, LyricLine,
    Lyrics, PlaybackEffect, PlaybackState, PlaylistPrivacy, PlaylistSummary, PremiumMode,
    QualityFallbackReason, RepeatMode, Rgb, SearchFilter, SearchResults, StreamTier, ThemeId,
    ThemePalette, Track, VisualizerMode, parse_autoeq_txt,
};
use senritsu_desktop::{
    DiscordPresence, MediaCommand, MediaControlsBridge, TrayBridge, TrayCommand,
};
use senritsu_innertube::client::MAX_CONTINUATION_PAGES;
use senritsu_innertube::{
    AuthCookies, InnerTubeClient, YtDlpSource, YtDlpStatus, detect_ytdlp_status,
    download_or_update_ytdlp,
};
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, info, warn};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Explore,
    Search,
    Library,
    CollectionDetail,
    Lyrics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryTab {
    Liked,
    Playlists,
    Subscriptions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Appearance,
    Audio,
    Equalizer,
    Account,
}

#[derive(Debug, Clone)]
pub enum PlaylistModal {
    Create {
        title: String,
        description: String,
        privacy: PlaylistPrivacy,
        submitting: bool,
    },
    ConfirmDelete {
        browse_id: String,
        title: String,
        submitting: bool,
    },
    AddToPlaylist {
        track: Track,
    },
}

#[derive(Debug, Clone)]
pub enum Message {
    // Navigation & Modals
    Navigate(Page),
    NavigateBack,
    SelectLibraryTab(LibraryTab),
    OpenSettings,
    OpenSettingsTab(SettingsTab),
    CloseSettings,
    SelectSettingsTab(SettingsTab),
    DismissBanner,
    AutoDismissBanner(u64),
    LibraryScrolled(AbsoluteOffset),
    CollectionScrolled(AbsoluteOffset),

    // Collection (Playlist / Album) Detail
    OpenCollection {
        browse_id: String,
        title: String,
        subtitle: String,
        thumbnail_url: Option<String>,
    },
    CollectionLoaded {
        load_id: u64,
        result: Result<(CollectionDetail, Option<String>), String>,
    },
    CollectionPageAppended {
        load_id: u64,
        result: Result<(Vec<Track>, Option<String>), String>,
    },

    // Cover Artwork Cache
    CoverLoaded {
        url: String,
        bytes: Option<Vec<u8>>,
    },

    // Search
    SearchQueryChanged(String),
    SearchFilterSelected(SearchFilter),
    SubmitSearch,
    SearchCompleted(Result<SearchResults, String>),

    // Feeds & Library
    RefreshHome,
    HomeLoaded(Result<HomeFeed, String>),
    ExploreLoaded(Result<HomeFeed, String>),
    LibraryLoaded {
        load_id: u64,
        result: Result<(LibraryData, Option<String>), String>,
    },
    LibraryLikedPageAppended {
        load_id: u64,
        result: Result<(Vec<Track>, Option<String>), String>,
    },

    // Playback & Queue
    PlayTrack(Track),
    PlayFromQueue {
        queue: Arc<[Track]>,
        index: usize,
    },
    StreamResolved {
        request_id: u64,
        track: Track,
        result: Result<Box<AudioStream>, String>,
    },
    LyricsLoaded(Option<Lyrics>),
    TogglePlayPause,
    NextTrack,
    PreviousTrack,
    SeekTo(f64),
    VolumeChanged(f32),
    ToggleShuffle,
    CycleRepeat,

    // Likes & Full Playlist Management (YouTube Music InnerTube sync)
    ToggleLikeTrack(Track),
    LikeActionCompleted {
        video_id: String,
        target_liked: bool,
        result: Result<(), String>,
    },
    OpenCreatePlaylistModal,
    CreatePlaylistTitleChanged(String),
    CreatePlaylistDescChanged(String),
    CreatePlaylistPrivacyChanged(PlaylistPrivacy),
    SubmitCreatePlaylist,
    PlaylistCreated {
        title: String,
        result: Result<String, String>,
    },
    RequestDeletePlaylist {
        browse_id: String,
        title: String,
    },
    ConfirmDeletePlaylist(String),
    PlaylistDeleted {
        browse_id: String,
        result: Result<(), String>,
    },
    OpenAddToPlaylistModal(Track),
    AddTrackToPlaylist {
        playlist_id: String,
        playlist_title: String,
        track: Track,
    },
    TrackAddedToPlaylist {
        playlist_title: String,
        result: Result<(), String>,
    },
    RemoveTrackFromPlaylist {
        index: usize,
    },
    TrackRemovedFromPlaylist {
        browse_id: String,
        index: usize,
        removed: Track,
        result: Result<(), String>,
    },
    MovePlaylistTrack {
        index: usize,
        delta: isize,
    },
    TrackMovedInPlaylist {
        browse_id: String,
        from: usize,
        to: usize,
        result: Result<(), String>,
    },
    ClosePlaylistModal,

    // Settings: i18n, Themes, Audio, Integrations
    SetLanguage(Language),
    SetTheme(ThemeId),
    ToggleAdaptiveAccent(bool),
    ToggleAnimeAtmosphere(bool),
    ToggleLyricsReading(bool),
    SetVisualizerMode(VisualizerMode),
    SetAudioQuality(AudioQuality),
    SetPremiumMode(PremiumMode),
    SetOutputDevice(String),
    ToggleEq(bool),
    SetEqBand(usize, f32),
    ResetEq,
    SetPlaybackEffect(PlaybackEffect),
    SetEffectSpeed(f32),
    SetCrossfadeSecs(u8),
    ImportAutoEqFile,
    AutoEqFilePicked(Result<Option<(String, String)>, String>),
    EqPresetNameChanged(String),
    SaveEqPreset,
    ApplyEqPreset(usize),
    DeleteEqPreset(usize),
    ToggleMute,
    ToggleMiniPlayer,
    MiniPlayerWindowReady {
        id: iced::window::Id,
        current_size: Size,
    },
    ToggleWindowVisible,
    FocusSearchShortcut,
    ToggleDiscordRpc(bool),
    ToggleMediaControls(bool),

    // Isolated One-Shot Login WebView Auth & Account Tier
    StartLoginFlow,
    LoginCompleted(Result<AuthCookies, String>),
    AccountProfileLoaded(Option<(AccountProfile, AccountSubscription)>),
    SubscriptionDetected(AccountSubscription),
    SignOut,

    // GitHub Releases Auto-Updater & Support
    CheckForUpdates,
    UpdateCheckCompleted(UpdateState),
    StartUpdateDownload,
    UpdateDownloadEvent(DownloadProgress),
    UpdateInstallCompleted(Result<(), String>),
    DismissUpdateBanner,
    OpenSupportUrl,

    // Event-driven AudioEngine status sync (zero idle full-window rebuilds)
    EngineStatusChanged,
    // Low-frequency sync ONLY for OS media keys and active synced lyrics highlighting
    PeriodicSync,

    // Deferred Windows SMTC initialization via real Win32 HWND after window creation
    WindowOpened(iced::window::Id),
    WindowHwndResolved(Option<isize>),

    // Cross-platform yt-dlp manager (startup auto-download & Settings manual update)
    YtDlpStatusLoaded(YtDlpStatus),
    UpdateYtDlp,
    YtDlpUpdateCompleted(Result<YtDlpStatus, String>),
    OutputDevicesLoaded(Vec<OutputDeviceInfo>),
}

#[derive(Clone)]
struct EngineWatchData {
    id: u64,
    clock: AudioClock,
}

impl Hash for EngineWatchData {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

fn watch_engine_status(
    data: &EngineWatchData,
) -> impl iced::futures::Stream<Item = Message> + use<> {
    let clock = data.clock.clone();
    iced::stream::channel(16, async move |mut tx| {
        let mut last_ver = clock.status_version();
        let mut interval = tokio::time::interval(Duration::from_millis(60));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            let cur = clock.status_version();
            if cur != last_ver {
                last_ver = cur;
                let _ = tx.try_send(Message::EngineStatusChanged);
            }
        }
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum QueueSource {
    Collection(String),
    LikedSongs,
}

#[derive(Debug, Clone)]
struct CandidateMeta {
    codec: String,
    bitrate_kbps: u32,
    tier: StreamTier,
}

pub struct SenritsuApp {
    pub config: AppConfig,
    pub i18n: I18n,
    pub page: Page,
    pub previous_page: Page,
    pub library_tab: LibraryTab,
    pub settings_open: bool,
    pub settings_tab: SettingsTab,

    pub auth_state: AuthState,
    pub account_profile: Option<AccountProfile>,
    pub subscription: AccountSubscription,
    pub status_banner: Option<String>,
    toast_seq: u64,
    pub library_liked_scroll_id: Id,
    pub library_playlists_scroll_id: Id,
    pub library_subs_scroll_id: Id,
    pub collection_scroll_id: Id,
    pub search_scroll_id: Id,
    library_scroll_offset: AbsoluteOffset,
    collection_scroll_offset: AbsoluteOffset,
    pub last_engine_status: EngineStatus,
    pub last_engine_generation: u64,
    pub active_engine_generation: u64,
    pub stream_request_id: u64,
    active_candidates: Vec<CandidateMeta>,
    active_candidate_applied: Option<usize>,

    pub home_feed: HomeFeed,
    pub explore_feed: HomeFeed,
    pub search_query: String,
    pub search_filter: SearchFilter,
    pub search_loading: bool,
    pub search_results: Option<SearchResults>,
    pub library: LibraryData,
    pub liked_video_ids: HashSet<String>,
    pub library_liked_loading_more: bool,
    library_load_id: u64,
    library_pages_loaded: usize,
    library_seen_tokens: HashSet<String>,
    pub collection_loading: bool,
    pub collection_loading_more: bool,
    collection_load_id: u64,
    collection_pages_loaded: usize,
    collection_seen_tokens: HashSet<String>,
    pub collection_detail: Option<CollectionDetail>,
    pub playlist_modal: Option<PlaylistModal>,

    pub playback: PlaybackState,
    pub queue: Vec<Track>,
    pub queue_index: usize,
    active_queue_source: Option<QueueSource>,
    pub lyrics: Option<Lyrics>,
    last_active_lyric_index: Option<usize>,
    pub adaptive_accent: Option<Rgb>,
    adaptive_accent_target: Option<Rgb>,
    pub cover_cache: CoverCache,
    pub eq_preset_name_input: String,
    pub mini_player: bool,
    saved_window_size: Option<Size>,
    window_minimized: bool,
    pre_mute_volume: f32,
    crossfade_triggered_gen: u64,

    pub output_devices: Vec<OutputDeviceInfo>,
    pub install_kind: InstallKind,
    pub update_state: UpdateState,
    pub update_banner_dismissed: bool,
    pub ytdlp_status: Option<YtDlpStatus>,
    pub ytdlp_updating: bool,
    pub ytdlp_error: Option<String>,
    pub innertube: InnerTubeClient,
    pub audio: AudioEngine,
    pub media_controls: MediaControlsBridge,
    pub discord: DiscordPresence,
    pub tray: TrayBridge,
    window_hwnd_queried: bool,
}

impl SenritsuApp {
    pub fn new() -> (Self, Task<Message>) {
        let config = AppConfig::load_or_default();
        let i18n = I18n::new(config.language);

        let saved_cookies = CredentialVault::load();
        let is_signed_in = saved_cookies
            .as_ref()
            .is_some_and(AuthCookies::is_authenticated);
        let (auth_state, initial_profile, cookies) = match saved_cookies {
            Some(c) if c.is_authenticated() => {
                let label = c
                    .account_label
                    .clone()
                    .unwrap_or_else(|| "YouTube Music".to_string());
                let cached_profile = if c.account_label.is_some()
                    || c.account_handle.is_some()
                    || c.account_avatar_url.is_some()
                {
                    Some(AccountProfile {
                        display_name: label.clone(),
                        handle: c.account_handle.clone(),
                        avatar_url: c.account_avatar_url.clone(),
                    })
                } else {
                    None
                };
                (AuthState::SignedIn { account_label: label }, cached_profile, c)
            }
            _ => (AuthState::Guest, None, AuthCookies::default()),
        };

        let innertube = InnerTubeClient::new(cookies, config.language.code(), "US");
        let audio = AudioEngine::spawn(
            config.volume,
            config.eq.clone(),
            config.playback_effect,
            config.effect_speed,
            config.crossfade_secs,
            config.visualizer_mode.is_enabled(),
            config.output_device.clone(),
        );
        // On Windows, souvlaki requires a real Win32 HWND which only exists after the iced
        // window is opened. Start disabled on Windows and lazily initialize via `WindowOpened`.
        #[cfg(target_os = "windows")]
        let media_controls = MediaControlsBridge::disabled();
        #[cfg(not(target_os = "windows"))]
        let media_controls = MediaControlsBridge::new(None);
        let discord = DiscordPresence::spawn(config.discord_rpc_enabled);
        let tray = TrayBridge::spawn();
        // Defer OS audio output device enumeration (WASAPI / PipeWire) to a background task
        // so first-window rendering is never blocked during startup.
        let output_devices = Vec::new();

        let seed_tracks = showcase_seed_tracks();
        let home_feed = HomeFeed {
            sections: vec![HomeSection {
                title: "Senritsu Quick Picks".to_string(),
                subtitle: Some("Curated Anime / Lo-Fi / Synthwave Showcase".to_string()),
                tracks: seed_tracks.clone(),
            }],
        };

        let playback = PlaybackState {
            volume: config.volume,
            ..Default::default()
        };

        let initial_subscription = innertube.detected_subscription();
        let install_kind = InstallKind::detect();

        let pre_mute_volume = playback.volume.max(0.5);
        let mut app = Self {
            config,
            i18n,
            page: Page::Home,
            previous_page: Page::Home,
            library_tab: LibraryTab::Liked,
            settings_open: false,
            settings_tab: SettingsTab::Appearance,
            auth_state,
            account_profile: initial_profile,
            subscription: initial_subscription,
            status_banner: None,
            toast_seq: 0,
            library_liked_scroll_id: Id::unique(),
            library_playlists_scroll_id: Id::unique(),
            library_subs_scroll_id: Id::unique(),
            collection_scroll_id: Id::unique(),
            search_scroll_id: Id::unique(),
            library_scroll_offset: AbsoluteOffset::default(),
            collection_scroll_offset: AbsoluteOffset::default(),
            last_engine_status: EngineStatus::Idle,
            last_engine_generation: 0,
            active_engine_generation: 0,
            stream_request_id: 0,
            active_candidates: Vec::new(),
            active_candidate_applied: None,
            home_feed,
            explore_feed: HomeFeed::default(),
            search_query: String::new(),
            search_filter: SearchFilter::All,
            search_loading: false,
            search_results: None,
            library: LibraryData::default(),
            liked_video_ids: HashSet::new(),
            library_liked_loading_more: false,
            library_load_id: 0,
            library_pages_loaded: 0,
            library_seen_tokens: HashSet::new(),
            collection_loading: false,
            collection_loading_more: false,
            collection_load_id: 0,
            collection_pages_loaded: 0,
            collection_seen_tokens: HashSet::new(),
            collection_detail: None,
            playlist_modal: None,
            playback,
            queue: seed_tracks,
            queue_index: 0,
            active_queue_source: None,
            lyrics: None,
            last_active_lyric_index: None,
            adaptive_accent: None,
            adaptive_accent_target: None,
            cover_cache: CoverCache::new(),
            eq_preset_name_input: String::new(),
            mini_player: false,
            saved_window_size: None,
            window_minimized: false,
            pre_mute_volume,
            crossfade_triggered_gen: 0,
            output_devices,
            install_kind,
            update_state: UpdateState::Checking,
            update_banner_dismissed: false,
            ytdlp_status: None,
            ytdlp_updating: false,
            ytdlp_error: None,
            innertube: innertube.clone(),
            audio,
            media_controls,
            discord,
            tray,
            window_hwnd_queried: !cfg!(target_os = "windows"),
        };

        if let Some(dir) = app.cover_cache.disk_dir() {
            tokio::task::spawn_blocking(move || cover_cache::prune_disk_cache(dir));
        }

        let seed_cover_task = app.fetch_covers_for_tracks(&app.queue.clone());
        let client_home = innertube.clone();
        let client_explore = innertube.clone();
        let startup_install_kind = app.install_kind;
        let mut startup_tasks = vec![
            seed_cover_task,
            Task::perform(
                async move {
                    updater::check_latest_release(updater::CURRENT_VERSION, startup_install_kind)
                        .await
                },
                Message::UpdateCheckCompleted,
            ),
            Task::perform(detect_ytdlp_status(), Message::YtDlpStatusLoaded),
            Task::perform(
                async {
                    tokio::task::spawn_blocking(list_output_devices)
                        .await
                        .unwrap_or_default()
                },
                Message::OutputDevicesLoaded,
            ),
            Task::perform(
                async move {
                    client_home
                        .fetch_home()
                        .await
                        .map_err(|e| e.to_string())
                },
                Message::HomeLoaded,
            ),
            Task::perform(
                async move {
                    client_explore
                        .fetch_explore()
                        .await
                        .map_err(|e| e.to_string())
                },
                Message::ExploreLoaded,
            ),
        ];

        #[cfg(target_os = "windows")]
        {
            startup_tasks.push(iced::window::oldest().then(|id_opt| match id_opt {
                Some(id) => Task::done(Message::WindowOpened(id)),
                None => Task::none(),
            }));
        }

        if is_signed_in {
            if let Some(avatar_url) = app
                .account_profile
                .as_ref()
                .and_then(|p| p.avatar_url.clone())
            {
                startup_tasks.push(app.fetch_covers(Some(avatar_url)));
            }
            let lib_task = app.trigger_library_load();
            let client_prof = innertube.clone();
            let client_sub = innertube;
            startup_tasks.push(lib_task);
            startup_tasks.push(Task::perform(
                async move { client_prof.fetch_account_profile().await },
                Message::AccountProfileLoaded,
            ));
            startup_tasks.push(Task::perform(
                async move { client_sub.fetch_account_subscription().await },
                Message::SubscriptionDetected,
            ));
        }

        (app, Task::batch(startup_tasks))
    }

    pub fn is_track_liked(&self, video_id: &str) -> bool {
        self.liked_video_ids.contains(video_id)
    }

    fn is_liked_songs_browse_id(browse_id: &str) -> bool {
        matches!(browse_id, "VLLM" | "LM" | "FEmusic_liked_videos")
    }

    pub fn effective_is_premium(&self) -> bool {
        self.config
            .premium_mode
            .effective_is_premium(self.subscription, self.innertube.is_authenticated())
    }

    /// Synchronizes `self.subscription` from `InnerTubeClient::detected_subscription()` without
    /// ever downgrading an already-confirmed `Premium` status, and persists newly confirmed
    /// `Premium` status in `CredentialVault`.
    fn sync_subscription_from_innertube(&mut self) {
        let detected = self.innertube.detected_subscription();
        if detected == AccountSubscription::Premium {
            let became_premium = self.subscription != AccountSubscription::Premium;
            self.subscription = AccountSubscription::Premium;
            if became_premium && let Some(auth) = self.innertube.auth_snapshot() {
                let _ = CredentialVault::save(&auth);
            }
        } else if self.subscription != AccountSubscription::Premium
            && detected != AccountSubscription::Unknown
        {
            self.subscription = detected;
        }
    }

    fn active_library_scroll_id(&self) -> Id {
        match self.library_tab {
            LibraryTab::Liked => self.library_liked_scroll_id.clone(),
            LibraryTab::Playlists => self.library_playlists_scroll_id.clone(),
            LibraryTab::Subscriptions => self.library_subs_scroll_id.clone(),
        }
    }

    /// Shows a non-intrusive floating toast notification that automatically dismisses after 3s.
    fn show_toast(&mut self, message: impl Into<String>) -> Task<Message> {
        self.status_banner = Some(message.into());
        self.toast_seq = self.toast_seq.wrapping_add(1);
        let seq = self.toast_seq;
        Task::perform(
            async move {
                tokio::time::sleep(Duration::from_secs(3)).await;
                seq
            },
            Message::AutoDismissBanner,
        )
    }

    /// Re-applies the saved pixel scroll offset for Library / Collection views when needed so
    /// clicking a track or action button never jumps the list back to `0.0`.
    fn preserve_list_scroll_task(&self) -> Task<Message> {
        match self.page {
            Page::Library if self.library_scroll_offset.y > 0.0 => {
                iced::widget::operation::scroll_to(
                    self.active_library_scroll_id(),
                    self.library_scroll_offset,
                )
            }
            Page::CollectionDetail if self.collection_scroll_offset.y > 0.0 => {
                iced::widget::operation::scroll_to(
                    self.collection_scroll_id.clone(),
                    self.collection_scroll_offset,
                )
            }
            _ => Task::none(),
        }
    }

    pub fn active_palette(&self) -> ThemePalette {
        let base = self.config.theme.palette();
        if self.config.adaptive_album_accent {
            base.with_adaptive_accent(self.adaptive_accent)
        } else {
            base
        }
    }

    pub fn title(&self) -> String {
        match &self.playback.current_track {
            Some(t) => format!("{} — {} | Senritsu (旋律)", t.title, t.artists_display()),
            None => "Senritsu (旋律) — Native YouTube Music".to_string(),
        }
    }

    pub fn theme(&self) -> Theme {
        style::iced_theme(self.active_palette())
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let engine_sub = Subscription::run_with(
            EngineWatchData {
                id: 1,
                clock: self.audio.clock(),
            },
            watch_engine_status,
        );

        let mut subs = vec![
            engine_sub,
            iced::time::every(Duration::from_millis(250)).map(|_| Message::PeriodicSync),
            iced::event::listen_with(|event, status, _window_id| {
                if status != iced::event::Status::Ignored {
                    return None;
                }
                if let iced::Event::Keyboard(keyboard::Event::KeyPressed {
                    key, modifiers, ..
                }) = event
                {
                    if modifiers.command() {
                        if let keyboard::Key::Character(ref ch) = key
                            && ch.eq_ignore_ascii_case("f")
                        {
                            return Some(Message::FocusSearchShortcut);
                        }
                        return None;
                    }
                    if modifiers.is_empty() {
                        match key {
                            keyboard::Key::Named(keyboard::key::Named::Space) => {
                                return Some(Message::TogglePlayPause);
                            }
                            keyboard::Key::Character(ref ch) if ch.eq_ignore_ascii_case("m") => {
                                return Some(Message::ToggleMute);
                            }
                            keyboard::Key::Character(ref ch) if ch.eq_ignore_ascii_case("l") => {
                                return Some(Message::Navigate(Page::Lyrics));
                            }
                            _ => {}
                        }
                    }
                }
                None
            }),
        ];

        if !self.window_hwnd_queried {
            subs.push(iced::window::open_events().map(Message::WindowOpened));
        }

        Subscription::batch(subs)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Navigate(page) => {
                if self.page != Page::CollectionDetail {
                    self.previous_page = self.page;
                }
                self.page = page;
                let cover_task = self.fetch_covers_for_page(page);
                if page == Page::Library && self.innertube.is_authenticated() {
                    let lib_task = self.trigger_library_load();
                    return Task::batch(vec![cover_task, lib_task]);
                }
                cover_task
            }
            Message::NavigateBack => {
                self.page = self.previous_page;
                self.fetch_covers_for_page(self.page)
            }
            Message::SelectLibraryTab(tab) => {
                if self.library_tab != tab {
                    self.library_tab = tab;
                    self.library_scroll_offset = AbsoluteOffset::default();
                    let reset_task = iced::widget::operation::scroll_to(
                        self.active_library_scroll_id(),
                        AbsoluteOffset { x: 0.0, y: 0.0 },
                    );
                    if tab == LibraryTab::Liked
                        && self.library.liked_songs.is_empty()
                        && !self.library_liked_loading_more
                        && self.innertube.is_authenticated()
                    {
                        let lib_task = self.trigger_library_load();
                        return Task::batch(vec![reset_task, lib_task]);
                    }
                    return reset_task;
                }
                Task::none()
            }
            Message::OpenSettings => {
                self.settings_open = true;
                self.sync_subscription_from_innertube();
                let mut tasks = vec![Task::perform(
                    async {
                        tokio::task::spawn_blocking(list_output_devices)
                            .await
                            .unwrap_or_default()
                    },
                    Message::OutputDevicesLoaded,
                )];
                if self.innertube.is_authenticated()
                    && self.subscription == AccountSubscription::Unknown
                {
                    let client_sub = self.innertube.clone();
                    tasks.push(Task::perform(
                        async move { client_sub.fetch_account_subscription().await },
                        Message::SubscriptionDetected,
                    ));
                }
                Task::batch(tasks)
            }
            Message::OpenSettingsTab(tab) => {
                self.settings_tab = tab;
                self.settings_open = true;
                self.sync_subscription_from_innertube();
                Task::perform(
                    async {
                        tokio::task::spawn_blocking(list_output_devices)
                            .await
                            .unwrap_or_default()
                    },
                    Message::OutputDevicesLoaded,
                )
            }
            Message::CloseSettings => {
                self.settings_open = false;
                Task::none()
            }
            Message::SelectSettingsTab(tab) => {
                self.settings_tab = tab;
                if tab == SettingsTab::Audio {
                    return Task::perform(
                        async {
                            tokio::task::spawn_blocking(list_output_devices)
                                .await
                                .unwrap_or_default()
                        },
                        Message::OutputDevicesLoaded,
                    );
                }
                Task::none()
            }
            Message::DismissBanner => {
                self.status_banner = None;
                self.playback.quality_notice = None;
                Task::none()
            }
            Message::AutoDismissBanner(seq) => {
                if self.toast_seq == seq {
                    self.status_banner = None;
                }
                Task::none()
            }
            Message::LibraryScrolled(offset) => {
                self.library_scroll_offset = offset;
                Task::none()
            }
            Message::CollectionScrolled(offset) => {
                self.collection_scroll_offset = offset;
                Task::none()
            }

            // Playlist / Album detail navigation (progressive continuation pagination)
            Message::OpenCollection {
                browse_id,
                title,
                subtitle,
                thumbnail_url,
            } => {
                if self.page != Page::CollectionDetail {
                    self.previous_page = self.page;
                }
                self.page = Page::CollectionDetail;
                let is_different_collection = self
                    .collection_detail
                    .as_ref()
                    .is_none_or(|prev| prev.browse_id != browse_id);
                let scroll_reset_task = if is_different_collection {
                    self.collection_scroll_offset = AbsoluteOffset::default();
                    iced::widget::operation::scroll_to(
                        self.collection_scroll_id.clone(),
                        AbsoluteOffset { x: 0.0, y: 0.0 },
                    )
                } else {
                    Task::none()
                };
                self.collection_load_id = self.collection_load_id.wrapping_add(1);
                let load_id = self.collection_load_id;
                self.collection_loading = true;
                self.collection_loading_more = false;
                self.collection_pages_loaded = 0;
                self.collection_seen_tokens.clear();
                let cover_task = self.fetch_covers(thumbnail_url.clone());

                // Share the already-loaded full Liked Songs cache with `VLLM` ("Beğendiğim müzikler")
                // so both views stay 100% in sync with zero duplicate fetching.
                if Self::is_liked_songs_browse_id(&browse_id)
                    && !self.library.liked_songs.is_empty()
                    && !self.library_liked_loading_more
                {
                    self.collection_loading = false;
                    self.collection_detail = Some(CollectionDetail {
                        browse_id,
                        title,
                        subtitle,
                        description: None,
                        thumbnail_url,
                        tracks: self.library.liked_songs.clone(),
                        related_albums: Vec::new(),
                        is_editable: false,
                    });
                    return Task::batch(vec![scroll_reset_task, cover_task]);
                }

                self.collection_detail = Some(CollectionDetail {
                    browse_id: browse_id.clone(),
                    title,
                    subtitle,
                    description: None,
                    thumbnail_url,
                    tracks: Vec::new(),
                    related_albums: Vec::new(),
                    is_editable: false,
                });
                let client = self.innertube.clone();
                let fetch_task = Task::perform(
                    async move {
                        let result = client
                            .fetch_collection_page(&browse_id)
                            .await
                            .map_err(|e| e.to_string());
                        (load_id, result)
                    },
                    |(load_id, result)| Message::CollectionLoaded { load_id, result },
                );
                Task::batch(vec![scroll_reset_task, cover_task, fetch_task])
            }
            Message::CollectionLoaded { load_id, result } => {
                if load_id != self.collection_load_id {
                    return Task::none();
                }
                self.collection_loading = false;
                match result {
                    Ok((mut detail, next_token)) => {
                        // Preserve clicked playlist title & cover if header didn't override them
                        if let Some(prev) = &self.collection_detail {
                            if detail.title == "Playlist" && !prev.title.is_empty() {
                                detail.title = prev.title.clone();
                            }
                            if detail.thumbnail_url.is_none() {
                                detail.thumbnail_url = prev.thumbnail_url.clone();
                            }
                        }
                        self.collection_pages_loaded = 1;
                        let mut urls: Vec<String> = detail.thumbnail_url.clone().into_iter().collect();
                        urls.extend(
                            detail
                                .tracks
                                .iter()
                                .filter_map(CoverCache::track_cover_url),
                        );
                        urls.extend(
                            detail
                                .related_albums
                                .iter()
                                .filter_map(|a| a.thumbnail_url.clone()),
                        );
                        let is_liked_collection = Self::is_liked_songs_browse_id(&detail.browse_id);
                        if is_liked_collection {
                            for t in &detail.tracks {
                                self.liked_video_ids.insert(t.video_id.clone());
                            }
                            if detail.tracks.len() >= self.library.liked_songs.len() {
                                self.library.liked_songs = detail.tracks.clone();
                            }
                        }
                        self.collection_detail = Some(detail);
                        let cover_task = self.fetch_covers(urls);

                        if let Some(token) = next_token
                            && self.collection_pages_loaded < MAX_CONTINUATION_PAGES
                            && self.collection_seen_tokens.insert(token.clone())
                        {
                            self.collection_loading_more = true;
                            let client = self.innertube.clone();
                            let cont_task = Task::perform(
                                async move {
                                    let res = client
                                        .fetch_browse_continuation(&token)
                                        .await
                                        .map_err(|e| e.to_string());
                                    (load_id, res)
                                },
                                |(load_id, result)| Message::CollectionPageAppended {
                                    load_id,
                                    result,
                                },
                            );
                            return Task::batch(vec![cover_task, cont_task]);
                        }
                        return cover_task;
                    }
                    Err(err) => {
                        warn!(%err, "Failed to load collection detail");
                        self.status_banner = Some(format!(
                            "{}: Çalma listesi yüklenemedi ({err})",
                            self.i18n.t("status.error_prefix")
                        ));
                    }
                }
                Task::none()
            }
            Message::CollectionPageAppended { load_id, result } => {
                if load_id != self.collection_load_id {
                    return Task::none();
                }
                match result {
                    Ok((mut more_tracks, next_token)) => {
                        self.collection_pages_loaded += 1;
                        let appended_empty = more_tracks.is_empty();
                        let mut cover_urls = Vec::new();
                        if let Some(detail) = self.collection_detail.as_mut() {
                            if detail.is_editable {
                                more_tracks.retain(|t| t.set_video_id.is_some());
                            }
                            // Inherit album title / header cover for album continuation pages
                            for track in &mut more_tracks {
                                if track.album.is_none() && detail.browse_id.starts_with("MPREb_") {
                                    track.album = Some(detail.title.clone());
                                }
                                if track.thumbnail_url.is_none() {
                                    track.thumbnail_url = detail.thumbnail_url.clone();
                                }
                            }
                            if detail.tracks.len() < 240 {
                                cover_urls.extend(
                                    more_tracks
                                        .iter()
                                        .take(240usize.saturating_sub(detail.tracks.len()))
                                        .filter_map(CoverCache::track_cover_url),
                                );
                            }
                            if self.active_queue_source
                                == Some(QueueSource::Collection(detail.browse_id.clone()))
                            {
                                self.queue.extend(more_tracks.iter().cloned());
                            }
                            let is_liked_collection =
                                Self::is_liked_songs_browse_id(&detail.browse_id);
                            if is_liked_collection {
                                for t in &more_tracks {
                                    self.liked_video_ids.insert(t.video_id.clone());
                                }
                            }
                            detail.tracks.extend(more_tracks);
                            if is_liked_collection
                                && detail.tracks.len() > self.library.liked_songs.len()
                            {
                                self.library.liked_songs = detail.tracks.clone();
                            }
                        }

                        let cover_task = self.fetch_covers(cover_urls);
                        if !appended_empty
                            && let Some(token) = next_token
                            && self.collection_pages_loaded < MAX_CONTINUATION_PAGES
                            && self.collection_seen_tokens.insert(token.clone())
                        {
                            let client = self.innertube.clone();
                            let cont_task = Task::perform(
                                async move {
                                    let res = client
                                        .fetch_browse_continuation(&token)
                                        .await
                                        .map_err(|e| e.to_string());
                                    (load_id, res)
                                },
                                |(load_id, result)| Message::CollectionPageAppended {
                                    load_id,
                                    result,
                                },
                            );
                            return Task::batch(vec![cover_task, cont_task]);
                        }
                        self.collection_loading_more = false;
                        cover_task
                    }
                    Err(err) => {
                        debug!(%err, "Collection continuation page stopped");
                        self.collection_loading_more = false;
                        Task::none()
                    }
                }
            }
            Message::CoverLoaded { url, bytes } => {
                self.cover_cache.finish_fetch(url.clone(), bytes);
                if self
                    .playback
                    .current_track
                    .as_ref()
                    .and_then(CoverCache::track_cover_url)
                    .as_deref()
                    == Some(url.as_str())
                    && let Some(dominant) = self.cover_cache.get_accent(&url)
                {
                    self.adaptive_accent_target = Some(dominant);
                    if self.adaptive_accent.is_none() {
                        self.adaptive_accent = Some(dominant);
                    }
                }
                Task::none()
            }

            Message::SearchQueryChanged(q) => {
                self.search_query = q;
                Task::none()
            }
            Message::SearchFilterSelected(filter) => {
                self.search_filter = filter;
                let scroll_reset = iced::widget::operation::scroll_to(
                    self.search_scroll_id.clone(),
                    AbsoluteOffset { x: 0.0, y: 0.0 },
                );
                if !self.search_query.trim().is_empty() {
                    let search_task = self.trigger_search();
                    return Task::batch(vec![scroll_reset, search_task]);
                }
                scroll_reset
            }
            Message::SubmitSearch => self.trigger_search(),
            Message::SearchCompleted(res) => {
                self.search_loading = false;
                match res {
                    Ok(results) => {
                        let urls: Vec<String> = results
                            .items
                            .iter()
                            .filter_map(|item| match item {
                                senritsu_core::SearchResultItem::Song(t) => {
                                    CoverCache::track_cover_url(t)
                                }
                                senritsu_core::SearchResultItem::Album(a) => {
                                    a.thumbnail_url.clone()
                                }
                                senritsu_core::SearchResultItem::Artist(a) => {
                                    a.thumbnail_url.clone()
                                }
                                senritsu_core::SearchResultItem::Playlist(p) => {
                                    p.thumbnail_url.clone()
                                }
                            })
                            .collect();
                        self.search_results = Some(results);
                        self.status_banner = None;
                        return self.fetch_covers(urls);
                    }
                    Err(err) => {
                        self.status_banner = Some(err);
                    }
                }
                Task::none()
            }

            Message::RefreshHome => {
                let client = self.innertube.clone();
                Task::perform(
                    async move { client.fetch_home().await.map_err(|e| e.to_string()) },
                    Message::HomeLoaded,
                )
            }
            Message::HomeLoaded(res) => {
                self.sync_subscription_from_innertube();
                if let Ok(feed) = res
                    && !feed.sections.is_empty()
                {
                    let cover_task = self.fetch_covers_for_feed(&feed);
                    self.home_feed = feed;
                    return cover_task;
                }
                Task::none()
            }
            Message::ExploreLoaded(res) => {
                if let Ok(feed) = res {
                    let cover_task = self.fetch_covers_for_feed(&feed);
                    self.explore_feed = feed;
                    return cover_task;
                }
                Task::none()
            }
            Message::LibraryLoaded { load_id, result } => {
                if load_id != self.library_load_id {
                    return Task::none();
                }
                self.sync_subscription_from_innertube();
                match result {
                    Ok((lib, next_liked_token)) => {
                        self.library_pages_loaded = 1;
                        let mut urls: Vec<String> = lib
                            .liked_songs
                            .iter()
                            .filter_map(CoverCache::track_cover_url)
                            .collect();
                        urls.extend(lib.playlists.iter().filter_map(|p| p.thumbnail_url.clone()));
                        urls.extend(
                            lib.subscriptions
                                .iter()
                                .filter_map(|a| a.thumbnail_url.clone()),
                        );
                        self.liked_video_ids = lib
                            .liked_songs
                            .iter()
                            .map(|t| t.video_id.clone())
                            .collect();
                        self.library = lib;
                        let cover_task = self.fetch_covers(urls);

                        if let Some(token) = next_liked_token
                            && self.library_pages_loaded < MAX_CONTINUATION_PAGES
                            && self.library_seen_tokens.insert(token.clone())
                        {
                            self.library_liked_loading_more = true;
                            let client = self.innertube.clone();
                            let cont_task = Task::perform(
                                async move {
                                    let res = client
                                        .fetch_browse_continuation(&token)
                                        .await
                                        .map_err(|e| e.to_string());
                                    (load_id, res)
                                },
                                |(load_id, result)| Message::LibraryLikedPageAppended {
                                    load_id,
                                    result,
                                },
                            );
                            return Task::batch(vec![cover_task, cont_task]);
                        }
                        self.library_liked_loading_more = false;
                        return cover_task;
                    }
                    Err(err) => {
                        self.library_liked_loading_more = false;
                        warn!(%err, "Failed to load user library");
                    }
                }
                Task::none()
            }
            Message::LibraryLikedPageAppended { load_id, result } => {
                if load_id != self.library_load_id {
                    return Task::none();
                }
                match result {
                    Ok((more_tracks, next_token)) => {
                        self.library_pages_loaded += 1;
                        let appended_empty = more_tracks.is_empty();
                        let mut cover_urls = Vec::new();
                        if self.library.liked_songs.len() < 240 {
                            cover_urls.extend(
                                more_tracks
                                    .iter()
                                    .take(240usize.saturating_sub(self.library.liked_songs.len()))
                                    .filter_map(CoverCache::track_cover_url),
                            );
                        }
                        let mut new_unique = Vec::with_capacity(more_tracks.len());
                        for t in more_tracks {
                            if self.liked_video_ids.insert(t.video_id.clone()) {
                                new_unique.push(t);
                            }
                        }
                        if self.active_queue_source == Some(QueueSource::LikedSongs) {
                            self.queue.extend(new_unique.iter().cloned());
                        }
                        self.library.liked_songs.extend(new_unique);
                        if let Some(detail) = self.collection_detail.as_mut()
                            && Self::is_liked_songs_browse_id(&detail.browse_id)
                        {
                            detail.tracks = self.library.liked_songs.clone();
                        }

                        let cover_task = self.fetch_covers(cover_urls);
                        if !appended_empty
                            && let Some(token) = next_token
                            && self.library_pages_loaded < MAX_CONTINUATION_PAGES
                            && self.library_seen_tokens.insert(token.clone())
                        {
                            let client = self.innertube.clone();
                            let cont_task = Task::perform(
                                async move {
                                    let res = client
                                        .fetch_browse_continuation(&token)
                                        .await
                                        .map_err(|e| e.to_string());
                                    (load_id, res)
                                },
                                |(load_id, result)| Message::LibraryLikedPageAppended {
                                    load_id,
                                    result,
                                },
                            );
                            return Task::batch(vec![cover_task, cont_task]);
                        }
                        self.library_liked_loading_more = false;
                        cover_task
                    }
                    Err(err) => {
                        debug!(%err, "Liked songs continuation page stopped");
                        self.library_liked_loading_more = false;
                        Task::none()
                    }
                }
            }

            Message::PlayTrack(track) => {
                self.active_queue_source = None;
                if let Some(pos) = self.queue.iter().position(|t| t.video_id == track.video_id) {
                    self.queue_index = pos;
                } else {
                    self.queue.push(track.clone());
                    self.queue_index = self.queue.len() - 1;
                }
                self.start_track_playback(track)
            }
            Message::PlayFromQueue { queue, index } => {
                if queue.is_empty() {
                    return Task::none();
                }
                self.active_queue_source = match self.page {
                    Page::CollectionDetail => self
                        .collection_detail
                        .as_ref()
                        .map(|d| QueueSource::Collection(d.browse_id.clone())),
                    Page::Library if self.library_tab == LibraryTab::Liked => {
                        Some(QueueSource::LikedSongs)
                    }
                    _ => None,
                };
                let clamped_idx = index.min(queue.len() - 1);
                let track = queue[clamped_idx].clone();
                self.queue = queue.to_vec();
                self.queue_index = clamped_idx;
                self.start_track_playback(track)
            }
            Message::StreamResolved {
                request_id,
                track,
                result,
            } => {
                self.sync_subscription_from_innertube();
                // Ignore stale or superseded resolves if the user already switched or re-triggered playback
                if request_id != self.stream_request_id
                    || self
                        .playback
                        .current_track
                        .as_ref()
                        .map(|t| t.video_id.as_str())
                        != Some(track.video_id.as_str())
                {
                    return Task::none();
                }

                match result {
                    Ok(stream) => {
                        self.begin_resolved_stream(track, *stream);
                        Task::none()
                    }
                    Err(err) => {
                        warn!(%err, video_id = %track.video_id, "Audio stream resolution failed");
                        self.playback.is_playing = false;
                        self.playback.quality_notice = None;
                        self.status_banner = Some(format!(
                            "{}: {err}",
                            self.i18n.t("status.error_prefix")
                        ));
                        Task::none()
                    }
                }
            }
            Message::LyricsLoaded(lyrics) => {
                self.last_active_lyric_index = None;
                self.lyrics = lyrics.or_else(|| {
                    self.playback.current_track.as_ref().map(|t| Lyrics {
                        synced: false,
                        source: Some("Senritsu".into()),
                        lines: vec![
                            LyricLine::new(
                                None,
                                format!("♪ {} — {}", t.title, t.artists_display()),
                            ),
                            LyricLine::new(None, self.i18n.t("lyrics.unavailable").to_string()),
                        ],
                    })
                });
                Task::none()
            }
            Message::TogglePlayPause => {
                if self.playback.current_track.is_none() && !self.queue.is_empty() {
                    let track = self.queue[self.queue_index.min(self.queue.len() - 1)].clone();
                    return self.start_track_playback(track);
                }
                if self.playback.is_playing {
                    self.audio.pause();
                    self.playback.is_playing = false;
                } else {
                    self.audio.resume();
                    self.playback.is_playing = true;
                }
                if let Some(track) = &self.playback.current_track {
                    let clock = self.audio.clock();
                    let pos_secs = clock.position_secs();
                    let dur_secs = clock
                        .duration_secs()
                        .max(self.playback.duration.as_secs_f64());
                    self.discord
                        .update_track(track, self.playback.is_playing, pos_secs, dur_secs);
                    if self.config.media_controls_enabled {
                        self.media_controls.update_playback(
                            self.playback.is_playing,
                            Duration::from_secs_f64(pos_secs),
                        );
                    }
                }
                Task::none()
            }
            Message::NextTrack => {
                if !self.queue.is_empty() {
                    self.queue_index = (self.queue_index + 1) % self.queue.len();
                    let next = self.queue[self.queue_index].clone();
                    return self.start_track_playback(next);
                }
                Task::none()
            }
            Message::PreviousTrack => {
                if !self.queue.is_empty() {
                    self.queue_index = if self.queue_index == 0 {
                        self.queue.len() - 1
                    } else {
                        self.queue_index - 1
                    };
                    let prev = self.queue[self.queue_index].clone();
                    return self.start_track_playback(prev);
                }
                Task::none()
            }
            Message::SeekTo(secs) => {
                let dur_secs = self
                    .audio
                    .clock()
                    .duration_secs()
                    .max(self.playback.duration.as_secs_f64())
                    .max(1.0);
                let clamped = secs.clamp(0.0, dur_secs);
                self.playback.position = Duration::from_secs_f64(clamped);
                self.audio.seek(clamped);
                if let Some(track) = &self.playback.current_track {
                    self.discord
                        .update_track(track, self.playback.is_playing, clamped, dur_secs);
                }
                Task::none()
            }
            Message::VolumeChanged(v) => {
                self.config.volume = v.clamp(0.0, 1.0);
                self.playback.volume = self.config.volume;
                self.audio.set_volume(self.config.volume);
                let _ = self.config.save();
                Task::none()
            }
            Message::ToggleShuffle => {
                self.playback.shuffle = !self.playback.shuffle;
                Task::none()
            }
            Message::CycleRepeat => {
                self.playback.repeat = self.playback.repeat.cycle();
                Task::none()
            }

            // Likes & Full Playlist Management
            Message::ToggleLikeTrack(track) => {
                if !self.innertube.is_authenticated() {
                    let msg = self.i18n.t("playlist.auth_required_like").to_string();
                    return self.show_toast(msg);
                }
                let currently_liked = self.liked_video_ids.contains(&track.video_id);
                let target_liked = !currently_liked;
                if target_liked {
                    self.liked_video_ids.insert(track.video_id.clone());
                    if !self
                        .library
                        .liked_songs
                        .iter()
                        .any(|t| t.video_id == track.video_id)
                    {
                        self.library.liked_songs.insert(0, track.clone());
                    }
                    if let Some(detail) = self.collection_detail.as_mut()
                        && Self::is_liked_songs_browse_id(&detail.browse_id)
                        && !detail.tracks.iter().any(|t| t.video_id == track.video_id)
                    {
                        detail.tracks.insert(0, track.clone());
                    }
                } else {
                    self.liked_video_ids.remove(&track.video_id);
                    self.library
                        .liked_songs
                        .retain(|t| t.video_id != track.video_id);
                    if let Some(detail) = self.collection_detail.as_mut()
                        && Self::is_liked_songs_browse_id(&detail.browse_id)
                    {
                        detail.tracks.retain(|t| t.video_id != track.video_id);
                    }
                }

                let scroll_task = self.preserve_list_scroll_task();
                let client = self.innertube.clone();
                let video_id = track.video_id;
                let api_task = Task::perform(
                    async move {
                        let res = if target_liked {
                            client.like_track(&video_id).await
                        } else {
                            client.unlike_track(&video_id).await
                        }
                        .map_err(|e| e.to_string());
                        (video_id, target_liked, res)
                    },
                    |(video_id, target_liked, result)| Message::LikeActionCompleted {
                        video_id,
                        target_liked,
                        result,
                    },
                );
                Task::batch(vec![scroll_task, api_task])
            }
            Message::LikeActionCompleted {
                video_id,
                target_liked,
                result,
            } => {
                if let Err(err) = result {
                    // Revert optimistic toggle on failure
                    if target_liked {
                        self.liked_video_ids.remove(&video_id);
                        self.library.liked_songs.retain(|t| t.video_id != video_id);
                    } else {
                        self.liked_video_ids.insert(video_id);
                    }
                    self.status_banner = Some(format!(
                        "{}: Beğeni güncellenemedi ({err})",
                        self.i18n.t("status.error_prefix")
                    ));
                }
                Task::none()
            }
            Message::OpenCreatePlaylistModal => {
                if !self.innertube.is_authenticated() {
                    self.status_banner =
                        Some(self.i18n.t("playlist.auth_required_create").to_string());
                    return Task::none();
                }
                self.playlist_modal = Some(PlaylistModal::Create {
                    title: String::new(),
                    description: String::new(),
                    privacy: PlaylistPrivacy::Private,
                    submitting: false,
                });
                Task::none()
            }
            Message::CreatePlaylistTitleChanged(val) => {
                if let Some(PlaylistModal::Create { title, .. }) = &mut self.playlist_modal {
                    *title = val;
                }
                Task::none()
            }
            Message::CreatePlaylistDescChanged(val) => {
                if let Some(PlaylistModal::Create { description, .. }) = &mut self.playlist_modal {
                    *description = val;
                }
                Task::none()
            }
            Message::CreatePlaylistPrivacyChanged(p) => {
                if let Some(PlaylistModal::Create { privacy, .. }) = &mut self.playlist_modal {
                    *privacy = p;
                }
                Task::none()
            }
            Message::SubmitCreatePlaylist => {
                let Some(PlaylistModal::Create {
                    title,
                    description,
                    privacy,
                    submitting,
                }) = &mut self.playlist_modal
                else {
                    return Task::none();
                };
                let trimmed_title = title.trim().to_string();
                if trimmed_title.is_empty() || *submitting {
                    return Task::none();
                }
                *submitting = true;
                let desc = description.trim().to_string();
                let priv_status = *privacy;
                let client = self.innertube.clone();
                let title_ret = trimmed_title.clone();
                Task::perform(
                    async move {
                        let res = client
                            .create_playlist(&trimmed_title, &desc, priv_status)
                            .await
                            .map_err(|e| e.to_string());
                        (title_ret, res)
                    },
                    |(title, result)| Message::PlaylistCreated { title, result },
                )
            }
            Message::PlaylistCreated { title, result } => {
                match result {
                    Ok(playlist_id) => {
                        let browse_id = if playlist_id.starts_with("VL") {
                            playlist_id
                        } else {
                            format!("VL{playlist_id}")
                        };
                        self.library.playlists.insert(
                            0,
                            PlaylistSummary {
                                browse_id,
                                title: title.clone(),
                                subtitle: "Çalma listesi".to_string(),
                                track_count: Some(0),
                                thumbnail_url: None,
                                is_owned: true,
                            },
                        );
                        self.playlist_modal = None;
                        let msg = format!("\"{title}\" {}", self.i18n.t("playlist.created_notice"));
                        let toast_task = self.show_toast(msg);
                        let lib_task = self.trigger_library_load();
                        return Task::batch(vec![toast_task, lib_task]);
                    }
                    Err(err) => {
                        if let Some(PlaylistModal::Create { submitting, .. }) =
                            &mut self.playlist_modal
                        {
                            *submitting = false;
                        }
                        self.status_banner = Some(format!(
                            "{}: Çalma listesi oluşturulamadı ({err})",
                            self.i18n.t("status.error_prefix")
                        ));
                    }
                }
                Task::none()
            }
            Message::RequestDeletePlaylist { browse_id, title } => {
                if !self.innertube.is_authenticated() {
                    return Task::none();
                }
                self.playlist_modal = Some(PlaylistModal::ConfirmDelete {
                    browse_id,
                    title,
                    submitting: false,
                });
                Task::none()
            }
            Message::ConfirmDeletePlaylist(browse_id) => {
                if let Some(PlaylistModal::ConfirmDelete { submitting, .. }) =
                    &mut self.playlist_modal
                {
                    if *submitting {
                        return Task::none();
                    }
                    *submitting = true;
                }
                let client = self.innertube.clone();
                let bid = browse_id.clone();
                Task::perform(
                    async move {
                        let res = client
                            .delete_playlist(&bid)
                            .await
                            .map_err(|e| e.to_string());
                        (bid, res)
                    },
                    |(browse_id, result)| Message::PlaylistDeleted { browse_id, result },
                )
            }
            Message::PlaylistDeleted { browse_id, result } => {
                self.playlist_modal = None;
                match result {
                    Ok(()) => {
                        self.library.playlists.retain(|p| p.browse_id != browse_id);
                        if self
                            .collection_detail
                            .as_ref()
                            .is_some_and(|d| d.browse_id == browse_id)
                        {
                            self.collection_detail = None;
                            self.page = Page::Library;
                        }
                        let msg = self.i18n.t("playlist.deleted_notice").to_string();
                        return self.show_toast(msg);
                    }
                    Err(err) => {
                        self.status_banner = Some(format!(
                            "{}: Çalma listesi silinemedi ({err})",
                            self.i18n.t("status.error_prefix")
                        ));
                    }
                }
                Task::none()
            }
            Message::OpenAddToPlaylistModal(track) => {
                if !self.innertube.is_authenticated() {
                    let msg = self.i18n.t("playlist.auth_required_add").to_string();
                    return self.show_toast(msg);
                }
                self.playlist_modal = Some(PlaylistModal::AddToPlaylist { track });
                let scroll_task = self.preserve_list_scroll_task();
                if self.library.playlists.is_empty() {
                    let lib_task = self.trigger_library_load();
                    return Task::batch(vec![scroll_task, lib_task]);
                }
                scroll_task
            }
            Message::AddTrackToPlaylist {
                playlist_id,
                playlist_title,
                track,
            } => {
                self.playlist_modal = None;
                let client = self.innertube.clone();
                let video_id = track.video_id;
                Task::perform(
                    async move {
                        let res = client
                            .add_track_to_playlist(&playlist_id, &video_id)
                            .await
                            .map_err(|e| e.to_string());
                        (playlist_title, res)
                    },
                    |(playlist_title, result)| Message::TrackAddedToPlaylist {
                        playlist_title,
                        result,
                    },
                )
            }
            Message::TrackAddedToPlaylist {
                playlist_title,
                result,
            } => {
                match result {
                    Ok(()) => {
                        let msg = format!(
                            "{} \"{playlist_title}\"",
                            self.i18n.t("playlist.added_notice")
                        );
                        return self.show_toast(msg);
                    }
                    Err(err) => {
                        self.status_banner = Some(format!(
                            "{}: Listeye eklenemedi ({err})",
                            self.i18n.t("status.error_prefix")
                        ));
                    }
                }
                Task::none()
            }
            Message::RemoveTrackFromPlaylist { index } => {
                let Some(detail) = self.collection_detail.as_mut() else {
                    return Task::none();
                };
                if index >= detail.tracks.len() {
                    return Task::none();
                }
                let Some(set_video_id) = detail.tracks[index].set_video_id.clone() else {
                    self.status_banner = Some(
                        "Bu parça için setVideoId bulunamadığından listeden çıkarılamadı."
                            .to_string(),
                    );
                    return Task::none();
                };
                let removed = detail.tracks.remove(index);
                let browse_id = detail.browse_id.clone();
                let video_id = removed.video_id.clone();
                let client = self.innertube.clone();
                Task::perform(
                    async move {
                        let res = client
                            .remove_track_from_playlist(&browse_id, &video_id, &set_video_id)
                            .await
                            .map_err(|e| e.to_string());
                        (browse_id, index, removed, res)
                    },
                    |(browse_id, index, removed, result)| Message::TrackRemovedFromPlaylist {
                        browse_id,
                        index,
                        removed,
                        result,
                    },
                )
            }
            Message::TrackRemovedFromPlaylist {
                browse_id,
                index,
                removed,
                result,
            } => {
                if let Err(err) = result {
                    // Roll back removal on API failure
                    if let Some(detail) = self.collection_detail.as_mut()
                        && detail.browse_id == browse_id
                    {
                        let pos = index.min(detail.tracks.len());
                        detail.tracks.insert(pos, removed);
                    }
                    self.status_banner = Some(format!(
                        "{}: Parça listeden çıkarılamadı ({err})",
                        self.i18n.t("status.error_prefix")
                    ));
                }
                Task::none()
            }
            Message::MovePlaylistTrack { index, delta } => {
                let Some(detail) = self.collection_detail.as_mut() else {
                    return Task::none();
                };
                let target_isize = index as isize + delta;
                if index >= detail.tracks.len()
                    || target_isize < 0
                    || target_isize as usize >= detail.tracks.len()
                {
                    return Task::none();
                }
                let target = target_isize as usize;
                let Some(moved_set_id) = detail.tracks[index].set_video_id.clone() else {
                    return Task::none();
                };

                // Optimistically reorder locally
                let item = detail.tracks.remove(index);
                detail.tracks.insert(target, item);

                // In InnerTube `ACTION_MOVE_VIDEO_BEFORE`, `movedSetVideoIdSuccessor` is the item
                // immediately AFTER the track's new position (or `None` when moved to the very end).
                let successor_set_id = detail
                    .tracks
                    .get(target + 1)
                    .and_then(|t| t.set_video_id.clone());

                let browse_id = detail.browse_id.clone();
                if self.active_queue_source == Some(QueueSource::Collection(browse_id.clone())) {
                    self.queue = detail.tracks.clone();
                }

                let client = self.innertube.clone();
                Task::perform(
                    async move {
                        let res = client
                            .move_track_before_in_playlist(
                                &browse_id,
                                &moved_set_id,
                                successor_set_id.as_deref(),
                            )
                            .await
                            .map_err(|e| e.to_string());
                        (browse_id, index, target, res)
                    },
                    |(browse_id, from, to, result)| Message::TrackMovedInPlaylist {
                        browse_id,
                        from,
                        to,
                        result,
                    },
                )
            }
            Message::TrackMovedInPlaylist {
                browse_id,
                from,
                to,
                result,
            } => {
                if let Err(err) = result {
                    // Revert swap on failure
                    if let Some(detail) = self.collection_detail.as_mut()
                        && detail.browse_id == browse_id
                        && to < detail.tracks.len()
                    {
                        let item = detail.tracks.remove(to);
                        let restore_idx = from.min(detail.tracks.len());
                        detail.tracks.insert(restore_idx, item);
                    }
                    self.status_banner = Some(format!(
                        "{}: Sıralama kaydedilemedi ({err})",
                        self.i18n.t("status.error_prefix")
                    ));
                }
                Task::none()
            }
            Message::ClosePlaylistModal => {
                self.playlist_modal = None;
                self.preserve_list_scroll_task()
            }

            // Settings
            Message::SetLanguage(lang) => {
                self.config.language = lang;
                self.i18n.set_language(lang);
                self.innertube.set_locale(lang.code());
                let _ = self.config.save();
                Task::none()
            }
            Message::SetTheme(theme) => {
                self.config.theme = theme;
                let _ = self.config.save();
                Task::none()
            }
            Message::ToggleAdaptiveAccent(flag) => {
                self.config.adaptive_album_accent = flag;
                let _ = self.config.save();
                Task::none()
            }
            Message::ToggleAnimeAtmosphere(flag) => {
                self.config.anime_atmosphere_enabled = flag;
                let _ = self.config.save();
                Task::none()
            }
            Message::ToggleLyricsReading(flag) => {
                self.config.show_lyrics_reading = flag;
                self.last_active_lyric_index = None;
                let _ = self.config.save();
                Task::none()
            }
            Message::SetVisualizerMode(mode) => {
                self.config.visualizer_mode = mode;
                self.audio.set_visualizer_enabled(mode.is_enabled());
                let _ = self.config.save();
                Task::none()
            }
            Message::SetAudioQuality(quality) => {
                self.config.audio_quality = quality;
                let _ = self.config.save();
                // Invalidate old 129k cached stream URLs & prefetch buffer so new quality applies immediately
                self.innertube.clear_stream_cache();
                self.audio.clear_prefetch();
                if quality == AudioQuality::High
                    && (!self.innertube.is_authenticated()
                        || self.config.premium_mode == PremiumMode::ForceFree)
                {
                    self.status_banner = Some(format!(
                        "{}: {}",
                        self.i18n.t("status.info_prefix"),
                        self.i18n.t("settings.premium_quality_note")
                    ));
                } else if self.playback.quality_notice.is_none()
                    && self
                        .status_banner
                        .as_deref()
                        .is_some_and(|b| b.contains(self.i18n.t("settings.premium_quality_note")))
                {
                    self.status_banner = None;
                }
                Task::none()
            }
            Message::SetPremiumMode(mode) => {
                self.config.premium_mode = mode;
                let _ = self.config.save();
                self.innertube.clear_stream_cache();
                self.audio.clear_prefetch();
                Task::none()
            }
            Message::SetOutputDevice(name) => {
                let selected = if name == self.i18n.t("settings.system_default") {
                    None
                } else {
                    Some(name)
                };
                self.config.output_device = selected.clone();
                self.audio.set_output_device(selected);
                let _ = self.config.save();
                Task::none()
            }
            Message::ToggleEq(enabled) => {
                self.config.eq.enabled = enabled;
                self.audio.set_eq(self.config.eq.clone());
                let _ = self.config.save();
                Task::none()
            }
            Message::SetEqBand(idx, gain_db) => {
                if let Some(band) = self.config.eq.bands.get_mut(idx) {
                    band.gain_db = gain_db.clamp(-12.0, 12.0);
                    self.audio.set_eq(self.config.eq.clone());
                    let _ = self.config.save();
                }
                Task::none()
            }
            Message::ResetEq => {
                self.config.eq.reset();
                self.audio.set_eq(self.config.eq.clone());
                let _ = self.config.save();
                Task::none()
            }
            Message::SetPlaybackEffect(effect) => {
                self.config.playback_effect = effect;
                self.config.effect_speed = effect.speed_ratio() as f32;
                self.audio.set_effect(effect);
                self.audio.set_effect_speed(self.config.effect_speed);
                let _ = self.config.save();
                Task::none()
            }
            Message::SetEffectSpeed(speed) => {
                let clamped = speed.clamp(0.75, 1.35);
                self.config.effect_speed = clamped;
                self.audio.set_effect_speed(clamped);
                let _ = self.config.save();
                Task::none()
            }
            Message::SetCrossfadeSecs(secs) => {
                let clamped = secs.min(8);
                self.config.crossfade_secs = clamped;
                self.audio.set_crossfade_secs(clamped);
                let _ = self.config.save();
                Task::none()
            }
            Message::ImportAutoEqFile => Task::perform(
                async {
                    tokio::task::spawn_blocking(pick_autoeq_txt_file)
                        .await
                        .map_err(|e| format!("Dosya seçici hatası: {e}"))?
                },
                Message::AutoEqFilePicked,
            ),
            Message::AutoEqFilePicked(res) => match res {
                Ok(Some((file_name, contents))) => match parse_autoeq_txt(&contents) {
                    Ok(parsed) => {
                        self.config.eq.enabled = true;
                        for (band, gain) in self
                            .config
                            .eq
                            .bands
                            .iter_mut()
                            .zip(parsed.bands_db.iter())
                        {
                            band.gain_db = *gain;
                        }
                        self.audio.set_eq(self.config.eq.clone());
                        if self.eq_preset_name_input.trim().is_empty() {
                            self.eq_preset_name_input = file_name
                                .trim_end_matches(".txt")
                                .trim_end_matches(".TXT")
                                .to_string();
                        }
                        let _ = self.config.save();
                        self.show_toast(format!(
                            "{}: {file_name}",
                            self.i18n.t("settings.eq_autoeq_imported")
                        ))
                    }
                    Err(err) => self.show_toast(format!(
                        "{}: {err}",
                        self.i18n.t("status.error_prefix")
                    )),
                },
                Ok(None) => Task::none(),
                Err(err) => self.show_toast(format!(
                    "{}: {err}",
                    self.i18n.t("status.error_prefix")
                )),
            },
            Message::EqPresetNameChanged(name) => {
                self.eq_preset_name_input = name;
                Task::none()
            }
            Message::SaveEqPreset => {
                let name = self.eq_preset_name_input.trim().to_string();
                if name.is_empty() {
                    return Task::none();
                }
                let bands_db = std::array::from_fn(|i| self.config.eq.bands[i].gain_db);
                if let Some(existing) = self.config.eq_presets.iter_mut().find(|p| p.name == name) {
                    existing.bands_db = bands_db;
                } else {
                    self.config.eq_presets.push(EqPreset {
                        name: name.clone(),
                        bands_db,
                    });
                }
                self.eq_preset_name_input.clear();
                let _ = self.config.save();
                self.show_toast(format!("{}: {name}", self.i18n.t("settings.eq_preset_saved")))
            }
            Message::ApplyEqPreset(idx) => {
                if let Some(preset) = self.config.eq_presets.get(idx).cloned() {
                    self.config.eq.enabled = true;
                    for (band, gain) in self.config.eq.bands.iter_mut().zip(preset.bands_db.iter()) {
                        band.gain_db = *gain;
                    }
                    self.audio.set_eq(self.config.eq.clone());
                    let _ = self.config.save();
                }
                Task::none()
            }
            Message::DeleteEqPreset(idx) => {
                if idx < self.config.eq_presets.len() {
                    self.config.eq_presets.remove(idx);
                    let _ = self.config.save();
                }
                Task::none()
            }
            Message::ToggleMute => {
                if self.playback.volume > 0.001 {
                    self.pre_mute_volume = self.playback.volume;
                    self.playback.volume = 0.0;
                } else {
                    self.playback.volume = self.pre_mute_volume.clamp(0.15, 1.0);
                }
                self.config.volume = self.playback.volume;
                self.audio.set_volume(self.playback.volume);
                let _ = self.config.save();
                Task::none()
            }
            Message::ToggleMiniPlayer => {
                if !self.mini_player {
                    // Entering Mini-Player: capture current window size first so we can restore it on exit
                    self.mini_player = true;
                    self.settings_open = false;
                    self.playlist_modal = None;
                    return iced::window::oldest().then(|id_opt| match id_opt {
                        Some(id) => iced::window::size(id).map(move |current_size| {
                            Message::MiniPlayerWindowReady { id, current_size }
                        }),
                        None => Task::none(),
                    });
                }

                // Exiting Mini-Player: restore default min_size and previous window size
                self.mini_player = false;
                let restore_size = self
                    .saved_window_size
                    .filter(|s| s.width >= 940.0 && s.height >= 620.0)
                    .unwrap_or(Size::new(1220.0, 800.0));
                iced::window::oldest().then(move |id_opt| match id_opt {
                    Some(id) => Task::batch([
                        iced::window::set_mode(id, iced::window::Mode::Windowed),
                        iced::window::set_min_size(id, Some(Size::new(940.0, 620.0))),
                        iced::window::resize(id, restore_size),
                    ]),
                    None => Task::none(),
                })
            }
            Message::MiniPlayerWindowReady { id, current_size } => {
                if !self.mini_player {
                    return Task::none();
                }
                if current_size.width >= 940.0 && current_size.height >= 620.0 {
                    self.saved_window_size = Some(current_size);
                }
                // Unmaximize & leave fullscreen BEFORE lowering min_size and resizing (KDE Wayland)
                Task::batch([
                    iced::window::maximize(id, false),
                    iced::window::set_mode(id, iced::window::Mode::Windowed),
                    iced::window::set_min_size(id, Some(Size::new(420.0, 110.0))),
                    iced::window::resize(
                        id,
                        Size::new(
                            views::mini_player::MINI_PLAYER_WIDTH,
                            views::mini_player::MINI_PLAYER_HEIGHT,
                        ),
                    ),
                ])
            }
            Message::ToggleWindowVisible => {
                self.window_minimized = !self.window_minimized;
                let minimize = self.window_minimized;
                iced::window::oldest().then(move |id_opt| match id_opt {
                    Some(id) => {
                        if minimize {
                            iced::window::minimize(id, true)
                        } else {
                            Task::batch([
                                iced::window::minimize(id, false),
                                iced::window::gain_focus(id),
                            ])
                        }
                    }
                    None => Task::none(),
                })
            }
            Message::FocusSearchShortcut => {
                self.settings_open = false;
                self.playlist_modal = None;
                let restore_task = if self.mini_player {
                    self.update(Message::ToggleMiniPlayer)
                } else {
                    Task::none()
                };
                if self.page != Page::CollectionDetail {
                    self.previous_page = self.page;
                }
                self.page = Page::Search;
                Task::batch([
                    restore_task,
                    iced::widget::operation::focus(views::search::search_input_id()),
                ])
            }
            Message::ToggleDiscordRpc(flag) => {
                self.config.discord_rpc_enabled = flag;
                self.discord.set_enabled(flag);
                if flag && let Some(track) = &self.playback.current_track {
                    let clock = self.audio.clock();
                    let pos_secs = clock.position_secs();
                    let dur_secs = clock
                        .duration_secs()
                        .max(self.playback.duration.as_secs_f64());
                    self.discord
                        .update_track(track, self.playback.is_playing, pos_secs, dur_secs);
                }
                let _ = self.config.save();
                Task::none()
            }
            Message::ToggleMediaControls(flag) => {
                self.config.media_controls_enabled = flag;
                let _ = self.config.save();
                Task::none()
            }
            Message::WindowOpened(id) => {
                if self.window_hwnd_queried || self.media_controls.is_initialized() {
                    return Task::none();
                }
                self.window_hwnd_queried = true;
                iced::window::run(id, |window| {
                    use iced::window::raw_window_handle::RawWindowHandle;
                    match window.window_handle() {
                        Ok(handle) => match handle.as_raw() {
                            RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
                            _ => None,
                        },
                        Err(_) => None,
                    }
                })
                .map(Message::WindowHwndResolved)
            }
            Message::WindowHwndResolved(hwnd_opt) => {
                if let Some(raw_hwnd) = hwnd_opt
                    && raw_hwnd != 0
                {
                    self.media_controls
                        .init_with_hwnd(raw_hwnd as *mut std::ffi::c_void);
                    if self.config.media_controls_enabled
                        && self.media_controls.is_initialized()
                        && let Some(track) = &self.playback.current_track
                    {
                        self.media_controls.update_metadata(track);
                        let pos = Duration::from_secs_f64(self.audio.clock().position_secs());
                        self.media_controls
                            .update_playback(self.playback.is_playing, pos);
                    }
                } else {
                    tracing::warn!(
                        "Could not resolve Win32 HWND for SMTC; media controls will remain disabled"
                    );
                }
                Task::none()
            }
            Message::YtDlpStatusLoaded(status) => {
                let missing = status.source == YtDlpSource::NotFound;
                self.ytdlp_status = Some(status);
                if missing && !self.ytdlp_updating {
                    info!("yt-dlp not found; starting automatic background download");
                    self.ytdlp_updating = true;
                    self.ytdlp_error = None;
                    return Task::perform(download_or_update_ytdlp(), Message::YtDlpUpdateCompleted);
                }
                Task::none()
            }
            Message::UpdateYtDlp => {
                if self.ytdlp_updating {
                    return Task::none();
                }
                self.ytdlp_updating = true;
                self.ytdlp_error = None;
                Task::perform(download_or_update_ytdlp(), Message::YtDlpUpdateCompleted)
            }
            Message::YtDlpUpdateCompleted(res) => {
                self.ytdlp_updating = false;
                match res {
                    Ok(status) => {
                        let ver_str = status.version.as_deref().unwrap_or("OK").to_string();
                        self.ytdlp_status = Some(status);
                        self.ytdlp_error = None;
                        self.innertube.clear_stream_cache();
                        self.show_toast(format!(
                            "{} ({ver_str})",
                            self.i18n.t("settings.ytdlp.updated_notice")
                        ))
                    }
                    Err(err) => {
                        warn!(%err, "yt-dlp download/update failed");
                        self.ytdlp_error = Some(err);
                        Task::none()
                    }
                }
            }
            Message::OutputDevicesLoaded(devices) => {
                self.output_devices = devices;
                Task::none()
            }

            // One-Shot Isolated Login WebView Flow
            Message::StartLoginFlow => {
                self.auth_state = AuthState::Authenticating;
                self.status_banner = Some(self.i18n.t("auth.launching_webview").to_string());
                Task::perform(
                    async {
                        tokio::task::spawn_blocking(senritsu_auth_helper::run_isolated_login_flow)
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| e.to_string())
                    },
                    Message::LoginCompleted,
                )
            }
            Message::LoginCompleted(res) => match res {
                Ok(cookies) => {
                    info!("Isolated login helper succeeded and exited cleanly");
                    let label = cookies
                        .account_label
                        .clone()
                        .unwrap_or_else(|| "YouTube Music".to_string());
                    self.innertube.set_auth(cookies);
                    self.audio.clear_prefetch();
                    self.subscription = AccountSubscription::Unknown;
                    self.auth_state = AuthState::SignedIn {
                        account_label: label,
                    };
                    self.status_banner = None;
                    let lib_task = self.trigger_library_load();
                    let client_prof = self.innertube.clone();
                    let client_sub = self.innertube.clone();
                    Task::batch(vec![
                        lib_task,
                        Task::perform(
                            async move { client_prof.fetch_account_profile().await },
                            Message::AccountProfileLoaded,
                        ),
                        Task::perform(
                            async move { client_sub.fetch_account_subscription().await },
                            Message::SubscriptionDetected,
                        ),
                    ])
                }
                Err(err) => {
                    self.auth_state = AuthState::Guest;
                    self.account_profile = None;
                    self.subscription = AccountSubscription::Free;
                    self.status_banner = Some(err);
                    Task::none()
                }
            },
            Message::AccountProfileLoaded(profile_opt) => {
                if let Some((profile, sub)) = profile_opt {
                    let avatar_url = profile.avatar_url.clone();
                    self.auth_state = AuthState::SignedIn {
                        account_label: profile.display_name.clone(),
                    };
                    self.account_profile = Some(profile);
                    if sub != AccountSubscription::Unknown
                        && (self.subscription != AccountSubscription::Premium
                            || sub == AccountSubscription::Premium)
                    {
                        self.subscription = sub;
                    }
                    if let Some(auth) = self.innertube.auth_snapshot() {
                        let _ = CredentialVault::save(&auth);
                    }
                    return self.fetch_covers(avatar_url);
                }
                Task::none()
            }
            Message::SubscriptionDetected(sub) => {
                if sub == AccountSubscription::Premium {
                    let became_premium = self.subscription != AccountSubscription::Premium;
                    self.subscription = AccountSubscription::Premium;
                    if became_premium && let Some(auth) = self.innertube.auth_snapshot() {
                        let _ = CredentialVault::save(&auth);
                    }
                } else if self.subscription != AccountSubscription::Premium {
                    self.subscription = if sub == AccountSubscription::Unknown {
                        AccountSubscription::Free
                    } else {
                        sub
                    };
                }
                Task::none()
            }
            Message::SignOut => {
                CredentialVault::clear();
                self.innertube.set_auth(AuthCookies::default());
                self.audio.clear_prefetch();
                self.auth_state = AuthState::Guest;
                self.account_profile = None;
                self.subscription = AccountSubscription::Free;
                self.library = LibraryData::default();
                self.liked_video_ids.clear();
                self.playlist_modal = None;
                self.library_liked_loading_more = false;
                self.library_load_id = self.library_load_id.wrapping_add(1);
                self.library_seen_tokens.clear();
                Task::none()
            }

            // GitHub Releases Auto-Updater
            Message::CheckForUpdates => {
                if matches!(
                    self.update_state,
                    UpdateState::Checking
                        | UpdateState::Downloading { .. }
                        | UpdateState::Installing { .. }
                ) {
                    return Task::none();
                }
                self.update_state = UpdateState::Checking;
                let kind = self.install_kind;
                Task::perform(
                    async move { updater::check_latest_release(updater::CURRENT_VERSION, kind).await },
                    Message::UpdateCheckCompleted,
                )
            }
            Message::UpdateCheckCompleted(state) => {
                if matches!(state, UpdateState::UpdateAvailable { .. }) {
                    self.update_banner_dismissed = false;
                }
                self.update_state = state;
                Task::none()
            }
            Message::StartUpdateDownload => {
                let UpdateState::UpdateAvailable {
                    version,
                    asset_url,
                    asset_name,
                    ..
                } = &self.update_state
                else {
                    return Task::none();
                };
                let ver = version.clone();
                let url = asset_url.clone();
                let name = asset_name.clone();
                self.update_banner_dismissed = false;
                self.update_state = UpdateState::Downloading {
                    version: ver,
                    progress: 0.0,
                };
                Task::run(
                    updater::download_asset_stream(url, name),
                    Message::UpdateDownloadEvent,
                )
            }
            Message::UpdateDownloadEvent(ev) => match ev {
                DownloadProgress::Percent(p) => {
                    if let UpdateState::Downloading { progress, .. } = &mut self.update_state {
                        *progress = p;
                    }
                    Task::none()
                }
                DownloadProgress::Finished(Ok(path)) => {
                    let ver = match &self.update_state {
                        UpdateState::Downloading { version, .. } => version.clone(),
                        _ => String::new(),
                    };
                    self.update_state = UpdateState::Installing { version: ver };
                    let kind = self.install_kind;
                    Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                updater::install_and_restart(&path, kind)
                            })
                            .await
                            .map_err(|e| format!("Kurulum görevi başarısız oldu: {e}"))?
                        },
                        Message::UpdateInstallCompleted,
                    )
                }
                DownloadProgress::Finished(Err(err)) => {
                    self.update_state = UpdateState::Error(err);
                    Task::none()
                }
            },
            Message::UpdateInstallCompleted(res) => match res {
                Ok(()) => iced::exit(),
                Err(err) => {
                    self.update_state = UpdateState::Error(err);
                    Task::none()
                }
            },
            Message::DismissUpdateBanner => {
                self.update_banner_dismissed = true;
                Task::none()
            }
            Message::OpenSupportUrl => {
                open_external_url("https://kreosus.com/egehansimarikk");
                Task::none()
            }

            Message::EngineStatusChanged => {
                let snap = self.audio.snapshot();

                // Ignore stale snapshots emitted by a previous track's AudioEngine generation
                if snap.generation < self.active_engine_generation {
                    return Task::none();
                }

                // If AudioEngine fell back to a backup stream candidate (idx > 0), keep the
                // player bar quality badge and downgrade notice strictly accurate.
                if let Some(chosen_idx) = snap.active_candidate_index
                    && self.active_candidate_applied != Some(chosen_idx)
                    && let Some(meta) = self.active_candidates.get(chosen_idx)
                {
                    let primary_was_premium = self
                        .active_candidates
                        .first()
                        .is_some_and(|m| m.tier == StreamTier::PremiumHigh);
                    self.playback.stream_codec = Some(meta.codec.clone());
                    self.playback.stream_bitrate_kbps = Some(meta.bitrate_kbps);
                    self.playback.stream_tier = Some(meta.tier);
                    if primary_was_premium && meta.tier != StreamTier::PremiumHigh {
                        let notice = format!(
                            "{}: {} ({} • {} kbps)",
                            self.i18n.t("status.info_prefix"),
                            self.i18n.t("status.fallback.premium_blocked"),
                            meta.codec,
                            meta.bitrate_kbps
                        );
                        self.playback.quality_notice = Some(notice.clone());
                        self.status_banner = Some(notice);
                    }
                    self.active_candidate_applied = Some(chosen_idx);
                }

                // Synchronize real-time AudioEngine status transitions with UI & OS controls.
                let status_changed = snap.generation != self.last_engine_generation
                    || snap.status != self.last_engine_status;
                if status_changed {
                    match &snap.status {
                        EngineStatus::Playing => {
                            self.playback.is_playing = true;
                            if snap.duration_secs > 1.0 {
                                self.playback.duration = Duration::from_secs_f64(snap.duration_secs);
                            }
                            if self.playback.quality_notice.is_none() {
                                self.status_banner = None;
                            }
                            if let Some(track) = &self.playback.current_track {
                                let dur_secs = if snap.duration_secs > 1.0 {
                                    snap.duration_secs
                                } else {
                                    self.playback.duration.as_secs_f64()
                                };
                                self.discord
                                    .update_track(track, true, snap.position_secs, dur_secs);
                                if self.config.media_controls_enabled {
                                    self.media_controls.update_playback(
                                        true,
                                        Duration::from_secs_f64(snap.position_secs),
                                    );
                                }
                            }
                            // Ensure upcoming queue track is prefetched & prebuffered in background
                            self.spawn_next_track_prefetch();
                        }
                        EngineStatus::Paused => {
                            self.playback.is_playing = false;
                            self.playback.position = Duration::from_secs_f64(snap.position_secs);
                            if let Some(track) = &self.playback.current_track {
                                let dur_secs = if snap.duration_secs > 1.0 {
                                    snap.duration_secs
                                } else {
                                    self.playback.duration.as_secs_f64()
                                };
                                self.discord
                                    .update_track(track, false, snap.position_secs, dur_secs);
                                if self.config.media_controls_enabled {
                                    self.media_controls.update_playback(
                                        false,
                                        Duration::from_secs_f64(snap.position_secs),
                                    );
                                }
                            }
                        }
                        EngineStatus::Error(err_msg) => {
                            self.playback.is_playing = false;
                            // Invalidate cached URL in case it expired or was rejected
                            if let Some(track) = &self.playback.current_track {
                                self.innertube.invalidate_cached_stream(&track.video_id);
                            }
                            self.status_banner = Some(format!(
                                "{}: {err_msg}",
                                self.i18n.t("status.error_prefix")
                            ));
                        }
                        EngineStatus::Finished => {
                            self.playback.is_playing = false;
                            self.last_engine_generation = snap.generation;
                            self.last_engine_status = snap.status.clone();
                            // Auto-advance according to RepeatMode
                            return match self.playback.repeat {
                                RepeatMode::One => {
                                    if let Some(track) = self.playback.current_track.clone() {
                                        self.start_track_playback(track)
                                    } else {
                                        Task::none()
                                    }
                                }
                                RepeatMode::All => self.update(Message::NextTrack),
                                RepeatMode::Off => {
                                    if self.queue_index + 1 < self.queue.len() {
                                        self.update(Message::NextTrack)
                                    } else {
                                        self.discord.clear();
                                        Task::none()
                                    }
                                }
                            };
                        }
                        EngineStatus::Idle | EngineStatus::Buffering => {}
                    }
                    self.last_engine_generation = snap.generation;
                    self.last_engine_status = snap.status;
                }
                Task::none()
            }

            Message::PeriodicSync => {
                self.sync_subscription_from_innertube();

                // Smoothly interpolate adaptive cover accent color for ambient glow & FFT visualizer
                if self.config.adaptive_album_accent
                    && let Some(target) = self.adaptive_accent_target
                {
                    let next = match self.adaptive_accent {
                        Some(cur) => Rgb::lerp(cur, target, 0.28),
                        None => target,
                    };
                    self.adaptive_accent = Some(next);
                }

                // Poll OS System Tray actions
                for cmd in self.tray.poll_commands() {
                    match cmd {
                        TrayCommand::PlayPause => return self.update(Message::TogglePlayPause),
                        TrayCommand::Next => return self.update(Message::NextTrack),
                        TrayCommand::ToggleMiniPlayer => {
                            return self.update(Message::ToggleMiniPlayer);
                        }
                        TrayCommand::ToggleShowHide => {
                            return self.update(Message::ToggleWindowVisible);
                        }
                        TrayCommand::Quit => return iced::exit(),
                    }
                }

                // Smooth Crossfade early handoff when crossfade_secs > 0
                if self.config.crossfade_secs > 0
                    && self.playback.is_playing
                    && self.crossfade_triggered_gen != self.active_engine_generation
                {
                    let clock = self.audio.clock();
                    let dur_secs = clock.duration_secs();
                    let pos_secs = clock.position_secs();
                    let xfade = self.config.crossfade_secs as f64;
                    let handoff_lead = (xfade * 0.5).max(0.5);
                    if dur_secs > xfade + 3.0
                        && pos_secs > 2.0
                        && (dur_secs - pos_secs) <= handoff_lead
                    {
                        let has_next = match self.playback.repeat {
                            RepeatMode::One | RepeatMode::All => true,
                            RepeatMode::Off => self.queue_index + 1 < self.queue.len(),
                        };
                        if has_next {
                            self.crossfade_triggered_gen = self.active_engine_generation;
                            return match self.playback.repeat {
                                RepeatMode::One => {
                                    if let Some(track) = self.playback.current_track.clone() {
                                        self.start_track_playback(track)
                                    } else {
                                        Task::none()
                                    }
                                }
                                _ => self.update(Message::NextTrack),
                            };
                        }
                    }
                }

                // Keep synced lyrics position fresh & auto-scroll active line while Lyrics page is open
                let mut scroll_task = Task::none();
                if self.page == Page::Lyrics && self.playback.is_playing {
                    let clock = self.audio.clock();
                    let pos_secs = clock.position_secs();
                    self.playback.position = Duration::from_secs_f64(pos_secs);

                    if let Some(lyrics) = &self.lyrics
                        && lyrics.synced
                        && !lyrics.lines.is_empty()
                    {
                        let current_ms = (pos_secs * 1000.0) as u64;
                        if let Some(idx) = views::lyrics::active_lyric_index(lyrics, current_ms)
                            && self.last_active_lyric_index != Some(idx)
                        {
                            self.last_active_lyric_index = Some(idx);
                            let ratio = views::lyrics::lyric_scroll_ratio(
                                lyrics,
                                idx,
                                self.config.show_lyrics_reading,
                            );
                            scroll_task = iced::widget::operation::snap_to(
                                views::lyrics::lyrics_scroll_id(),
                                RelativeOffset { x: 0.0, y: ratio },
                            );
                        }
                    }
                }

                // Poll Linux MPRIS2 / Windows SMTC OS media key events
                if self.config.media_controls_enabled {
                    for cmd in self.media_controls.poll_commands() {
                        match cmd {
                            MediaCommand::Play => {
                                self.audio.resume();
                                self.playback.is_playing = true;
                            }
                            MediaCommand::Pause => {
                                self.audio.pause();
                                self.playback.is_playing = false;
                            }
                            MediaCommand::Toggle => {
                                if self.playback.is_playing {
                                    self.audio.pause();
                                    self.playback.is_playing = false;
                                } else {
                                    self.audio.resume();
                                    self.playback.is_playing = true;
                                }
                            }
                            MediaCommand::Next => return self.update(Message::NextTrack),
                            MediaCommand::Previous => return self.update(Message::PreviousTrack),
                            MediaCommand::Stop => {
                                self.active_engine_generation = self.audio.stop();
                                self.playback.is_playing = false;
                                self.discord.clear();
                            }
                        }
                    }
                }
                scroll_task
            }
        }
    }

    fn fetch_covers(&mut self, urls: impl IntoIterator<Item = String>) -> Task<Message> {
        let missing = self.cover_cache.reserve_missing(urls);
        if missing.is_empty() {
            return Task::none();
        }
        let http = self.cover_cache.http_client();
        let disk_dir = self.cover_cache.disk_dir();
        let sem = self.cover_cache.semaphore();

        let tasks = missing.into_iter().map(|url| {
            let http = http.clone();
            let disk_dir = disk_dir.clone();
            let sem = Arc::clone(&sem);
            Task::perform(
                async move {
                    let bytes = cover_cache::fetch_cover_bytes(http, disk_dir, sem, url.clone())
                        .await;
                    (url, bytes)
                },
                |(url, bytes)| Message::CoverLoaded { url, bytes },
            )
        });
        Task::batch(tasks)
    }

    fn fetch_covers_for_tracks(&mut self, tracks: &[Track]) -> Task<Message> {
        let urls: Vec<String> = tracks
            .iter()
            .filter_map(CoverCache::track_cover_url)
            .collect();
        self.fetch_covers(urls)
    }

    fn fetch_covers_for_feed(&mut self, feed: &HomeFeed) -> Task<Message> {
        let urls: Vec<String> = feed
            .sections
            .iter()
            .flat_map(|s| s.tracks.iter().take(12))
            .filter_map(CoverCache::track_cover_url)
            .collect();
        self.fetch_covers(urls)
    }

    fn fetch_covers_for_page(&mut self, page: Page) -> Task<Message> {
        let urls: Vec<String> = match page {
            Page::Home => self
                .home_feed
                .sections
                .iter()
                .flat_map(|s| s.tracks.iter().take(12))
                .filter_map(CoverCache::track_cover_url)
                .collect(),
            Page::Explore => self
                .explore_feed
                .sections
                .iter()
                .flat_map(|s| s.tracks.iter().take(8))
                .filter_map(CoverCache::track_cover_url)
                .collect(),
            Page::Library => {
                let mut u: Vec<String> = self
                    .library
                    .liked_songs
                    .iter()
                    .filter_map(CoverCache::track_cover_url)
                    .collect();
                u.extend(
                    self.library
                        .playlists
                        .iter()
                        .filter_map(|p| p.thumbnail_url.clone()),
                );
                u.extend(
                    self.library
                        .subscriptions
                        .iter()
                        .filter_map(|a| a.thumbnail_url.clone()),
                );
                u
            }
            Page::CollectionDetail => {
                if let Some(detail) = &self.collection_detail {
                    let mut u: Vec<String> = detail.thumbnail_url.clone().into_iter().collect();
                    u.extend(
                        detail
                            .tracks
                            .iter()
                            .filter_map(CoverCache::track_cover_url),
                    );
                    u
                } else {
                    Vec::new()
                }
            }
            Page::Search | Page::Lyrics => Vec::new(),
        };
        self.fetch_covers(urls)
    }

    fn trigger_library_load(&mut self) -> Task<Message> {
        self.library_load_id = self.library_load_id.wrapping_add(1);
        let load_id = self.library_load_id;
        self.library_pages_loaded = 0;
        self.library_liked_loading_more = false;
        self.library_seen_tokens.clear();
        let client = self.innertube.clone();
        Task::perform(
            async move {
                let result = client
                    .fetch_library_first_page()
                    .await
                    .map_err(|e| e.to_string());
                (load_id, result)
            },
            |(load_id, result)| Message::LibraryLoaded { load_id, result },
        )
    }

    fn trigger_search(&mut self) -> Task<Message> {
        let q = self.search_query.trim().to_string();
        if q.is_empty() {
            return Task::none();
        }
        self.search_loading = true;
        self.page = Page::Search;
        let filter = self.search_filter;
        let client = self.innertube.clone();
        Task::perform(
            async move { client.search(&q, filter).await.map_err(|e| e.to_string()) },
            Message::SearchCompleted,
        )
    }

    fn upcoming_track(&self) -> Option<Track> {
        if self.queue.len() <= 1 {
            return None;
        }
        let next_idx = if self.queue_index + 1 < self.queue.len() {
            self.queue_index + 1
        } else if self.playback.repeat == RepeatMode::All {
            0
        } else {
            return None;
        };
        let candidate = self.queue.get(next_idx)?;
        if self
            .playback
            .current_track
            .as_ref()
            .is_some_and(|cur| cur.video_id == candidate.video_id)
        {
            return None;
        }
        Some(candidate.clone())
    }

    /// Silently resolves the next track in the queue into the TTL stream cache and begins
    /// prebuffering its audio bytes on a background task (zero UI thread overhead).
    fn spawn_next_track_prefetch(&self) {
        let Some(next) = self.upcoming_track() else {
            return;
        };
        let client = self.innertube.clone();
        let audio = self.audio.clone();
        let quality = self.config.audio_quality;
        let premium_mode = self.config.premium_mode;
        let video_id = next.video_id;

        tokio::spawn(async move {
            match client
                .prefetch_audio_stream(&video_id, quality, premium_mode)
                .await
            {
                Ok(stream) => {
                    let spec = HttpStreamSpec {
                        url: stream.url,
                        mime_type: stream.mime_type,
                        user_agent: stream.user_agent,
                        extra_headers: stream.request_headers,
                        content_length: stream.content_length,
                    };
                    audio.prefetch_stream(spec);
                }
                Err(err) => {
                    debug!(%video_id, %err, "Background next-track prefetch skipped");
                }
            }
        });
    }

    /// Backfills real track duration across all visible lists once playback resolves metadata.
    fn backfill_track_duration(&mut self, video_id: &str, secs: u64) {
        if secs == 0 {
            return;
        }
        let apply = |t: &mut Track| {
            if t.video_id == video_id && t.duration_secs.is_none_or(|d| d == 0) {
                t.duration_secs = Some(secs);
            }
        };
        for sec in &mut self.home_feed.sections {
            for t in &mut sec.tracks {
                apply(t);
            }
        }
        for sec in &mut self.explore_feed.sections {
            for t in &mut sec.tracks {
                apply(t);
            }
        }
        for t in &mut self.library.liked_songs {
            apply(t);
        }
        if let Some(detail) = &mut self.collection_detail {
            for t in &mut detail.tracks {
                apply(t);
            }
        }
        if let Some(results) = &mut self.search_results {
            for item in &mut results.items {
                if let senritsu_core::SearchResultItem::Song(t) = item {
                    apply(t);
                }
            }
        }
        for t in &mut self.queue {
            apply(t);
        }
    }

    fn begin_resolved_stream(&mut self, track: Track, stream: AudioStream) {
        self.sync_subscription_from_innertube();
        let duration_secs = stream
            .duration_ms
            .map(|ms| ms as f64 / 1000.0)
            .or_else(|| track.duration_secs.map(|s| s as f64))
            .unwrap_or(210.0);
        if let Some(real_ms) = stream.duration_ms {
            self.backfill_track_duration(&track.video_id, (real_ms + 500) / 1000);
        }
        let kbps = stream.bitrate_bps / 1000;
        self.playback.duration = Duration::from_secs_f64(duration_secs);
        self.playback.stream_codec = Some(stream.codec.clone());
        self.playback.stream_bitrate_kbps = Some(kbps);
        self.playback.stream_tier = Some(stream.tier);
        self.playback.stream_client = Some(stream.client_name.clone());

        if let Some(reason) = stream.fallback_reason {
            let reason_key = match reason {
                QualityFallbackReason::RequiresPremiumAccount => "status.fallback.requires_premium",
                QualityFallbackReason::PremiumStreamBlocked => "status.fallback.premium_blocked",
                QualityFallbackReason::TrackHasNoPremiumFormat => {
                    "status.fallback.no_premium_format"
                }
            };
            let notice = format!(
                "{}: {} ({} • {} kbps)",
                self.i18n.t("status.info_prefix"),
                self.i18n.t(reason_key),
                stream.codec,
                kbps
            );
            self.playback.quality_notice = Some(notice.clone());
            self.status_banner = Some(notice);
        } else {
            self.playback.quality_notice = None;
            self.status_banner = Some(format!(
                "{} ({} • {}k)...",
                self.i18n.t("status.buffering"),
                stream.codec,
                kbps
            ));
        }

        // Build ordered candidate list & matching UI metadata for runtime fallback tracking
        let mut specs = Vec::with_capacity(1 + stream.fallback_candidates.len());
        let mut metas = Vec::with_capacity(1 + stream.fallback_candidates.len());
        metas.push(CandidateMeta {
            codec: stream.codec,
            bitrate_kbps: kbps,
            tier: stream.tier,
        });
        specs.push(HttpStreamSpec {
            url: stream.url,
            mime_type: stream.mime_type,
            user_agent: stream.user_agent,
            extra_headers: stream.request_headers,
            content_length: stream.content_length,
        });
        for fb in stream.fallback_candidates {
            metas.push(CandidateMeta {
                codec: fb.codec,
                bitrate_kbps: fb.bitrate_bps / 1000,
                tier: fb.tier,
            });
            specs.push(HttpStreamSpec {
                url: fb.url,
                mime_type: fb.mime_type,
                user_agent: fb.user_agent,
                extra_headers: fb.request_headers,
                content_length: fb.content_length,
            });
        }

        self.active_candidates = metas;
        self.active_candidate_applied = Some(0);
        self.active_engine_generation = self.audio.play_streams(specs, duration_secs);
        if self.config.media_controls_enabled {
            self.media_controls.update_metadata(&track);
        }

        // Immediately start prefetching & prebuffering the next track in the queue!
        self.spawn_next_track_prefetch();
    }

    fn start_track_playback(&mut self, track: Track) -> Task<Message> {
        self.stream_request_id = self.stream_request_id.wrapping_add(1);
        let request_id = self.stream_request_id;

        // Immediately stop any previous track so its snapshots / EOF cannot race the new track
        self.active_engine_generation = self.audio.stop();
        self.active_candidates.clear();
        self.active_candidate_applied = None;

        self.playback.current_track = Some(track.clone());
        self.playback.is_playing = false;
        self.playback.position = Duration::ZERO;
        self.playback.duration = Duration::from_secs(track.duration_secs.unwrap_or(210));
        self.playback.stream_codec = None;
        self.playback.stream_bitrate_kbps = None;
        self.playback.stream_tier = None;
        self.playback.stream_client = None;
        self.playback.quality_notice = None;
        self.last_active_lyric_index = None;

        // Apply adaptive accent color target from decoded cover art (or track hint/fallback)
        let target_accent = self
            .cover_cache
            .get_accent_for_track(&track)
            .or_else(|| track.accent_hint.map(|[r, g, b]| Rgb::new(r, g, b)))
            .or_else(|| Some(deterministic_track_accent(&track.video_id)));
        self.adaptive_accent_target = target_accent;
        if self.adaptive_accent.is_none() {
            self.adaptive_accent = target_accent;
        }

        let client_lyrics = self.innertube.clone();
        let quality = self.config.audio_quality;
        let premium_mode = self.config.premium_mode;
        let video_id_lyrics = track.video_id.clone();
        let title_lyrics = track.title.clone();
        let artist_lyrics = track.artists_display();
        let duration_lyrics = track.duration_secs;

        let cover_task = self.fetch_covers(CoverCache::track_cover_url(&track));

        let lyrics_task = Task::perform(
            async move {
                client_lyrics
                    .fetch_best_lyrics(
                        &video_id_lyrics,
                        &title_lyrics,
                        &artist_lyrics,
                        duration_lyrics,
                    )
                    .await
            },
            Message::LyricsLoaded,
        );

        let scroll_task = self.preserve_list_scroll_task();
        // Zero-latency fast path: if this track was already resolved or prefetched into the
        // TTL cache, hand it directly to AudioEngine without waiting on yt-dlp!
        if let Some(cached_stream) =
            self.innertube
                .peek_cached_stream(&track.video_id, quality, premium_mode)
        {
            info!(video_id = %track.video_id, "Instant playback from TTL stream cache");
            self.begin_resolved_stream(track, cached_stream);
            return Task::batch(vec![scroll_task, cover_task, lyrics_task]);
        }

        let loading_msg = self.i18n.t("status.loading_stream").to_string();
        let toast_task = self.show_toast(loading_msg);
        let client_stream = self.innertube.clone();
        let track_clone = track;

        Task::batch(vec![
            scroll_task,
            toast_task,
            cover_task,
            Task::perform(
                async move {
                    let res = client_stream
                        .resolve_audio_stream(&track_clone.video_id, quality, premium_mode)
                        .await
                        .map(Box::new)
                        .map_err(|e| e.to_string());
                    (request_id, track_clone, res)
                },
                |(request_id, track, result)| Message::StreamResolved {
                    request_id,
                    track,
                    result,
                },
            ),
            lyrics_task,
        ])
    }

    pub fn view(&self) -> Element<'_, Message> {
        let palette = self.active_palette();

        if self.mini_player {
            return views::mini_player::view(self, palette);
        }

        let backdrop = canvas(views::backdrop::AmbientBackdrop {
            palette,
            anime_atmosphere_enabled: self.config.anime_atmosphere_enabled,
            clock: self.audio.clock(),
        })
        .width(Length::Fill)
        .height(Length::Fill);

        let sidebar = views::sidebar::view(self, palette);

        let main_page = match self.page {
            Page::Home => views::home::view(self, palette),
            Page::Explore => views::explore::view(self, palette),
            Page::Search => views::search::view(self, palette),
            Page::Library => views::library::view(self, palette),
            Page::CollectionDetail => views::collection::view(self, palette),
            Page::Lyrics => views::lyrics::view(self, palette),
        };

        let workspace_row = row![
            sidebar,
            container(main_page)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding([16, 20]),
        ]
        .spacing(14)
        .height(Length::Fill);

        let player_bar = views::player_bar::view(self, palette);

        let foreground = container(
            column![workspace_row, player_bar]
                .spacing(12)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(14);

        // Floating top-right toast overlay: NEVER lives in normal page flow, so it never pushes
        // content down, never truncates page headers, and never resets scrollable offsets.
        let toast_layer: Element<'_, Message> = if let Some(banner) = &self.status_banner {
            let toast_card = container(
                row![
                    text(banner.as_str())
                        .size(13)
                        .color(style::rgb(palette.text_primary)),
                    button(icon(
                        Icon::Close,
                        14.0,
                        style::rgba(palette.text_primary, 0.78),
                    ))
                    .padding([4, 6])
                    .style(style::pill_button(palette, false))
                    .on_press(Message::DismissBanner),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .max_width(480)
            .padding([10, 16])
            .style(style::glass_panel(palette, 14.0));

            container(toast_card)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_right(Length::Fill)
                .align_top(Length::Fill)
                .padding(iced::Padding {
                    top: 22.0,
                    right: 28.0,
                    bottom: 0.0,
                    left: 0.0,
                })
                .into()
        } else {
            container(space::horizontal().width(0).height(0))
                .width(0)
                .height(0)
                .into()
        };

        // Top Anime Update Banner overlay: floats gracefully at top-center with glowing theme
        // accent border & zero layout push when a new GitHub Release is available or downloading.
        let update_banner_layer: Element<'_, Message> = if !self.update_banner_dismissed {
            match &self.update_state {
                UpdateState::UpdateAvailable { version, .. } => {
                    let banner_card = container(
                        row![
                            icon(Icon::Sparkles, 18.0, style::rgb(palette.accent)),
                            text(format!(
                                "{}: v{version}",
                                self.i18n.t("updater.banner_ready")
                            ))
                            .size(13)
                            .color(style::rgb(palette.text_primary)),
                            button(
                                row![
                                    icon(Icon::Download, 14.0, Color::WHITE),
                                    text(self.i18n.t("updater.download_btn")).size(12),
                                ]
                                .spacing(6)
                                .align_y(Alignment::Center),
                            )
                            .padding([6, 14])
                            .style(style::primary_button(palette))
                            .on_press(Message::StartUpdateDownload),
                            button(icon(
                                Icon::Close,
                                14.0,
                                style::rgba(palette.text_primary, 0.78),
                            ))
                            .padding([4, 6])
                            .style(style::pill_button(palette, false))
                            .on_press(Message::DismissUpdateBanner),
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center),
                    )
                    .padding([10, 18])
                    .style(move |_| container::Style {
                        background: Some(iced::Background::Color(style::rgba(
                            palette.surface_elevated,
                            0.94,
                        ))),
                        border: iced::Border {
                            radius: 16.0.into(),
                            color: style::rgba(palette.accent, 0.80),
                            width: 1.5,
                        },
                        shadow: iced::Shadow {
                            color: style::rgba(palette.accent, 0.25),
                            offset: iced::Vector::new(0.0, 6.0),
                            blur_radius: 18.0,
                        },
                        ..Default::default()
                    });

                    container(banner_card)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .center_x(Length::Fill)
                        .align_top(Length::Fill)
                        .padding(iced::Padding {
                            top: 18.0,
                            right: 24.0,
                            bottom: 0.0,
                            left: 250.0,
                        })
                        .into()
                }
                UpdateState::Downloading { version, progress } => {
                    let pct = (progress * 100.0).round() as u32;
                    let banner_card = container(
                        column![
                            row![
                                icon(Icon::Download, 16.0, style::rgb(palette.accent)),
                                text(format!(
                                    "{} v{version} ({pct}%)",
                                    self.i18n.t("updater.status.downloading")
                                ))
                                .size(13)
                                .color(style::rgb(palette.text_primary)),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                            progress_bar(0.0..=100.0, progress * 100.0)
                                .length(Length::Fixed(320.0))
                                .girth(6.0),
                        ]
                        .spacing(8),
                    )
                    .padding([10, 18])
                    .style(move |_| container::Style {
                        background: Some(iced::Background::Color(style::rgba(
                            palette.surface_elevated,
                            0.95,
                        ))),
                        border: iced::Border {
                            radius: 16.0.into(),
                            color: style::rgba(palette.accent, 0.80),
                            width: 1.5,
                        },
                        ..Default::default()
                    });

                    container(banner_card)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .center_x(Length::Fill)
                        .align_top(Length::Fill)
                        .padding(iced::Padding {
                            top: 18.0,
                            right: 24.0,
                            bottom: 0.0,
                            left: 250.0,
                        })
                        .into()
                }
                UpdateState::Installing { version } => {
                    let banner_card = container(
                        row![
                            icon(Icon::Sparkles, 16.0, style::rgb(palette.accent)),
                            text(format!(
                                "{} (v{version})",
                                self.i18n.t("updater.status.installing")
                            ))
                            .size(13)
                            .color(style::rgb(palette.text_primary)),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    )
                    .padding([10, 18])
                    .style(style::glass_panel(palette, 16.0));

                    container(banner_card)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .center_x(Length::Fill)
                        .align_top(Length::Fill)
                        .padding(iced::Padding {
                            top: 18.0,
                            right: 24.0,
                            bottom: 0.0,
                            left: 250.0,
                        })
                        .into()
                }
                _ => container(space::horizontal().width(0).height(0))
                    .width(0)
                    .height(0)
                    .into(),
            }
        } else {
            container(space::horizontal().width(0).height(0))
                .width(0)
                .height(0)
                .into()
        };

        if let Some(modal) = &self.playlist_modal {
            let overlay = views::playlist_modals::view(self, modal, palette);
            stack![backdrop, foreground, toast_layer, update_banner_layer, overlay].into()
        } else if self.settings_open {
            let modal = views::settings::view(self, palette);
            stack![backdrop, foreground, toast_layer, update_banner_layer, modal].into()
        } else {
            stack![backdrop, foreground, toast_layer, update_banner_layer].into()
        }
    }
}

fn open_external_url(url: &str) {
    let url = url.to_string();
    std::thread::spawn(move || {
        #[cfg(target_os = "windows")]
        let res = std::process::Command::new("cmd")
            .args(["/C", "start", "", &url])
            .spawn();

        #[cfg(target_os = "macos")]
        let res = std::process::Command::new("open").arg(&url).spawn();

        #[cfg(all(unix, not(target_os = "macos")))]
        let res = std::process::Command::new("xdg-open").arg(&url).spawn();

        if let Err(err) = res {
            warn!(%err, %url, "Failed to open external URL in default browser");
        }
    });
}

fn deterministic_track_accent(video_id: &str) -> Rgb {
    let hash = video_id
        .bytes()
        .fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u32));
    let palette = [
        Rgb::new(255, 94, 156),  // Sakura Pink
        Rgb::new(56, 189, 248),  // Cyber Cyan
        Rgb::new(168, 85, 247),  // Astral Violet
        Rgb::new(251, 146, 60),  // Lo-Fi Sunset Amber
        Rgb::new(52, 211, 153),  // Neon Mint
    ];
    palette[(hash as usize) % palette.len()]
}

fn showcase_seed_tracks() -> Vec<Track> {
    vec![
        Track {
            video_id: "5qap5aO4i9A".into(),
            title: "Midnight Tokyo Lo-Fi Session".into(),
            artists: vec!["Senritsu Nocturne".into()],
            album: Some("Neon Rain Anthology".into()),
            duration_secs: Some(224),
            thumbnail_url: None,
            accent_hint: Some([255, 107, 169]),
            is_explicit: false,
            set_video_id: None,
        },
        Track {
            video_id: "jfKfPfyJRdk".into(),
            title: "Sakura Horizon (Acoustic)".into(),
            artists: vec!["Haru & Kaze".into()],
            album: Some("Spring Resonance".into()),
            duration_secs: Some(198),
            thumbnail_url: None,
            accent_hint: Some([56, 189, 248]),
            is_explicit: false,
            set_video_id: None,
        },
        Track {
            video_id: "DWcJFNfaw9c".into(),
            title: "Shibuya Afterglow 2099".into(),
            artists: vec!["Akira Synth".into()],
            album: Some("Cyberdrift OST".into()),
            duration_secs: Some(251),
            thumbnail_url: None,
            accent_hint: Some([168, 85, 247]),
            is_explicit: false,
            set_video_id: None,
        },
        Track {
            video_id: "4xDzrJKXOOY".into(),
            title: "Rain on the Shinkansen Window".into(),
            artists: vec!["Ame Collective".into()],
            album: Some("Dusk Transit".into()),
            duration_secs: Some(209),
            thumbnail_url: None,
            accent_hint: Some([251, 146, 60]),
            is_explicit: false,
            set_video_id: None,
        },
    ]
}

/// Opens a native OS file dialog to select an AutoEQ `.txt` profile and returns
/// `(file_name, contents)` without adding heavy GUI dialog dependencies.
fn pick_autoeq_txt_file() -> Result<Option<(String, String)>, String> {
    #[cfg(target_os = "windows")]
    let path_str = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let ps_script = "Add-Type -AssemblyName System.Windows.Forms; \
            $d = New-Object System.Windows.Forms.OpenFileDialog; \
            $d.Filter = 'AutoEQ (*.txt)|*.txt|All files (*.*)|*.*'; \
            $d.Title = 'Import AutoEQ Profile'; \
            if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { Write-Output $d.FileName }";
        let output = std::process::Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", ps_script])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("Dosya seçici açılamadı: {e}"))?;
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };

    #[cfg(not(target_os = "windows"))]
    let path_str = {
        let output = std::process::Command::new("zenity")
            .args([
                "--file-selection",
                "--title=Import AutoEQ Profile",
                "--file-filter=AutoEQ (*.txt) | *.txt",
            ])
            .output()
            .or_else(|_| {
                std::process::Command::new("kdialog")
                    .args(["--getopenfilename", ".", "*.txt|AutoEQ Profile (*.txt)"])
                    .output()
            })
            .map_err(|e| format!("Dosya seçici (zenity/kdialog) bulunamadı: {e}"))?;
        if !output.status.success() {
            return Ok(None);
        }
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };

    if path_str.is_empty() {
        return Ok(None);
    }

    let path = std::path::PathBuf::from(&path_str);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("autoeq.txt")
        .to_string();
    let contents =
        std::fs::read_to_string(&path).map_err(|e| format!("AutoEQ dosyası okunamadı: {e}"))?;
    Ok(Some((file_name, contents)))
}
