use iced::widget::{button, container, text_input};
use iced::{Background, Border, Color, Shadow, Theme, Vector};
use senritsu_core::{Rgb, ThemePalette};

pub fn rgb(c: Rgb) -> Color {
    Color::from_rgb8(c.r, c.g, c.b)
}

pub fn rgba(c: Rgb, a: f32) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, a)
}

pub fn iced_theme(palette: ThemePalette) -> Theme {
    let custom = iced::theme::Palette {
        background: rgb(palette.background),
        text: rgb(palette.text_primary),
        primary: rgb(palette.accent),
        success: Color::from_rgb8(52, 211, 153),
        warning: Color::from_rgb8(251, 191, 36),
        danger: Color::from_rgb8(244, 63, 94),
    };
    Theme::custom(palette.id.display_name().to_string(), custom)
}

pub fn glass_panel(palette: ThemePalette, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(rgb(palette.text_primary)),
        background: Some(Background::Color(rgba(palette.surface, palette.glass_alpha))),
        border: Border {
            color: rgba(palette.border, 0.42),
            width: 1.0,
            radius: radius.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.24),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 22.0,
        },
        snap: true,
    }
}

pub fn elevated_card(palette: ThemePalette, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(rgb(palette.text_primary)),
        background: Some(Background::Color(rgba(
            palette.surface_elevated,
            (palette.glass_alpha + 0.08).min(0.95),
        ))),
        border: Border {
            color: rgba(palette.border, 0.5),
            width: 1.0,
            radius: radius.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.20),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 14.0,
        },
        snap: true,
    }
}

pub fn accent_badge(palette: ThemePalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(rgb(palette.accent)),
        background: Some(Background::Color(rgba(palette.accent, 0.16))),
        border: Border {
            color: rgba(palette.accent, 0.5),
            width: 1.0,
            radius: 999.0.into(),
        },
        ..Default::default()
    }
}

pub fn modal_scrim() -> impl Fn(&Theme) -> container::Style {
    |_| container::Style {
        background: Some(Background::Color(Color::from_rgba(0.02, 0.02, 0.06, 0.72))),
        ..Default::default()
    }
}

pub fn nav_button(
    palette: ThemePalette,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if active {
            rgba(palette.accent, 0.20)
        } else if hovered {
            rgba(palette.surface_elevated, 0.75)
        } else {
            Color::TRANSPARENT
        };
        let border_color = if active {
            rgba(palette.accent, 0.55)
        } else {
            Color::TRANSPARENT
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if active {
                rgb(palette.text_primary)
            } else {
                rgb(palette.text_secondary)
            },
            border: Border {
                color: border_color,
                width: 1.0,
                radius: 12.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn primary_button(palette: ThemePalette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let alpha = match status {
            button::Status::Hovered => 0.92,
            button::Status::Pressed => 0.80,
            _ => 1.0,
        };
        button::Style {
            background: Some(Background::Color(rgba(palette.accent, alpha))),
            text_color: Color::WHITE,
            border: Border {
                color: rgba(palette.accent, 0.85),
                width: 1.0,
                radius: 12.0.into(),
            },
            shadow: Shadow {
                color: rgba(palette.accent, 0.35),
                offset: Vector::new(0.0, 4.0),
                blur_radius: 14.0,
            },
            snap: true,
        }
    }
}

pub fn pill_button(
    palette: ThemePalette,
    selected: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if selected {
            rgba(palette.accent, 0.24)
        } else if hovered {
            rgba(palette.surface_elevated, 0.85)
        } else {
            rgba(palette.surface, 0.65)
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if selected {
                rgb(palette.text_primary)
            } else {
                rgb(palette.text_secondary)
            },
            border: Border {
                color: if selected {
                    rgba(palette.accent, 0.72)
                } else {
                    rgba(palette.border, 0.45)
                },
                width: 1.0,
                radius: 999.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn track_row_button(
    palette: ThemePalette,
    is_current: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if is_current {
            rgba(palette.accent, 0.16)
        } else if hovered {
            rgba(palette.surface_elevated, 0.78)
        } else {
            rgba(palette.surface, 0.44)
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: rgb(palette.text_primary),
            border: Border {
                color: if is_current {
                    rgba(palette.accent, 0.62)
                } else if hovered {
                    rgba(palette.border, 0.6)
                } else {
                    rgba(palette.border, 0.25)
                },
                width: 1.0,
                radius: 14.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn search_input(
    palette: ThemePalette,
) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let focused = matches!(status, text_input::Status::Focused { .. });
        text_input::Style {
            background: Background::Color(rgba(palette.surface_elevated, 0.85)),
            border: Border {
                color: if focused {
                    rgb(palette.accent)
                } else {
                    rgba(palette.border, 0.55)
                },
                width: if focused { 1.5 } else { 1.0 },
                radius: 14.0.into(),
            },
            icon: rgb(palette.text_secondary),
            placeholder: rgba(palette.text_secondary, 0.65),
            value: rgb(palette.text_primary),
            selection: rgba(palette.accent, 0.35),
        }
    }
}
