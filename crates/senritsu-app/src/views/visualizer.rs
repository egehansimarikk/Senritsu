use crate::style::rgba;
use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, Stroke, gradient};
use iced::{Point, Rectangle, Renderer, Size, Theme, window};
use senritsu_audio::{AudioClock, VISUALIZER_BANDS};
use senritsu_core::{ThemePalette, VisualizerMode};
use std::time::Instant;

pub struct VisualizerState {
    display_bands: [f32; VISUALIZER_BANDS],
    peaks: [f32; VISUALIZER_BANDS],
    phase: f32,
    last_frame: Option<Instant>,
}

impl Default for VisualizerState {
    fn default() -> Self {
        Self {
            display_bands: [0.0; VISUALIZER_BANDS],
            peaks: [0.0; VISUALIZER_BANDS],
            phase: 0.0,
            last_frame: None,
        }
    }
}

/// GPU-accelerated 60 FPS reactive audio visualizer (`SpectrumBars` & `AmbientWave`).
///
/// Only requests VSync redraws while playback is active OR while bars/waves are still
/// decaying toward zero — guaranteeing 0% idle GPU/CPU usage when paused or `Off`.
pub struct AudioVisualizer {
    pub mode: VisualizerMode,
    pub palette: ThemePalette,
    pub clock: AudioClock,
    /// `false` for the subtle player-bar underlay; `true` for the prominent Lyrics stage.
    pub prominent: bool,
}

impl<Message> canvas::Program<Message> for AudioVisualizer {
    type State = VisualizerState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        if self.mode == VisualizerMode::Off {
            state.last_frame = None;
            return None;
        }

        if let canvas::Event::Window(window::Event::RedrawRequested(now)) = event {
            let dt = state
                .last_frame
                .map(|prev| now.saturating_duration_since(prev).as_secs_f32().min(0.05))
                .unwrap_or(1.0 / 60.0);
            state.last_frame = Some(*now);

            let playing = self.clock.is_playing();
            let mut target = [0.0_f32; VISUALIZER_BANDS];
            if playing {
                self.clock.read_spectrum(&mut target);
            }

            let attack = (1.0 - (-dt * 26.0).exp()).clamp(0.05, 1.0);
            let decay = (-dt * 7.5).exp();
            let peak_decay = (-dt * 2.2).exp();
            let mut max_val = 0.0_f32;

            for i in 0..VISUALIZER_BANDS {
                let cur = state.display_bands[i];
                let t = target[i];
                let next = if t > cur {
                    cur + (t - cur) * attack
                } else {
                    (cur * decay).max(t)
                };
                state.display_bands[i] = if next < 0.0015 { 0.0 } else { next };

                let p = state.peaks[i];
                let next_p = if state.display_bands[i] > p {
                    state.display_bands[i]
                } else {
                    p * peak_decay
                };
                state.peaks[i] = if next_p < 0.002 { 0.0 } else { next_p };

                if state.display_bands[i] > max_val {
                    max_val = state.display_bands[i];
                }
                if state.peaks[i] > max_val {
                    max_val = state.peaks[i];
                }
            }

            if playing || max_val > 0.002 {
                state.phase = (state.phase + dt * 2.4) % 10_000.0;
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
        if self.mode == VisualizerMode::Off || bounds.width <= 2.0 || bounds.height <= 2.0 {
            return Vec::new();
        }

        let mut frame = Frame::new(renderer, bounds.size());
        match self.mode {
            VisualizerMode::Off => {}
            VisualizerMode::SpectrumBars => self.draw_spectrum_bars(&mut frame, state, bounds.size()),
            VisualizerMode::AmbientWave => self.draw_ambient_wave(&mut frame, state, bounds.size()),
        }

        vec![frame.into_geometry()]
    }
}

impl AudioVisualizer {
    fn draw_spectrum_bars(&self, frame: &mut Frame, state: &VisualizerState, size: Size) {
        let w = size.width;
        let h = size.height;
        let count = VISUALIZER_BANDS;
        let gap = if self.prominent { 5.0 } else { 4.0 };
        let pad_x = if self.prominent { 12.0 } else { 14.0 };
        let usable_w = (w - pad_x * 2.0).max(16.0);
        let bar_w = ((usable_w - gap * (count as f32 - 1.0)) / count as f32).max(2.0);
        let max_h = h * if self.prominent { 0.86 } else { 0.72 };

        let alpha_top = if self.prominent {
            if self.palette.id.is_light() { 0.62 } else { 0.78 }
        } else if self.palette.id.is_light() {
            0.22
        } else {
            0.28
        };
        let alpha_bot = if self.prominent { 0.16 } else { 0.05 };

        let bar_grad = gradient::Linear::new(Point::new(0.0, h), Point::new(0.0, h - max_h))
            .add_stop(0.0, rgba(self.palette.accent_secondary, alpha_bot))
            .add_stop(0.55, rgba(self.palette.accent_secondary, alpha_top * 0.85))
            .add_stop(1.0, rgba(self.palette.accent, alpha_top));

        let peak_color = rgba(
            self.palette.accent,
            if self.prominent { 0.88 } else { 0.36 },
        );

        let mut bars_path = canvas::path::Builder::new();
        let mut peaks_path = canvas::path::Builder::new();

        for i in 0..count {
            let amp = state.display_bands[i];
            let peak = state.peaks[i];
            if amp < 0.004 && peak < 0.004 {
                continue;
            }
            let x = pad_x + i as f32 * (bar_w + gap);
            let bar_h = (amp * max_h).max(2.0);
            let y = h - bar_h;
            let r = (bar_w * 0.45).min(bar_h * 0.5);

            // Rounded top-cap bar silhouette
            bars_path.move_to(Point::new(x, h));
            bars_path.line_to(Point::new(x, y + r));
            bars_path.quadratic_curve_to(Point::new(x, y), Point::new(x + r, y));
            bars_path.line_to(Point::new(x + bar_w - r, y));
            bars_path.quadratic_curve_to(Point::new(x + bar_w, y), Point::new(x + bar_w, y + r));
            bars_path.line_to(Point::new(x + bar_w, h));
            bars_path.close();

            if peak > 0.02 {
                let py = (h - peak * max_h - 3.0).clamp(2.0, h - 3.0);
                peaks_path.rectangle(Point::new(x, py), Size::new(bar_w, 2.5));
            }
        }

        frame.fill(&bars_path.build(), bar_grad);
        frame.fill(&peaks_path.build(), peak_color);
    }

    fn draw_ambient_wave(&self, frame: &mut Frame, state: &VisualizerState, size: Size) {
        let w = size.width;
        let h = size.height;
        let max_amp = state
            .display_bands
            .iter()
            .copied()
            .fold(0.0_f32, f32::max);
        if max_amp < 0.004 {
            return;
        }

        let fill_alpha = if self.prominent {
            if self.palette.id.is_light() { 0.24 } else { 0.34 }
        } else if self.palette.id.is_light() {
            0.12
        } else {
            0.16
        };
        let stroke_alpha = if self.prominent { 0.85 } else { 0.38 };

        // Draw 2 layered smooth quadratic-Bezier audio waves (secondary aura + primary crest)
        for layer in 0..2 {
            let phase_shift = if layer == 0 { 0.0 } else { 1.45 };
            let height_scale = if layer == 0 {
                if self.prominent { 0.72 } else { 0.60 }
            } else if self.prominent {
                0.52
            } else {
                0.44
            };
            let base_y = h * if self.prominent { 0.90 } else { 0.94 };

            let mut pts = [Point::ORIGIN; VISUALIZER_BANDS];
            for (i, pt) in pts.iter_mut().enumerate() {
                let u = i as f32 / (VISUALIZER_BANDS - 1) as f32;
                let band_idx = if layer == 0 {
                    i
                } else {
                    (VISUALIZER_BANDS - 1 - i) / 2 + i / 2
                };
                let amp = state.display_bands[band_idx];
                // Gentle edge taper + subtle sinusoidal breath
                let edge_env = (u * std::f32::consts::PI).sin().powf(0.45);
                let ripple = 1.0 + 0.14 * (u * 8.0 + state.phase + phase_shift).sin();
                let dy = (amp * ripple * edge_env * h * height_scale).min(base_y - 4.0);
                *pt = Point::new(u * w, base_y - dy);
            }

            let mut stroke_builder = canvas::path::Builder::new();
            stroke_builder.move_to(pts[0]);
            for i in 0..(VISUALIZER_BANDS - 1) {
                let mid = Point::new(
                    (pts[i].x + pts[i + 1].x) * 0.5,
                    (pts[i].y + pts[i + 1].y) * 0.5,
                );
                stroke_builder.quadratic_curve_to(pts[i], mid);
            }
            stroke_builder.line_to(pts[VISUALIZER_BANDS - 1]);
            let crest = stroke_builder.build();

            let mut fill_builder = canvas::path::Builder::new();
            fill_builder.move_to(Point::new(0.0, h));
            fill_builder.line_to(pts[0]);
            for i in 0..(VISUALIZER_BANDS - 1) {
                let mid = Point::new(
                    (pts[i].x + pts[i + 1].x) * 0.5,
                    (pts[i].y + pts[i + 1].y) * 0.5,
                );
                fill_builder.quadratic_curve_to(pts[i], mid);
            }
            fill_builder.line_to(pts[VISUALIZER_BANDS - 1]);
            fill_builder.line_to(Point::new(w, h));
            fill_builder.close();
            let area = fill_builder.build();

            let (c1, c2) = if layer == 0 {
                (self.palette.accent, self.palette.accent_secondary)
            } else {
                (self.palette.accent_secondary, self.palette.accent)
            };

            let fill_grad = gradient::Linear::new(Point::new(0.0, 0.0), Point::new(0.0, h))
                .add_stop(0.0, rgba(c1, fill_alpha))
                .add_stop(1.0, rgba(c2, 0.02));
            frame.fill(&area, fill_grad);

            frame.stroke(
                &crest,
                Stroke::default()
                    .with_width(if layer == 0 { 2.2 } else { 1.4 })
                    .with_color(rgba(c1, stroke_alpha)),
            );
        }
    }
}
