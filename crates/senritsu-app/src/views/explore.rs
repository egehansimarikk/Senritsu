use crate::app::{Message, SenritsuApp};
use crate::icons::{Icon, icon};
use crate::style;
use crate::views::home::track_card;
use iced::widget::{Id, button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length};
use senritsu_core::ThemePalette;

const MOOD_PRESETS: &[(&str, &str)] = &[
    ("Anime & J-Pop", "anime opening jpop"),
    ("Lo-Fi Chill", "lofi hip hop chill beats"),
    ("Cyberpunk / Synthwave", "synthwave cyberpunk night drive"),
    ("Focus & Study", "ambient focus instrumental"),
    ("Acoustic & Indie", "indie acoustic session"),
    ("Turkish Alt / Rock", "turkish alternative rock"),
];

pub fn view<'a>(app: &'a SenritsuApp, palette: ThemePalette) -> Element<'a, Message> {
    let header = column![
        text(app.i18n.t("explore.title"))
            .size(28)
            .color(style::rgb(palette.text_primary)),
        text(app.i18n.t("explore.subtitle"))
            .size(14)
            .color(style::rgb(palette.text_secondary)),
    ]
    .spacing(6);

    let mut moods_row_1 = row![].spacing(10);
    let mut moods_row_2 = row![].spacing(10);

    for (idx, (label, query)) in MOOD_PRESETS.iter().enumerate() {
        let chip = button(
            column![
                text(*label)
                    .size(14)
                    .color(style::rgb(palette.text_primary)),
                row![
                    icon(Icon::ChevronRight, 13.0, style::rgb(palette.accent)),
                    text(*query)
                        .size(11)
                        .color(style::rgb(palette.text_secondary)),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            ]
            .spacing(4),
        )
        .width(Length::Fill)
        .padding([14, 16])
        .style(style::track_row_button(palette, false))
        .on_press(Message::SearchQueryChanged((*query).to_string()));

        if idx < 3 {
            moods_row_1 = moods_row_1.push(chip);
        } else {
            moods_row_2 = moods_row_2.push(chip);
        }
    }

    let moods_section = column![
        text(app.i18n.t("explore.moods"))
            .size(18)
            .color(style::rgb(palette.text_primary)),
        moods_row_1,
        moods_row_2,
    ]
    .spacing(10);

    let mut content = column![header, moods_section].spacing(22);

    let current_id = app
        .playback
        .current_track
        .as_ref()
        .map(|t| t.video_id.as_str());

    if app.explore_feed.sections.is_empty() {
        content = content.push(
            container(
                text(app.i18n.t("explore.new_releases"))
                    .size(14)
                    .color(style::rgb(palette.text_secondary)),
            )
            .width(Length::Fill)
            .padding(20)
            .style(style::glass_panel(palette, 16.0)),
        );
    } else {
        for section in &app.explore_feed.sections {
            let mut list = column![].spacing(8);
            for track in section.tracks.iter().take(8) {
                let is_current = current_id == Some(track.video_id.as_str());
                let is_liked = app.is_track_liked(&track.video_id);
                list = list.push(track_card(
                    track,
                    &app.cover_cache,
                    palette,
                    is_current,
                    is_liked,
                ));
            }
            content = content.push(
                column![
                    text(section.title.as_str())
                        .size(18)
                        .color(style::rgb(palette.text_primary)),
                    list,
                ]
                .spacing(10),
            );
        }
    }

    scrollable(content.padding(iced::Padding {
        top: 0.0,
        right: 8.0,
        bottom: 12.0,
        left: 0.0,
    }))
    .id(Id::new("senritsu_explore_scroll"))
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
