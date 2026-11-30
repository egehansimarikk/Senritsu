use senritsu_core::{EqSettings, PlaybackEffect};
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

    pub fn reset(&mut self) {
        for f in &mut self.filters {
            f.reset();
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

/// Zero-allocation real-time stereo variable-speed resampler using 4-point Catmull-Rom cubic
/// Hermite interpolation for smooth, low-aliasing Nightcore (`1.20x`) and Slowed (`0.84x`) playback.
#[derive(Debug, Clone)]
pub struct StereoResampler {
    /// Sliding 4-frame stereo history `[y(-1), y(0), y(1), y(2)]`.
    window: [(f32, f32); 4],
    primed: bool,
    phase: f64,
    current_rate: f64,
}

impl Default for StereoResampler {
    fn default() -> Self {
        Self::new()
    }
}

impl StereoResampler {
    pub fn new() -> Self {
        Self {
            window: [(0.0, 0.0); 4],
            primed: false,
            phase: 0.0,
            current_rate: 1.0,
        }
    }

    pub fn reset(&mut self) {
        self.window = [(0.0, 0.0); 4];
        self.primed = false;
        self.phase = 0.0;
        self.current_rate = 1.0;
    }

    /// Generates `out.len() / 2` stereo frames into `out` by pulling normal-speed `1.0x`
    /// source frames from `next_frame` on demand (zero heap allocations).
    pub fn process_pull<F>(&mut self, out: &mut [f32], target_rate: f64, mut next_frame: F)
    where
        F: FnMut() -> Option<(f32, f32)>,
    {
        let target = target_rate.clamp(0.5, 2.0);
        // Fast path: exact 1.0x bypass once rate has settled
        if (self.current_rate - 1.0).abs() < 1e-4 && (target - 1.0).abs() < 1e-4 && self.phase < 1e-4
        {
            self.current_rate = 1.0;
            for frame in out.as_chunks_mut::<2>().0 {
                let (l, r) = next_frame().unwrap_or((0.0, 0.0));
                frame[0] = l;
                frame[1] = r;
                // Keep history warm so switching to Nightcore/Slowed is click-free
                self.window[0] = self.window[1];
                self.window[1] = self.window[2];
                self.window[2] = self.window[3];
                self.window[3] = (l, r);
            }
            self.primed = true;
            return;
        }

        if !self.primed {
            let f0 = next_frame().unwrap_or((0.0, 0.0));
            let f1 = next_frame().unwrap_or(f0);
            let f2 = next_frame().unwrap_or(f1);
            self.window = [f0, f0, f1, f2];
            self.phase = 0.0;
            self.primed = true;
        }

        let rate_smoothing = 0.0012_f64;
        for frame in out.as_chunks_mut::<2>().0 {
            self.current_rate += (target - self.current_rate) * rate_smoothing;

            while self.phase >= 1.0 {
                self.phase -= 1.0;
                let next = next_frame().unwrap_or((0.0, 0.0));
                self.window[0] = self.window[1];
                self.window[1] = self.window[2];
                self.window[2] = self.window[3];
                self.window[3] = next;
            }

            let t = self.phase as f32;
            frame[0] = catmull_rom(
                self.window[0].0,
                self.window[1].0,
                self.window[2].0,
                self.window[3].0,
                t,
            );
            frame[1] = catmull_rom(
                self.window[0].1,
                self.window[1].1,
                self.window[2].1,
                self.window[3].1,
                t,
            );

            self.phase += self.current_rate;
        }
    }
}

#[inline]
fn catmull_rom(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let a0 = -0.5 * y0 + 1.5 * y1 - 1.5 * y2 + 0.5 * y3;
    let a1 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let a2 = -0.5 * y0 + 0.5 * y2;
    let a3 = y1;
    ((a0 * t + a1) * t + a2) * t + a3
}

/// Lowpass-damped feedback comb filter (Freeverb / Schroeder topology, zero runtime allocations).
#[derive(Debug, Clone)]
struct CombFilter {
    buf: Vec<f32>,
    idx: usize,
    filter_store: f32,
    feedback: f32,
    damp1: f32,
    damp2: f32,
}

impl CombFilter {
    fn new(delay_samples: usize, feedback: f32, damping: f32) -> Self {
        Self {
            buf: vec![0.0; delay_samples.max(1)],
            idx: 0,
            filter_store: 0.0,
            feedback,
            damp1: damping,
            damp2: 1.0 - damping,
        }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let output = self.buf[self.idx];
        self.filter_store = output * self.damp2 + self.filter_store * self.damp1;
        // Flush subnormals to prevent CPU spikes on silent tails
        if self.filter_store.abs() < 1e-20 {
            self.filter_store = 0.0;
        }
        self.buf[self.idx] = input + self.filter_store * self.feedback;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        output
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
        self.filter_store = 0.0;
    }
}

/// Schroeder allpass diffuser for smooth, lush reverb tail density (zero runtime allocations).
#[derive(Debug, Clone)]
struct AllpassFilter {
    buf: Vec<f32>,
    idx: usize,
    feedback: f32,
}

impl AllpassFilter {
    fn new(delay_samples: usize, feedback: f32) -> Self {
        Self {
            buf: vec![0.0; delay_samples.max(1)],
            idx: 0,
            feedback,
        }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let buf_out = self.buf[self.idx];
        let output = -input + buf_out;
        let next = input + buf_out * self.feedback;
        self.buf[self.idx] = if next.abs() < 1e-20 { 0.0 } else { next };
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        output
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
    }
}

/// Pure-Rust stereo Schroeder / Freeverb room reverb pre-allocated for the output sample rate.
/// Uses 4 parallel damped comb filters + 2 series allpass diffusers per channel with stereo spread.
#[derive(Debug, Clone)]
pub struct StereoReverb {
    combs_l: [CombFilter; 4],
    combs_r: [CombFilter; 4],
    allpass_l: [AllpassFilter; 2],
    allpass_r: [AllpassFilter; 2],
    current_wet: f32,
}

impl StereoReverb {
    pub fn new(sample_rate: f32) -> Self {
        let scale = (sample_rate / 44_100.0).clamp(0.5, 4.0);
        let scaled = |base: usize| ((base as f32 * scale).round() as usize).max(16);
        let spread = scaled(23);

        // Classic mutually-prime Freeverb comb & allpass tunings for warm, non-metallic room ambience
        let comb_tunings = [1116usize, 1188, 1277, 1356];
        let allpass_tunings = [556usize, 441];
        let feedback = 0.80_f32;
        let damping = 0.36_f32;

        let combs_l = std::array::from_fn(|i| CombFilter::new(scaled(comb_tunings[i]), feedback, damping));
        let combs_r =
            std::array::from_fn(|i| CombFilter::new(scaled(comb_tunings[i]) + spread, feedback, damping));
        let allpass_l = std::array::from_fn(|i| AllpassFilter::new(scaled(allpass_tunings[i]), 0.5));
        let allpass_r =
            std::array::from_fn(|i| AllpassFilter::new(scaled(allpass_tunings[i]) + spread, 0.5));

        Self {
            combs_l,
            combs_r,
            allpass_l,
            allpass_r,
            current_wet: 0.0,
        }
    }

    pub fn reset(&mut self) {
        for c in &mut self.combs_l {
            c.reset();
        }
        for c in &mut self.combs_r {
            c.reset();
        }
        for a in &mut self.allpass_l {
            a.reset();
        }
        for a in &mut self.allpass_r {
            a.reset();
        }
    }

    #[inline]
    pub fn process_stereo_frame(&mut self, left: f32, right: f32, target_wet: f32) -> (f32, f32) {
        let target = target_wet.clamp(0.0, 0.85);
        self.current_wet += (target - self.current_wet) * 0.0006;

        // Complete zero-cost bypass when reverb is inactive and tail has faded out
        if self.current_wet < 1e-4 && target < 1e-4 {
            self.current_wet = 0.0;
            return (left, right);
        }

        // Feed stereo-summed input (gentle gain scaling prevents comb saturation)
        let mono_in = (left + right) * 0.14;
        let mut wet_l = 0.0_f32;
        let mut wet_r = 0.0_f32;

        for comb in &mut self.combs_l {
            wet_l += comb.process(mono_in);
        }
        for comb in &mut self.combs_r {
            wet_r += comb.process(mono_in);
        }
        for ap in &mut self.allpass_l {
            wet_l = ap.process(wet_l);
        }
        for ap in &mut self.allpass_r {
            wet_r = ap.process(wet_r);
        }

        let wet = self.current_wet;
        let dry = 1.0 - wet * 0.35;
        (left * dry + wet_l * wet, right * dry + wet_r * wet)
    }
}

/// Full modular audio DSP chain:
/// Resampler (external pull) -> 10-band Parametric EQ -> Stereo Room Reverb -> Smoothed Volume -> Soft Limiter -> RMS tap.
#[derive(Debug, Clone)]
pub struct DspPipeline {
    pub eq: ParametricEq10,
    pub reverb: StereoReverb,
    target_gain: f32,
    current_gain: f32,
    rms_level: f32,
}

impl DspPipeline {
    pub fn new(sample_rate: f32, volume: f32, eq_settings: &EqSettings) -> Self {
        let clamped = volume.clamp(0.0, 1.5);
        Self {
            eq: ParametricEq10::new(sample_rate, eq_settings),
            reverb: StereoReverb::new(sample_rate),
            target_gain: clamped,
            current_gain: clamped,
            rms_level: 0.0,
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.target_gain = volume.clamp(0.0, 1.5);
    }

    pub fn reset_state(&mut self) {
        self.eq.reset();
        self.reverb.reset();
    }

    pub fn rms_level(&self) -> f32 {
        self.rms_level
    }

    /// Processes an interleaved stereo `f32` PCM buffer in-place (`Normal` mode helper).
    pub fn process_interleaved(&mut self, samples: &mut [f32]) {
        self.process_interleaved_with_effect(samples, PlaybackEffect::Normal);
    }

    /// Processes an interleaved stereo `f32` PCM buffer in-place through:
    /// 10-Band EQ -> Stereo Room Reverb (when `SlowedReverb`) -> Smoothed Master Volume -> Soft Limiter.
    pub fn process_interleaved_with_effect(&mut self, samples: &mut [f32], effect: PlaybackEffect) {
        let mut energy = 0.0_f32;
        let smoothing = 0.002_f32;
        let target_wet = effect.reverb_wet();

        for frame in samples.as_chunks_mut::<2>().0 {
            self.current_gain += (self.target_gain - self.current_gain) * smoothing;
            let (eq_l, eq_r) = self.eq.process_stereo_frame(frame[0], frame[1]);
            let (rev_l, rev_r) = self.reverb.process_stereo_frame(eq_l, eq_r, target_wet);
            // Gentle soft-clipping prevents harsh digital clipping when EQ boosts + reverb sum
            let out_l = (rev_l * self.current_gain).tanh();
            let out_r = (rev_r * self.current_gain).tanh();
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

    #[test]
    fn resampler_handles_nightcore_and_slowed_without_nan() {
        let mut resampler = StereoResampler::new();
        let src: Vec<(f32, f32)> = (0..8192)
            .map(|i| {
                let v = (i as f32 * 0.03).sin() * 0.6;
                (v, -v)
            })
            .collect();
        let mut cursor = 0usize;
        let mut out = vec![0.0_f32; 4096]; // 2048 stereo frames

        resampler.process_pull(&mut out, PlaybackEffect::Nightcore.speed_ratio(), || {
            let item = src.get(cursor).copied();
            cursor += 1;
            item
        });
        assert!(out.iter().all(|s| s.is_finite()));
        assert!(cursor > 2048); // Consumed faster than 1.0x for Nightcore

        cursor = 0;
        resampler.reset();
        resampler.process_pull(&mut out, PlaybackEffect::SlowedReverb.speed_ratio(), || {
            let item = src.get(cursor).copied();
            cursor += 1;
            item
        });
        assert!(out.iter().all(|s| s.is_finite()));
        assert!(cursor < 2048); // Consumed slower than 1.0x for Slowed
    }

    #[test]
    fn slowed_reverb_produces_warm_tail_and_remains_bounded() {
        let eq = EqSettings::default();
        let mut dsp = DspPipeline::new(48_000.0, 0.9, &eq);
        // Feed an impulse burst followed by silence and verify reverb tail rings cleanly
        let mut buf = vec![0.0_f32; 8192];
        for i in 0..512 {
            let s = (i as f32 * 0.08).sin() * 0.7;
            buf[i * 2] = s;
            buf[i * 2 + 1] = s;
        }
        dsp.process_interleaved_with_effect(&mut buf, PlaybackEffect::SlowedReverb);
        assert!(buf.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        let tail_energy: f32 = buf[3000..].iter().map(|s| s * s).sum();
        assert!(tail_energy > 1e-4, "Expected audible reverb tail in SlowedReverb mode");
    }
}
