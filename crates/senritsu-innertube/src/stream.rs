use senritsu_core::{AudioQuality, AudioStream, StreamTier};
use serde_json::Value;
use std::collections::HashMap;
use url::Url;

/// Handles adaptive audio stream scoring (`mp4a`/AAC prioritized for pure-Rust `symphonia`
/// decoding) and optional signature deciphering when `WEB_REMIX` returns `signatureCipher`.
pub struct CipherDecipherer {
    ops: Vec<CipherOp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CipherOp {
    Reverse,
    Splice(usize),
    Swap(usize),
}

impl Default for CipherDecipherer {
    fn default() -> Self {
        Self::new()
    }
}

impl CipherDecipherer {
    pub fn new() -> Self {
        Self { ops: Vec::new() }
    }

    pub fn with_ops(ops: Vec<CipherOp>) -> Self {
        Self { ops }
    }

    /// Lightweight pure-Rust parser that extracts standard YouTube `signatureCipher`
    /// transformation operations (`reverse`, `splice`, `swap`) from YouTube's player `base.js`.
    pub fn from_player_js(js: &str) -> Option<Self> {
        // Locate a decipher function body matching `a=a.split(""); ... return a.join("")`
        let split_marker = ".split(\"\");";
        let join_marker = ".join(\"\")";
        let start = js.find(split_marker)?;
        let tail = &js[start + split_marker.len()..];
        let end = tail.find(join_marker)?;
        let body = &tail[..end];
        if body.len() > 600 {
            return None;
        }

        // Extract helper object name from first statement like `Xy.ab(a,12)`
        let helper_name = body
            .split(';')
            .find_map(|stmt| {
                let s = stmt.trim();
                let dot = s.find('.')?;
                let obj = &s[..dot];
                if !obj.is_empty()
                    && obj
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
                {
                    Some(obj.to_string())
                } else {
                    None
                }
            })?;

        // Find helper object definition `var <helper_name>={...};`
        let def_pat = format!("var {helper_name}={{");
        let def_start = js.find(&def_pat)? + def_pat.len();
        let def_tail = &js[def_start..];
        let def_end = def_tail.find("};")?;
        let def_body = &def_tail[..def_end];

        let mut method_kinds: HashMap<String, char> = HashMap::new();
        for entry in def_body.split("},") {
            let trimmed = entry.trim();
            if let Some(colon) = trimmed.find(':') {
                let name = trimmed[..colon].trim().trim_matches('"').trim_matches('\'');
                let impl_str = &trimmed[colon + 1..];
                if impl_str.contains(".reverse(") {
                    method_kinds.insert(name.to_string(), 'r');
                } else if impl_str.contains(".splice(") {
                    method_kinds.insert(name.to_string(), 's');
                } else if impl_str.contains("a[0]") && impl_str.contains('%') {
                    method_kinds.insert(name.to_string(), 'w');
                }
            }
        }

        let mut ops = Vec::new();
        for stmt in body.split(';') {
            let s = stmt.trim();
            let prefix = format!("{helper_name}.");
            if let Some(rest) = s.strip_prefix(&prefix)
                && let Some(paren) = rest.find('(')
            {
                let method = &rest[..paren];
                let args = &rest[paren + 1..].trim_end_matches(')');
                let num = args
                    .split(',')
                    .nth(1)
                    .and_then(|n| n.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                match method_kinds.get(method) {
                    Some('r') => ops.push(CipherOp::Reverse),
                    Some('s') => ops.push(CipherOp::Splice(num)),
                    Some('w') => ops.push(CipherOp::Swap(num)),
                    _ => {}
                }
            }
        }

        if ops.is_empty() {
            None
        } else {
            Some(Self { ops })
        }
    }

    pub fn decipher_signature(&self, sig: &str) -> String {
        let mut chars: Vec<char> = sig.chars().collect();
        for op in &self.ops {
            match *op {
                CipherOp::Reverse => chars.reverse(),
                CipherOp::Splice(n) => {
                    if n < chars.len() {
                        chars.drain(0..n);
                    }
                }
                CipherOp::Swap(pos) => {
                    if !chars.is_empty() {
                        let idx = pos % chars.len();
                        chars.swap(0, idx);
                    }
                }
            }
        }
        chars.into_iter().collect()
    }

    /// Resolves a `signatureCipher` query string (`url=...&sp=sig&s=...`) into a playable URL.
    pub fn resolve_cipher_url(&self, cipher: &str) -> Option<String> {
        let params: HashMap<String, String> = url::form_urlencoded::parse(cipher.as_bytes())
            .into_owned()
            .collect();

        let base_url = params.get("url")?;
        let raw_sig = params.get("s")?;
        let sig_param = params.get("sp").map(String::as_str).unwrap_or("signature");

        if self.ops.is_empty() {
            return None;
        }

        let deciphered = self.decipher_signature(raw_sig);
        let mut parsed = Url::parse(base_url).ok()?;
        parsed.query_pairs_mut().append_pair(sig_param, &deciphered);
        Some(parsed.to_string())
    }
}

/// Context attached to every parsed candidate so `googlevideo.com` requests
/// match the exact InnerTube client identity that generated the URL.
#[derive(Debug, Clone)]
pub struct StreamClientContext<'a> {
    pub client_name: &'a str,
    pub client_version: &'a str,
    pub user_agent: &'a str,
    pub request_headers: Vec<(String, String)>,
}

pub struct StreamSelector;

impl StreamSelector {
    /// Inspects `playabilityStatus` and returns an error reason if the track is not playable.
    pub fn extract_playability_error(player_json: &Value) -> Option<String> {
        let status = player_json
            .pointer("/playabilityStatus/status")
            .and_then(Value::as_str)?;
        if status == "OK" {
            return None;
        }
        let reason = player_json
            .pointer("/playabilityStatus/reason")
            .or_else(|| {
                player_json
                    .pointer("/playabilityStatus/errorScreen/playerErrorMessageRenderer/reason/simpleText")
            })
            .and_then(Value::as_str)
            .unwrap_or("Oynatılamıyor");
        Some(format!("{status}: {reason}"))
    }

    /// Returns `true` if `streamingData.adaptiveFormats` contains any YouTube Music Premium
    /// high-bitrate audio format (`AUDIO_QUALITY_HIGH`, `itag 141` 256k AAC, or `itag 774` 256k Opus).
    pub fn player_offers_premium_audio(player_json: &Value) -> bool {
        let Some(adaptive) = player_json
            .pointer("/streamingData/adaptiveFormats")
            .and_then(Value::as_array)
        else {
            return false;
        };

        adaptive.iter().any(|fmt| {
            let mime = fmt
                .get("mimeType")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !mime.starts_with("audio/") {
                return false;
            }
            let itag = fmt.get("itag").and_then(Value::as_u64).map(|v| v as u32);
            let aq = fmt.get("audioQuality").and_then(Value::as_str);
            let bitrate = fmt
                .get("averageBitrate")
                .or_else(|| fmt.get("bitrate"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32;
            classify_stream_tier(itag, aq, bitrate, true) == StreamTier::PremiumHigh
        })
    }

    /// Returns all Symphonia-compatible audio candidates ranked best-first according to
    /// `quality` and `allow_premium_tier`:
    /// 1) Adaptive audio-only `audio/mp4` (`mp4a` / AAC): `itag 141` (Premium 256k),
    ///    `itag 140` (Standard 128k), `itag 139` (Low 48k)
    /// 2) Other adaptive audio streams natively supported by Symphonia (`vorbis`, `flac`, `mp3`)
    /// 3) Muxed `formats` (`video/mp4` containing `mp4a` audio, e.g. `itag 18`) as a reliable
    ///    403/SABR fallback when YouTube blocks adaptive-only streams on a given client.
    pub fn select_audio_candidates(
        video_id: &str,
        player_json: &Value,
        quality: AudioQuality,
        allow_premium_tier: bool,
        decipherer: &CipherDecipherer,
        client_ctx: &StreamClientContext<'_>,
    ) -> Vec<AudioStream> {
        let mut candidates = Vec::new();

        // 1. Adaptive audio-only formats (`audio/mp4`, `audio/webm`, etc.)
        if let Some(adaptive) = player_json
            .pointer("/streamingData/adaptiveFormats")
            .and_then(Value::as_array)
        {
            for fmt in adaptive {
                if let Some(stream) =
                    parse_format_entry(video_id, fmt, true, decipherer, client_ctx)
                    && is_symphonia_decodable(&stream.mime_type, &stream.codec)
                {
                    candidates.push(stream);
                }
            }
        }

        // 2. Also collect muxed `formats` (e.g. itag=18 MP4+AAC-LC) as fallback candidates in case
        //    YouTube returns 403 on adaptiveFormats for a client identity.
        if let Some(muxed) = player_json
            .pointer("/streamingData/formats")
            .and_then(Value::as_array)
        {
            for fmt in muxed {
                if let Some(stream) =
                    parse_format_entry(video_id, fmt, false, decipherer, client_ctx)
                    && is_symphonia_decodable(&stream.mime_type, &stream.codec)
                {
                    candidates.push(stream);
                }
            }
        }

        // If caller does not have Premium access, avoid trying Premium-only 256k formats first
        // when standard/low compatible streams are available.
        let has_non_premium = candidates
            .iter()
            .any(|c| c.tier != StreamTier::PremiumHigh);
        if !allow_premium_tier && has_non_premium {
            candidates.retain(|c| c.tier != StreamTier::PremiumHigh);
        }

        // Sort descending (best candidate first)
        candidates.sort_by(|a, b| {
            score_stream(b, quality, allow_premium_tier)
                .cmp(&score_stream(a, quality, allow_premium_tier))
        });

        // Deduplicate by URL while preserving priority order
        let mut seen = std::collections::HashSet::new();
        candidates.retain(|s| seen.insert(s.url.clone()));
        candidates
    }

    /// Selects the single highest-ranked Symphonia-compatible audio stream.
    pub fn select_best_audio(
        video_id: &str,
        player_json: &Value,
        quality: AudioQuality,
        allow_premium_tier: bool,
        decipherer: &CipherDecipherer,
        client_ctx: &StreamClientContext<'_>,
    ) -> Option<AudioStream> {
        Self::select_audio_candidates(
            video_id,
            player_json,
            quality,
            allow_premium_tier,
            decipherer,
            client_ctx,
        )
        .into_iter()
        .next()
    }
}

/// Classifies a YouTube format into `Low`, `Standard`, or `PremiumHigh` using `itag`,
/// `audioQuality`, bitrate, and whether the format is audio-only.
///
/// Muxed `video/*` streams (such as `itag 18`) carry combined video+audio bitrates (~500-800 kbps)
/// with ~96 kbps AAC audio, so they are NEVER classified as `PremiumHigh`.
pub fn classify_stream_tier(
    itag: Option<u32>,
    audio_quality: Option<&str>,
    bitrate_bps: u32,
    is_audio_only: bool,
) -> StreamTier {
    if !is_audio_only {
        return StreamTier::Standard;
    }

    if matches!(itag, Some(141 | 774 | 256 | 258 | 327 | 328))
        || audio_quality == Some("AUDIO_QUALITY_HIGH")
        || bitrate_bps >= 200_000
    {
        StreamTier::PremiumHigh
    } else if matches!(itag, Some(139 | 249 | 250 | 599 | 600))
        || audio_quality == Some("AUDIO_QUALITY_LOW")
        || (bitrate_bps > 0 && bitrate_bps <= 72_000)
    {
        StreamTier::Low
    } else {
        StreamTier::Standard
    }
}

/// Returns `true` for formats cleanly decodable by Senritsu's pure-Rust `symphonia 0.5` engine.
/// Accepts AAC-LC (`mp4a.40.2`, e.g. `itag 140` / `itag 141` / `itag 18`), Vorbis, FLAC, and MP3.
/// Explicitly rejects HE-AAC (`mp4a.40.5`, `mp4a.40.29` / `itag 139`), Opus (unsupported by
/// `symphonia 0.5`), and Dolby AC-3 / E-AC-3 (`ac-3`, `ec-3`).
pub fn is_symphonia_decodable(mime_type: &str, codec: &str) -> bool {
    let mime_lower = mime_type.to_ascii_lowercase();
    let codec_lower = codec.to_ascii_lowercase();

    if codec_lower.contains("mp4a.40.5")
        || codec_lower.contains("mp4a.40.29")
        || codec_lower.contains("opus")
        || codec_lower.contains("ec-3")
        || codec_lower.contains("ac-3")
        || codec_lower.contains("dtsc")
        || codec_lower.contains("iamf")
        || codec_lower.contains("alac")
    {
        return false;
    }

    if codec_lower.contains("mp4a.40.2") || codec_lower == "mp4a" {
        return true;
    }
    if mime_lower.starts_with("audio/mp4") && !mime_lower.contains("codecs=") {
        return true;
    }
    if mime_lower.starts_with("audio/")
        && (codec_lower.contains("vorbis")
            || codec_lower.contains("flac")
            || mime_lower.contains("mpeg")
            || mime_lower.contains("mp3"))
    {
        return true;
    }

    false
}

fn score_stream(s: &AudioStream, quality: AudioQuality, allow_premium_tier: bool) -> i64 {
    let codec_lower = s.codec.to_ascii_lowercase();
    let mime_lower = s.mime_type.to_ascii_lowercase();

    // Adaptive audio-only streams MUST always outrank muxed video/mp4 fallbacks (itag 18).
    let codec_bonus: i64 = if mime_lower.starts_with("audio/mp4")
        || (mime_lower.starts_with("audio/") && codec_lower.contains("mp4a"))
    {
        2_000_000
    } else if mime_lower.starts_with("audio/")
        && (codec_lower.contains("vorbis")
            || codec_lower.contains("flac")
            || mime_lower.contains("mpeg"))
    {
        1_500_000
    } else if mime_lower.starts_with("video/mp4") && codec_lower.contains("mp4a") {
        // Reliable muxed fallback (e.g. itag=18) when adaptive streams are blocked
        100_000
    } else {
        -1_000_000
    };

    let effective_quality = if quality == AudioQuality::High && !allow_premium_tier {
        AudioQuality::Medium
    } else {
        quality
    };

    let tier_bonus: i64 = match (effective_quality, s.tier) {
        (AudioQuality::High, StreamTier::PremiumHigh) => 400_000,
        (AudioQuality::High, StreamTier::Standard) => 200_000,
        (AudioQuality::High, StreamTier::Low) => 50_000,

        (AudioQuality::Medium, StreamTier::Standard) => 300_000,
        (AudioQuality::Medium, StreamTier::Low) => 100_000,
        (AudioQuality::Medium, StreamTier::PremiumHigh) => -100_000,

        (AudioQuality::Low, StreamTier::Low) => 300_000,
        (AudioQuality::Low, StreamTier::Standard) => 100_000,
        (AudioQuality::Low, StreamTier::PremiumHigh) => -100_000,
    };

    let target_bitrate: i64 = match effective_quality {
        AudioQuality::Low => 64_000,
        AudioQuality::Medium => 128_000,
        AudioQuality::High => 256_000,
    };

    let clamped_bitrate = (s.bitrate_bps as i64).min(512_000);
    let bitrate_score = match effective_quality {
        AudioQuality::High => clamped_bitrate,
        _ => -((clamped_bitrate - target_bitrate).abs()),
    };

    codec_bonus + tier_bonus + bitrate_score
}

fn parse_format_entry(
    video_id: &str,
    fmt: &Value,
    audio_only_required: bool,
    decipherer: &CipherDecipherer,
    client_ctx: &StreamClientContext<'_>,
) -> Option<AudioStream> {
    let mime = fmt.get("mimeType")?.as_str()?;
    let is_audio_only = mime.starts_with("audio/");
    if audio_only_required && !is_audio_only {
        return None;
    }

    let url = if let Some(direct) = fmt.get("url").and_then(Value::as_str) {
        direct.to_string()
    } else {
        let cipher = fmt
            .get("signatureCipher")
            .or_else(|| fmt.get("cipher"))
            .and_then(Value::as_str)?;
        decipherer.resolve_cipher_url(cipher)?
    };

    let itag = fmt.get("itag").and_then(Value::as_u64).map(|v| v as u32);
    let audio_quality = fmt
        .get("audioQuality")
        .and_then(Value::as_str)
        .map(String::from);

    let raw_bitrate_bps = fmt
        .get("averageBitrate")
        .or_else(|| fmt.get("bitrate"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;

    // For muxed video/mp4 fallback streams (e.g. itag 18), `bitrate` includes the H.264 video
    // stream (~500-800 kbps). Use the known AAC audio track bitrate so UI & scoring stay accurate.
    let bitrate_bps = if is_audio_only {
        raw_bitrate_bps
    } else {
        match itag {
            Some(18) => 96_000,
            Some(22) => 192_000,
            _ => raw_bitrate_bps.min(128_000),
        }
    };

    let sample_rate = fmt
        .get("audioSampleRate")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<u32>().ok());

    let content_length = fmt
        .get("contentLength")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<u64>().ok());

    let duration_ms = fmt
        .get("approxDurationMs")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<u64>().ok());

    let codec = extract_audio_codec(mime, is_audio_only);
    let tier = classify_stream_tier(itag, audio_quality.as_deref(), bitrate_bps, is_audio_only);

    Some(AudioStream {
        video_id: video_id.to_string(),
        url,
        mime_type: mime.to_string(),
        codec,
        bitrate_bps,
        sample_rate,
        content_length,
        duration_ms,
        user_agent: client_ctx.user_agent.to_string(),
        itag,
        audio_quality,
        tier,
        client_name: client_ctx.client_name.to_string(),
        client_version: client_ctx.client_version.to_string(),
        request_headers: client_ctx.request_headers.clone(),
        fallback_reason: None,
        fallback_candidates: Vec::new(),
    })
}

fn extract_audio_codec(mime: &str, is_audio_only: bool) -> String {
    if let Some(pos) = mime.find("codecs=\"") {
        let rest = &mime[pos + 8..];
        if let Some(end) = rest.find('"') {
            let codecs = &rest[..end];
            if !is_audio_only {
                // Muxed `video/mp4; codecs="avc1.42001E, mp4a.40.2"` -> extract `mp4a.40.2`
                if let Some(audio_part) = codecs
                    .split(',')
                    .map(str::trim)
                    .find(|c| c.to_ascii_lowercase().contains("mp4a"))
                {
                    return audio_part.to_string();
                }
            }
            return codecs.to_string();
        }
    }
    mime.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn test_ctx() -> StreamClientContext<'static> {
        StreamClientContext {
            client_name: "ANDROID_MUSIC",
            client_version: "8.05.51",
            user_agent: "TestUA/1.0",
            request_headers: Vec::new(),
        }
    }

    #[test]
    fn prefers_symphonia_compatible_aac_m4a_over_opus() {
        let mock_player = json!({
            "playabilityStatus": { "status": "OK" },
            "streamingData": {
                "adaptiveFormats": [
                    {
                        "itag": 136,
                        "mimeType": "video/mp4; codecs=\"avc1.4d401f\"",
                        "bitrate": 800000,
                        "url": "https://example.invalid/video"
                    },
                    {
                        "itag": 140,
                        "audioQuality": "AUDIO_QUALITY_MEDIUM",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "bitrate": 128000,
                        "audioSampleRate": "44100",
                        "url": "https://example.invalid/m4a"
                    },
                    {
                        "itag": 251,
                        "audioQuality": "AUDIO_QUALITY_MEDIUM",
                        "mimeType": "audio/webm; codecs=\"opus\"",
                        "bitrate": 160000,
                        "audioSampleRate": "48000",
                        "url": "https://example.invalid/opus"
                    }
                ]
            }
        });

        let selected = StreamSelector::select_best_audio(
            "dQw4w9WgXcQ",
            &mock_player,
            AudioQuality::High,
            true,
            &CipherDecipherer::new(),
            &test_ctx(),
        )
        .expect("audio stream");

        assert_eq!(selected.codec, "mp4a.40.2");
        assert_eq!(selected.url, "https://example.invalid/m4a");
        assert_eq!(selected.sample_rate, Some(44_100));
        assert_eq!(selected.user_agent, "TestUA/1.0");
        assert_eq!(selected.itag, Some(140));
        assert_eq!(selected.tier, StreamTier::Standard);
    }

    #[test]
    fn premium_user_selects_256k_while_free_user_selects_standard_128k() {
        let mock_player = json!({
            "playabilityStatus": { "status": "OK" },
            "streamingData": {
                "adaptiveFormats": [
                    {
                        "itag": 141,
                        "audioQuality": "AUDIO_QUALITY_HIGH",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "averageBitrate": 256000,
                        "audioSampleRate": "44100",
                        "url": "https://example.invalid/m4a-256"
                    },
                    {
                        "itag": 140,
                        "audioQuality": "AUDIO_QUALITY_MEDIUM",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "averageBitrate": 128000,
                        "audioSampleRate": "44100",
                        "url": "https://example.invalid/m4a-128"
                    },
                    {
                        "itag": 139,
                        "audioQuality": "AUDIO_QUALITY_LOW",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.5\"",
                        "averageBitrate": 48000,
                        "audioSampleRate": "22050",
                        "url": "https://example.invalid/m4a-48"
                    }
                ]
            }
        });

        assert!(StreamSelector::player_offers_premium_audio(&mock_player));

        let premium_pick = StreamSelector::select_best_audio(
            "abc123",
            &mock_player,
            AudioQuality::High,
            true,
            &CipherDecipherer::new(),
            &test_ctx(),
        )
        .expect("premium pick");
        assert_eq!(premium_pick.itag, Some(141));
        assert_eq!(premium_pick.tier, StreamTier::PremiumHigh);

        let free_pick = StreamSelector::select_best_audio(
            "abc123",
            &mock_player,
            AudioQuality::High,
            false,
            &CipherDecipherer::new(),
            &test_ctx(),
        )
        .expect("free pick");
        assert_eq!(free_pick.itag, Some(140));
        assert_eq!(free_pick.tier, StreamTier::Standard);

        // Even when AudioQuality::Low is requested, HE-AAC (mp4a.40.5, itag 139) is rejected
        // in favor of Symphonia-compatible AAC-LC (mp4a.40.2, itag 140).
        let low_pick = StreamSelector::select_best_audio(
            "abc123",
            &mock_player,
            AudioQuality::Low,
            false,
            &CipherDecipherer::new(),
            &test_ctx(),
        )
        .expect("low pick");
        assert_eq!(low_pick.itag, Some(140));
        assert_eq!(low_pick.codec, "mp4a.40.2");
        assert_eq!(low_pick.tier, StreamTier::Standard);
    }

    #[test]
    fn decipherer_applies_ops_in_order() {
        let d = CipherDecipherer::with_ops(vec![
            CipherOp::Reverse,
            CipherOp::Splice(1),
            CipherOp::Swap(2),
        ]);
        assert_eq!(d.decipher_signature("abcd"), "abc");
    }

    #[test]
    fn parses_playability_errors() {
        let blocked = json!({
            "playabilityStatus": {
                "status": "LOGIN_REQUIRED",
                "reason": "Sign in to confirm your age"
            }
        });
        let err = StreamSelector::extract_playability_error(&blocked).expect("playability err");
        assert!(err.contains("LOGIN_REQUIRED"));
    }

    #[test]
    fn muxed_itag18_is_standard_fallback_and_never_outranks_audio_only() {
        let mock_player = json!({
            "playabilityStatus": { "status": "OK" },
            "streamingData": {
                "formats": [
                    {
                        "itag": 18,
                        "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                        "bitrate": 650000,
                        "audioQuality": "AUDIO_QUALITY_LOW",
                        "audioSampleRate": "44100",
                        "url": "https://example.invalid/muxed-18"
                    }
                ],
                "adaptiveFormats": [
                    {
                        "itag": 141,
                        "audioQuality": "AUDIO_QUALITY_HIGH",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "averageBitrate": 256000,
                        "audioSampleRate": "44100",
                        "url": "https://example.invalid/m4a-256"
                    },
                    {
                        "itag": 140,
                        "audioQuality": "AUDIO_QUALITY_MEDIUM",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "averageBitrate": 128000,
                        "audioSampleRate": "44100",
                        "url": "https://example.invalid/m4a-128"
                    }
                ]
            }
        });

        // Premium user: must pick itag 141 (256k), then 140 (128k), then muxed 18 LAST
        let premium_list = StreamSelector::select_audio_candidates(
            "abc123",
            &mock_player,
            AudioQuality::High,
            true,
            &CipherDecipherer::new(),
            &test_ctx(),
        );
        let premium_itags: Vec<Option<u32>> = premium_list.iter().map(|s| s.itag).collect();
        assert_eq!(premium_itags, vec![Some(141), Some(140), Some(18)]);
        assert_eq!(premium_list[2].tier, StreamTier::Standard);
        assert_eq!(premium_list[2].codec, "mp4a.40.2");
        assert_eq!(premium_list[2].bitrate_bps, 96_000);

        // Free user: must drop 141, pick 140 first, and KEEP muxed 18 as fallback!
        let free_list = StreamSelector::select_audio_candidates(
            "abc123",
            &mock_player,
            AudioQuality::High,
            false,
            &CipherDecipherer::new(),
            &test_ctx(),
        );
        let free_itags: Vec<Option<u32>> = free_list.iter().map(|s| s.itag).collect();
        assert_eq!(free_itags, vec![Some(140), Some(18)]);
    }

    #[test]
    fn rejects_undecodable_dolby_ec3_and_ac3_in_mp4_container() {
        let mock_player = json!({
            "playabilityStatus": { "status": "OK" },
            "streamingData": {
                "adaptiveFormats": [
                    {
                        "itag": 328,
                        "audioQuality": "AUDIO_QUALITY_HIGH",
                        "mimeType": "audio/mp4; codecs=\"ec-3\"",
                        "bitrate": 384000,
                        "url": "https://example.invalid/ec3-384"
                    },
                    {
                        "itag": 141,
                        "audioQuality": "AUDIO_QUALITY_HIGH",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "bitrate": 256000,
                        "url": "https://example.invalid/m4a-256"
                    }
                ]
            }
        });

        let selected = StreamSelector::select_best_audio(
            "abc123",
            &mock_player,
            AudioQuality::High,
            true,
            &CipherDecipherer::new(),
            &test_ctx(),
        )
        .expect("aac stream");
        assert_eq!(selected.itag, Some(141));
        assert_eq!(selected.codec, "mp4a.40.2");
    }

    #[test]
    fn rejects_he_aac_mp4a_40_5_and_selects_mp4a_40_2() {
        let mock_player = json!({
            "playabilityStatus": { "status": "OK" },
            "streamingData": {
                "adaptiveFormats": [
                    {
                        "itag": 139,
                        "audioQuality": "AUDIO_QUALITY_LOW",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.5\"",
                        "bitrate": 48800,
                        "url": "https://example.invalid/heaac-139"
                    },
                    {
                        "itag": 140,
                        "audioQuality": "AUDIO_QUALITY_MEDIUM",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "bitrate": 128000,
                        "url": "https://example.invalid/aaclc-140"
                    }
                ]
            }
        });

        let candidates = StreamSelector::select_audio_candidates(
            "abc123",
            &mock_player,
            AudioQuality::Low,
            false,
            &CipherDecipherer::new(),
            &test_ctx(),
        );
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].itag, Some(140));
        assert_eq!(candidates[0].codec, "mp4a.40.2");
        assert!(!is_symphonia_decodable(
            "audio/mp4; codecs=\"mp4a.40.5\"",
            "mp4a.40.5"
        ));
    }
}
