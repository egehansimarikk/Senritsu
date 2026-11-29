use crate::style::rgba;
use iced::mouse;
use iced::widget::canvas::{self, Cache, Frame, Geometry, Path, Stroke, gradient};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme, window};
use senritsu_audio::AudioClock;
use senritsu_core::{AnimeAtmosphere, Rgb, ThemeId, ThemePalette};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BackdropCacheKey {
    theme_id: ThemeId,
    background: Rgb,
    accent: Rgb,
    accent_secondary: Rgb,
    atmosphere: AnimeAtmosphere,
    anime_enabled: bool,
}

#[derive(Default)]
pub struct BackdropState {
    static_cache: Cache,
    cached_key: Option<BackdropCacheKey>,
    phase: f32,
    last_frame: Option<Instant>,
}

/// GPU-accelerated 60+ FPS VSync ambient backdrop.
///
/// Key optimizations:
/// 1. Base background, soft GPU linear ambient gradient, and static horizon grid are baked into
///    a `canvas::Cache` (`static_cache`) that only redraws on palette or window-size changes —
///    eliminating per-frame full-screen translucent circle tessellation & overdraw.
/// 2. Animated anime atmospheric motifs advance via `Window::RedrawRequested` +
///    `canvas::Action::request_redraw()` without publishing any `Message`, so the main application
///    widget tree (`SenritsuApp::view`) is NEVER rebuilt on animation frames.
/// 3. Particles are batched into 1-2 `Path::new` draw calls per frame to minimize CPU tessellation.
pub struct AmbientBackdrop {
    pub palette: ThemePalette,
    pub anime_atmosphere_enabled: bool,
    pub clock: AudioClock,
}

impl AmbientBackdrop {
    fn cache_key(&self) -> BackdropCacheKey {
        BackdropCacheKey {
            theme_id: self.palette.id,
            background: self.palette.background,
            accent: self.palette.accent,
            accent_secondary: self.palette.accent_secondary,
            atmosphere: self.palette.atmosphere,
            anime_enabled: self.anime_atmosphere_enabled,
        }
    }

    fn is_animated(&self) -> bool {
        self.anime_atmosphere_enabled && self.palette.atmosphere != AnimeAtmosphere::Minimal
    }
}

impl<Message> canvas::Program<Message> for AmbientBackdrop {
    type State = BackdropState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let key = self.cache_key();
        if state.cached_key != Some(key) {
            state.static_cache.clear();
            state.cached_key = Some(key);
        }

        if let canvas::Event::Window(window::Event::RedrawRequested(now)) = event {
            if self.is_animated() {
                let dt = state
                    .last_frame
                    .map(|prev| now.saturating_duration_since(prev).as_secs_f32().min(0.05))
                    .unwrap_or(1.0 / 60.0);
                state.phase = (state.phase + dt * 0.90) % 10_000.0;
                state.last_frame = Some(*now);
                return Some(canvas::Action::request_redraw());
            } else {
                state.last_frame = None;
            }
        }

        None
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let w = bounds.width;
        let h = bounds.height;

        // Layer 1: Cached GPU-friendly single-quad gradient backdrop + static horizon grid.
        // Zero tessellation cost on animation frames!
        let static_geo = state.static_cache.draw(renderer, bounds.size(), |frame| {
            let bg = Color::from_rgb8(
                self.palette.background.r,
                self.palette.background.g,
                self.palette.background.b,
            );
            let primary_alpha = if self.palette.id.is_light() {
                0.11
            } else {
                0.17
            };
            let secondary_alpha = if self.palette.id.is_light() {
                0.08
            } else {
                0.14
            };

            let top_left = blend_color(bg, self.palette.accent, primary_alpha);
            let bottom_right = blend_color(bg, self.palette.accent_secondary, secondary_alpha);

            let bg_gradient = gradient::Linear::new(Point::ORIGIN, Point::new(w, h))
                .add_stop(0.0, top_left)
                .add_stop(0.48, bg)
                .add_stop(1.0, bottom_right);

            frame.fill_rectangle(Point::ORIGIN, bounds.size(), bg_gradient);

            // Static CyberHorizon perspective grid baked once into the cache
            if self.anime_atmosphere_enabled
                && self.palette.atmosphere == AnimeAtmosphere::CyberHorizon
            {
                let horizon_y = h * 0.68;
                let line_color = rgba(self.palette.accent, 0.11);
                let grid = Path::new(|b| {
                    for row in 0..7 {
                        let t = row as f32 / 6.0;
                        let y = horizon_y + (t * t) * (h - horizon_y);
                        b.move_to(Point::new(0.0, y));
                        b.line_to(Point::new(w, y));
                    }
                    for col in -6..=6 {
                        let top_x = w * 0.5 + col as f32 * (w * 0.06);
                        let bot_x = w * 0.5 + col as f32 * (w * 0.19);
                        b.move_to(Point::new(top_x, horizon_y));
                        b.line_to(Point::new(bot_x, h));
                    }
                });
                frame.stroke(&grid, Stroke::default().with_color(line_color).with_width(1.0));
            }
        });

        if !self.is_animated() {
            return vec![static_geo];
        }

        // Layer 2: Lightweight batched particle pass (1-2 draw calls total, 60+ FPS VSync)
        let mut frame = Frame::new(renderer, bounds.size());
        let phase = state.phase;
        let energy = self.clock.rms_level().clamp(0.0, 1.0);

        match self.palette.atmosphere {
            AnimeAtmosphere::Minimal => {}
            AnimeAtmosphere::SakuraDrift => {
                // 12 gentle sakura petals batched into 2 single-fill paths (near & far depth tiers)
                let far = Path::new(|b| {
                    for i in 0..6 {
                        let seed = i as f32 * 1.93;
                        let px = ((seed * 211.0 + phase * (16.0 + (i % 3) as f32 * 4.5))
                            % (w + 60.0))
                            - 30.0;
                        let py = ((seed * 149.0 + phase * (12.0 + (i % 2) as f32 * 3.5))
                            % (h + 60.0))
                            - 30.0;
                        b.circle(Point::new(px, py), 3.2 + (i % 3) as f32 * 0.8);
                    }
                });
                let near = Path::new(|b| {
                    for i in 6..12 {
                        let seed = i as f32 * 1.73;
                        let px = ((seed * 197.0 + phase * (24.0 + (i % 3) as f32 * 6.0))
                            % (w + 80.0))
                            - 40.0;
                        let py = ((seed * 131.0 + phase * (17.0 + (i % 3) as f32 * 4.0))
                            % (h + 80.0))
                            - 40.0;
                        b.circle(Point::new(px, py), 4.8 + (i % 2) as f32 * 1.4);
                    }
                });
                frame.fill(&far, rgba(self.palette.accent, 0.12));
                frame.fill(&near, rgba(self.palette.accent, 0.19 + energy * 0.06));
            }
            AnimeAtmosphere::CyberHorizon => {
                // Subtle audio-reactive neon horizon glow line scrolling gently
                let horizon_y = h * 0.68;
                let scan_t = (phase * 0.22) % 1.0;
                let scan_y = horizon_y + (scan_t * scan_t) * (h - horizon_y);
                frame.fill_rectangle(
                    Point::new(0.0, horizon_y - 1.0),
                    Size::new(w, 2.0),
                    rgba(self.palette.accent, 0.20 + energy * 0.16),
                );
                frame.fill_rectangle(
                    Point::new(0.0, scan_y),
                    Size::new(w, 1.5),
                    rgba(self.palette.accent_secondary, 0.18),
                );
            }
            AnimeAtmosphere::LofiRain => {
                // 16 diagonal lo-fi rain streaks batched into ONE single stroked Path
                let rain = Path::new(|b| {
                    for i in 0..16 {
                        let seed = i as f32 * 2.37;
                        let x = ((seed * 263.0 + phase * 26.0) % (w + 100.0)) - 50.0;
                        let y = ((seed * 181.0 + phase * 115.0) % (h + 120.0)) - 60.0;
                        let len = 18.0 + (i % 4) as f32 * 7.5;
                        b.move_to(Point::new(x, y));
                        b.line_to(Point::new(x - len * 0.22, y + len));
                    }
                });
                frame.stroke(
                    &rain,
                    Stroke::default()
                        .with_color(rgba(self.palette.accent_secondary, 0.15))
                        .with_width(1.2),
                );
            }
            AnimeAtmosphere::AstralAurora => {
                // 18 twinkling stars batched into 2 alternating alpha groups + 1 soft aurora ribbon
                let shimmer_a = 0.10 + 0.12 * ((phase * 1.2).sin() * 0.5 + 0.5);
                let shimmer_b = 0.10 + 0.12 * ((phase * 1.2 + 2.2).sin() * 0.5 + 0.5);
                let stars_a = Path::new(|b| {
                    for i in (0..18).step_by(2) {
                        let seed = i as f32 * 3.17;
                        let x = (seed * 313.0) % w.max(1.0);
                        let y = (seed * 199.0) % (h * 0.65).max(1.0);
                        b.circle(Point::new(x, y), 1.8);
                    }
                });
                let stars_b = Path::new(|b| {
                    for i in (1..18).step_by(2) {
                        let seed = i as f32 * 3.17;
                        let x = (seed * 313.0) % w.max(1.0);
                        let y = (seed * 199.0) % (h * 0.65).max(1.0);
                        b.circle(Point::new(x, y), 2.3);
                    }
                });
                frame.fill(&stars_a, rgba(self.palette.accent_secondary, shimmer_a));
                frame.fill(&stars_b, rgba(self.palette.accent_secondary, shimmer_b));
                frame.fill_rectangle(
                    Point::new(0.0, h * 0.14 + (phase * 0.45).sin() * 12.0),
                    Size::new(w, 2.0),
                    rgba(self.palette.accent, 0.11 + energy * 0.08),
                );
            }
        }

        vec![static_geo, frame.into_geometry()]
    }
}

fn blend_color(base: Color, accent: Rgb, alpha: f32) -> Color {
    let a = alpha.clamp(0.0, 1.0);
    let ar = accent.r as f32 / 255.0;
    let ag = accent.g as f32 / 255.0;
    let ab = accent.b as f32 / 255.0;
    Color::from_rgb(
        base.r * (1.0 - a) + ar * a,
        base.g * (1.0 - a) + ag * a,
        base.b * (1.0 - a) + ab * a,
    )
}
