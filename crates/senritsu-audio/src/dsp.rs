use senritsu_core::EqSettings;
use std::f32::consts::PI;

/// Direct Form II Transposed stereo biquad filter implementing Audio EQ Cookbook
/// peaking EQ transfer functions for crisp, artifact-free parametric equalization.
#[derive(Debug, Clone)]
pub struct BiquadFilter {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: [f32; 2],
    z2: [f32; 2],
}

impl Default for BiquadFilter {
    fn default() -> Self {
        Self::identity()
    }
}

impl BiquadFilter {
    pub fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    pub fn peaking_eq(sample_rate: f32, freq_hz: f32, q: f32, gain_db: f32) -> Self {
        if gain_db.abs() < 0.05 || freq_hz >= sample_rate * 0.48 {
            return Self::identity();
        }

        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * freq_hz / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w0;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha / a;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    #[inline]
    pub fn process_sample(&mut self, channel: usize, x: f32) -> f32 {
        let ch = channel.min(1);
        let y = self.b0 * x + self.z1[ch];
        self.z1[ch] = self.b1 * x - self.a1 * y + self.z2[ch];
        self.z2[ch] = self.b2 * x - self.a2 * y;
        y
    }

    pub fn reset(&mut self) {
        self.z1 = [0.0; 2];
        self.z2 = [0.0; 2];
    }
}

/// Modular 10-band parametric EQ cascade (31Hz through 16kHz).
#[derive(Debug, Clone)]
pub struct ParametricEq10 {
    pub enabled: bool,
    sample_rate: f32,
    filters: [BiquadFilter; 10],
}

impl ParametricEq10 {
    pub fn new(sample_rate: f32, settings: &EqSettings) -> Self {
        let mut eq = Self {
            enabled: settings.enabled,
            sample_rate,
            filters: std::array::from_fn(|_| BiquadFilter::identity()),
        };
        eq.apply_settings(settings);
        eq
    }

    pub fn apply_settings(&mut self, settings: &EqSettings) {
        self.enabled = settings.enabled;
        for (i, band) in settings.bands.iter().enumerate() {
            self.filters[i] = BiquadFilter::peaking_eq(
                self.sample_rate,
                band.frequency_hz,
                band.q,
                band.gain_db.clamp(-12.0, 12.0),
            );
        }
    }

    #[inline]
    pub fn process_stereo_frame(&mut self, left: f32, right: f32) -> (f32, f32) {
        if !self.enabled {
            return (left, right);
        }
        let mut l = left;
        let mut r = right;
        for filter in &mut self.filters {
            l = filter.process_sample(0, l);
            r = filter.process_sample(1, r);
        }
        (l, r)
    }
}

/// Full modular audio DSP chain: 10-band Parametric EQ -> Smoothed Volume -> Soft Limiter -> RMS tap.
#[derive(Debug, Clone)]
pub struct DspPipeline {
    pub eq: ParametricEq10,
    target_gain: f32,
    current_gain: f32,
    rms_level: f32,
}

impl DspPipeline {
    pub fn new(sample_rate: f32, volume: f32, eq_settings: &EqSettings) -> Self {
        let clamped = volume.clamp(0.0, 1.5);
        Self {
            eq: ParametricEq10::new(sample_rate, eq_settings),
            target_gain: clamped,
            current_gain: clamped,
            rms_level: 0.0,
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.target_gain = volume.clamp(0.0, 1.5);
    }

    pub fn rms_level(&self) -> f32 {
        self.rms_level
    }

    /// Processes an interleaved stereo `f32` PCM buffer in-place.
    pub fn process_interleaved(&mut self, samples: &mut [f32]) {
        let mut energy = 0.0_f32;
        let smoothing = 0.002_f32;

        for frame in samples.chunks_exact_mut(2) {
            self.current_gain += (self.target_gain - self.current_gain) * smoothing;
            let (l, r) = self.eq.process_stereo_frame(frame[0], frame[1]);
            // Gentle soft-clipping prevents harsh digital clipping when EQ boosts are high
            let out_l = (l * self.current_gain).tanh();
            let out_r = (r * self.current_gain).tanh();
            frame[0] = out_l;
            frame[1] = out_r;
            energy += 0.5 * (out_l * out_l + out_r * out_r);
        }

        let frames = (samples.len() / 2).max(1) as f32;
        self.rms_level = (energy / frames).sqrt().clamp(0.0, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dsp_pipeline_passes_signal_and_tracks_rms() {
        let eq = EqSettings::default();
        let mut dsp = DspPipeline::new(48_000.0, 0.8, &eq);
        let mut buf = vec![0.5_f32; 512];
        dsp.process_interleaved(&mut buf);
        assert!(dsp.rms_level() > 0.2);
        assert!(buf.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    }

    #[test]
    fn eq_boost_remains_stable() {
        let mut eq = EqSettings::default();
        eq.enabled = true;
        eq.bands[0].gain_db = 9.0;
        eq.bands[5].gain_db = -6.0;
        let mut dsp = DspPipeline::new(48_000.0, 1.0, &eq);
        let mut buf: Vec<f32> = (0..1024)
            .map(|i| (i as f32 * 0.05).sin() * 0.35)
            .collect();
        dsp.process_interleaved(&mut buf);
        assert!(buf.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    }
}
