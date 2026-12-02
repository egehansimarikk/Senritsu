use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn lerp(self, other: Rgb, t: f32) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        let ch = |a: u8, b: u8| -> u8 {
            ((a as f32) + ((b as f32) - (a as f32)) * t)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Rgb::new(ch(self.r, other.r), ch(self.g, other.g), ch(self.b, other.b))
    }

    pub fn to_f32(self) -> [f32; 3] {
        [
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
        ]
    }

    pub fn with_alpha(self, a: f32) -> Rgba {
        Rgba {
            r: self.r as f32 / 255.0,
            g: self.g as f32 / 255.0,
            b: self.b as f32 / 255.0,
            a,
        }
    }

    pub fn blend(self, other: Rgb, t: f32) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        let mix = |a: u8, b: u8| -> u8 {
            ((a as f32) * (1.0 - t) + (b as f32) * t).round() as u8
        };
        Rgb {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }
}

/// Visual atmosphere style rendered subtly behind translucent UI layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnimeAtmosphere {
    /// Clean minimal gradient glow (classic themes)
    Minimal,
    /// Soft cherry blossom twilight bokeh & drifting petal glow
    SakuraDrift,
    /// Neon Tokyo horizon aura & subtle cyber grid lines
    CyberHorizon,
    /// Warm dusk lo-fi window rain streaks & amber glow
    LofiRain,
    /// Deep starlight violet aurora arcs
    AstralAurora,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ThemeId {
    ObsidianDark,
    PorcelainLight,
    #[default]
    SakuraMidnight,
    NeoTokyoCyber,
    LofiRain,
    AstralViolet,
}

impl ThemeId {
    pub const ALL: [ThemeId; 6] = [
        ThemeId::SakuraMidnight,
        ThemeId::NeoTokyoCyber,
        ThemeId::LofiRain,
        ThemeId::AstralViolet,
        ThemeId::ObsidianDark,
        ThemeId::PorcelainLight,
    ];

    pub fn display_name(&self) -> &'static str {
        match self {
            ThemeId::ObsidianDark => "Obsidian Dark",
            ThemeId::PorcelainLight => "Porcelain Light",
            ThemeId::SakuraMidnight => "Sakura Midnight (Anime)",
            ThemeId::NeoTokyoCyber => "Neo-Tokyo Cyber (Anime)",
            ThemeId::LofiRain => "Lo-Fi Rain (Anime)",
            ThemeId::AstralViolet => "Astral Violet (Anime)",
        }
    }

    pub fn is_anime(&self) -> bool {
        matches!(
            self,
            ThemeId::SakuraMidnight
                | ThemeId::NeoTokyoCyber
                | ThemeId::LofiRain
                | ThemeId::AstralViolet
        )
    }

    pub fn is_light(&self) -> bool {
        matches!(self, ThemeId::PorcelainLight)
    }

    pub fn palette(&self) -> ThemePalette {
        match self {
            ThemeId::ObsidianDark => ThemePalette {
                id: *self,
                background: Rgb::new(12, 13, 18),
                surface: Rgb::new(20, 22, 30),
                surface_elevated: Rgb::new(30, 33, 45),
                glass_alpha: 0.78,
                border: Rgb::new(56, 62, 82),
                text_primary: Rgb::new(244, 245, 250),
                text_secondary: Rgb::new(156, 163, 184),
                accent: Rgb::new(244, 63, 94),
                accent_secondary: Rgb::new(99, 102, 241),
                atmosphere: AnimeAtmosphere::Minimal,
            },
            ThemeId::PorcelainLight => ThemePalette {
                id: *self,
                background: Rgb::new(245, 246, 251),
                surface: Rgb::new(255, 255, 255),
                surface_elevated: Rgb::new(236, 239, 248),
                glass_alpha: 0.86,
                border: Rgb::new(212, 218, 234),
                text_primary: Rgb::new(20, 24, 38),
                text_secondary: Rgb::new(94, 104, 128),
                accent: Rgb::new(225, 29, 72),
                accent_secondary: Rgb::new(79, 70, 229),
                atmosphere: AnimeAtmosphere::Minimal,
            },
            ThemeId::SakuraMidnight => ThemePalette {
                id: *self,
                background: Rgb::new(15, 13, 28),
                surface: Rgb::new(26, 22, 44),
                surface_elevated: Rgb::new(38, 31, 64),
                glass_alpha: 0.76,
                border: Rgb::new(84, 64, 118),
                text_primary: Rgb::new(252, 244, 250),
                text_secondary: Rgb::new(186, 168, 206),
                accent: Rgb::new(255, 107, 169),
                accent_secondary: Rgb::new(168, 85, 247),
                atmosphere: AnimeAtmosphere::SakuraDrift,
            },
            ThemeId::NeoTokyoCyber => ThemePalette {
                id: *self,
                background: Rgb::new(9, 12, 24),
                surface: Rgb::new(15, 21, 40),
                surface_elevated: Rgb::new(22, 31, 58),
                glass_alpha: 0.74,
                border: Rgb::new(44, 98, 138),
                text_primary: Rgb::new(234, 250, 255),
                text_secondary: Rgb::new(140, 186, 214),
                accent: Rgb::new(34, 211, 238),
                accent_secondary: Rgb::new(244, 63, 158),
                atmosphere: AnimeAtmosphere::CyberHorizon,
            },
            ThemeId::LofiRain => ThemePalette {
                id: *self,
                background: Rgb::new(18, 17, 26),
                surface: Rgb::new(29, 27, 40),
                surface_elevated: Rgb::new(42, 39, 58),
                glass_alpha: 0.80,
                border: Rgb::new(82, 74, 102),
                text_primary: Rgb::new(248, 241, 234),
                text_secondary: Rgb::new(186, 174, 168),
                accent: Rgb::new(251, 146, 60),
                accent_secondary: Rgb::new(167, 139, 250),
                atmosphere: AnimeAtmosphere::LofiRain,
            },
            ThemeId::AstralViolet => ThemePalette {
                id: *self,
                background: Rgb::new(13, 11, 26),
                surface: Rgb::new(22, 19, 43),
                surface_elevated: Rgb::new(34, 29, 66),
                glass_alpha: 0.76,
                border: Rgb::new(78, 68, 132),
                text_primary: Rgb::new(244, 242, 255),
                text_secondary: Rgb::new(172, 168, 216),
                accent: Rgb::new(167, 139, 250),
                accent_secondary: Rgb::new(251, 191, 36),
                atmosphere: AnimeAtmosphere::AstralAurora,
            },
        }
    }
}

impl std::fmt::Display for ThemeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.display_name())
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub id: ThemeId,
    pub background: Rgb,
    pub surface: Rgb,
    pub surface_elevated: Rgb,
    pub glass_alpha: f32,
    pub border: Rgb,
    pub text_primary: Rgb,
    pub text_secondary: Rgb,
    pub accent: Rgb,
    pub accent_secondary: Rgb,
    pub atmosphere: AnimeAtmosphere,
}

impl ThemePalette {
    /// Blend an extracted album-art dominant color into the theme's accent and border
    /// while preserving readability and contrast.
    pub fn with_adaptive_accent(mut self, album_rgb: Option<Rgb>) -> Self {
        if let Some(col) = album_rgb {
            self.accent = self.accent.blend(col, 0.55);
            self.border = self.border.blend(col, 0.22);
        }
        self
    }
}

/// Extract a vibrant dominant accent color from raw RGB24 image bytes (e.g. album art).
pub fn extract_dominant_accent(rgb_pixels: &[u8]) -> Option<Rgb> {
    let mut r_sum: u64 = 0;
    let mut g_sum: u64 = 0;
    let mut b_sum: u64 = 0;
    let mut weight_sum: u64 = 0;

    for chunk in rgb_pixels.chunks_exact(3) {
        let (r, g, b) = (chunk[0], chunk[1], chunk[2]);
        let max = r.max(g).max(b) as u64;
        let min = r.min(g).min(b) as u64;
        let sat = max - min;
        // Favor saturated, mid-to-bright tones over muddy grays or near-black shadows
        if max > 48 && sat > 24 {
            let weight = sat + (max / 4);
            r_sum += r as u64 * weight;
            g_sum += g as u64 * weight;
            b_sum += b as u64 * weight;
            weight_sum += weight;
        }
    }

    if weight_sum == 0 {
        return None;
    }

    Some(Rgb::new(
        (r_sum / weight_sum).min(255) as u8,
        (g_sum / weight_sum).min(255) as u8,
        (b_sum / weight_sum).min(255) as u8,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_accent_blends_cleanly() {
        let base = ThemeId::SakuraMidnight.palette();
        let adapted = base.with_adaptive_accent(Some(Rgb::new(56, 189, 248)));
        assert_ne!(base.accent, adapted.accent);
    }

    #[test]
    fn extracts_dominant_color() {
        let pixels = [20, 20, 20, 255, 80, 140, 250, 90, 145];
        let dominant = extract_dominant_accent(&pixels).expect("dominant color");
        assert!(dominant.r > 200);
        assert!(dominant.b > 120);
    }
}
