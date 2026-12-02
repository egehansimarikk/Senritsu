use crate::i18n::Language;
use crate::models::{AudioQuality, PlaybackEffect, PremiumMode, VisualizerMode};
use crate::theme::ThemeId;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// Standard 10-band parametric EQ center frequencies (Hz).
pub const EQ_FREQUENCIES_HZ: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EqBandConfig {
    pub frequency_hz: f32,
    /// Gain in decibels, clamped to [-12.0, +12.0].
    pub gain_db: f32,
    /// Quality factor (bandwidth).
    pub q: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EqSettings {
    pub enabled: bool,
    pub bands: [EqBandConfig; 10],
}

impl Default for EqSettings {
    fn default() -> Self {
        let bands = std::array::from_fn(|i| EqBandConfig {
            frequency_hz: EQ_FREQUENCIES_HZ[i],
            gain_db: 0.0,
            q: 1.41,
        });
        Self {
            enabled: false,
            bands,
        }
    }
}

impl EqSettings {
    pub fn reset(&mut self) {
        for band in &mut self.bands {
            band.gain_db = 0.0;
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_effect_speed() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EqPreset {
    pub name: String,
    pub bands_db: [f32; 10],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub language: Language,
    pub theme: ThemeId,
    pub adaptive_album_accent: bool,
    pub anime_atmosphere_enabled: bool,
    #[serde(default)]
    pub visualizer_mode: VisualizerMode,
    #[serde(default = "default_true")]
    pub show_lyrics_reading: bool,
    pub volume: f32,
    #[serde(default)]
    pub audio_quality: AudioQuality,
    #[serde(default)]
    pub premium_mode: PremiumMode,
    pub output_device: Option<String>,
    pub eq: EqSettings,
    #[serde(default)]
    pub eq_presets: Vec<EqPreset>,
    #[serde(default)]
    pub playback_effect: PlaybackEffect,
    #[serde(default = "default_effect_speed")]
    pub effect_speed: f32,
    /// Crossfade duration in seconds (`0` = gapless instant handoff, `1..=8` = smooth crossfade).
    #[serde(default)]
    pub crossfade_secs: u8,
    pub discord_rpc_enabled: bool,
    pub media_controls_enabled: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            language: Language::Turkish,
            theme: ThemeId::SakuraMidnight,
            adaptive_album_accent: true,
            anime_atmosphere_enabled: true,
            visualizer_mode: VisualizerMode::SpectrumBars,
            show_lyrics_reading: true,
            volume: 0.85,
            audio_quality: AudioQuality::Medium,
            premium_mode: PremiumMode::Auto,
            output_device: None,
            eq: EqSettings::default(),
            eq_presets: Vec::new(),
            playback_effect: PlaybackEffect::Normal,
            effect_speed: 1.0,
            crossfade_secs: 0,
            discord_rpc_enabled: true,
            media_controls_enabled: true,
        }
    }
}

impl AppConfig {
    pub fn config_dir() -> Option<PathBuf> {
        ProjectDirs::from("io", "senritsu", "Senritsu").map(|dirs| dirs.config_dir().to_path_buf())
    }

    pub fn data_dir() -> Option<PathBuf> {
        ProjectDirs::from("io", "senritsu", "Senritsu")
            .map(|dirs| dirs.data_local_dir().to_path_buf())
    }

    /// Managed per-user binary directory:
    /// - Windows: `%LOCALAPPDATA%\senritsu\Senritsu\data\bin`
    /// - Linux: `~/.local/share/senritsu/bin`
    pub fn managed_bin_dir() -> Option<PathBuf> {
        Self::data_dir().map(|dir| dir.join("bin"))
    }

    /// Path to the app-managed `yt-dlp` binary inside `managed_bin_dir()`.
    pub fn managed_ytdlp_path() -> Option<PathBuf> {
        let bin_name = if cfg!(windows) {
            "yt-dlp.exe"
        } else {
            "yt-dlp"
        };
        Self::managed_bin_dir().map(|dir| dir.join(bin_name))
    }

    pub fn config_path() -> Option<PathBuf> {
        Self::config_dir().map(|dir| dir.join("config.json"))
    }

    pub fn load_or_default() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };

        match fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> Result<(), std::io::Error> {
        let Some(dir) = Self::config_dir() else {
            return Ok(());
        };
        fs::create_dir_all(&dir)?;
        let path = dir.join("config.json");
        let content = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(path, content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserializes_legacy_config_without_premium_mode() {
        let legacy = r#"{
            "language": "Turkish",
            "theme": "SakuraMidnight",
            "adaptive_album_accent": true,
            "anime_atmosphere_enabled": true,
            "volume": 0.8,
            "audio_quality": "High",
            "output_device": null,
            "eq": {
                "enabled": false,
                "bands": [
                    {"frequency_hz": 31.0, "gain_db": 0.0, "q": 1.41},
                    {"frequency_hz": 62.0, "gain_db": 0.0, "q": 1.41},
                    {"frequency_hz": 125.0, "gain_db": 0.0, "q": 1.41},
                    {"frequency_hz": 250.0, "gain_db": 0.0, "q": 1.41},
                    {"frequency_hz": 500.0, "gain_db": 0.0, "q": 1.41},
                    {"frequency_hz": 1000.0, "gain_db": 0.0, "q": 1.41},
                    {"frequency_hz": 2000.0, "gain_db": 0.0, "q": 1.41},
                    {"frequency_hz": 4000.0, "gain_db": 0.0, "q": 1.41},
                    {"frequency_hz": 8000.0, "gain_db": 0.0, "q": 1.41},
                    {"frequency_hz": 16000.0, "gain_db": 0.0, "q": 1.41}
                ]
            },
            "discord_rpc_enabled": true,
            "media_controls_enabled": true
        }"#;

        let parsed: AppConfig = serde_json::from_str(legacy).expect("legacy config");
        assert_eq!(parsed.audio_quality, AudioQuality::High);
        assert_eq!(parsed.premium_mode, PremiumMode::Auto);
        assert!(parsed.show_lyrics_reading);
    }
}
