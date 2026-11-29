use crate::app::{Message, PlaylistModal, SenritsuApp};
use crate::cover_cache::cover_thumbnail;
use crate::icons::{Icon, icon};
use crate::style;
use iced::widget::{button, column, container, opaque, row, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length};
use senritsu_core::{PlaylistPrivacy, ThemePalette};

pub fn view<'a>(
    app: &'a SenritsuApp,
    modal: &'a PlaylistModal,
    palette: ThemePalette,
) -> Element<'a, Message> {
    let card: Element<'a, Message> = match modal {
        PlaylistModal::Create {
            title,
            description,
            privacy,
            submitting,
        } => {
            let mut privacy_row = row![].spacing(8);
            for opt in PlaylistPrivacy::ALL {
                privacy_row = privacy_row.push(
                    button(text(app.i18n.t(opt.i18n_key())).size(12))
                        .padding([7, 14])
                        .style(style::pill_button(palette, *privacy == opt))
                        .on_press(Message::CreatePlaylistPrivacyChanged(opt)),
                );
            }

            let submit_btn = if *submitting || title.trim().is_empty() {
                button(
                    text(if *submitting {
                        app.i18n.t("playlist.creating")
                    } else {
                        app.i18n.t("playlist.create_submit")
                    })
                    .size(13),
                )
                .padding([9, 20])
                .style(style::pill_button(palette, false))
            } else {
                button(text(app.i18n.t("playlist.create_submit")).size(13))
                    .padding([9, 20])
                    .style(style::primary_button(palette))
                    .on_press(Message::SubmitCreatePlaylist)
            };

            container(
                column![
                    row![
                        text(app.i18n.t("playlist.create_title"))
                            .size(20)
                            .color(style::rgb(palette.text_primary))
                            .width(Length::Fill),
                        button(icon(Icon::Close, 15.0, style::rgb(palette.text_secondary)))
                            .padding([6, 8])
                            .style(style::pill_button(palette, false))
                            .on_press(Message::ClosePlaylistModal),
                    ]
                    .align_y(Alignment::Center),
                    column![
                        text(app.i18n.t("playlist.field_title"))
                            .size(12)
                            .color(style::rgb(palette.text_secondary)),
                        text_input(app.i18n.t("playlist.placeholder_title"), title)
                            .on_input(Message::CreatePlaylistTitleChanged)
                            .on_submit(Message::SubmitCreatePlaylist)
                            .padding([10, 12])
                            .style(style::search_input(palette)),
                    ]
                    .spacing(6),
                    column![
                        text(app.i18n.t("playlist.field_desc"))
                            .size(12)
                            .color(style::rgb(palette.text_secondary)),
                        text_input(app.i18n.t("playlist.placeholder_desc"), description)
                            .on_input(Message::CreatePlaylistDescChanged)
                            .padding([10, 12])
                            .style(style::search_input(palette)),
                    ]
                    .spacing(6),
                    column![
                        text(app.i18n.t("playlist.field_privacy"))
                            .size(12)
                            .color(style::rgb(palette.text_secondary)),
                        privacy_row,
                    ]
                    .spacing(6),
                    row![
                        space::horizontal(),
                        button(text(app.i18n.t("playlist.cancel")).size(13))
                            .padding([9, 16])
                            .style(style::pill_button(palette, false))
                            .on_press(Message::ClosePlaylistModal),
                        submit_btn,
                    ]
                    .spacing(10),
                ]
                .spacing(16),
            )
            .width(460)
            .padding(24)
            .style(style::glass_panel(palette, 20.0))
            .into()
        }

        PlaylistModal::ConfirmDelete {
            browse_id,
            title,
            submitting,
        } => {
            let confirm_btn = if *submitting {
                button(text(app.i18n.t("playlist.deleting")).size(13))
                    .padding([9, 18])
                    .style(style::pill_button(palette, false))
            } else {
                button(text(app.i18n.t("playlist.delete_confirm_btn")).size(13))
                    .padding([9, 18])
                    .style(style::primary_button(palette))
                    .on_press(Message::ConfirmDeletePlaylist(browse_id.clone()))
            };

            container(
                column![
                    text(app.i18n.t("playlist.delete_title"))
                        .size(20)
                        .color(style::rgb(palette.text_primary)),
                    text(format!(
                        "\"{title}\" {}",
                        app.i18n.t("playlist.delete_confirm_prefix")
                    ))
                    .size(14)
                    .color(style::rgb(palette.text_secondary)),
                    row![
                        space::horizontal(),
                        button(text(app.i18n.t("playlist.cancel")).size(13))
                            .padding([9, 16])
                            .style(style::pill_button(palette, false))
                            .on_press(Message::ClosePlaylistModal),
                        confirm_btn,
                    ]
                    .spacing(10),
                ]
                .spacing(18),
            )
            .width(440)
            .padding(24)
            .style(style::glass_panel(palette, 20.0))
            .into()
        }

        PlaylistModal::AddToPlaylist { track } => {
            let owned_playlists: Vec<_> = app
                .library
                .playlists
                .iter()
                .filter(|p| p.is_owned)
                .collect();

            let list_body: Element<'a, Message> = if owned_playlists.is_empty() {
                container(
                    text(app.i18n.t("playlist.no_owned"))
                        .size(13)
                        .color(style::rgb(palette.text_secondary)),
                )
                .width(Length::Fill)
                .padding(16)
                .style(style::elevated_card(palette, 12.0))
                .into()
            } else {
                let mut col = column![].spacing(8);
                for pl in owned_playlists {
                    let cover = cover_thumbnail(
                        pl.thumbnail_url
                            .as_deref()
                            .and_then(|u| app.cover_cache.get(u)),
                        Icon::ListMusic,
                        16.0,
                        40.0,
                        8.0,
                        palette.accent,
                        palette.border,
                    );
                    col = col.push(
                        button(
                            row![
                                cover,
                                column![
                                    text(pl.title.as_str())
                                        .size(14)
                                        .color(style::rgb(palette.text_primary)),
                                    text(pl.subtitle.as_str())
                                        .size(11)
                                        .color(style::rgb(palette.text_secondary)),
                                ]
                                .spacing(2)
                                .width(Length::Fill),
                                icon(Icon::Plus, 16.0, style::rgb(palette.accent)),
                            ]
                            .spacing(12)
                            .align_y(Alignment::Center),
                        )
                        .width(Length::Fill)
                        .padding([8, 12])
                        .style(style::track_row_button(palette, false))
                        .on_press(Message::AddTrackToPlaylist {
                            playlist_id: pl.browse_id.clone(),
                            playlist_title: pl.title.clone(),
                            track: track.clone(),
                        }),
                    );
                }
                scrollable(col)
                    .height(Length::Fixed(280.0))
                    .width(Length::Fill)
                    .into()
            };

            container(
                column![
                    row![
                        column![
                            text(app.i18n.t("playlist.add_title"))
                                .size(19)
                                .color(style::rgb(palette.text_primary)),
                            text(format!("{} — {}", track.title, track.artists_display()))
                                .size(12)
                                .color(style::rgb(palette.text_secondary)),
                        ]
                        .spacing(2)
                        .width(Length::Fill),
                        button(icon(Icon::Close, 15.0, style::rgb(palette.text_secondary)))
                            .padding([6, 8])
                            .style(style::pill_button(palette, false))
                            .on_press(Message::ClosePlaylistModal),
                    ]
                    .align_y(Alignment::Center),
                    list_body,
                    row![
                        button(text(app.i18n.t("playlist.new")).size(13))
                            .padding([8, 14])
                            .style(style::pill_button(palette, true))
                            .on_press(Message::OpenCreatePlaylistModal),
                        space::horizontal(),
                        button(text(app.i18n.t("settings.close")).size(13))
                            .padding([8, 16])
                            .style(style::pill_button(palette, false))
                            .on_press(Message::ClosePlaylistModal),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(14),
            )
            .width(460)
            .padding(24)
            .style(style::glass_panel(palette, 20.0))
            .into()
        }
    };

    opaque(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(style::modal_scrim()),
    )
}
