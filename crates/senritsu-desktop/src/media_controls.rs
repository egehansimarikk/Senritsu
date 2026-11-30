use senritsu_core::Track;
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, PlatformConfig};
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;
use tracing::{debug, warn};

/// Normalized OS media key events forwarded from MPRIS2 (Linux) or SMTC (Windows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCommand {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Stop,
}

/// Cross-platform OS media transport integration (Linux MPRIS2 D-Bus & Windows SMTC).
pub struct MediaControlsBridge {
    controls: Option<MediaControls>,
    rx: Receiver<MediaCommand>,
}

impl MediaControlsBridge {
    /// Creates a disabled (no-op) bridge. Used on Windows until the real Win32 `HWND`
    /// is available after window creation, or when media controls fail to initialize.
    pub fn disabled() -> Self {
        let (_tx, rx) = mpsc::channel();
        Self { controls: None, rx }
    }

    /// Initializes OS media controls. Gracefully degrades to a no-op if the platform
    /// session (e.g., headless CI without D-Bus, or missing/invalid Windows HWND) is unavailable.
    pub fn new(hwnd: Option<*mut c_void>) -> Self {
        // On Windows, souvlaki panics if `hwnd` is `None` or null. Never call it without a valid HWND.
        #[cfg(target_os = "windows")]
        {
            if hwnd.is_none_or(|ptr| ptr.is_null()) {
                warn!("Skipping Windows SMTC initialization: missing or null HWND");
                return Self::disabled();
            }
        }

        let (tx, rx) = mpsc::channel();

        let config = PlatformConfig {
            dbus_name: "senritsu",
            display_name: "Senritsu (旋律)",
            hwnd,
        };

        let init_result = catch_unwind(AssertUnwindSafe(|| MediaControls::new(config)));
        let controls = match init_result {
            Ok(Ok(mut mc)) => {
                let attach_res = catch_unwind(AssertUnwindSafe(|| {
                    mc.attach(move |event: MediaControlEvent| {
                        let cmd = match event {
                            MediaControlEvent::Play => Some(MediaCommand::Play),
                            MediaControlEvent::Pause => Some(MediaCommand::Pause),
                            MediaControlEvent::Toggle => Some(MediaCommand::Toggle),
                            MediaControlEvent::Next => Some(MediaCommand::Next),
                            MediaControlEvent::Previous => Some(MediaCommand::Previous),
                            MediaControlEvent::Stop => Some(MediaCommand::Stop),
                            _ => None,
                        };
                        if let Some(c) = cmd {
                            let _ = tx.send(c);
                        }
                    })
                }));

                match attach_res {
                    Ok(Ok(())) => {
                        debug!("Initialized OS media controls (MPRIS2 / SMTC)");
                        Some(mc)
                    }
                    Ok(Err(err)) => {
                        warn!(?err, "Could not attach OS media control handler");
                        None
                    }
                    Err(_) => {
                        warn!("OS media control attach panicked; continuing with media controls disabled");
                        None
                    }
                }
            }
            Ok(Err(err)) => {
                warn!(?err, "OS media controls unavailable in current session");
                None
            }
            Err(_) => {
                warn!("OS media controls initialization panicked; continuing with media controls disabled");
                None
            }
        };

        Self { controls, rx }
    }

    /// Lazily initializes OS media controls once a valid native window handle (`HWND`) is obtained.
    pub fn init_with_hwnd(&mut self, hwnd: *mut c_void) {
        if self.controls.is_some() || hwnd.is_null() {
            return;
        }
        *self = Self::new(Some(hwnd));
    }

    pub fn is_initialized(&self) -> bool {
        self.controls.is_some()
    }

    pub fn poll_commands(&self) -> Vec<MediaCommand> {
        let mut cmds = Vec::new();
        while let Ok(cmd) = self.rx.try_recv() {
            cmds.push(cmd);
        }
        cmds
    }

    pub fn update_metadata(&mut self, track: &Track) {
        let Some(controls) = self.controls.as_mut() else {
            return;
        };
        let artist = track.artists_display();
        let meta = MediaMetadata {
            title: Some(&track.title),
            artist: Some(&artist),
            album: track.album.as_deref(),
            cover_url: track.thumbnail_url.as_deref(),
            duration: track.duration_secs.map(Duration::from_secs),
        };
        let _ = controls.set_metadata(meta);
    }

    pub fn update_playback(&mut self, playing: bool, position: Duration) {
        let Some(controls) = self.controls.as_mut() else {
            return;
        };
        let state = if playing {
            MediaPlayback::Playing {
                progress: Some(souvlaki::MediaPosition(position)),
            }
        } else {
            MediaPlayback::Paused {
                progress: Some(souvlaki::MediaPosition(position)),
            }
        };
        let _ = controls.set_playback(state);
    }
}
