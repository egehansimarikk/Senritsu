use crate::app::{Message, SenritsuApp};
use crate::cover_cache::cover_thumbnail;
use crate::icons::{Icon, icon};
use crate::style;
use crate::views::home::{PlaylistRowControls, track_card_full};
use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Alignment, Color, Element, Length};
use senritsu_core::ThemePalette;
use std::sync::Arc;

pub fn view<'a>(app: &'a SenritsuApp, palette: ThemePalette) -> Element<'a, Message> {
    let back_label = app
        .i18n
        .t("collection.back")
        .trim_start_matches('←')
        .trim();
    let back_btn = button(
        row![
            icon(Icon::ChevronLeft, 15.0, style::rgb(palette.text_secondary)),
            text(back_label).size(13),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([8, 16])
    .style(style::pill_button(palette, false))
    .on_press(Message::NavigateBack);

    if app.collection_loading {
        let title = app
            .collection_detail
            .as_ref()
            .map(|c| c.title.as_str())
            .unwrap_or_else(|| app.i18n.t("collection.loading_title"));
        return column![
            back_btn,
            container(
                column![
                    text(title)
                        .size(22)
                        .color(style::rgb(palette.text_primary)),
                    text(app.i18n.t("collection.loading_tracks"))
                        .size(14)
                        .color(style::rgb(palette.accent)),
                ]
                .spacing(10),
            )
            .width(Length::Fill)
            .padding(28)
            .style(style::glass_panel(palette, 20.0)),
        ]
        .spacing(16)
        .height(Length::Fill)
        .into();
    }

    let Some(detail) = &app.collection_detail else {
        return column![
            back_btn,
            container(
                text(app.i18n.t("collection.not_found"))
                    .size(15)
                    .color(style::rgb(palette.text_secondary)),
            )
            .width(Length::Fill)
            .padding(24)
            .style(style::glass_panel(palette, 18.0)),
        ]
        .spacing(16)
        .into();
    };

    let cover_handle = detail
        .thumbnail_url
        .as_deref()
        .and_then(|url| app.cover_cache.get(url));
    let cover_art = cover_thumbnail(
        cover_handle,
        Icon::ListMusic,
        32.0,
        96.0,
        16.0,
        palette.accent,
        palette.border,
    );

    let track_count_text = if app.collection_loading_more {
        format!(
            "{} {} ({})",
            detail.tracks.len(),
            app.i18n.t("collection.track_count"),
            app.i18n.t("collection.loading_more")
        )
    } else {
        format!(
            "{} {}",
            detail.tracks.len(),
            app.i18n.t("collection.track_count")
        )
    };
    let mut meta_col = column![
        text(detail.title.as_str())
            .size(26)
            .color(style::rgb(palette.text_primary)),
        text(if detail.subtitle.is_empty() {
            track_count_text.clone()
        } else {
            format!("{} • {}", detail.subtitle, track_count_text)
        })
        .size(13)
        .color(style::rgb(palette.text_secondary)),
    ]
    .spacing(6)
    .width(Length::Fill);

    if let Some(desc) = &detail.description
        && !desc.is_empty()
    {
        meta_col = meta_col.push(
            text(desc.as_str())
                .size(12)
                .color(style::rgba(palette.text_secondary, 0.85)),
        );
    }

    let shared_tracks: Arc<[senritsu_core::Track]> = Arc::from(detail.tracks.as_slice());

    let is_owned_playlist = detail.is_editable
        || app
            .library
            .playlists
            .iter()
            .any(|p| p.is_owned && p.browse_id == detail.browse_id);

    let mut header_actions = row![].spacing(8).align_y(Alignment::Center);
    if !detail.tracks.is_empty() {
        header_actions = header_actions.push(
            button(
                row![
                    icon(Icon::Play, 15.0, Color::WHITE),
                    text(app.i18n.t("home.play_now")).size(14),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([10, 20])
            .style(style::primary_button(palette))
            .on_press(Message::PlayFromQueue {
                queue: Arc::clone(&shared_tracks),
                index: 0,
            }),
        );
    }
    if is_owned_playlist {
        header_actions = header_actions.push(
            button(
                row![
                    icon(Icon::Trash, 14.0, style::rgb(palette.text_secondary)),
                    text(app.i18n.t("playlist.delete")).size(13),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([10, 14])
            .style(style::pill_button(palette, false))
            .on_press(Message::RequestDeletePlaylist {
                browse_id: detail.browse_id.clone(),
                title: detail.title.clone(),
            }),
        );
    }

    let header_card = container(
        row![cover_art, meta_col, header_actions]
            .spacing(18)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(20)
    .style(style::glass_panel(palette, 20.0));

    let current_id = app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.video_id.as_str());

    let tracks_view: Element<'a, Message> =
        if detail.tracks.is_empty() && detail.related_albums.is_empty() {
            container(
                text(app.i18n.t("collection.empty"))
                    .size(14)
                    .color(style::rgb(palette.text_secondary)),
            )
            .width(Length::Fill)
            .padding(24)
            .style(style::glass_panel(palette, 16.0))
            .into()
        } else {
            let total = detail.tracks.len();
            let mut list = column![].spacing(8);
            for (idx, track) in detail.tracks.iter().enumerate() {
                let is_current = current_id == Some(track.video_id.as_str());
                let is_liked = app.is_track_liked(&track.video_id);
                let msg = Message::PlayFromQueue {
                    queue: Arc::clone(&shared_tracks),
                    index: idx,
                };
                let controls = if is_owned_playlist {
                    Some(PlaylistRowControls {
                        index: idx,
                        can_move_up: idx > 0,
                        can_move_down: idx + 1 < total,
                        can_edit_item: track.set_video_id.is_some(),
                    })
                } else {
                    None
                };
                list = list.push(track_card_full(
                    track,
                    &app.cover_cache,
                    palette,
                    is_current,
                    is_liked,
                    controls,
                    msg,
                ));
            }

            // On Artist (`UC...`) detail pages, display the artist's albums below their top songs.
            if !detail.related_albums.is_empty() {
                list = list.push(
                    container(
                        text(app.i18n.t("search.filter.albums"))
                            .size(18)
                            .color(style::rgb(palette.text_primary)),
                    )
                    .padding(iced::Padding {
                        top: 14.0,
                        right: 0.0,
                        bottom: 4.0,
                        left: 0.0,
                    }),
                );
                for album in &detail.related_albums {
                    let album_cover = cover_thumbnail(
                        album
                            .thumbnail_url
                            .as_deref()
                            .and_then(|u| app.cover_cache.get(u)),
                        Icon::Disc,
                        18.0,
                        44.0,
                        10.0,
                        palette.accent,
                        palette.border,
                    );
                    list = list.push(
                        button(
                            row![
                                album_cover,
                                column![
                                    text(album.title.as_str())
                                        .size(14)
                                        .color(style::rgb(palette.text_primary)),
                                    text(album.artist.as_str())
                                        .size(12)
                                        .color(style::rgb(palette.text_secondary)),
                                ]
                                .spacing(2)
                                .width(Length::Fill),
                                icon(
                                    Icon::ChevronRight,
                                    16.0,
                                    style::rgb(palette.text_secondary),
                                ),
                            ]
                            .spacing(14)
                            .align_y(Alignment::Center),
                        )
                        .width(Length::Fill)
                        .padding([10, 14])
                        .style(style::track_row_button(palette, false))
                        .on_press(Message::OpenCollection {
                            browse_id: album.browse_id.clone(),
                            title: album.title.clone(),
                            subtitle: album.artist.clone(),
                            thumbnail_url: album.thumbnail_url.clone(),
                        }),
                    );
                }
            }

            scrollable(list.padding(iced::Padding {
                top: 0.0,
                right: 8.0,
                bottom: 12.0,
                left: 0.0,
            }))
            .id(app.collection_scroll_id.clone())
            .on_scroll(|vp| Message::CollectionScrolled(vp.absolute_offset()))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        };

    column![back_btn, header_card, tracks_view]
        .spacing(14)
        .height(Length::Fill)
        .into()
}
