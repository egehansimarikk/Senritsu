use crate::app::{Message, SenritsuApp};
use crate::cover_cache::cover_thumbnail;
use crate::icons::{Icon, icon};
use crate::style;
use crate::views::visualizer::AudioVisualizer;
use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, Path, Text};
use iced::widget::{button, canvas as canvas_widget, column, container, row, slider, stack, text};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, window};
use senritsu_audio::AudioClock;
use senritsu_core::models::format_seconds;
use senritsu_core::{AudioQuality, RepeatMode, StreamTier, ThemePalette, VisualizerMode};

pub fn view<'a>(app: &'a SenritsuApp, palette: ThemePalette) -> Element<'a, Message> {
    let (title, artist, art_color) = match &app.playback.current_track {
        Some(t) => (
            t.title.as_str(),
            t.artists_display(),
            t.accent_hint
                .map(|[r, g, b]| senritsu_core::Rgb::new(r, g, b))
                .unwrap_or(palette.accent),
        ),
        None => (
            app.i18n.t("player.nothing_playing"),
            app.i18n.t("player.select_track").to_string(),
            palette.accent,
        ),
    };

    let cover_handle = app
        .playback
        .current_track
        .as_ref()
        .and_then(|t| app.cover_cache.get_for_track(t));
    let cover = cover_thumbnail(
        cover_handle,
        Icon::Music,
        20.0,
        50.0,
        12.0,
        art_color,
        palette.border,
    );

    let mut track_meta = row![
        cover,
        column![
            text(title)
                .size(14)
                .color(style::rgb(palette.text_primary)),
            text(artist)
                .size(12)
                .color(style::rgb(palette.text_secondary)),
        ]
        .spacing(2)
        .width(Length::Fill),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .width(Length::FillPortion(3));

    if let Some(current_track) = &app.playback.current_track {
        let is_liked = app.is_track_liked(&current_track.video_id);
        track_meta = track_meta
            .push(
                button(icon(
                    if is_liked {
                        Icon::HeartFilled
                    } else {
                        Icon::Heart
                    },
                    15.0,
                    if is_liked {
                        style::rgb(palette.accent)
                    } else {
                        style::rgb(palette.text_secondary)
                    },
                ))
                .padding([6, 8])
                .style(style::pill_button(palette, is_liked))
                .on_press(Message::ToggleLikeTrack(current_track.clone())),
            )
            .push(
                button(icon(Icon::Plus, 15.0, style::rgb(palette.text_secondary)))
                    .padding([6, 8])
                    .style(style::pill_button(palette, false))
                    .on_press(Message::OpenAddToPlaylistModal(current_track.clone())),
            );
    }

    // Playback transport buttons
    let repeat_icon = match app.playback.repeat {
        RepeatMode::Off | RepeatMode::All => Icon::Repeat,
        RepeatMode::One => Icon::RepeatOne,
    };
    let repeat_active = app.playback.repeat != RepeatMode::Off;

    let controls = row![
        button(icon(
            Icon::Shuffle,
            15.0,
            if app.playback.shuffle {
                style::rgb(palette.accent)
            } else {
                style::rgb(palette.text_secondary)
            },
        ))
        .padding([7, 10])
        .style(style::pill_button(palette, app.playback.shuffle))
        .on_press(Message::ToggleShuffle),
        button(icon(
            Icon::SkipBack,
            16.0,
            style::rgb(palette.text_primary),
        ))
        .padding([7, 11])
        .style(style::pill_button(palette, false))
        .on_press(Message::PreviousTrack),
        button(icon(
            if app.playback.is_playing {
                Icon::Pause
            } else {
                Icon::Play
            },
            17.0,
            Color::WHITE,
        ))
        .padding([9, 18])
        .style(style::primary_button(palette))
        .on_press(Message::TogglePlayPause),
        button(icon(
            Icon::SkipForward,
            16.0,
            style::rgb(palette.text_primary),
        ))
        .padding([7, 11])
        .style(style::pill_button(palette, false))
        .on_press(Message::NextTrack),
        button(icon(
            repeat_icon,
            15.0,
            if repeat_active {
                style::rgb(palette.accent)
            } else {
                style::rgb(palette.text_secondary)
            },
        ))
        .padding([7, 10])
        .style(style::pill_button(palette, repeat_active))
        .on_press(Message::CycleRepeat),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    // Self-updating 60+ FPS seekbar & MM:SS time counter canvas: reads live playback progress
    // lock-free from `AudioClock` so ticking progress NEVER triggers a full-window view rebuild.
    let seekbar = canvas_widget(SeekbarProgram {
        clock: app.audio.clock(),
        has_track: app.playback.current_track.is_some(),
        fallback_position_secs: app.playback.position.as_secs_f64(),
        fallback_duration_secs: app.playback.duration.as_secs_f64().max(1.0),
        palette,
        preview_prefix: app.i18n.t("player.preview_at").to_string(),
    })
    .width(Length::Fill)
    .height(34);

    let center_transport = column![controls, seekbar]
        .spacing(4)
        .align_x(Alignment::Center)
        .width(Length::FillPortion(5));

    let codec_label = match (&app.playback.stream_codec, app.playback.stream_bitrate_kbps) {
        (Some(codec), Some(kbps)) => {
            let tier = app.playback.stream_tier.unwrap_or(StreamTier::Standard);
            format!(
                "{} • {}k • {}",
                codec.to_uppercase(),
                kbps,
                app.i18n.t(tier.i18n_key())
            )
        }
        _ => {
            let idle_key = if app.config.audio_quality == AudioQuality::High
                && app.effective_is_premium()
            {
                "player.quality_premium"
            } else if app.config.audio_quality == AudioQuality::Low {
                "player.quality_low"
            } else {
                "player.quality_standard"
            };
            app.i18n.t(idle_key).to_string()
        }
    };

    let is_muted = app.playback.volume <= 0.001;
    let right_controls = column![
        row![
            container(text(codec_label).size(10).color(style::rgb(palette.accent)))
                .padding([3, 8])
                .style(style::accent_badge(palette)),
            button(icon(
                Icon::Minimize2,
                13.0,
                style::rgb(palette.text_secondary),
            ))
            .padding([4, 7])
            .style(style::pill_button(palette, false))
            .on_press(Message::ToggleMiniPlayer),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        row![
            button(icon(
                if is_muted {
                    Icon::VolumeMute
                } else {
                    Icon::Volume
                },
                16.0,
                if is_muted {
                    style::rgb(palette.accent)
                } else {
                    style::rgb(palette.text_secondary)
                },
            ))
            .padding([4, 6])
            .style(style::pill_button(palette, is_muted))
            .on_press(Message::ToggleMute),
            slider(0.0..=1.0, app.playback.volume, Message::VolumeChanged)
                .step(0.01_f32)
                .width(105),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(6)
    .align_x(Alignment::End)
    .width(Length::FillPortion(3));

    const PLAYER_BAR_HEIGHT: f32 = 96.0;

    let foreground_row = container(
        row![track_meta, center_transport, right_controls]
            .spacing(16)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(PLAYER_BAR_HEIGHT))
    .center_y(Length::Fixed(PLAYER_BAR_HEIGHT))
    .padding([10, 18]);

    let body: Element<'a, Message> = if app.config.visualizer_mode != VisualizerMode::Off {
        let vis_layer = canvas_widget(AudioVisualizer {
            mode: app.config.visualizer_mode,
            palette,
            clock: app.audio.clock(),
            prominent: false,
        })
        .width(Length::Fill)
        .height(Length::Fixed(PLAYER_BAR_HEIGHT));

        stack![vis_layer, foreground_row]
            .width(Length::Fill)
            .height(Length::Fixed(PLAYER_BAR_HEIGHT))
            .into()
    } else {
        foreground_row.into()
    };

    container(body)
        .width(Length::Fill)
        .height(Length::Fixed(PLAYER_BAR_HEIGHT))
        .style(style::glass_panel(palette, 20.0))
        .into()
}

const TIME_LABEL_W: f32 = 42.0;

#[derive(Default)]
struct SeekbarState {
    was_hovered: bool,
}

/// Custom GPU canvas seekbar + live MM:SS time readout + hover preview timestamp.
/// Reads live `AudioClock` atomics and schedules VSync redraws only while playing or hovering,
/// keeping the rest of the application widget tree completely untouched!
struct SeekbarProgram {
    clock: AudioClock,
    has_track: bool,
    fallback_position_secs: f64,
    fallback_duration_secs: f64,
    palette: ThemePalette,
    preview_prefix: String,
}

impl SeekbarProgram {
    fn live_times(&self) -> (f64, f64) {
        if !self.has_track {
            return (0.0, 1.0);
        }
        let live_dur = self.clock.duration_secs();
        let dur = if live_dur > 1.0 {
            live_dur
        } else {
            self.fallback_duration_secs
        };
        let pos = if self.clock.is_playing() || live_dur > 1.0 {
            self.clock.position_secs().clamp(0.0, dur)
        } else {
            self.fallback_position_secs.clamp(0.0, dur)
        };
        (pos, dur)
    }

    fn bar_span(bounds_width: f32) -> (f32, f32) {
        let left = TIME_LABEL_W;
        let right = (bounds_width - TIME_LABEL_W).max(left + 20.0);
        (left, right - left)
    }
}

impl canvas::Program<Message> for SeekbarProgram {
    type State = SeekbarState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let (bar_x, bar_w) = Self::bar_span(bounds.width);

        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(pos) = cursor.position_in(bounds)
                    && pos.x >= bar_x - 6.0
                    && pos.x <= bar_x + bar_w + 6.0
                {
                    let (_, dur) = self.live_times();
                    let ratio = ((pos.x - bar_x) / bar_w.max(1.0)).clamp(0.0, 1.0) as f64;
                    return Some(canvas::Action::publish(Message::SeekTo(ratio * dur)));
                }
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let is_hovered = cursor.position_in(bounds).is_some();
                if is_hovered || state.was_hovered {
                    state.was_hovered = is_hovered;
                    return Some(canvas::Action::request_redraw());
                }
            }
            canvas::Event::Window(window::Event::RedrawRequested(_))
                if self.has_track && self.clock.is_playing() =>
            {
                return Some(canvas::Action::request_redraw());
            }
            _ => {}
        }
        None
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let (pos_secs, dur_secs) = self.live_times();
        let (bar_x, bar_w) = Self::bar_span(bounds.width);
        let track_y = bounds.height * 0.66;
        let track_h = 5.0;

        // Elapsed time label (left)
        frame.fill_text(Text {
            content: format_seconds(pos_secs as u64),
            position: Point::new(0.0, track_y - 7.0),
            color: style::rgb(self.palette.text_secondary),
            size: 11.0.into(),
            ..Text::default()
        });

        // Total duration label (right)
        frame.fill_text(Text {
            content: format_seconds(dur_secs as u64),
            position: Point::new(bar_x + bar_w + 8.0, track_y - 7.0),
            color: style::rgb(self.palette.text_secondary),
            size: 11.0.into(),
            ..Text::default()
        });

        // Background track
        frame.fill_rectangle(
            Point::new(bar_x, track_y - track_h * 0.5),
            Size::new(bar_w, track_h),
            style::rgba(self.palette.border, 0.45),
        );

        let progress = (pos_secs / dur_secs.max(1.0)).clamp(0.0, 1.0) as f32;
        let filled_w = bar_w * progress;

        // Filled active progress
        frame.fill_rectangle(
            Point::new(bar_x, track_y - track_h * 0.5),
            Size::new(filled_w, track_h),
            style::rgb(self.palette.accent),
        );

        // Playhead thumb
        let thumb = Path::circle(Point::new(bar_x + filled_w, track_y), 5.5);
        frame.fill(&thumb, style::rgb(self.palette.text_primary));

        // Hover preview tooltip & indicator
        if let Some(pos) = cursor.position_in(bounds)
            && pos.x >= bar_x
            && pos.x <= bar_x + bar_w
        {
            let hover_ratio = ((pos.x - bar_x) / bar_w.max(1.0)).clamp(0.0, 1.0) as f64;
            let preview_secs = (hover_ratio * dur_secs) as u64;
            let hover_x = pos
                .x
                .clamp(bar_x + 28.0, (bar_x + bar_w - 28.0).max(bar_x + 28.0));

            // Faint hover line
            frame.fill_rectangle(
                Point::new(pos.x - 1.0, track_y - 6.0),
                Size::new(2.0, 12.0),
                style::rgba(self.palette.accent_secondary, 0.9),
            );

            let label = format!("{} {}", self.preview_prefix, format_seconds(preview_secs));
            frame.fill_text(Text {
                content: label,
                position: Point::new(hover_x - 32.0, 1.0),
                color: style::rgb(self.palette.accent),
                size: 11.0.into(),
                ..Text::default()
            });
        }

        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        _state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        let (bar_x, bar_w) = Self::bar_span(bounds.width);
        if let Some(pos) = cursor.position_in(bounds)
            && pos.x >= bar_x - 6.0
            && pos.x <= bar_x + bar_w + 6.0
        {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}
