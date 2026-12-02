use crate::app::{Message, SenritsuApp};
use crate::cover_cache::cover_thumbnail;
use crate::icons::{Icon, icon};
use crate::style;
use crate::views::visualizer::AudioVisualizer;
use iced::widget::{
    button, canvas as canvas_widget, column, container, progress_bar, row, stack, text, tooltip,
};
use iced::{Alignment, Color, Element, Length};
use senritsu_core::{ThemePalette, VisualizerMode};

pub const MINI_PLAYER_WIDTH: f32 = 460.0;
pub const MINI_PLAYER_HEIGHT: f32 = 128.0;

/// Compact strip Mini-Player view (`460×128`): 48×48 album art, clipped track title/artist +
/// thin progress bar, mini 32-band FFT spectrum background, compact transport buttons, and a
/// prominent "Expand to Full View" button.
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
        48.0,
        10.0,
        art_color,
        palette.border,
    );

    let clock = app.audio.clock();
    let dur = clock
        .duration_secs()
        .max(app.playback.duration.as_secs_f64())
        .max(1.0);
    let pos = if app.playback.is_playing {
        clock.position_secs()
    } else {
        app.playback.position.as_secs_f64()
    };
    let progress = (pos / dur).clamp(0.0, 1.0) as f32;

    let meta = container(
        column![
            text(title)
                .size(13)
                .wrapping(text::Wrapping::None)
                .color(style::rgb(palette.text_primary)),
            text(artist)
                .size(11)
                .wrapping(text::Wrapping::None)
                .color(style::rgb(palette.text_secondary)),
            progress_bar(0.0..=1.0, progress)
                .girth(3.5)
                .length(Length::Fill),
        ]
        .spacing(4)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .clip(true);

    let expand_btn = tooltip(
        button(icon(Icon::Maximize2, 14.0, style::rgb(palette.accent)))
            .padding([7, 9])
            .style(style::pill_button(palette, true))
            .on_press(Message::ToggleMiniPlayer),
        container(
            text(app.i18n.t("mini_player.expand"))
                .size(11)
                .color(style::rgb(palette.text_primary)),
        )
        .padding([4, 8])
        .style(style::elevated_card(palette, 8.0)),
        tooltip::Position::Top,
    );

    let controls = row![
        button(icon(
            Icon::SkipBack,
            14.0,
            style::rgb(palette.text_primary),
        ))
        .padding([6, 8])
        .style(style::pill_button(palette, false))
        .on_press(Message::PreviousTrack),
        button(icon(
            if app.playback.is_playing {
                Icon::Pause
            } else {
                Icon::Play
            },
            15.0,
            Color::WHITE,
        ))
        .padding([7, 12])
        .style(style::primary_button(palette))
        .on_press(Message::TogglePlayPause),
        button(icon(
            Icon::SkipForward,
            14.0,
            style::rgb(palette.text_primary),
        ))
        .padding([6, 8])
        .style(style::pill_button(palette, false))
        .on_press(Message::NextTrack),
        expand_btn,
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    let foreground = container(
        row![cover, meta, controls]
            .spacing(10)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(MINI_PLAYER_HEIGHT))
    .center_y(Length::Fixed(MINI_PLAYER_HEIGHT))
    .padding([10, 14]);

    let vis_mode = if app.config.visualizer_mode == VisualizerMode::Off {
        VisualizerMode::SpectrumBars
    } else {
        app.config.visualizer_mode
    };

    let vis_layer = canvas_widget(AudioVisualizer {
        mode: vis_mode,
        palette,
        clock,
        prominent: false,
    })
    .width(Length::Fill)
    .height(Length::Fixed(MINI_PLAYER_HEIGHT));

    let card = container(
        stack![vis_layer, foreground]
            .width(Length::Fill)
            .height(Length::Fixed(MINI_PLAYER_HEIGHT)),
    )
    .width(Length::Fill)
    .height(Length::Fixed(MINI_PLAYER_HEIGHT))
    .style(style::glass_panel(palette, 16.0));

    container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .center_y(Length::Fill)
        .padding(6)
        .style(move |_| container::Style {
            background: Some(iced::Background::Color(style::rgb(palette.background))),
            ..Default::default()
        })
        .into()
}
