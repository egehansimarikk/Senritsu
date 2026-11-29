use crate::app::{LibraryTab, Message, SenritsuApp};
use crate::cover_cache::cover_thumbnail;
use crate::icons::{Icon, icon};
use crate::style;
use crate::views::home::track_card_with_message;
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Element, Length};
use senritsu_core::{AuthState, ThemePalette};
use std::sync::Arc;

pub fn view<'a>(app: &'a SenritsuApp, palette: ThemePalette) -> Element<'a, Message> {
    let header = text(app.i18n.t("library.title"))
        .size(28)
        .color(style::rgb(palette.text_primary));

    if matches!(app.auth_state, AuthState::Guest | AuthState::Authenticating) {
        let guest_card = container(
            column![
                text(app.i18n.t("library.guest_title"))
                    .size(20)
                    .color(style::rgb(palette.text_primary)),
                text(app.i18n.t("library.guest_desc"))
                    .size(14)
                    .color(style::rgb(palette.text_secondary)),
                text(app.i18n.t("auth.webview_note"))
                    .size(12)
                    .color(style::rgb(palette.accent)),
                button(text(app.i18n.t("auth.sign_in")).size(14))
                    .padding([12, 22])
                    .style(style::primary_button(palette))
                    .on_press(Message::StartLoginFlow),
            ]
            .spacing(14)
            .max_width(540),
        )
        .width(Length::Fill)
        .padding(28)
        .style(style::glass_panel(palette, 20.0));

        return column![header, guest_card].spacing(18).into();
    }

    let liked_label = if app.library.liked_songs.is_empty() {
        app.i18n.t("library.tab.liked").to_string()
    } else if app.library_liked_loading_more {
        format!(
            "{} ({}+)",
            app.i18n.t("library.tab.liked"),
            app.library.liked_songs.len()
        )
    } else {
        format!(
            "{} ({})",
            app.i18n.t("library.tab.liked"),
            app.library.liked_songs.len()
        )
    };

    let tabs = row![
        tab_pill(
            liked_label,
            app.library_tab == LibraryTab::Liked,
            LibraryTab::Liked,
            palette,
        ),
        tab_pill(
            app.i18n.t("library.tab.playlists").to_string(),
            app.library_tab == LibraryTab::Playlists,
            LibraryTab::Playlists,
            palette,
        ),
        tab_pill(
            app.i18n.t("library.tab.subscriptions").to_string(),
            app.library_tab == LibraryTab::Subscriptions,
            LibraryTab::Subscriptions,
            palette,
        ),
    ]
    .spacing(8);

    let current_id = app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.video_id.as_str());

    let list_view: Element<'a, Message> = match app.library_tab {
        LibraryTab::Liked => {
            let shared_liked: Arc<[senritsu_core::Track]> =
                Arc::from(app.library.liked_songs.as_slice());
            let mut col = column![].spacing(8);
            for (idx, track) in app.library.liked_songs.iter().enumerate() {
                let is_current = current_id == Some(track.video_id.as_str());
                let is_liked = app.is_track_liked(&track.video_id);
                col = col.push(track_card_with_message(
                    track,
                    &app.cover_cache,
                    palette,
                    is_current,
                    is_liked,
                    Message::PlayFromQueue {
                        queue: Arc::clone(&shared_liked),
                        index: idx,
                    },
                ));
            }
            scrollable(col.padding(iced::Padding {
                top: 0.0,
                right: 8.0,
                bottom: 12.0,
                left: 0.0,
            }))
            .id(app.library_liked_scroll_id.clone())
            .on_scroll(|vp| Message::LibraryScrolled(vp.absolute_offset()))
            .height(Length::Fill)
            .width(Length::Fill)
            .into()
        }
        LibraryTab::Playlists => {
            let new_playlist_bar = row![
                button(text(app.i18n.t("playlist.new")).size(13))
                    .padding([8, 16])
                    .style(style::primary_button(palette))
                    .on_press(Message::OpenCreatePlaylistModal),
                space::horizontal(),
            ]
            .align_y(Alignment::Center);

            let mut col = column![new_playlist_bar].spacing(10);
            for pl in &app.library.playlists {
                let pl_cover = cover_thumbnail(
                    pl.thumbnail_url
                        .as_deref()
                        .and_then(|u| app.cover_cache.get(u)),
                    Icon::ListMusic,
                    18.0,
                    44.0,
                    10.0,
                    palette.accent,
                    palette.border,
                );
                let open_btn = button(
                    row![
                        pl_cover,
                        column![
                            text(pl.title.as_str())
                                .size(14)
                                .color(style::rgb(palette.text_primary)),
                            text(pl.subtitle.as_str())
                                .size(12)
                                .color(style::rgb(palette.text_secondary)),
                        ]
                        .spacing(2)
                        .width(Length::Fill),
                        space::horizontal().width(8),
                        icon(Icon::ChevronRight, 16.0, style::rgb(palette.text_secondary)),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([10, 14])
                .style(style::track_row_button(palette, false))
                .on_press(Message::OpenCollection {
                    browse_id: pl.browse_id.clone(),
                    title: pl.title.clone(),
                    subtitle: pl.subtitle.clone(),
                    thumbnail_url: pl.thumbnail_url.clone(),
                });

                let row_el: Element<'a, Message> = if pl.is_owned {
                    let del_btn = button(
                        row![
                            icon(Icon::Trash, 13.0, style::rgb(palette.text_secondary)),
                            text(app.i18n.t("playlist.delete")).size(12),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    )
                    .padding([8, 12])
                    .style(style::pill_button(palette, false))
                    .on_press(Message::RequestDeletePlaylist {
                        browse_id: pl.browse_id.clone(),
                        title: pl.title.clone(),
                    });
                    row![open_btn, del_btn]
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .width(Length::Fill)
                        .into()
                } else {
                    open_btn.into()
                };

                col = col.push(row_el);
            }
            scrollable(col.padding(iced::Padding {
                top: 0.0,
                right: 8.0,
                bottom: 12.0,
                left: 0.0,
            }))
            .id(app.library_playlists_scroll_id.clone())
            .on_scroll(|vp| Message::LibraryScrolled(vp.absolute_offset()))
            .height(Length::Fill)
            .width(Length::Fill)
            .into()
        }
        LibraryTab::Subscriptions => {
            let mut col = column![].spacing(8);
            for artist in &app.library.subscriptions {
                let artist_cover = cover_thumbnail(
                    artist
                        .thumbnail_url
                        .as_deref()
                        .and_then(|u| app.cover_cache.get(u)),
                    Icon::Mic,
                    16.0,
                    40.0,
                    20.0,
                    palette.accent_secondary,
                    palette.border,
                );
                col = col.push(
                    container(
                        row![
                            artist_cover,
                            text(artist.name.as_str())
                                .size(14)
                                .color(style::rgb(palette.text_primary)),
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([10, 14])
                    .style(style::elevated_card(palette, 14.0)),
                );
            }
            scrollable(col)
                .id(app.library_subs_scroll_id.clone())
                .on_scroll(|vp| Message::LibraryScrolled(vp.absolute_offset()))
                .height(Length::Fill)
                .width(Length::Fill)
                .into()
        }
    };

    column![header, tabs, list_view]
        .spacing(16)
        .height(Length::Fill)
        .into()
}

fn tab_pill<'a>(
    label: String,
    active: bool,
    tab: LibraryTab,
    palette: ThemePalette,
) -> Element<'a, Message> {
    button(text(label).size(13))
        .padding([8, 16])
        .style(style::pill_button(palette, active))
        .on_press(Message::SelectLibraryTab(tab))
        .into()
}
