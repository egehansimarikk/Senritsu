use crate::app::{Message, SenritsuApp, SettingsTab};
use crate::icons::{Icon, icon};
use crate::style;
use crate::updater::{self, UpdateState};
use iced::widget::{
    button, column, container, image, opaque, pick_list, progress_bar, row, rule, scrollable,
    slider, space, svg, text, text_input, toggler,
};
use iced::{Alignment, Color, ContentFit, Element, Length};
use senritsu_core::{
    AccountSubscription, AudioQuality, AuthState, Language, PlaybackEffect, PremiumMode, ThemeId,
    ThemePalette, VisualizerMode, brand,
};

pub fn view<'a>(app: &'a SenritsuApp, palette: ThemePalette) -> Element<'a, Message> {
    let header = row![
        column![
            text(app.i18n.t("settings.title"))
                .size(22)
                .color(style::rgb(palette.text_primary)),
            text(app.i18n.t(tab_subtitle_key(app.settings_tab)))
                .size(12)
                .color(style::rgb(palette.text_secondary)),
        ]
        .spacing(2),
        space::horizontal(),
        button(text(app.i18n.t("settings.close")).size(13))
            .padding([8, 18])
            .style(style::pill_button(palette, false))
            .on_press(Message::CloseSettings),
    ]
    .align_y(Alignment::Center);

    // Left category navigation sidebar
    let nav_sidebar = container(
        column![
            category_button(
                Icon::Palette,
                app.i18n.t("settings.tab.appearance"),
                app.settings_tab == SettingsTab::Appearance,
                SettingsTab::Appearance,
                palette,
            ),
            category_button(
                Icon::Headphones,
                app.i18n.t("settings.tab.audio"),
                app.settings_tab == SettingsTab::Audio,
                SettingsTab::Audio,
                palette,
            ),
            category_button(
                Icon::Sliders,
                app.i18n.t("settings.tab.equalizer"),
                app.settings_tab == SettingsTab::Equalizer,
                SettingsTab::Equalizer,
                palette,
            ),
            category_button(
                Icon::Shield,
                app.i18n.t("settings.tab.account"),
                app.settings_tab == SettingsTab::Account,
                SettingsTab::Account,
                palette,
            ),
            space::vertical(),
            text(format!("{} v{}", brand::APP_NAME, brand::APP_VERSION))
                .size(11)
                .color(style::rgba(palette.text_secondary, 0.75)),
        ]
        .spacing(8)
        .height(Length::Fill),
    )
    .width(210)
    .height(Length::Fill)
    .padding(12)
    .style(style::elevated_card(palette, 16.0));

    let active_panel = match app.settings_tab {
        SettingsTab::Appearance => view_appearance(app, palette),
        SettingsTab::Audio => view_audio(app, palette),
        SettingsTab::Equalizer => view_equalizer(app, palette),
        SettingsTab::Account => view_account(app, palette),
    };

    let right_body = scrollable(
        container(active_panel)
            .width(Length::Fill)
            .padding(iced::Padding {
                top: 2.0,
                right: 12.0,
                bottom: 16.0,
                left: 2.0,
            }),
    )
    .width(Length::Fill)
    .height(Length::Fill);

    let split = row![nav_sidebar, right_body]
        .spacing(18)
        .height(Length::Fill);

    let modal_card = container(column![header, rule::horizontal(1), split].spacing(16))
        .width(840)
        .height(620)
        .padding(24)
        .style(style::glass_panel(palette, 22.0));

    // Wrap the modal backdrop in `opaque(...)` so scroll wheel, clicks, and hovers NEVER
    // bleed through to the page underneath while Settings is open.
    opaque(
        container(modal_card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(style::modal_scrim()),
    )
}

fn tab_subtitle_key(tab: SettingsTab) -> &'static str {
    match tab {
        SettingsTab::Appearance => "settings.subtitle.appearance",
        SettingsTab::Audio => "settings.subtitle.audio",
        SettingsTab::Equalizer => "settings.subtitle.equalizer",
        SettingsTab::Account => "settings.subtitle.account",
    }
}

fn category_button<'a>(
    cat_icon: Icon,
    label: &'a str,
    active: bool,
    tab: SettingsTab,
    palette: ThemePalette,
) -> Element<'a, Message> {
    let icon_color = if active {
        style::rgb(palette.accent)
    } else {
        style::rgb(palette.text_secondary)
    };
    button(
        row![icon(cat_icon, 16.0, icon_color), text(label).size(13)]
            .spacing(10)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([11, 14])
    .style(style::nav_button(palette, active))
    .on_press(Message::SelectSettingsTab(tab))
    .into()
}

fn settings_card<'a>(
    title: &'a str,
    content: impl Into<Element<'a, Message>>,
    palette: ThemePalette,
) -> Element<'a, Message> {
    container(
        column![
            text(title).size(14).color(style::rgb(palette.accent)),
            content.into(),
        ]
        .spacing(12),
    )
    .width(Length::Fill)
    .padding(16)
    .style(style::elevated_card(palette, 14.0))
    .into()
}

fn view_appearance<'a>(app: &'a SenritsuApp, palette: ThemePalette) -> Element<'a, Message> {
    let mut lang_row = row![].spacing(8);
    for lang in Language::ALL {
        let selected = app.config.language == lang;
        lang_row = lang_row.push(
            button(text(lang.native_name()).size(13))
                .padding([8, 16])
                .style(style::pill_button(palette, selected))
                .on_press(Message::SetLanguage(lang)),
        );
    }

    let mut theme_grid_top = row![].spacing(8);
    let mut theme_grid_bot = row![].spacing(8);
    for (idx, theme_id) in ThemeId::ALL.iter().enumerate() {
        let selected = app.config.theme == *theme_id;
        let preview = theme_id.palette();
        let chip = button(
            row![
                icon(Icon::Dot, 12.0, style::rgb(preview.accent)),
                text(theme_id.display_name()).size(12),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([10, 12])
        .style(style::pill_button(palette, selected))
        .on_press(Message::SetTheme(*theme_id));

        if idx < 3 {
            theme_grid_top = theme_grid_top.push(chip);
        } else {
            theme_grid_bot = theme_grid_bot.push(chip);
        }
    }

    let mut vis_row = row![].spacing(8);
    for mode in VisualizerMode::ALL {
        let selected = app.config.visualizer_mode == mode;
        vis_row = vis_row.push(
            button(
                text(app.i18n.t(mode.i18n_key()))
                    .size(12)
                    .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([8, 12])
            .style(style::pill_button(palette, selected))
            .on_press(Message::SetVisualizerMode(mode)),
        );
    }

    let effects_col = column![
        row![
            text(app.i18n.t("settings.adaptive_accent"))
                .size(13)
                .color(style::rgb(palette.text_primary))
                .width(Length::Fill),
            toggler(app.config.adaptive_album_accent).on_toggle(Message::ToggleAdaptiveAccent),
        ]
        .align_y(Alignment::Center),
        rule::horizontal(1),
        row![
            text(app.i18n.t("settings.anime_atmosphere"))
                .size(13)
                .color(style::rgb(palette.text_primary))
                .width(Length::Fill),
            toggler(app.config.anime_atmosphere_enabled).on_toggle(Message::ToggleAnimeAtmosphere),
        ]
        .align_y(Alignment::Center),
        rule::horizontal(1),
        row![
            text(app.i18n.t("settings.lyrics_reading"))
                .size(13)
                .color(style::rgb(palette.text_primary))
                .width(Length::Fill),
            toggler(app.config.show_lyrics_reading).on_toggle(Message::ToggleLyricsReading),
        ]
        .align_y(Alignment::Center),
        rule::horizontal(1),
        column![
            text(app.i18n.t("settings.visualizer_mode"))
                .size(13)
                .color(style::rgb(palette.text_primary)),
            vis_row,
        ]
        .spacing(8),
    ]
    .spacing(12);

    column![
        settings_card(app.i18n.t("settings.section.language"), lang_row, palette),
        settings_card(
            app.i18n.t("settings.section.appearance"),
            column![theme_grid_top, theme_grid_bot].spacing(8),
            palette,
        ),
        settings_card(app.i18n.t("settings.section.effects"), effects_col, palette),
    ]
    .spacing(14)
    .into()
}

fn view_audio<'a>(app: &'a SenritsuApp, palette: ThemePalette) -> Element<'a, Message> {
    let mut quality_row = row![].spacing(8);
    for q in AudioQuality::ALL {
        let selected = app.config.audio_quality == q;
        quality_row = quality_row.push(
            button(text(app.i18n.t(q.i18n_key())).size(12))
                .padding([8, 14])
                .style(style::pill_button(palette, selected))
                .on_press(Message::SetAudioQuality(q)),
        );
    }

    let mut premium_mode_row = row![].spacing(8);
    for mode in PremiumMode::ALL {
        let selected = app.config.premium_mode == mode;
        premium_mode_row = premium_mode_row.push(
            button(text(app.i18n.t(mode.i18n_key())).size(12))
                .padding([8, 12])
                .style(style::pill_button(palette, selected))
                .on_press(Message::SetPremiumMode(mode)),
        );
    }

    let tier_status_key = match (&app.auth_state, app.subscription, app.config.premium_mode) {
        (AuthState::Guest | AuthState::Authenticating, _, _) => "settings.account_tier.guest",
        (AuthState::SignedIn { .. }, _, PremiumMode::ForcePremium) => {
            "settings.account_tier.premium"
        }
        (AuthState::SignedIn { .. }, _, PremiumMode::ForceFree) => "settings.account_tier.free",
        (AuthState::SignedIn { .. }, AccountSubscription::Premium, _) => {
            "settings.account_tier.premium"
        }
        (AuthState::SignedIn { .. }, AccountSubscription::Free, _) => "settings.account_tier.free",
        (AuthState::SignedIn { .. }, AccountSubscription::Unknown, _) => {
            "settings.account_tier.unknown"
        }
    };

    let quality_content = column![
        row![
            text(app.i18n.t("settings.audio_quality"))
                .size(13)
                .color(style::rgb(palette.text_primary))
                .width(Length::Fill),
            quality_row,
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        rule::horizontal(1),
        row![
            text(app.i18n.t("settings.premium_mode"))
                .size(13)
                .color(style::rgb(palette.text_primary))
                .width(Length::Fill),
            premium_mode_row,
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        container(
            text(app.i18n.t(tier_status_key))
                .size(12)
                .color(style::rgb(if app.effective_is_premium() {
                    palette.accent
                } else {
                    palette.text_secondary
                })),
        )
        .padding([6, 12])
        .style(style::accent_badge(palette)),
        text(app.i18n.t("settings.premium_quality_note"))
            .size(11)
            .color(style::rgb(palette.text_secondary)),
        rule::horizontal(1),
        row![
            text(app.i18n.t("settings.crossfade"))
                .size(13)
                .color(style::rgb(palette.text_primary))
                .width(Length::Fill),
            slider(
                0.0..=8.0,
                app.config.crossfade_secs as f32,
                |v| Message::SetCrossfadeSecs(v.round() as u8),
            )
            .step(1.0_f32)
            .width(150),
            text(if app.config.crossfade_secs == 0 {
                app.i18n.t("settings.crossfade_gapless").to_string()
            } else {
                format!("{}s", app.config.crossfade_secs)
            })
            .size(12)
            .color(style::rgb(palette.accent))
            .width(72),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    ]
    .spacing(12);

    // Clean PipeWire/PulseAudio filtered device selector
    let default_label = app.i18n.t("settings.system_default").to_string();
    let mut device_options = vec![default_label.clone()];
    for dev in &app.output_devices {
        if !device_options.contains(&dev.name) {
            device_options.push(dev.name.clone());
        }
    }
    let selected_device = app
        .config
        .output_device
        .clone()
        .filter(|d| device_options.contains(d))
        .unwrap_or(default_label);

    let output_content = column![
        text(app.i18n.t("settings.output_device"))
            .size(13)
            .color(style::rgb(palette.text_primary)),
        pick_list(device_options, Some(selected_device), Message::SetOutputDevice)
            .width(Length::Fill)
            .padding([10, 12]),
    ]
    .spacing(8);

    let integrations_content = column![
        row![
            text(app.i18n.t("settings.media_controls"))
                .size(13)
                .color(style::rgb(palette.text_primary))
                .width(Length::Fill),
            toggler(app.config.media_controls_enabled).on_toggle(Message::ToggleMediaControls),
        ]
        .align_y(Alignment::Center),
        rule::horizontal(1),
        row![
            text(app.i18n.t("settings.discord_rpc"))
                .size(13)
                .color(style::rgb(palette.text_primary))
                .width(Length::Fill),
            toggler(app.config.discord_rpc_enabled).on_toggle(Message::ToggleDiscordRpc),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(12);

    let ytdlp_source_label = match &app.ytdlp_status {
        Some(status) => app.i18n.t(status.source.i18n_key()),
        None => app.i18n.t("settings.ytdlp.checking"),
    };
    let ytdlp_version_label = app
        .ytdlp_status
        .as_ref()
        .and_then(|s| s.version.as_deref())
        .unwrap_or("—");

    let ytdlp_btn: Element<'a, Message> = if app.ytdlp_updating {
        button(text(app.i18n.t("settings.ytdlp.updating")).size(12))
            .padding([8, 14])
            .style(style::pill_button(palette, false))
            .into()
    } else {
        button(
            row![
                icon(Icon::Download, 14.0, Color::WHITE),
                text(app.i18n.t("settings.ytdlp.update_btn")).size(12),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([8, 14])
        .style(style::primary_button(palette))
        .on_press(Message::UpdateYtDlp)
        .into()
    };

    let mut ytdlp_content = column![
        row![
            column![
                row![
                    text(format!("{}:", app.i18n.t("settings.ytdlp.source_label")))
                        .size(12)
                        .color(style::rgb(palette.text_secondary)),
                    container(
                        text(ytdlp_source_label)
                            .size(11)
                            .color(style::rgb(palette.accent)),
                    )
                    .padding([2, 8])
                    .style(style::accent_badge(palette)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                row![
                    text(format!("{}:", app.i18n.t("settings.ytdlp.version_label")))
                        .size(12)
                        .color(style::rgb(palette.text_secondary)),
                    text(ytdlp_version_label)
                        .size(12)
                        .color(style::rgb(palette.text_primary)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            ]
            .spacing(6)
            .width(Length::Fill),
            ytdlp_btn,
        ]
        .spacing(12)
        .align_y(Alignment::Center),
        text(app.i18n.t("settings.ytdlp.hint"))
            .size(11)
            .color(style::rgb(palette.text_secondary)),
    ]
    .spacing(10);

    if let Some(err) = &app.ytdlp_error {
        ytdlp_content = ytdlp_content.push(
            text(format!("{}: {err}", app.i18n.t("status.error_prefix")))
                .size(11)
                .color(style::rgb(palette.accent)),
        );
    }

    column![
        settings_card(app.i18n.t("settings.section.audio"), quality_content, palette),
        settings_card(app.i18n.t("settings.section.output"), output_content, palette),
        settings_card(app.i18n.t("settings.section.ytdlp"), ytdlp_content, palette),
        settings_card(
            app.i18n.t("settings.section.integrations"),
            integrations_content,
            palette,
        ),
    ]
    .spacing(14)
    .into()
}

fn view_equalizer<'a>(app: &'a SenritsuApp, palette: ThemePalette) -> Element<'a, Message> {
    // Compact 3-way segmented pill selector for real-time Playback DSP Effects
    let mut effect_pills = row![].spacing(8);
    for effect in PlaybackEffect::ALL {
        let selected = app.config.playback_effect == effect;
        effect_pills = effect_pills.push(
            button(
                text(app.i18n.t(effect.i18n_key()))
                    .size(12)
                    .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([9, 12])
            .style(style::pill_button(palette, selected))
            .on_press(Message::SetPlaybackEffect(effect)),
        );
    }

    let mut effects_dsp_col = column![
        text(app.i18n.t("effect.subtitle"))
            .size(12)
            .color(style::rgb(palette.text_secondary)),
        effect_pills,
    ]
    .spacing(10);

    if app.config.playback_effect != PlaybackEffect::Normal {
        effects_dsp_col = effects_dsp_col.push(
            row![
                text(app.i18n.t("effect.speed_ratio"))
                    .size(12)
                    .color(style::rgb(palette.text_secondary))
                    .width(150),
                slider(
                    0.75..=1.35,
                    app.config.effect_speed,
                    Message::SetEffectSpeed,
                )
                .step(0.01_f32)
                .width(Length::Fill),
                text(format!("{:.2}x", app.config.effect_speed))
                    .size(12)
                    .color(style::rgb(palette.accent))
                    .width(52),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );
    }

    let controls_row = row![
        text(app.i18n.t("settings.eq_enabled"))
            .size(13)
            .color(style::rgb(palette.text_primary))
            .width(Length::Fill),
        button(
            row![
                icon(Icon::Upload, 13.0, style::rgb(palette.text_primary)),
                text(app.i18n.t("settings.eq_import_autoeq")).size(12),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([7, 12])
        .style(style::pill_button(palette, false))
        .on_press(Message::ImportAutoEqFile),
        button(text(app.i18n.t("settings.eq_reset")).size(12))
            .padding([7, 14])
            .style(style::pill_button(palette, false))
            .on_press(Message::ResetEq),
        toggler(app.config.eq.enabled).on_toggle(Message::ToggleEq),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let preset_save_row = row![
        text_input(
            app.i18n.t("settings.eq_preset_placeholder"),
            &app.eq_preset_name_input,
        )
        .on_input(Message::EqPresetNameChanged)
        .on_submit(Message::SaveEqPreset)
        .padding([7, 12])
        .size(12)
        .style(style::search_input(palette))
        .width(Length::Fill),
        button(
            row![
                icon(Icon::Save, 13.0, Color::WHITE),
                text(app.i18n.t("settings.eq_save_preset")).size(12),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([7, 14])
        .style(style::primary_button(palette))
        .on_press(Message::SaveEqPreset),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut presets_col = column![preset_save_row].spacing(10);
    if !app.config.eq_presets.is_empty() {
        let mut preset_list = column![].spacing(6);
        for (idx, preset) in app.config.eq_presets.iter().enumerate() {
            preset_list = preset_list.push(
                row![
                    button(text(preset.name.as_str()).size(12))
                        .width(Length::Fill)
                        .padding([6, 12])
                        .style(style::pill_button(palette, false))
                        .on_press(Message::ApplyEqPreset(idx)),
                    button(icon(Icon::Trash, 13.0, style::rgb(palette.text_secondary)))
                        .padding([6, 8])
                        .style(style::pill_button(palette, false))
                        .on_press(Message::DeleteEqPreset(idx)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }
        presets_col = presets_col.push(preset_list);
    }

    let mut eq_bands_col = column![].spacing(10);
    for (idx, band) in app.config.eq.bands.iter().enumerate() {
        let freq_label = if band.frequency_hz >= 1000.0 {
            format!("{} kHz", (band.frequency_hz / 1000.0) as u32)
        } else {
            format!("{} Hz", band.frequency_hz as u32)
        };
        let gain_label = format!("{:+.1} dB", band.gain_db);
        eq_bands_col = eq_bands_col.push(
            row![
                text(freq_label)
                    .size(12)
                    .color(style::rgb(palette.text_secondary))
                    .width(60),
                slider(-12.0..=12.0, band.gain_db, move |val| {
                    Message::SetEqBand(idx, val)
                })
                .step(0.5_f32)
                .width(Length::Fill),
                text(gain_label)
                    .size(12)
                    .color(style::rgb(palette.accent))
                    .width(62),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        );
    }

    column![
        settings_card(
            app.i18n.t("settings.section.effects_dsp"),
            effects_dsp_col,
            palette,
        ),
        settings_card(app.i18n.t("settings.section.eq_status"), controls_row, palette),
        settings_card(app.i18n.t("settings.section.eq_presets"), presets_col, palette),
        settings_card(app.i18n.t("settings.section.eq_bands"), eq_bands_col, palette),
    ]
    .spacing(14)
    .into()
}

fn view_account<'a>(app: &'a SenritsuApp, palette: ThemePalette) -> Element<'a, Message> {
    let account_action: Element<'a, Message> = match &app.auth_state {
        AuthState::SignedIn { .. } => button(text(app.i18n.t("auth.sign_out")).size(13))
            .padding([9, 18])
            .style(style::pill_button(palette, false))
            .on_press(Message::SignOut)
            .into(),
        _ => button(text(app.i18n.t("auth.sign_in")).size(13))
            .padding([9, 18])
            .style(style::primary_button(palette))
            .on_press(Message::StartLoginFlow)
            .into(),
    };

    let profile_row: Element<'a, Message> = match &app.auth_state {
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
            let is_premium = app.effective_is_premium();
            let tier_label = if is_premium {
                app.i18n.t("player.tier.premium")
            } else {
                app.i18n.t("player.tier.standard")
            };

            let avatar_size = 46.0;
            let avatar_radius = 23.0;
            let avatar: Element<'a, Message> = if let Some(img_handle) = avatar_handle {
                container(
                    image(img_handle)
                        .width(avatar_size)
                        .height(avatar_size)
                        .content_fit(ContentFit::Cover)
                        .border_radius(avatar_radius),
                )
                .width(avatar_size)
                .height(avatar_size)
                .style(move |_| container::Style {
                    border: iced::Border {
                        radius: avatar_radius.into(),
                        color: style::rgba(palette.accent, 0.55),
                        width: 1.5,
                    },
                    ..Default::default()
                })
                .into()
            } else {
                let initial = display_name
                    .chars()
                    .find(|c| !c.is_whitespace())
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_else(|| "S".to_string());
                container(text(initial).size(19).color(Color::WHITE))
                    .width(avatar_size)
                    .height(avatar_size)
                    .center_x(avatar_size)
                    .center_y(avatar_size)
                    .style(move |_| container::Style {
                        background: Some(iced::Background::Color(style::rgba(
                            palette.accent,
                            0.88,
                        ))),
                        border: iced::Border {
                            radius: avatar_radius.into(),
                            color: style::rgba(palette.border, 0.55),
                            width: 1.5,
                        },
                        ..Default::default()
                    })
                    .into()
            };

            let mut info_col = column![
                text(display_name)
                    .size(15)
                    .color(style::rgb(palette.text_primary)),
            ]
            .spacing(3)
            .width(Length::Fill);

            if let Some(handle) = handle_opt {
                info_col = info_col.push(
                    text(handle)
                        .size(12)
                        .color(style::rgb(palette.text_secondary)),
                );
            }

            info_col = info_col.push(
                container(
                    text(tier_label)
                        .size(10)
                        .color(style::rgb(if is_premium {
                            palette.accent
                        } else {
                            palette.text_secondary
                        })),
                )
                .padding([2, 9])
                .style(style::accent_badge(palette)),
            );

            row![avatar, info_col, account_action]
                .spacing(14)
                .align_y(Alignment::Center)
                .into()
        }
        AuthState::Authenticating => row![
            text(app.i18n.t("auth.waiting_window"))
                .size(14)
                .color(style::rgb(palette.accent))
                .width(Length::Fill),
            account_action,
        ]
        .spacing(14)
        .align_y(Alignment::Center)
        .into(),
        AuthState::Guest => row![
            text(app.i18n.t("auth.guest_not_signed_in"))
                .size(14)
                .color(style::rgb(palette.text_primary))
                .width(Length::Fill),
            account_action,
        ]
        .spacing(14)
        .align_y(Alignment::Center)
        .into(),
    };

    let account_content = column![
        profile_row,
        rule::horizontal(1),
        text(app.i18n.t("auth.webview_note"))
            .size(12)
            .color(style::rgb(palette.text_secondary)),
    ]
    .spacing(12);

    // Anime-styled App & Updates card
    let (status_text, status_accent, action_btn): (String, bool, Element<'a, Message>) =
        match &app.update_state {
            UpdateState::Idle => (
                app.i18n.t("updater.status.idle").to_string(),
                false,
                button(
                    row![
                        icon(Icon::Refresh, 14.0, style::rgba(palette.text_primary, 0.85)),
                        text(app.i18n.t("updater.check_btn")).size(12),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([8, 14])
                .style(style::pill_button(palette, false))
                .on_press(Message::CheckForUpdates)
                .into(),
            ),
            UpdateState::Checking => (
                app.i18n.t("updater.status.checking").to_string(),
                true,
                button(text(app.i18n.t("updater.status.checking")).size(12))
                    .padding([8, 14])
                    .style(style::pill_button(palette, false))
                    .into(),
            ),
            UpdateState::UpToDate => (
                app.i18n.t("updater.status.up_to_date").to_string(),
                true,
                button(
                    row![
                        icon(Icon::Refresh, 14.0, style::rgba(palette.text_primary, 0.85)),
                        text(app.i18n.t("updater.check_btn")).size(12),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([8, 14])
                .style(style::pill_button(palette, false))
                .on_press(Message::CheckForUpdates)
                .into(),
            ),
            UpdateState::UpdateAvailable { version, .. } => (
                format!("{}: v{version}", app.i18n.t("updater.status.available")),
                true,
                button(
                    row![
                        icon(Icon::Download, 14.0, Color::WHITE),
                        text(app.i18n.t("updater.update_now_btn")).size(12),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([8, 16])
                .style(style::primary_button(palette))
                .on_press(Message::StartUpdateDownload)
                .into(),
            ),
            UpdateState::Downloading { version, progress } => (
                format!(
                    "{} v{version} ({}%)",
                    app.i18n.t("updater.status.downloading"),
                    (progress * 100.0).round() as u32
                ),
                true,
                container(
                    text(format!("{}%", (progress * 100.0).round() as u32))
                        .size(12)
                        .color(style::rgb(palette.accent)),
                )
                .padding([6, 12])
                .style(style::accent_badge(palette))
                .into(),
            ),
            UpdateState::Installing { version } => (
                format!(
                    "{} (v{version})",
                    app.i18n.t("updater.status.installing")
                ),
                true,
                container(icon(Icon::Sparkles, 16.0, style::rgb(palette.accent)))
                    .padding([6, 12])
                    .style(style::accent_badge(palette))
                    .into(),
            ),
            UpdateState::Error(err) => (
                format!("{}: {err}", app.i18n.t("status.error_prefix")),
                false,
                button(
                    row![
                        icon(Icon::Refresh, 14.0, style::rgba(palette.text_primary, 0.85)),
                        text(app.i18n.t("updater.check_btn")).size(12),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([8, 14])
                .style(style::pill_button(palette, false))
                .on_press(Message::CheckForUpdates)
                .into(),
            ),
        };

    let mut updates_col = column![
        row![
            container(
                text(format!("v{}", updater::CURRENT_VERSION))
                    .size(11)
                    .color(style::rgb(palette.accent)),
            )
            .padding([3, 10])
            .style(style::accent_badge(palette)),
            container(
                text(app.install_kind.label())
                    .size(11)
                    .color(style::rgb(palette.text_secondary)),
            )
            .padding([3, 10])
            .style(style::accent_badge(palette)),
            space::horizontal(),
            action_btn,
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        row![
            icon(
                Icon::Sparkles,
                15.0,
                if status_accent {
                    style::rgb(palette.accent)
                } else {
                    style::rgb(palette.text_secondary)
                },
            ),
            text(status_text).size(13).color(if status_accent {
                style::rgb(palette.text_primary)
            } else {
                style::rgb(palette.text_secondary)
            }),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(10);

    if let UpdateState::Downloading { progress, .. } = &app.update_state {
        updates_col = updates_col.push(
            progress_bar(0.0..=100.0, progress * 100.0)
                .length(Length::Fill)
                .girth(6.0),
        );
    }

    let support_content = row![
        text(app.i18n.t("support.description"))
            .size(12)
            .color(style::rgb(palette.text_secondary))
            .width(Length::Fill),
        button(
            row![
                icon(Icon::HeartFilled, 14.0, Color::WHITE),
                text(app.i18n.t("support.button")).size(12),
            ]
            .spacing(7)
            .align_y(Alignment::Center),
        )
        .padding([8, 16])
        .style(style::primary_button(palette))
        .on_press(Message::OpenSupportUrl),
    ]
    .spacing(14)
    .align_y(Alignment::Center);

    let about_content = row![
        svg(svg::Handle::from_memory(brand::LOGO_SVG_BYTES))
            .width(56)
            .height(56),
        column![
            text(format!(
                "{} ({}) v{}",
                brand::APP_NAME,
                brand::APP_KANJI,
                brand::APP_VERSION
            ))
            .size(16)
            .color(style::rgb(palette.text_primary)),
            text("100% Native Rust • iced (wgpu) • InnerTube • Symphonia + cpal")
                .size(12)
                .color(style::rgb(palette.text_secondary)),
        ]
        .spacing(4),
    ]
    .spacing(16)
    .align_y(Alignment::Center);

    column![
        settings_card(app.i18n.t("settings.section.account"), account_content, palette),
        settings_card(app.i18n.t("updater.section_title"), updates_col, palette),
        settings_card(app.i18n.t("support.section_title"), support_content, palette),
        settings_card(app.i18n.t("settings.section.about"), about_content, palette),
    ]
    .spacing(14)
    .into()
}
