use senritsu_core::Track;
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, PlatformConfig};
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
    /// Initializes OS media controls. Gracefully degrades to a no-op if the platform
    /// session (e.g., headless CI without D-Bus) is unavailable.
    pub fn new(hwnd: Option<*mut std::ffi::c_void>) -> Self {
        let (tx, rx) = mpsc::channel();

        let config = PlatformConfig {
            dbus_name: "senritsu",
            display_name: "Senritsu (旋律)",
            hwnd,
        };

        let controls = match MediaControls::new(config) {
            Ok(mut mc) => {
                let attach_res = mc.attach(move |event: MediaControlEvent| {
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
                });
                if let Err(err) = attach_res {
                    warn!(?err, "Could not attach OS media control handler");
                    None
                } else {
                    debug!("Initialized OS media controls (MPRIS2 / SMTC)");
                    Some(mc)
                }
            }
            Err(err) => {
                warn!(?err, "OS media controls unavailable in current session");
                None
            }
        };

        Self { controls, rx }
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
