use discord_rich_presence::{DiscordIpc, DiscordIpcClient, activity};
use senritsu_core::Track;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::{debug, warn};

/// Official Senritsu Discord Application ID (overridable via `SENRITSU_DISCORD_APP_ID`).
pub const DEFAULT_DISCORD_APP_ID: &str = "1576599885283852510";

#[derive(Clone)]
struct TrackPresence {
    title: String,
    artist: String,
    large_image: String,
    playing: bool,
    position_secs: f64,
    duration_secs: f64,
}

enum RpcCommand {
    Update(TrackPresence),
    Clear,
    SetEnabled(bool),
    Shutdown,
}

/// Non-blocking Discord Rich Presence background worker with automatic silent reconnect
/// and clean IPC shutdown.
pub struct DiscordPresence {
    tx: Sender<RpcCommand>,
}

impl DiscordPresence {
    pub fn spawn(enabled: bool) -> Self {
        let (tx, rx) = mpsc::channel::<RpcCommand>();
        let app_id = std::env::var("SENRITSU_DISCORD_APP_ID")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_DISCORD_APP_ID.to_string());

        thread::Builder::new()
            .name("senritsu-discord-rpc".into())
            .spawn(move || {
                let mut is_enabled = enabled;
                let mut client: Option<DiscordIpcClient> = None;
                let mut last_presence: Option<TrackPresence> = None;

                let send_presence = |client: &mut Option<DiscordIpcClient>,
                                     app_id: &str,
                                     p: &TrackPresence| {
                    if client.is_none()
                        && let Ok(mut c) = DiscordIpcClient::new(app_id)
                    {
                        if c.connect().is_ok() {
                            debug!("Connected to Discord IPC");
                            *client = Some(c);
                        } else {
                            return;
                        }
                    }

                    if let Some(c) = client.as_mut() {
                        let artist_clean = if p.artist.trim().is_empty() {
                            "Senritsu".to_string()
                        } else {
                            p.artist.clone()
                        };
                        let state_text = if p.playing {
                            artist_clean
                        } else {
                            format!("Duraklatıldı • {artist_clean}")
                        };

                        let mut payload = activity::Activity::new()
                            .activity_type(activity::ActivityType::Listening)
                            .details(&p.title)
                            .state(&state_text)
                            .assets(
                                activity::Assets::new()
                                    .large_image(&p.large_image)
                                    .large_text("Senritsu (旋律)"),
                            );

                        if p.playing && p.duration_secs > 1.0 {
                            let now_secs = SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs() as i64;
                            let pos = p.position_secs.clamp(0.0, p.duration_secs).round() as i64;
                            let dur = p.duration_secs.round() as i64;
                            let start_ts = now_secs.saturating_sub(pos);
                            let end_ts = start_ts.saturating_add(dur);
                            payload = payload.timestamps(
                                activity::Timestamps::new().start(start_ts).end(end_ts),
                            );
                        }

                        if let Err(err) = c.set_activity(payload) {
                            warn!(?err, "Discord RPC update failed; resetting IPC");
                            let _ = c.close();
                            *client = None;
                        }
                    }
                };

                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        RpcCommand::SetEnabled(flag) => {
                            is_enabled = flag;
                            if !is_enabled {
                                if let Some(mut c) = client.take() {
                                    let _ = c.clear_activity();
                                    let _ = c.close();
                                }
                            } else if let Some(ref p) = last_presence {
                                send_presence(&mut client, &app_id, p);
                            }
                        }
                        RpcCommand::Clear => {
                            last_presence = None;
                            if let Some(c) = client.as_mut()
                                && let Err(err) = c.clear_activity()
                            {
                                debug!(?err, "Discord RPC clear_activity failed; resetting IPC");
                                let _ = c.close();
                                client = None;
                            }
                        }
                        RpcCommand::Update(presence) => {
                            last_presence = Some(presence.clone());
                            if !is_enabled {
                                continue;
                            }
                            send_presence(&mut client, &app_id, &presence);
                        }
                        RpcCommand::Shutdown => {
                            if let Some(mut c) = client.take() {
                                let _ = c.clear_activity();
                                let _ = c.close();
                            }
                            break;
                        }
                    }
                }
            })
            .ok();

        Self { tx }
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.tx.send(RpcCommand::SetEnabled(enabled));
    }

    pub fn update_track(
        &self,
        track: &Track,
        playing: bool,
        position_secs: f64,
        duration_secs: f64,
    ) {
        let large_image = track
            .thumbnail_url
            .clone()
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
            .or_else(|| {
                if !track.video_id.is_empty() {
                    Some(format!(
                        "https://i.ytimg.com/vi/{}/hqdefault.jpg",
                        track.video_id
                    ))
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "senritsu_logo".to_string());

        let _ = self.tx.send(RpcCommand::Update(TrackPresence {
            title: track.title.clone(),
            artist: track.artists_display(),
            large_image,
            playing,
            position_secs,
            duration_secs,
        }));
    }

    pub fn clear(&self) {
        let _ = self.tx.send(RpcCommand::Clear);
    }
}

impl Drop for DiscordPresence {
    fn drop(&mut self) {
        let _ = self.tx.send(RpcCommand::Shutdown);
    }
}
