use crate::app::{Message, SenritsuApp};
use crate::icons::{Icon, icon};
use crate::style;
use iced::widget::{Id, button, column, container, row, scrollable, text};
use iced::{Alignment, Background, Border, Color, Element, Length};
use senritsu_core::ThemePalette;

pub const LYRICS_SCROLL_ID_STR: &str = "senritsu_lyrics_scroll";

pub fn lyrics_scroll_id() -> Id {
    Id::new(LYRICS_SCROLL_ID_STR)
}

/// Computes the index of the currently active lyric line for `current_ms` in synced lyrics.
pub fn active_lyric_index(lyrics: &senritsu_core::Lyrics, current_ms: u64) -> Option<usize> {
    if !lyrics.synced {
        return None;
    }
    lyrics
        .lines
        .iter()
        .enumerate()
        .rev()
        .find(|(_, line)| line.start_ms.is_some_and(|ms| ms <= current_ms))
        .map(|(i, _)| i)
}

pub fn view<'a>(app: &'a SenritsuApp, palette: ThemePalette) -> Element<'a, Message> {
    let Some(track) = &app.playback.current_track else {
        return container(
            column![
                icon(Icon::Lyrics, 42.0, style::rgb(palette.accent)),
                text(app.i18n.t("lyrics.empty"))
                    .size(16)
                    .color(style::rgb(palette.text_secondary)),
            ]
            .spacing(12)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .style(style::glass_panel(palette, 20.0))
        .into();
    };

    let is_synced = app.lyrics.as_ref().is_some_and(|l| l.synced);
    let badge_text = if is_synced {
        app.i18n.t("lyrics.synced_badge")
    } else {
        app.i18n.t("lyrics.static_badge")
    };

    let mut subtitle_col = column![
        text(track.title.as_str())
            .size(24)
            .color(style::rgb(palette.text_primary)),
        text(track.artists_display())
            .size(14)
            .color(style::rgb(palette.text_secondary)),
    ]
    .spacing(4)
    .width(Length::Fill);

    if is_synced {
        subtitle_col = subtitle_col.push(
            text(app.i18n.t("lyrics.seek_hint"))
                .size(11)
                .color(style::rgba(palette.accent, 0.85)),
        );
    }

    let header = row![
        subtitle_col,
        container(text(badge_text).size(11).color(style::rgb(palette.accent)))
            .padding([5, 12])
            .style(style::accent_badge(palette)),
    ]
    .align_y(Alignment::Center);

    let live_pos_secs = if app.playback.is_playing {
        app.audio.clock().position_secs()
    } else {
        app.playback.position.as_secs_f64()
    };
    let current_ms = (live_pos_secs * 1000.0) as u64;
    let mut lines_col = column![].spacing(10).padding([12, 8]);

    if let Some(lyrics) = &app.lyrics {
        let active_idx = active_lyric_index(lyrics, current_ms);

        for (idx, line) in lyrics.lines.iter().enumerate() {
            let is_active = active_idx == Some(idx);
            let line_size = if is_active { 25 } else { 19 };
            let line_color = if is_active {
                style::rgb(palette.accent)
            } else if !lyrics.synced {
                style::rgb(palette.text_primary)
            } else if active_idx.is_some_and(|a| idx < a) {
                style::rgba(palette.text_primary, 0.44)
            } else {
                style::rgba(palette.text_primary, 0.68)
            };

            if let Some(ms) = line.start_ms.filter(|_| lyrics.synced) {
                let target_secs = ms as f64 / 1000.0;
                let line_btn = button(text(line.text.as_str()).size(line_size).color(line_color))
                    .width(Length::Fill)
                    .padding([8, 12])
                    .style(move |_, status| {
                        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                        let bg = if is_active {
                            style::rgba(palette.accent, 0.14)
                        } else if hovered {
                            style::rgba(palette.surface_elevated, 0.55)
                        } else {
                            Color::TRANSPARENT
                        };
                        button::Style {
                            background: Some(Background::Color(bg)),
                            text_color: line_color,
                            border: Border {
                                radius: 12.0.into(),
                                color: if is_active {
                                    style::rgba(palette.accent, 0.35)
                                } else {
                                    Color::TRANSPARENT
                                },
                                width: 1.0,
                            },
                            ..Default::default()
                        }
                    })
                    .on_press(Message::SeekTo(target_secs));
                lines_col = lines_col.push(line_btn);
            } else {
                lines_col = lines_col.push(
                    container(text(line.text.as_str()).size(line_size).color(line_color))
                        .padding([4, 8]),
                );
            }
        }

        if let Some(src) = &lyrics.source {
            lines_col = lines_col.push(
                container(
                    text(src.as_str())
                        .size(12)
                        .color(style::rgb(palette.text_secondary)),
                )
                .padding([12, 8]),
            );
        }
    } else {
        lines_col = lines_col.push(
            text(app.i18n.t("lyrics.unavailable"))
                .size(16)
                .color(style::rgb(palette.text_secondary)),
        );
    }

    container(
        column![
            header,
            scrollable(lines_col)
                .id(lyrics_scroll_id())
                .width(Length::Fill)
                .height(Length::Fill),
        ]
        .spacing(16)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(24)
    .style(style::glass_panel(palette, 20.0))
    .into()
}
