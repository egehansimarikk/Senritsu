use crate::app::{Message, Page, SenritsuApp};
use crate::cover_cache::cover_thumbnail;
use crate::icons::{Icon, icon};
use crate::style;
use iced::widget::{button, column, container, row, rule, space, svg, text};
use iced::{Alignment, Element, Length};
use senritsu_core::{AuthState, ThemePalette, brand};

pub fn view<'a>(app: &'a SenritsuApp, palette: ThemePalette) -> Element<'a, Message> {
    let logo_handle = svg::Handle::from_memory(brand::LOGO_SVG_BYTES);
    let brand_header = row![
        svg(logo_handle).width(38).height(38),
        column![
            text(brand::APP_NAME)
                .size(20)
                .color(style::rgb(palette.text_primary)),
            text(brand::APP_KANJI)
                .size(12)
                .color(style::rgb(palette.accent)),
        ]
        .spacing(1),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let nav_items = [
        (Page::Home, Icon::Home, app.i18n.t("nav.home")),
        (Page::Explore, Icon::Explore, app.i18n.t("nav.explore")),
        (Page::Search, Icon::Search, app.i18n.t("nav.search")),
        (Page::Library, Icon::Library, app.i18n.t("nav.library")),
        (Page::Lyrics, Icon::Lyrics, app.i18n.t("nav.lyrics")),
    ];

    let mut nav_col = column![].spacing(6);
    for (page, nav_icon, label) in nav_items {
        let active = app.page == page
            || (app.page == Page::CollectionDetail && app.previous_page == page);
        let icon_color = if active {
            style::rgb(palette.accent)
        } else {
            style::rgba(palette.text_primary, 0.78)
        };
        let btn = button(
            row![
                icon(nav_icon, 18.0, icon_color),
                text(label).size(14),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([10, 14])
        .style(style::nav_button(palette, active))
        .on_press(Message::Navigate(page));
        nav_col = nav_col.push(btn);
    }

    // Account card (shows Guest vs Signed-In status & launches one-shot Login WebView)
    let account_card: Element<'a, Message> = match &app.auth_state {
        AuthState::Guest => container(
            column![
                text(app.i18n.t("auth.guest_mode"))
                    .size(12)
                    .color(style::rgb(palette.text_secondary)),
                button(
                    text(app.i18n.t("auth.sign_in"))
                        .size(13)
                        .align_x(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([8, 10])
                .style(style::primary_button(palette))
                .on_press(Message::StartLoginFlow),
            ]
            .spacing(8),
        )
        .padding(12)
        .width(Length::Fill)
        .style(style::elevated_card(palette, 14.0))
        .into(),
        AuthState::Authenticating => container(
            text(app.i18n.t("auth.launching_webview"))
                .size(12)
                .color(style::rgb(palette.accent)),
        )
        .padding(12)
        .width(Length::Fill)
        .style(style::elevated_card(palette, 14.0))
        .into(),
        AuthState::SignedIn { account_label } => {
            let display_name = app
                .account_profile
                .as_ref()
                .map(|p| p.display_name.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(account_label.as_str());
            let handle_opt = app
                .account_profile
                .as_ref()
                .and_then(|p| p.handle.as_deref());
            let avatar_handle = app
                .account_profile
                .as_ref()
                .and_then(|p| p.avatar_url.as_deref())
                .and_then(|url| app.cover_cache.get(url));
            let tier_label = if app.effective_is_premium() {
                app.i18n.t("player.tier.premium")
            } else {
                app.i18n.t("player.tier.standard")
            };

            let avatar = cover_thumbnail(
                avatar_handle,
                Icon::User,
                18.0,
                40.0,
                20.0,
                palette.accent,
                palette.border,
            );

            let mut meta = column![
                text(display_name)
                    .size(13)
                    .color(style::rgb(palette.text_primary)),
            ]
            .spacing(2)
            .width(Length::Fill);

            if let Some(handle) = handle_opt {
                meta = meta.push(
                    text(handle)
                        .size(11)
                        .color(style::rgb(palette.text_secondary)),
                );
            }

            meta = meta.push(
                container(
                    text(tier_label)
                        .size(10)
                        .color(style::rgb(if app.effective_is_premium() {
                            palette.accent
                        } else {
                            palette.text_secondary
                        })),
                )
                .padding([2, 8])
                .style(style::accent_badge(palette)),
            );

            container(row![avatar, meta].spacing(10).align_y(Alignment::Center))
                .padding(10)
                .width(Length::Fill)
                .style(style::elevated_card(palette, 14.0))
                .into()
        }
    };

    let settings_icon_color = if app.settings_open {
        style::rgb(palette.accent)
    } else {
        style::rgba(palette.text_primary, 0.78)
    };
    let settings_btn = button(
        row![
            icon(Icon::Settings, 18.0, settings_icon_color),
            text(app.i18n.t("nav.settings")).size(14),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([10, 14])
    .style(style::nav_button(palette, app.settings_open))
    .on_press(Message::OpenSettings);

    // Quick theme indicator chip
    let theme_chip = container(
        text(app.config.theme.display_name())
            .size(11)
            .color(style::rgb(palette.accent)),
    )
    .padding([4, 10])
    .style(style::accent_badge(palette));

    let content = column![
        brand_header,
        theme_chip,
        rule::horizontal(1),
        nav_col,
        space::vertical(),
        account_card,
        settings_btn,
    ]
    .spacing(12)
    .height(Length::Fill);

    container(content)
        .width(236)
        .height(Length::Fill)
        .padding(16)
        .style(style::glass_panel(palette, 20.0))
        .into()
}
