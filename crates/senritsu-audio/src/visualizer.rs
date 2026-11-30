use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Number of logarithmically spaced frequency bands exposed to the UI visualizer.
pub const VISUALIZER_BANDS: usize = 32;
/// Fixed power-of-two window size for the pure-Rust in-place radix-2 FFT (zero heap allocations).
pub const FFT_SIZE: usize = 512;
const HOP_SIZE: usize = 256;

/// Lock-free shared spectrum state written by the audio thread and read by the 60 FPS UI canvas.
pub struct VisualizerBuffer {
    bands: [AtomicU32; VISUALIZER_BANDS],
    enabled: AtomicBool,
}

impl VisualizerBuffer {
    pub fn new(enabled: bool) -> Self {
        Self {
            bands: std::array::from_fn(|_| AtomicU32::new(0.0_f32.to_bits())),
            enabled: AtomicBool::new(enabled),
        }
    }

    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
        if !enabled {
            self.clear();
        }
    }

    pub fn clear(&self) {
        let zero = 0.0_f32.to_bits();
        for b in &self.bands {
            b.store(zero, Ordering::Relaxed);
        }
    }

    #[inline]
    pub fn write_bands(&self, values: &[f32; VISUALIZER_BANDS]) {
        for (slot, &val) in self.bands.iter().zip(values.iter()) {
            slot.store(val.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        }
    }

    /// Reads the latest normalized `[0.0..=1.0]` 32-band spectrum into `out` without locking.
    #[inline]
    pub fn read_bands(&self, out: &mut [f32; VISUALIZER_BANDS]) {
        for (dst, slot) in out.iter_mut().zip(self.bands.iter()) {
            *dst = f32::from_bits(slot.load(Ordering::Relaxed));
        }
    }

    /// Smoothly decays all bands toward zero when playback is paused or idle.
    #[inline]
    pub fn decay_idle(&self, factor: f32) {
        let zero = 0.0_f32.to_bits();
        for slot in &self.bands {
            let cur = f32::from_bits(slot.load(Ordering::Relaxed));
            if cur > 0.001 {
                let next = cur * factor;
                slot.store(
                    if next < 0.001 { zero } else { next.to_bits() },
                    Ordering::Relaxed,
                );
            } else if cur != 0.0 {
                slot.store(zero, Ordering::Relaxed);
            }
        }
    }
}

/// Zero-allocation pure-Rust 512-point radix-2 FFT spectrum analyzer producing 32 logarithmic
/// frequency bands (sub-bass ~40 Hz to treble ~16 kHz) with fast attack and smooth falloff.
#[derive(Debug, Clone)]
pub struct SpectrumAnalyzer {
    sample_rate: f32,
    ring: [f32; FFT_SIZE],
    write_idx: usize,
    samples_since_fft: usize,
    hann: [f32; FFT_SIZE],
    re: [f32; FFT_SIZE],
    im: [f32; FFT_SIZE],
    band_ranges: [(usize, usize); VISUALIZER_BANDS],
    smoothed: [f32; VISUALIZER_BANDS],
}

impl SpectrumAnalyzer {
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(8_000.0);
        let hann = std::array::from_fn(|i| {
            0.5 * (1.0 - (2.0 * PI * i as f32 / (FFT_SIZE - 1) as f32).cos())
        });
        let band_ranges = compute_log_band_ranges(sr);
        Self {
            sample_rate: sr,
            ring: [0.0; FFT_SIZE],
            write_idx: 0,
            samples_since_fft: 0,
            hann,
            re: [0.0; FFT_SIZE],
            im: [0.0; FFT_SIZE],
            band_ranges,
            smoothed: [0.0; VISUALIZER_BANDS],
        }
    }

    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    pub fn reset(&mut self) {
        self.ring = [0.0; FFT_SIZE];
        self.write_idx = 0;
        self.samples_since_fft = 0;
        self.smoothed = [0.0; VISUALIZER_BANDS];
    }

    /// Feeds post-DSP interleaved stereo `f32` samples into the ring buffer and updates `target`
    /// every `HOP_SIZE` samples. Immediately returns with zero CPU work if `target` is disabled.
    pub fn push_interleaved(&mut self, samples: &[f32], target: &VisualizerBuffer) {
        if !target.is_enabled() {
            return;
        }

        for frame in samples.as_chunks::<2>().0 {
            let mono = 0.5 * (frame[0] + frame[1]);
            self.ring[self.write_idx] = mono;
            self.write_idx = (self.write_idx + 1) & (FFT_SIZE - 1);
            self.samples_since_fft += 1;

            if self.samples_since_fft >= HOP_SIZE {
                self.samples_since_fft = 0;
                self.compute_bands();
                target.write_bands(&self.smoothed);
            }
        }
    }

    fn compute_bands(&mut self) {
        // Copy windowed ring buffer in chronological order into FFT scratch arrays
        for i in 0..FFT_SIZE {
            let idx = (self.write_idx + i) & (FFT_SIZE - 1);
            self.re[i] = self.ring[idx] * self.hann[i];
            self.im[i] = 0.0;
        }

        fft_radix2_in_place(&mut self.re, &mut self.im);

        let inv_n = 2.0 / FFT_SIZE as f32;
        for b in 0..VISUALIZER_BANDS {
            let (lo, hi) = self.band_ranges[b];
            let mut sum_sq = 0.0_f32;
            let mut peak = 0.0_f32;
            let count = (hi - lo).max(1);
            for k in lo..hi {
                let mag = self.re[k].hypot(self.im[k]) * inv_n;
                sum_sq += mag * mag;
                if mag > peak {
                    peak = mag;
                }
            }
            let rms = (sum_sq / count as f32).sqrt();
            // Blend peak & RMS for punchy yet musical visual response
            let energy = rms * 0.65 + peak * 0.35;
            let db = 20.0 * (energy + 1e-6).log10();
            // Subtle treble lift (+0 dB bass -> +9 dB treble) for balanced visual spectrum
            let tilt = (b as f32 / (VISUALIZER_BANDS - 1) as f32) * 9.0;
            // Map [-60 dB .. -4 dB] to [0.0 .. 1.0]
            let norm = ((db + tilt + 58.0) / 52.0).clamp(0.0, 1.0);
            // Smooth curve: fast attack, smooth exponential decay
            let prev = self.smoothed[b];
            self.smoothed[b] = if norm > prev {
                prev + (norm - prev) * 0.52
            } else {
                prev * 0.82 + norm * 0.18
            };
        }
    }
}

/// Precomputes 32 logarithmically spaced FFT bin ranges covering ~40 Hz to ~16 kHz.
fn compute_log_band_ranges(sample_rate: f32) -> [(usize, usize); VISUALIZER_BANDS] {
    let nyquist = (sample_rate * 0.5).max(4_000.0);
    let min_hz = 42.0_f32;
    let max_hz = nyquist.min(16_500.0);
    let max_bin = FFT_SIZE / 2;
    let hz_per_bin = sample_rate / FFT_SIZE as f32;
    let log_min = min_hz.ln();
    let log_max = max_hz.ln();

    std::array::from_fn(|i| {
        let f0 = (log_min + (log_max - log_min) * (i as f32 / VISUALIZER_BANDS as f32)).exp();
        let f1 =
            (log_min + (log_max - log_min) * ((i + 1) as f32 / VISUALIZER_BANDS as f32)).exp();
        let lo = ((f0 / hz_per_bin).floor() as usize).clamp(1, max_bin - 1);
        let hi = ((f1 / hz_per_bin).ceil() as usize).clamp(lo + 1, max_bin);
        (lo, hi)
    })
}

/// In-place iterative radix-2 Cooley-Tukey FFT on fixed-size stack arrays (zero allocations).
fn fft_radix2_in_place(re: &mut [f32; FFT_SIZE], im: &mut [f32; FFT_SIZE]) {
    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..FFT_SIZE {
        let mut bit = FFT_SIZE >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    // Butterfly stages
    let mut len = 2usize;
    while len <= FFT_SIZE {
        let half = len >> 1;
        let angle = -2.0 * PI / len as f32;
        let w_step_re = angle.cos();
        let w_step_im = angle.sin();

        let mut start = 0usize;
        while start < FFT_SIZE {
            let mut w_re = 1.0_f32;
            let mut w_im = 0.0_f32;
            for k in 0..half {
                let u_idx = start + k;
                let v_idx = u_idx + half;
                let t_re = w_re * re[v_idx] - w_im * im[v_idx];
                let t_im = w_re * im[v_idx] + w_im * re[v_idx];
                re[v_idx] = re[u_idx] - t_re;
                im[v_idx] = im[u_idx] - t_im;
                re[u_idx] += t_re;
                im[u_idx] += t_im;

                let next_re = w_re * w_step_re - w_im * w_step_im;
                let next_im = w_re * w_step_im + w_im * w_step_re;
                w_re = next_re;
                w_im = next_im;
            }
            start += len;
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_stereo_sine(freq_hz: f32, sample_rate: f32, frames: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = (2.0 * PI * freq_hz * i as f32 / sample_rate).sin() * 0.8;
            out.push(s);
            out.push(s);
        }
        out
    }

    #[test]
    fn fft_analyzer_separates_bass_and_treble_into_log_bands() {
        let sr = 48_000.0;
        let vis = VisualizerBuffer::new(true);
        let mut analyzer = SpectrumAnalyzer::new(sr);

        // 1. Low bass tone (100 Hz) should peak in the lower third of bands
        let bass = synth_stereo_sine(100.0, sr, 2048);
        analyzer.push_interleaved(&bass, &vis);
        let mut bass_bands = [0.0_f32; VISUALIZER_BANDS];
        vis.read_bands(&mut bass_bands);
        let (bass_peak_idx, bass_peak_val) = bass_bands
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        assert!(bass_peak_val > 0.35, "Expected strong bass peak, got {bass_peak_val}");
        assert!(bass_peak_idx < 10, "Expected 100 Hz in low bands, got idx {bass_peak_idx}");

        // 2. High treble tone (8000 Hz) should peak in the upper third of bands
        analyzer.reset();
        vis.clear();
        let treble = synth_stereo_sine(8_000.0, sr, 2048);
        analyzer.push_interleaved(&treble, &vis);
        let mut treble_bands = [0.0_f32; VISUALIZER_BANDS];
        vis.read_bands(&mut treble_bands);
        let (treble_peak_idx, treble_peak_val) = treble_bands
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        assert!(treble_peak_val > 0.35, "Expected strong treble peak, got {treble_peak_val}");
        assert!(
            treble_peak_idx > 20,
            "Expected 8 kHz in high bands, got idx {treble_peak_idx}"
        );
    }

    #[test]
    fn disabled_visualizer_does_zero_work_and_idle_decay_reaches_zero() {
        let vis = VisualizerBuffer::new(false);
        let mut analyzer = SpectrumAnalyzer::new(48_000.0);
        let tone = synth_stereo_sine(440.0, 48_000.0, 1024);
        analyzer.push_interleaved(&tone, &vis);
        let mut bands = [0.0_f32; VISUALIZER_BANDS];
        vis.read_bands(&mut bands);
        assert!(bands.iter().all(|&b| b == 0.0));

        // Enable, populate, then decay cleanly to zero
        vis.set_enabled(true);
        analyzer.push_interleaved(&tone, &vis);
        vis.read_bands(&mut bands);
        assert!(bands.iter().any(|&b| b > 0.2));

        for _ in 0..80 {
            vis.decay_idle(0.85);
        }
        vis.read_bands(&mut bands);
        assert!(bands.iter().all(|&b| b == 0.0));
    }
}
