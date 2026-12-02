use crate::app::{Message, SenritsuApp};
use crate::cover_cache::cover_thumbnail;
use crate::icons::{Icon, icon};
use crate::style;
use crate::views::home::track_card_with_message;
use iced::widget::{Id, button, column, container, row, scrollable, text, text_input};
use iced::{Alignment, Color, Element, Length};
use senritsu_core::{SearchFilter, SearchResultItem, ThemePalette, Track};
use std::sync::Arc;

pub fn search_input_id() -> Id {
    Id::new("senritsu_search_input")
}

pub fn view<'a>(app: &'a SenritsuApp, palette: ThemePalette) -> Element<'a, Message> {
    let input = text_input(app.i18n.t("search.placeholder"), &app.search_query)
        .id(search_input_id())
        .on_input(Message::SearchQueryChanged)
        .on_submit(Message::SubmitSearch)
        .padding([12, 16])
        .size(15)
        .style(style::search_input(palette))
        .width(Length::Fill);

    let search_btn = button(
        row![
            icon(Icon::Search, 15.0, Color::WHITE),
            text(app.i18n.t("search.button")).size(14),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
    )
    .padding([12, 20])
    .style(style::primary_button(palette))
    .on_press(Message::SubmitSearch);

    let search_bar = row![input, search_btn]
        .spacing(10)
        .align_y(Alignment::Center);

    let mut filter_pills = row![].spacing(8);
    for filter in SearchFilter::ALL {
        let selected = app.search_filter == filter;
        filter_pills = filter_pills.push(
            button(text(app.i18n.t(filter.i18n_key())).size(13))
                .padding([7, 14])
                .style(style::pill_button(palette, selected))
                .on_press(Message::SearchFilterSelected(filter)),
        );
    }

    let current_id = app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.video_id.as_str());

    let body: Element<'a, Message> = if app.search_loading {
        container(
            text(app.i18n.t("search.searching"))
                .size(15)
                .color(style::rgb(palette.accent)),
        )
        .width(Length::Fill)
        .padding(32)
        .style(style::glass_panel(palette, 16.0))
        .into()
    } else if let Some(results) = &app.search_results {
        if results.items.is_empty() {
            container(
                text(app.i18n.t("search.no_results"))
                    .size(14)
                    .color(style::rgb(palette.text_secondary)),
            )
            .width(Length::Fill)
            .padding(28)
            .style(style::glass_panel(palette, 16.0))
            .into()
        } else {
            let song_queue: Arc<[Track]> = results
                .items
                .iter()
                .filter_map(|item| match item {
                    SearchResultItem::Song(t) => Some(t.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .into();

            let mut song_idx = 0usize;
            let mut list = column![].spacing(8);
            for item in &results.items {
                match item {
                    SearchResultItem::Song(track) => {
                        let is_current = current_id == Some(track.video_id.as_str());
                        let is_liked = app.is_track_liked(&track.video_id);
                        let idx = song_idx;
                        song_idx += 1;
                        list = list.push(track_card_with_message(
                            track,
                            &app.cover_cache,
                            palette,
                            is_current,
                            is_liked,
                            Message::PlayFromQueue {
                                queue: Arc::clone(&song_queue),
                                index: idx,
                            },
                        ));
                    }
                    SearchResultItem::Album(album) => {
                        let cover = album
                            .thumbnail_url
                            .as_deref()
                            .and_then(|u| app.cover_cache.get(u));
                        list = list.push(clickable_collection_row(
                            cover,
                            Icon::Disc,
                            &album.title,
                            &album.artist,
                            &album.browse_id,
                            album.thumbnail_url.clone(),
                            palette,
                        ));
                    }
                    SearchResultItem::Artist(artist) => {
                        let cover = artist
                            .thumbnail_url
                            .as_deref()
                            .and_then(|u| app.cover_cache.get(u));
                        let sub = artist
                            .subscribers
                            .as_deref()
                            .unwrap_or_else(|| app.i18n.t("search.filter.artists"));
                        list = list.push(clickable_artist_row(
                            cover,
                            &artist.name,
                            sub,
                            &artist.browse_id,
                            artist.thumbnail_url.clone(),
                            palette,
                        ));
                    }
                    SearchResultItem::Playlist(pl) => {
                        let cover = pl
                            .thumbnail_url
                            .as_deref()
                            .and_then(|u| app.cover_cache.get(u));
                        list = list.push(clickable_collection_row(
                            cover,
                            Icon::ListMusic,
                            &pl.title,
                            &pl.subtitle,
                            &pl.browse_id,
                            pl.thumbnail_url.clone(),
                            palette,
                        ));
                    }
                }
            }
            scrollable(list.padding(iced::Padding {
                top: 0.0,
                right: 8.0,
                bottom: 12.0,
                left: 0.0,
            }))
            .id(app.search_scroll_id.clone())
            .height(Length::Fill)
            .width(Length::Fill)
            .into()
        }
    } else {
        container(
            text(app.i18n.t("search.empty_prompt"))
                .size(14)
                .color(style::rgb(palette.text_secondary)),
        )
        .width(Length::Fill)
        .padding(28)
        .style(style::glass_panel(palette, 16.0))
        .into()
    };

    column![search_bar, filter_pills, body]
        .spacing(14)
        .height(Length::Fill)
        .into()
}

fn clickable_collection_row<'a>(
    cover: Option<iced::widget::image::Handle>,
    fallback_icon: Icon,
    title: &'a str,
    subtitle: &'a str,
    browse_id: &str,
    thumbnail_url: Option<String>,
    palette: ThemePalette,
) -> Element<'a, Message> {
    let thumb = cover_thumbnail(
        cover,
        fallback_icon,
        18.0,
        44.0,
        10.0,
        palette.accent,
        palette.border,
    );
    button(
        row![
            thumb,
            column![
                text(title).size(14).color(style::rgb(palette.text_primary)),
                text(subtitle)
                    .size(12)
                    .color(style::rgb(palette.text_secondary)),
            ]
            .spacing(2)
            .width(Length::Fill),
            icon(Icon::ChevronRight, 16.0, style::rgb(palette.text_secondary)),
        ]
        .spacing(14)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([10, 14])
    .style(style::track_row_button(palette, false))
    .on_press(Message::OpenCollection {
        browse_id: browse_id.to_string(),
        title: title.to_string(),
        subtitle: subtitle.to_string(),
        thumbnail_url,
    })
    .into()
}

fn clickable_artist_row<'a>(
    cover: Option<iced::widget::image::Handle>,
    name: &'a str,
    subtitle: &'a str,
    browse_id: &str,
    thumbnail_url: Option<String>,
    palette: ThemePalette,
) -> Element<'a, Message> {
    let thumb = cover_thumbnail(
        cover,
        Icon::Mic,
        18.0,
        44.0,
        22.0,
        palette.accent_secondary,
        palette.border,
    );
    button(
        row![
            thumb,
            column![
                text(name).size(14).color(style::rgb(palette.text_primary)),
                text(subtitle)
                    .size(12)
                    .color(style::rgb(palette.text_secondary)),
            ]
            .spacing(2)
            .width(Length::Fill),
            icon(Icon::ChevronRight, 16.0, style::rgb(palette.text_secondary)),
        ]
        .spacing(14)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([10, 14])
    .style(style::track_row_button(palette, false))
    .on_press(Message::OpenCollection {
        browse_id: browse_id.to_string(),
        title: name.to_string(),
        subtitle: subtitle.to_string(),
        thumbnail_url,
    })
    .into()
}
