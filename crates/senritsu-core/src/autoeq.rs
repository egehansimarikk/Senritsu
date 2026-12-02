//! Pure-Rust AutoEQ `.txt` profile parser for Senritsu's 10-band parametric equalizer.
//!
//! Supports both standard AutoEQ export formats:
//! 1. **GraphicEQ** (`GraphicEQ: 20 -1.2; 25 -1.4; 31.5 -1.6; ...`) — log-frequency
//!    interpolated onto Senritsu's 10 standard EQ center frequencies (`31 Hz .. 16 kHz`).
//! 2. **Parametric EQ** (`Preamp: -4.2 dB` + `Filter 1: ON PK Fc 105 Hz Gain 3.4 dB Q 0.71`) —
//!    evaluates the composite peaking-filter magnitude response at each of Senritsu's 10 bands.

use crate::config::EQ_FREQUENCIES_HZ;

/// Parsed 10-band gain table (in dB, clamped to `[-12.0, +12.0]`) mapped to `EQ_FREQUENCIES_HZ`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedAutoEq {
    pub bands_db: [f32; 10],
    pub preamp_db: f32,
}

/// Parses an AutoEQ `.txt` profile (either `GraphicEQ:` or `Preamp:`/`Filter:` format)
/// into Senritsu's 10-band EQ gains (`31 Hz .. 16 kHz`).
pub fn parse_autoeq_txt(input: &str) -> Result<ParsedAutoEq, String> {
    if let Some(parsed) = try_parse_graphic_eq(input) {
        return Ok(parsed);
    }
    if let Some(parsed) = try_parse_parametric_eq(input) {
        return Ok(parsed);
    }
    Err("Geçerli AutoEQ biçimi bulunamadı (GraphicEQ veya Filter satırları gerekli)".to_string())
}

fn try_parse_graphic_eq(input: &str) -> Option<ParsedAutoEq> {
    let mut points: Vec<(f32, f32)> = Vec::new();

    for line in input.lines() {
        let trimmed = line.trim();
        let body = if let Some(rest) = trimmed.strip_prefix("GraphicEQ:") {
            rest
        } else if let Some(rest) = trimmed.strip_prefix("graphiceq:") {
            rest
        } else {
            continue;
        };

        for pair in body.split(';') {
            let mut parts = pair.split_whitespace();
            let Some(freq_s) = parts.next() else {
                continue;
            };
            let Some(gain_s) = parts.next() else {
                continue;
            };
            if let (Ok(freq), Ok(gain)) = (freq_s.parse::<f32>(), gain_s.parse::<f32>())
                && freq > 0.0
                && freq.is_finite()
                && gain.is_finite()
            {
                points.push((freq, gain));
            }
        }
    }

    if points.is_empty() {
        return None;
    }

    points.sort_by(|a, b| a.0.total_cmp(&b.0));

    let bands_db = std::array::from_fn(|i| {
        let target_f = EQ_FREQUENCIES_HZ[i];
        let gain = interpolate_log_freq(&points, target_f);
        // Round to 0.5 dB steps to match slider granularity
        ((gain * 2.0).round() / 2.0).clamp(-12.0, 12.0)
    });

    Some(ParsedAutoEq {
        bands_db,
        preamp_db: 0.0,
    })
}

fn interpolate_log_freq(points: &[(f32, f32)], target_hz: f32) -> f32 {
    if points.len() == 1 || target_hz <= points[0].0 {
        return points[0].1;
    }
    let last = points[points.len() - 1];
    if target_hz >= last.0 {
        return last.1;
    }

    let log_target = target_hz.ln();
    for pair in points.windows(2) {
        let (f0, g0) = pair[0];
        let (f1, g1) = pair[1];
        if target_hz >= f0 && target_hz <= f1 {
            let denom = (f1.ln() - f0.ln()).max(1e-6);
            let t = ((log_target - f0.ln()) / denom).clamp(0.0, 1.0);
            return g0 + (g1 - g0) * t;
        }
    }
    last.1
}

#[derive(Debug, Clone, Copy)]
struct ParametricBand {
    fc: f32,
    gain_db: f32,
    q: f32,
}

fn try_parse_parametric_eq(input: &str) -> Option<ParsedAutoEq> {
    let mut preamp_db = 0.0_f32;
    let mut filters: Vec<ParametricBand> = Vec::new();

    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        if let Some(rest) = strip_prefix_ascii_ci(line, "Preamp:") {
            if let Some(val_str) = rest.split_whitespace().next()
                && let Ok(val) = val_str.parse::<f32>()
                && val.is_finite()
            {
                preamp_db = val;
            }
            continue;
        }

        if strip_prefix_ascii_ci(line, "Filter").is_some() {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            let is_on = tokens.iter().any(|t| t.eq_ignore_ascii_case("ON"));
            if !is_on {
                continue;
            }

            let fc = find_token_value(&tokens, "Fc");
            let gain = find_token_value(&tokens, "Gain");
            let q = find_token_value(&tokens, "Q").unwrap_or(1.41);

            if let (Some(fc), Some(gain_db)) = (fc, gain)
                && fc > 0.0
                && q > 0.05
            {
                filters.push(ParametricBand { fc, gain_db, q });
            }
        }
    }

    if filters.is_empty() {
        return None;
    }

    // Evaluate composite bell response at each of the 10 standard EQ center frequencies.
    let bands_db = std::array::from_fn(|i| {
        let f = EQ_FREQUENCIES_HZ[i];
        let mut total_db = 0.0_f32;
        for flt in &filters {
            let octaves = (f / flt.fc).log2();
            // Approximate bandwidth of a peaking filter with quality factor Q
            let bw_oct = (1.0 / flt.q.max(0.2)).clamp(0.15, 4.0);
            let weight = (-0.5 * (octaves / (bw_oct * 0.65)).powi(2)).exp();
            total_db += flt.gain_db * weight;
        }
        ((total_db * 2.0).round() / 2.0).clamp(-12.0, 12.0)
    });

    Some(ParsedAutoEq {
        bands_db,
        preamp_db,
    })
}

fn strip_prefix_ascii_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn find_token_value(tokens: &[&str], key: &str) -> Option<f32> {
    for idx in 0..tokens.len().saturating_sub(1) {
        if tokens[idx].eq_ignore_ascii_case(key)
            && let Ok(val) = tokens[idx + 1].parse::<f32>()
            && val.is_finite()
        {
            return Some(val);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_graphiceq_autoeq_format() {
        let sample = "GraphicEQ: 20 4.0; 31 4.0; 62 2.0; 125 0.0; 250 -1.5; 500 -2.0; 1000 0.0; 2000 1.5; 4000 3.0; 8000 2.0; 16000 -1.0";
        let parsed = parse_autoeq_txt(sample).expect("parse GraphicEQ");
        assert_eq!(parsed.bands_db[0], 4.0);
        assert_eq!(parsed.bands_db[1], 2.0);
        assert_eq!(parsed.bands_db[4], -2.0);
        assert_eq!(parsed.bands_db[7], 3.0);
        assert_eq!(parsed.bands_db[9], -1.0);
    }

    #[test]
    fn parses_parametric_autoeq_format() {
        let sample = "\
Preamp: -5.2 dB
Filter 1: ON PK Fc 62 Hz Gain 5.0 dB Q 1.2
Filter 2: OFF PK Fc 500 Hz Gain -8.0 dB Q 1.0
Filter 3: ON PK Fc 4000 Hz Gain -3.5 dB Q 1.41
";
        let parsed = parse_autoeq_txt(sample).expect("parse ParametricEQ");
        assert!((parsed.preamp_db - (-5.2)).abs() < 0.01);
        assert!(parsed.bands_db[1] >= 4.5, "62Hz band should be boosted");
        assert!(parsed.bands_db[7] <= -3.0, "4kHz band should be attenuated");
        // Disabled filter at 500 Hz should not have -8 dB cut
        assert!(parsed.bands_db[4].abs() < 1.0);
    }

    #[test]
    fn rejects_invalid_autoeq_input() {
        assert!(parse_autoeq_txt("hello world\nno filters here").is_err());
    }
}
