/// Embedded original vector logo for Senritsu (旋律).
pub const LOGO_SVG_BYTES: &[u8] = include_bytes!("../../../assets/brand/senritsu-logo.svg");

pub const APP_NAME: &str = "Senritsu";
pub const APP_KANJI: &str = "旋律";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Procedurally renders a crisp RGBA8888 application window icon from the Senritsu emblem
/// (rounded night-indigo squircle with glowing sakura-to-cyan melody wave) so no binary
/// raster blob is required in version control.
pub fn generate_window_icon_rgba(size: u32) -> Vec<u8> {
    let mut pixels = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let half = s * 0.5;
    let corner_r = s * 0.22;
    let half_box = s * 0.44 - corner_r;

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5 - half;
            let py = y as f32 + 0.5 - half;

            // Signed distance to rounded squircle
            let qx = px.abs() - half_box;
            let qy = py.abs() - half_box;
            let dist_box = (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - corner_r;

            let idx = ((y * size + x) * 4) as usize;
            if dist_box > 1.0 {
                continue;
            }

            let alpha_edge = (1.0 - dist_box.clamp(0.0, 1.0)).clamp(0.0, 1.0);
            let u = x as f32 / s;
            let v = y as f32 / s;

            // Base deep midnight-violet gradient
            let mut r = 24.0 + 18.0 * (1.0 - u) + 12.0 * v;
            let mut g = 20.0 + 12.0 * v;
            let mut b = 46.0 + 28.0 * (1.0 - v);

            // Subtle glowing outer border
            if dist_box > -s * 0.045 {
                let border_mix = 0.65;
                let ar = 255.0 * (1.0 - u) + 56.0 * u;
                let ag = 94.0 * (1.0 - u) + 189.0 * u;
                let ab = 156.0 * (1.0 - u) + 248.0 * u;
                r = r * (1.0 - border_mix) + ar * border_mix;
                g = g * (1.0 - border_mix) + ag * border_mix;
                b = b * (1.0 - border_mix) + ab * border_mix;
            }

            // Stylized 'S' harmonic wave curve sampled across vertical axis
            let nx = (u - 0.5) * 2.0;
            let ny = (v - 0.5) * 2.0;
            let wave_x = -0.32 * (ny * std::f32::consts::PI).sin();
            let dist_wave = (nx - wave_x).abs();
            let in_y_range = ny.abs() < 0.58;

            if in_y_range && dist_wave < 0.14 {
                let glow = (1.0 - dist_wave / 0.14).powf(0.55);
                let grad = (1.0 - v).clamp(0.0, 1.0);
                let wr = 255.0 * (1.0 - grad) + 56.0 * grad;
                let wg = 94.0 * (1.0 - grad) + 189.0 * grad;
                let wb = 156.0 * (1.0 - grad) + 248.0 * grad;
                r = r * (1.0 - glow) + wr * glow;
                g = g * (1.0 - glow) + wg * glow;
                b = b * (1.0 - glow) + wb * glow;
            }

            // Side resonance pulse bars
            let left_bar = (nx + 0.56).abs() < 0.06 && ny.abs() < 0.24;
            let right_bar = (nx - 0.56).abs() < 0.06 && ny.abs() < 0.26;
            if left_bar {
                r = 255.0;
                g = 94.0;
                b = 156.0;
            } else if right_bar {
                r = 56.0;
                g = 189.0;
                b = 248.0;
            }

            pixels[idx] = r.clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = g.clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = b.clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = (alpha_edge * 255.0) as u8;
        }
    }

    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_rgba_icon() {
        let icon = generate_window_icon_rgba(64);
        assert_eq!(icon.len(), 64 * 64 * 4);
        // Center pixel should be opaque
        let center_alpha = icon[(32 * 64 + 32) * 4 + 3];
        assert_eq!(center_alpha, 255);
        // Corner outside squircle should be transparent
        assert_eq!(icon[3], 0);
    }
}
