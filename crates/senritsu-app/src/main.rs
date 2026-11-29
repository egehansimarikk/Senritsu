mod app;
mod cover_cache;
mod icons;
mod style;
mod updater;
mod views;

use app::SenritsuApp;
use iced::{Size, window};
use senritsu_core::brand;
use tracing_subscriber::EnvFilter;

fn main() -> iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let icon_rgba = brand::generate_window_icon_rgba(64);
    let icon = window::icon::from_rgba(icon_rgba, 64, 64).ok();

    iced::application(SenritsuApp::new, SenritsuApp::update, SenritsuApp::view)
        .title(SenritsuApp::title)
        .theme(SenritsuApp::theme)
        .subscription(SenritsuApp::subscription)
        .window(window::Settings {
            size: Size::new(1280.0, 820.0),
            min_size: Some(Size::new(940.0, 620.0)),
            icon,
            ..Default::default()
        })
        .run()
}
