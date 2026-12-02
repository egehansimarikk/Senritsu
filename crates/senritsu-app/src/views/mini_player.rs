use crate::app::{Message, SenritsuApp};
use crate::cover_cache::cover_thumbnail;
use crate::icons::{Icon, icon};
use crate::style;
use crate::views::visualizer::AudioVisualizer;
use iced::widget::{button, canvas as canvas_widget, column, container, row, stack, text};
use iced::{Alignment, Color, Element, Length};
use senritsu_core::{ThemePalette, VisualizerMode};

pub const MINI_PLAYER_WIDTH: f32 = 460.0;
pub const MINI_PLAYER_HEIGHT: f32 = 128.0;

/// Compact strip Mini-Player view: album art + track metadata + mini 32-band FFT spectrum
/// + core playback transport controls + Expand button.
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
        22.0,
        64.0,
        14.0,
        art_color,
        palette.border,
    );

    let meta = column![
        text(title)
            .size(14)
            .color(style::rgb(palette.text_primary)),
        text(artist)
            .size(11)
            .color(style::rgb(palette.text_secondary)),
    ]
    .spacing(3)
    .width(Length::Fill);

    let controls = row![
        button(icon(
            Icon::SkipBack,
            15.0,
            style::rgb(palette.text_primary),
        ))
        .padding([7, 9])
        .style(style::pill_button(palette, false))
        .on_press(Message::PreviousTrack),
        button(icon(
            if app.playback.is_playing {
                Icon::Pause
            } else {
                Icon::Play
            },
            16.0,
            Color::WHITE,
        ))
        .padding([8, 14])
        .style(style::primary_button(palette))
        .on_press(Message::TogglePlayPause),
        button(icon(
            Icon::SkipForward,
            15.0,
            style::rgb(palette.text_primary),
        ))
        .padding([7, 9])
        .style(style::pill_button(palette, false))
        .on_press(Message::NextTrack),
        button(icon(
            Icon::Maximize2,
            14.0,
            style::rgb(palette.text_secondary),
        ))
        .padding([7, 9])
        .style(style::pill_button(palette, false))
        .on_press(Message::ToggleMiniPlayer),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let foreground = container(
        row![cover, meta, controls]
            .spacing(12)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .center_y(Length::Fill)
    .padding([12, 16]);

    let vis_mode = if app.config.visualizer_mode == VisualizerMode::Off {
        VisualizerMode::SpectrumBars
    } else {
        app.config.visualizer_mode
    };

    let vis_layer = canvas_widget(AudioVisualizer {
        mode: vis_mode,
        palette,
        clock: app.audio.clock(),
        prominent: false,
    })
    .width(Length::Fill)
    .height(Length::Fill);

    let card = container(
        stack![vis_layer, foreground]
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(style::glass_panel(palette, 18.0));

    container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(8)
        .style(move |_| container::Style {
            background: Some(iced::Background::Color(style::rgb(palette.background))),
            ..Default::default()
        })
        .into()
}
