use crate::app::{Message, SenritsuApp};
use crate::cover_cache::{CoverCache, cover_thumbnail};
use crate::icons::{Icon, icon};
use crate::style;
use iced::widget::{Id, button, column, container, row, scrollable, space, text};
use iced::{Alignment, Element, Length};
use senritsu_core::{ThemePalette, Track};
use std::sync::Arc;

pub fn view<'a>(app: &'a SenritsuApp, palette: ThemePalette) -> Element<'a, Message> {
    let hero = container(
        row![
            column![
                container(
                    text(app.i18n.t("app.tagline"))
                        .size(11)
                        .color(style::rgb(palette.accent)),
                )
                .padding([4, 10])
                .style(style::accent_badge(palette)),
                text(app.i18n.t("home.greeting"))
                    .size(28)
                    .color(style::rgb(palette.text_primary)),
                text(app.i18n.t("home.subtitle"))
                    .size(14)
                    .color(style::rgb(palette.text_secondary)),
            ]
            .spacing(8),
            space::horizontal(),
            button(
                row![
                    icon(Icon::Refresh, 14.0, style::rgb(palette.text_secondary)),
                    text(app.i18n.t("home.refresh")).size(13),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([10, 16])
            .style(style::pill_button(palette, false))
            .on_press(Message::RefreshHome),
        ]
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(22)
    .style(style::glass_panel(palette, 20.0));

    let mut sections_col = column![hero].spacing(20);

    let current_id = app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.video_id.as_str());

    for section in &app.home_feed.sections {
        let mut header = column![
            text(section.title.as_str())
                .size(20)
                .color(style::rgb(palette.text_primary))
        ]
        .spacing(2);

        if let Some(sub) = &section.subtitle {
            header = header.push(
                text(sub.as_str())
                    .size(12)
                    .color(style::rgb(palette.text_secondary)),
            );
        }

        let section_tracks: Arc<[Track]> =
            section.tracks.iter().take(12).cloned().collect::<Vec<_>>().into();
        let mut list = column![].spacing(8);
        for (idx, track) in section.tracks.iter().take(12).enumerate() {
            let is_current = current_id == Some(track.video_id.as_str());
            let is_liked = app.is_track_liked(&track.video_id);
            list = list.push(track_card_with_message(
                track,
                &app.cover_cache,
                palette,
                is_current,
                is_liked,
                Message::PlayFromQueue {
                    queue: Arc::clone(&section_tracks),
                    index: idx,
                },
            ));
        }

        sections_col = sections_col.push(column![header, list].spacing(10));
    }

    scrollable(sections_col.padding(iced::Padding {
        top: 0.0,
        right: 8.0,
        bottom: 12.0,
        left: 0.0,
    }))
    .id(Id::new("senritsu_home_scroll"))
    .height(Length::Fill)
    .width(Length::Fill)
    .into()
}

/// Optional reorder / remove controls shown on user-owned playlist rows.
#[derive(Debug, Clone, Copy)]
pub struct PlaylistRowControls {
    pub index: usize,
    pub can_move_up: bool,
    pub can_move_down: bool,
    pub can_edit_item: bool,
}

pub fn track_card<'a>(
    track: &'a Track,
    cover_cache: &CoverCache,
    palette: ThemePalette,
    is_current: bool,
    is_liked: bool,
) -> Element<'a, Message> {
    track_card_with_message(
        track,
        cover_cache,
        palette,
        is_current,
        is_liked,
        Message::PlayTrack(track.clone()),
    )
}

pub fn track_card_with_message<'a>(
    track: &'a Track,
    cover_cache: &CoverCache,
    palette: ThemePalette,
    is_current: bool,
    is_liked: bool,
    on_press: Message,
) -> Element<'a, Message> {
    track_card_full(track, cover_cache, palette, is_current, is_liked, None, on_press)
}

pub fn track_card_full<'a>(
    track: &'a Track,
    cover_cache: &CoverCache,
    palette: ThemePalette,
    is_current: bool,
    is_liked: bool,
    playlist_controls: Option<PlaylistRowControls>,
    on_press: Message,
) -> Element<'a, Message> {
    let art_accent = track
        .accent_hint
        .map(|[r, g, b]| senritsu_core::Rgb::new(r, g, b))
        .unwrap_or(palette.accent);

    let cover_thumb = cover_thumbnail(
        cover_cache.get_for_track(track),
        if is_current { Icon::Play } else { Icon::Music },
        18.0,
        44.0,
        10.0,
        art_accent,
        palette.border,
    );

    let info = column![
        text(track.title.as_str())
            .size(14)
            .color(if is_current {
                style::rgb(palette.accent)
            } else {
                style::rgb(palette.text_primary)
            }),
        text(track.artists_display())
            .size(12)
            .color(style::rgb(palette.text_secondary)),
    ]
    .spacing(2)
    .width(Length::Fill);

    let album_label = text(track.album.as_deref().unwrap_or(""))
        .size(12)
        .color(style::rgb(palette.text_secondary));

    let duration_str = track.duration_formatted();
    let mut main_row = row![cover_thumb, info, album_label]
        .spacing(14)
        .align_y(Alignment::Center);
    if !duration_str.is_empty() {
        main_row = main_row.push(
            text(duration_str)
                .size(12)
                .color(style::rgb(palette.text_secondary)),
        );
    }

    let play_btn = button(main_row)
        .width(Length::Fill)
        .padding([8, 12])
        .style(style::track_row_button(palette, is_current))
        .on_press(on_press);

    let like_btn = button(icon(
        if is_liked {
            Icon::HeartFilled
        } else {
            Icon::Heart
        },
        16.0,
        if is_liked {
            style::rgb(palette.accent)
        } else {
            style::rgba(palette.text_primary, 0.78)
        },
    ))
    .padding([7, 9])
    .style(style::pill_button(palette, is_liked))
    .on_press(Message::ToggleLikeTrack(track.clone()));

    let add_btn = button(icon(
        Icon::Plus,
        16.0,
        style::rgba(palette.text_primary, 0.78),
    ))
    .padding([7, 9])
    .style(style::pill_button(palette, false))
    .on_press(Message::OpenAddToPlaylistModal(track.clone()));

    let mut actions = row![like_btn, add_btn]
        .spacing(6)
        .align_y(Alignment::Center);

    if let Some(ctrl) = playlist_controls
        && ctrl.can_edit_item
    {
        let up_btn = if ctrl.can_move_up {
            button(icon(Icon::ArrowUp, 14.0, style::rgb(palette.text_secondary)))
                .padding([7, 8])
                .style(style::pill_button(palette, false))
                .on_press(Message::MovePlaylistTrack {
                    index: ctrl.index,
                    delta: -1,
                })
        } else {
            button(icon(
                Icon::ArrowUp,
                14.0,
                style::rgba(palette.text_secondary, 0.35),
            ))
            .padding([7, 8])
            .style(style::pill_button(palette, false))
        };

        let down_btn = if ctrl.can_move_down {
            button(icon(
                Icon::ArrowDown,
                14.0,
                style::rgb(palette.text_secondary),
            ))
            .padding([7, 8])
            .style(style::pill_button(palette, false))
            .on_press(Message::MovePlaylistTrack {
                index: ctrl.index,
                delta: 1,
            })
        } else {
            button(icon(
                Icon::ArrowDown,
                14.0,
                style::rgba(palette.text_secondary, 0.35),
            ))
            .padding([7, 8])
            .style(style::pill_button(palette, false))
        };

        let remove_btn = button(icon(Icon::Close, 14.0, style::rgb(palette.text_secondary)))
            .padding([7, 8])
            .style(style::pill_button(palette, false))
            .on_press(Message::RemoveTrackFromPlaylist { index: ctrl.index });

        actions = actions.push(up_btn).push(down_btn).push(remove_btn);
    }

    row![play_btn, actions]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .into()
}
