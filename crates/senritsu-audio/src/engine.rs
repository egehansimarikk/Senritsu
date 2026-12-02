use crate::decoder::StreamDecoder;
use crate::dsp::{DspPipeline, StereoResampler};
use crate::output::resolve_output_device;
use crate::stream_source::{HttpStreamSpec, INITIAL_PREBUFFER_BYTES, ProgressiveHttpSource};
use crate::visualizer::{SpectrumAnalyzer, VISUALIZER_BANDS, VisualizerBuffer};
use cpal::traits::{DeviceTrait, StreamTrait};
use ringbuf::HeapRb;
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use senritsu_core::{EqSettings, PlaybackEffect};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;
use thiserror::Error;
use tracing::{debug, error, info, warn};

pub use crate::stream_source::parse_content_range_total;

#[derive(Debug, Error)]
pub enum AudioEngineError {
    #[error("No audio output device available")]
    NoOutputDevice,
    #[error("Audio command channel closed")]
    ChannelClosed,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum EngineStatus {
    #[default]
    Idle,
    Buffering,
    Playing,
    Paused,
    Finished,
    Error(String),
}

#[derive(Debug, Clone, Default)]
pub struct AudioSnapshot {
    pub status: EngineStatus,
    pub generation: u64,
    pub active_candidate_index: Option<usize>,
    pub is_playing: bool,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub rms_level: f32,
}

enum EngineCommand {
    PlayStreams {
        generation: u64,
        candidates: Vec<HttpStreamSpec>,
        duration_hint_secs: f64,
        cancel_flag: Arc<AtomicBool>,
    },
    Pause,
    Resume,
    Stop {
        generation: u64,
    },
    Seek(f64),
    SetVolume(f32),
    SetEq(EqSettings),
    SetOutputDevice(Option<String>),
}

/// Lock-free atomic handle allowing 60+ FPS UI canvases (seekbar, timestamp, ambient backdrop)
/// to read live playback progress, audio RMS energy, and status transitions without mutex contention
/// or rebuilding the main application widget tree.
#[derive(Clone)]
pub struct AudioClock {
    is_playing: Arc<AtomicBool>,
    position_ms: Arc<AtomicU64>,
    duration_ms: Arc<AtomicU64>,
    rms_bits: Arc<AtomicU32>,
    visualizer: Arc<VisualizerBuffer>,
    status_version: Arc<AtomicU64>,
}

impl AudioClock {
    pub fn is_playing(&self) -> bool {
        self.is_playing.load(Ordering::Relaxed)
    }

    pub fn position_secs(&self) -> f64 {
        self.position_ms.load(Ordering::Relaxed) as f64 / 1000.0
    }

    pub fn duration_secs(&self) -> f64 {
        self.duration_ms.load(Ordering::Relaxed) as f64 / 1000.0
    }

    pub fn rms_level(&self) -> f32 {
        f32::from_bits(self.rms_bits.load(Ordering::Relaxed))
    }

    /// Reads the latest 32-band logarithmic spectrum (`[0.0..=1.0]`) without locking.
    #[inline]
    pub fn read_spectrum(&self, out: &mut [f32; VISUALIZER_BANDS]) {
        self.visualizer.read_bands(out);
    }

    /// Monotonically incremented whenever `EngineStatus`, `generation`, or `active_candidate` changes.
    pub fn status_version(&self) -> u64 {
        self.status_version.load(Ordering::Acquire)
    }
}

/// Holds a single background-prebuffered `ProgressiveHttpSource`.
/// If evicted without being promoted to playback, `ProgressiveHttpSource::drop` automatically
/// cancels its background downloader cleanly.
struct PrefetchedSource {
    url: String,
    source: ProgressiveHttpSource,
}

/// Thread-safe handle to Senritsu's native Rust audio playback & DSP engine.
#[derive(Clone)]
pub struct AudioEngine {
    tx: mpsc::Sender<EngineCommand>,
    is_playing: Arc<AtomicBool>,
    position_ms: Arc<AtomicU64>,
    duration_ms: Arc<AtomicU64>,
    rms_bits: Arc<AtomicU32>,
    effect_atomic: Arc<AtomicU8>,
    speed_ratio_bits: Arc<AtomicU32>,
    crossfade_secs: Arc<AtomicU8>,
    visualizer: Arc<VisualizerBuffer>,
    status: Arc<Mutex<EngineStatus>>,
    status_version: Arc<AtomicU64>,
    generation_counter: Arc<AtomicU64>,
    active_generation: Arc<AtomicU64>,
    active_candidate: Arc<Mutex<Option<usize>>>,
    active_cancel: Arc<Mutex<Arc<AtomicBool>>>,
    prefetched: Arc<Mutex<Option<PrefetchedSource>>>,
}

impl AudioEngine {
    pub fn spawn(
        initial_volume: f32,
        initial_eq: EqSettings,
        initial_effect: PlaybackEffect,
        initial_effect_speed: f32,
        initial_crossfade_secs: u8,
        initial_visualizer_enabled: bool,
        initial_device: Option<String>,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<EngineCommand>();
        let is_playing = Arc::new(AtomicBool::new(false));
        let position_ms = Arc::new(AtomicU64::new(0));
        let duration_ms = Arc::new(AtomicU64::new(0));
        let rms_bits = Arc::new(AtomicU32::new(0));
        let effect_atomic = Arc::new(AtomicU8::new(initial_effect.to_u8()));
        let speed_ratio_bits = Arc::new(AtomicU32::new(
            initial_effect_speed.clamp(0.75, 1.35).to_bits(),
        ));
        let crossfade_secs = Arc::new(AtomicU8::new(initial_crossfade_secs.min(8)));
        let dsp_reset_atomic = Arc::new(AtomicBool::new(false));
        let visualizer = Arc::new(VisualizerBuffer::new(initial_visualizer_enabled));
        let status = Arc::new(Mutex::new(EngineStatus::Idle));
        let status_version = Arc::new(AtomicU64::new(0));
        let generation_counter = Arc::new(AtomicU64::new(0));
        let active_generation = Arc::new(AtomicU64::new(0));
        let active_candidate = Arc::new(Mutex::new(None));
        let active_cancel = Arc::new(Mutex::new(Arc::new(AtomicBool::new(false))));
        let prefetched = Arc::new(Mutex::new(None));

        let playing_c = Arc::clone(&is_playing);
        let pos_c = Arc::clone(&position_ms);
        let dur_c = Arc::clone(&duration_ms);
        let rms_c = Arc::clone(&rms_bits);
        let eff_c = Arc::clone(&effect_atomic);
        let spd_c = Arc::clone(&speed_ratio_bits);
        let xfade_c = Arc::clone(&crossfade_secs);
        let rst_c = Arc::clone(&dsp_reset_atomic);
        let vis_c = Arc::clone(&visualizer);
        let status_c = Arc::clone(&status);
        let ver_c = Arc::clone(&status_version);
        let gen_c = Arc::clone(&active_generation);
        let cand_c = Arc::clone(&active_candidate);
        let pref_c = Arc::clone(&prefetched);

        thread::Builder::new()
            .name("senritsu-audio-engine".into())
            .spawn(move || {
                run_audio_worker(
                    rx,
                    initial_volume,
                    initial_eq,
                    initial_device,
                    playing_c,
                    pos_c,
                    dur_c,
                    rms_c,
                    eff_c,
                    spd_c,
                    xfade_c,
                    rst_c,
                    vis_c,
                    status_c,
                    ver_c,
                    gen_c,
                    cand_c,
                    pref_c,
                );
            })
            .expect("spawn audio engine thread");

        Self {
            tx,
            is_playing,
            position_ms,
            duration_ms,
            rms_bits,
            effect_atomic,
            speed_ratio_bits,
            crossfade_secs,
            visualizer,
            status,
            status_version,
            generation_counter,
            active_generation,
            active_candidate,
            active_cancel,
            prefetched,
        }
    }

    /// Returns a lock-free atomic clock handle for smooth 60+ FPS UI rendering.
    pub fn clock(&self) -> AudioClock {
        AudioClock {
            is_playing: Arc::clone(&self.is_playing),
            position_ms: Arc::clone(&self.position_ms),
            duration_ms: Arc::clone(&self.duration_ms),
            rms_bits: Arc::clone(&self.rms_bits),
            visualizer: Arc::clone(&self.visualizer),
            status_version: Arc::clone(&self.status_version),
        }
    }

    /// Silently starts downloading and buffering the upcoming track in the background
    /// (capped to a single slot in RAM) so transitioning to the next song starts instantly.
    pub fn prefetch_stream(&self, spec: HttpStreamSpec) {
        if spec.url.starts_with("ytdlp-pipe://") {
            return;
        }
        if let Ok(mut guard) = self.prefetched.lock() {
            if guard.as_ref().is_some_and(|p| p.url == spec.url) {
                return;
            }
            // Drop any stale prefetch before starting the new one so RAM stays bounded to 1 track
            *guard = None;
            let cancel = Arc::new(AtomicBool::new(false));
            let url = spec.url.clone();
            match ProgressiveHttpSource::start_background(spec, cancel) {
                Ok(source) => {
                    debug!("Started background audio prebuffer for upcoming track");
                    *guard = Some(PrefetchedSource { url, source });
                }
                Err(err) => {
                    debug!(%err, "Background audio prebuffer skipped");
                }
            }
        }
    }

    /// Cancels and drops any prefetched audio buffer.
    pub fn clear_prefetch(&self) {
        if let Ok(mut guard) = self.prefetched.lock() {
            *guard = None;
        }
    }

    /// Cancels any active stream download immediately and begins progressive playback
    /// from the ranked list of verified stream candidates (automatically falling back to
    /// subsequent candidates if the first fails with HTTP 403 or a container error).
    /// Returns the monotonic playback generation ID associated with this command.
    pub fn play_streams(&self, candidates: Vec<HttpStreamSpec>, duration_hint_secs: f64) -> u64 {
        let generation = self.generation_counter.fetch_add(1, Ordering::AcqRel) + 1;
        let new_cancel = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = self.active_cancel.lock() {
            guard.store(true, Ordering::Release);
            *guard = Arc::clone(&new_cancel);
        }
        let _ = self.tx.send(EngineCommand::PlayStreams {
            generation,
            candidates,
            duration_hint_secs,
            cancel_flag: new_cancel,
        });
        generation
    }

    pub fn play_url(
        &self,
        url: String,
        mime_type: String,
        user_agent: String,
        duration_hint_secs: f64,
    ) -> u64 {
        self.play_streams(
            vec![HttpStreamSpec {
                url,
                mime_type,
                user_agent,
                extra_headers: Vec::new(),
                content_length: None,
            }],
            duration_hint_secs,
        )
    }

    pub fn pause(&self) {
        let _ = self.tx.send(EngineCommand::Pause);
    }

    pub fn resume(&self) {
        let _ = self.tx.send(EngineCommand::Resume);
    }

    pub fn stop(&self) -> u64 {
        let generation = self.generation_counter.fetch_add(1, Ordering::AcqRel) + 1;
        if let Ok(guard) = self.active_cancel.lock() {
            guard.store(true, Ordering::Release);
        }
        let _ = self.tx.send(EngineCommand::Stop { generation });
        generation
    }

    pub fn seek(&self, secs: f64) {
        let _ = self.tx.send(EngineCommand::Seek(secs));
    }

    pub fn set_volume(&self, volume: f32) {
        let _ = self.tx.send(EngineCommand::SetVolume(volume));
    }

    pub fn set_eq(&self, eq: EqSettings) {
        let _ = self.tx.send(EngineCommand::SetEq(eq));
    }

    /// Lock-free instant playback DSP effect switch (`Normal`, `Nightcore`, `SlowedReverb`).
    pub fn set_effect(&self, effect: PlaybackEffect) {
        self.effect_atomic.store(effect.to_u8(), Ordering::Relaxed);
    }

    /// Lock-free custom speed/pitch ratio for Nightcore & Slowed+Reverb (`0.75x ..= 1.35x`).
    pub fn set_effect_speed(&self, speed: f32) {
        self.speed_ratio_bits
            .store(speed.clamp(0.75, 1.35).to_bits(), Ordering::Relaxed);
    }

    /// Lock-free crossfade duration in seconds (`0` = gapless, `1..=8` = smooth equal-power fade).
    pub fn set_crossfade_secs(&self, secs: u8) {
        self.crossfade_secs.store(secs.min(8), Ordering::Relaxed);
    }

    /// Enables or disables real-time FFT spectrum analysis (zero CPU overhead when disabled).
    pub fn set_visualizer_enabled(&self, enabled: bool) {
        self.visualizer.set_enabled(enabled);
    }

    pub fn set_output_device(&self, device_name: Option<String>) {
        let _ = self.tx.send(EngineCommand::SetOutputDevice(device_name));
    }

    pub fn snapshot(&self) -> AudioSnapshot {
        let status = self
            .status
            .lock()
            .map(|g| g.clone())
            .unwrap_or(EngineStatus::Idle);
        let active_candidate_index = self.active_candidate.lock().ok().and_then(|g| *g);
        AudioSnapshot {
            status,
            generation: self.active_generation.load(Ordering::Acquire),
            active_candidate_index,
            is_playing: self.is_playing.load(Ordering::Relaxed),
            position_secs: self.position_ms.load(Ordering::Relaxed) as f64 / 1000.0,
            duration_secs: self.duration_ms.load(Ordering::Relaxed) as f64 / 1000.0,
            rms_level: f32::from_bits(self.rms_bits.load(Ordering::Relaxed)),
        }
    }
}

fn set_status(
    slot: &Arc<Mutex<EngineStatus>>,
    version: &Arc<AtomicU64>,
    new_status: EngineStatus,
) {
    if let Ok(mut guard) = slot.lock() {
        *guard = new_status;
    }
    version.fetch_add(1, Ordering::Release);
}

fn set_active_candidate(
    slot: &Arc<Mutex<Option<usize>>>,
    version: &Arc<AtomicU64>,
    idx: Option<usize>,
) {
    if let Ok(mut guard) = slot.lock() {
        *guard = idx;
    }
    version.fetch_add(1, Ordering::Release);
}

fn take_matching_prefetch(
    slot: &Arc<Mutex<Option<PrefetchedSource>>>,
    url: &str,
) -> Option<ProgressiveHttpSource> {
    let mut guard = slot.lock().ok()?;
    if guard.as_ref().is_some_and(|p| p.url == url) {
        guard.take().map(|p| p.source)
    } else {
        None
    }
}

/// Attempts each ranked `HttpStreamSpec` candidate in order and returns the first
/// `(candidate_index, StreamDecoder)` that opens and probes cleanly.
/// If a matching prefetched `ProgressiveHttpSource` is already buffered in RAM, promotes it
/// immediately with zero extra HTTP requests!
fn open_first_playable_candidate(
    candidates: Vec<HttpStreamSpec>,
    cancel_flag: &Arc<AtomicBool>,
    prefetched: Option<&Arc<Mutex<Option<PrefetchedSource>>>>,
) -> Result<(usize, StreamDecoder), String> {
    if candidates.is_empty() {
        return Err("Oynatılabilir ses akışı adayı bulunamadı".into());
    }

    let mut last_err = String::from("Ses akışı başlatılamadı");
    for (idx, spec) in candidates.into_iter().enumerate() {
        if cancel_flag.load(Ordering::Acquire) {
            return Err("Akış iptal edildi".into());
        }
        let mime_type = spec.mime_type.clone();

        // Fast path: promote already-prebuffered background stream if URL matches!
        if let Some(slot) = prefetched
            && let Some(pref_source) = take_matching_prefetch(slot, &spec.url)
        {
            pref_source.bind_playback_cancel(Arc::clone(cancel_flag));
            match pref_source.wait_prebuffered(INITIAL_PREBUFFER_BYTES) {
                Ok(()) => {
                    match StreamDecoder::from_media_source(Box::new(pref_source), Some(&mime_type))
                    {
                        Ok(dec) => {
                            info!(
                                candidate = idx,
                                %mime_type,
                                "Instant playback handoff from prebuffered background stream"
                            );
                            return Ok((idx, dec));
                        }
                        Err(err) => {
                            warn!(candidate = idx, %err, "Prefetched stream probe failed; retrying fresh");
                        }
                    }
                }
                Err(err) => {
                    if cancel_flag.load(Ordering::Acquire) {
                        return Err("Akış iptal edildi".into());
                    }
                    warn!(candidate = idx, %err, "Prefetched stream buffer failed; retrying fresh");
                }
            }
        }

        info!(
            candidate = idx,
            %mime_type,
            user_agent = %spec.user_agent,
            "Opening progressive HTTP Range stream"
        );

        match ProgressiveHttpSource::open(spec, Arc::clone(cancel_flag)) {
            Ok(source) => {
                match StreamDecoder::from_media_source(Box::new(source), Some(&mime_type)) {
                    Ok(dec) => return Ok((idx, dec)),
                    Err(err) => {
                        last_err = format!("Ses çözümlenemedi ({mime_type}): {err}");
                        warn!(candidate = idx, "{last_err}");
                    }
                }
            }
            Err(err) => {
                if cancel_flag.load(Ordering::Acquire) {
                    return Err("Akış iptal edildi".into());
                }
                last_err = format!("Ses akışı indirilemedi: {err}");
                warn!(candidate = idx, "{last_err}");
            }
        }
    }

    Err(last_err)
}

#[allow(clippy::too_many_arguments)]
fn run_audio_worker(
    rx: mpsc::Receiver<EngineCommand>,
    mut volume: f32,
    mut eq_settings: EqSettings,
    mut preferred_device: Option<String>,
    is_playing: Arc<AtomicBool>,
    position_ms: Arc<AtomicU64>,
    duration_ms: Arc<AtomicU64>,
    rms_bits: Arc<AtomicU32>,
    effect_atomic: Arc<AtomicU8>,
    speed_ratio_bits: Arc<AtomicU32>,
    crossfade_secs: Arc<AtomicU8>,
    dsp_reset_atomic: Arc<AtomicBool>,
    visualizer: Arc<VisualizerBuffer>,
    status: Arc<Mutex<EngineStatus>>,
    status_version: Arc<AtomicU64>,
    active_generation: Arc<AtomicU64>,
    active_candidate: Arc<Mutex<Option<usize>>>,
    prefetched: Arc<Mutex<Option<PrefetchedSource>>>,
) {
    let mut decoder: Option<StreamDecoder> = None;
    let mut current_cancel: Option<Arc<AtomicBool>> = None;
    let mut _current_stream: Option<cpal::Stream> = None;
    let mut ring_prod: Option<ringbuf::HeapProd<f32>> = None;
    let mut dsp_shared: Option<Arc<Mutex<DspPipeline>>> = None;
    let mut decoder_sample_rate: u32 = 48_000;
    let mut output_sample_rate: u32 = 48_000;
    let mut frames_written: u64 = 0;
    let mut pending_pcm: Vec<f32> = Vec::new();
    let mut pending_offset: usize = 0;
    let mut decoder_eof = false;

    loop {
        let timeout = if is_playing.load(Ordering::Relaxed) && (decoder.is_some() || !pending_pcm.is_empty()) {
            Duration::from_millis(6)
        } else {
            Duration::from_millis(35)
        };

        if let Ok(cmd) = rx.recv_timeout(timeout) {
            match cmd {
                EngineCommand::PlayStreams {
                    generation,
                    candidates,
                    duration_hint_secs,
                    cancel_flag,
                } => {
                    if cancel_flag.load(Ordering::Acquire) {
                        continue;
                    }

                    active_generation.store(generation, Ordering::Release);
                    set_active_candidate(&active_candidate, &status_version, None);
                    is_playing.store(false, Ordering::Relaxed);
                    set_status(&status, &status_version, EngineStatus::Buffering);
                    _current_stream = None;
                    ring_prod = None;
                    decoder = None;
                    pending_pcm.clear();
                    pending_offset = 0;
                    decoder_eof = false;
                    frames_written = 0;
                    position_ms.store(0, Ordering::Relaxed);
                    duration_ms.store((duration_hint_secs * 1000.0) as u64, Ordering::Relaxed);

                    let (chosen_idx, dec) = match open_first_playable_candidate(
                        candidates,
                        &cancel_flag,
                        Some(&prefetched),
                    ) {
                        Ok(pair) => pair,
                        Err(err) => {
                            if cancel_flag.load(Ordering::Acquire) {
                                continue;
                            }
                            error!("{err}");
                            set_status(&status, &status_version, EngineStatus::Error(err));
                            continue;
                        }
                    };

                    if cancel_flag.load(Ordering::Acquire) {
                        continue;
                    }

                    set_active_candidate(&active_candidate, &status_version, Some(chosen_idx));
                    decoder_sample_rate = dec.info.sample_rate;
                    if let Some(dur) = dec.info.duration_secs {
                        duration_ms.store((dur * 1000.0) as u64, Ordering::Relaxed);
                    }
                    let dsp = Arc::new(Mutex::new(DspPipeline::new(
                        decoder_sample_rate as f32,
                        volume,
                        &eq_settings,
                    )));
                    match open_cpal_stream(
                        preferred_device.as_deref(),
                        decoder_sample_rate,
                        Arc::clone(&is_playing),
                        Arc::clone(&position_ms),
                        Arc::clone(&duration_ms),
                        Arc::clone(&dsp),
                        Arc::clone(&rms_bits),
                        Arc::clone(&effect_atomic),
                        Arc::clone(&speed_ratio_bits),
                        Arc::clone(&crossfade_secs),
                        Arc::clone(&dsp_reset_atomic),
                        Arc::clone(&visualizer),
                    ) {
                        Ok((stream, prod, actual_rate)) => {
                            output_sample_rate = actual_rate;
                            // Reconfigure DSP filter coefficients for actual output sample rate
                            if actual_rate != decoder_sample_rate
                                && let Ok(mut guard) = dsp.lock()
                            {
                                *guard = DspPipeline::new(
                                    actual_rate as f32,
                                    volume,
                                    &eq_settings,
                                );
                            }
                            if let Err(err) = stream.play() {
                                let msg = format!("Ses çıkışı başlatılamadı: {err}");
                                warn!("{msg}");
                                set_status(&status, &status_version, EngineStatus::Error(msg));
                                continue;
                            }
                            _current_stream = Some(stream);
                            ring_prod = Some(prod);
                            dsp_shared = Some(dsp);
                            decoder = Some(dec);
                            current_cancel = Some(cancel_flag);
                            is_playing.store(true, Ordering::Relaxed);
                            set_status(&status, &status_version, EngineStatus::Playing);
                            info!(
                                candidate = chosen_idx,
                                decoder_sample_rate,
                                output_sample_rate,
                                "Progressive native Symphonia + cpal playback started"
                            );
                        }
                        Err(err) => {
                            warn!(%err, "Failed to open cpal audio output stream");
                            set_status(&status, &status_version, EngineStatus::Error(err));
                        }
                    }
                }
                EngineCommand::Pause => {
                    is_playing.store(false, Ordering::Relaxed);
                    if decoder.is_some() {
                        set_status(&status, &status_version, EngineStatus::Paused);
                    }
                }
                EngineCommand::Resume => {
                    if decoder.is_some() {
                        is_playing.store(true, Ordering::Relaxed);
                        set_status(&status, &status_version, EngineStatus::Playing);
                    }
                }
                EngineCommand::Stop { generation } => {
                    active_generation.store(generation, Ordering::Release);
                    set_active_candidate(&active_candidate, &status_version, None);
                    is_playing.store(false, Ordering::Relaxed);
                    decoder = None;
                    current_cancel = None;
                    _current_stream = None;
                    ring_prod = None;
                    pending_pcm.clear();
                    pending_offset = 0;
                    decoder_eof = false;
                    frames_written = 0;
                    position_ms.store(0, Ordering::Relaxed);
                    set_status(&status, &status_version, EngineStatus::Idle);
                }
                EngineCommand::Seek(secs) => {
                    if let Some(dec) = decoder.as_mut()
                        && dec.seek_seconds(secs).is_ok()
                    {
                        pending_pcm.clear();
                        pending_offset = 0;
                        decoder_eof = false;
                        dsp_reset_atomic.store(true, Ordering::Release);
                        frames_written = (secs.max(0.0) * output_sample_rate as f64) as u64;
                        position_ms.store((secs.max(0.0) * 1000.0) as u64, Ordering::Relaxed);
                    }
                }
                EngineCommand::SetVolume(v) => {
                    volume = v.clamp(0.0, 1.5);
                    if let Some(dsp) = dsp_shared.as_ref()
                        && let Ok(mut guard) = dsp.lock()
                    {
                        guard.set_volume(volume);
                    }
                }
                EngineCommand::SetEq(eq) => {
                    eq_settings = eq;
                    if let Some(dsp) = dsp_shared.as_ref()
                        && let Ok(mut guard) = dsp.lock()
                    {
                        guard.eq.apply_settings(&eq_settings);
                    }
                }
                EngineCommand::SetOutputDevice(dev) => {
                    preferred_device = dev;
                    if decoder.is_some()
                        && let Some(dsp) = dsp_shared.as_ref()
                        && let Ok((stream, prod, actual_rate)) = open_cpal_stream(
                            preferred_device.as_deref(),
                            decoder_sample_rate,
                            Arc::clone(&is_playing),
                            Arc::clone(&position_ms),
                            Arc::clone(&duration_ms),
                            Arc::clone(dsp),
                            Arc::clone(&rms_bits),
                            Arc::clone(&effect_atomic),
                            Arc::clone(&speed_ratio_bits),
                            Arc::clone(&crossfade_secs),
                            Arc::clone(&dsp_reset_atomic),
                            Arc::clone(&visualizer),
                        )
                    {
                        output_sample_rate = actual_rate;
                        let _ = stream.play();
                        _current_stream = Some(stream);
                        ring_prod = Some(prod);
                    }
                }
            }
        }

        // Feed decoded & resampled stereo PCM into lock-free ring buffer while playing
        if is_playing.load(Ordering::Relaxed)
            && let Some(prod) = ring_prod.as_mut()
        {
            // 1. Flush any leftover samples from the previous decoded packet
            if pending_offset < pending_pcm.len() && prod.vacant_len() > 0 {
                let pushed = prod.push_slice(&pending_pcm[pending_offset..]);
                pending_offset += pushed;
                frames_written += (pushed / 2) as u64;
                if pending_offset >= pending_pcm.len() {
                    pending_pcm.clear();
                    pending_offset = 0;
                }
            }

            // 2. Decode more packets while ring buffer has room
            while pending_pcm.is_empty() && prod.vacant_len() >= 4096 && !decoder_eof {
                let Some(dec) = decoder.as_mut() else {
                    break;
                };
                match dec.next_stereo_pcm() {
                    Ok(Some(raw_pcm)) => {
                        let pcm = if decoder_sample_rate != output_sample_rate {
                            resample_stereo_linear(&raw_pcm, decoder_sample_rate, output_sample_rate)
                        } else {
                            raw_pcm
                        };
                        let pushed = prod.push_slice(&pcm);
                        frames_written += (pushed / 2) as u64;
                        if pushed < pcm.len() {
                            pending_pcm = pcm;
                            pending_offset = pushed;
                        }
                    }
                    Ok(None) => {
                        decoder_eof = true;
                        break;
                    }
                    Err(err) => {
                        let was_cancelled = current_cancel
                            .as_ref()
                            .is_some_and(|c| c.load(Ordering::Acquire));
                        is_playing.store(false, Ordering::Relaxed);
                        decoder = None;
                        if !was_cancelled {
                            let msg = format!("Çalma sırasında çözümleme hatası: {err}");
                            warn!("{msg}");
                            set_status(&status, &status_version, EngineStatus::Error(msg));
                        }
                        break;
                    }
                }
            }

            // Update playback position cleanly, subtracting buffered audio still waiting in ringbuf
            let buffered_frames = (prod.occupied_len() / 2) as u64;
            let played_frames = frames_written.saturating_sub(buffered_frames);
            let ms = (played_frames * 1000) / output_sample_rate.max(1) as u64;
            position_ms.store(ms, Ordering::Relaxed);

            // Detect clean end-of-track once decoder reached EOF and ring buffer drained
            if decoder_eof && pending_pcm.is_empty() && prod.occupied_len() == 0 {
                is_playing.store(false, Ordering::Relaxed);
                decoder = None;
                set_status(&status, &status_version, EngineStatus::Finished);
            }
        }
    }
}

/// Linearly resamples interleaved stereo `f32` PCM from `src_rate` to `dst_rate`
/// so 44.1 kHz YouTube AAC streams play pitch-accurately on 48 kHz PipeWire/WASAPI devices.
pub fn resample_stereo_linear(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    let src_frames = input.len() / 2;
    if src_frames == 0 || src_rate == 0 || dst_rate == 0 || src_rate == dst_rate {
        return input.to_vec();
    }

    let ratio = src_rate as f64 / dst_rate as f64;
    let dst_frames = ((src_frames as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(dst_frames * 2);

    for i in 0..dst_frames {
        let src_pos = i as f64 * ratio;
        let idx = (src_pos.floor() as usize).min(src_frames - 1);
        let next = (idx + 1).min(src_frames - 1);
        let frac = (src_pos - idx as f64) as f32;

        let l0 = input[idx * 2];
        let r0 = input[idx * 2 + 1];
        let l1 = input[next * 2];
        let r1 = input[next * 2 + 1];

        out.push(l0 + (l1 - l0) * frac);
        out.push(r0 + (r1 - r0) * frac);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn open_cpal_stream(
    preferred_device: Option<&str>,
    target_sample_rate: u32,
    is_playing: Arc<AtomicBool>,
    position_ms: Arc<AtomicU64>,
    duration_ms: Arc<AtomicU64>,
    dsp: Arc<Mutex<DspPipeline>>,
    rms_bits: Arc<AtomicU32>,
    effect_atomic: Arc<AtomicU8>,
    speed_ratio_bits: Arc<AtomicU32>,
    crossfade_secs: Arc<AtomicU8>,
    dsp_reset_atomic: Arc<AtomicBool>,
    visualizer: Arc<VisualizerBuffer>,
) -> Result<(cpal::Stream, ringbuf::HeapProd<f32>, u32), String> {
    let device = resolve_output_device(preferred_device)
        .ok_or_else(|| "Ses çıkış cihazı bulunamadı".to_string())?;
    let default_cfg = device
        .default_output_config()
        .map_err(|e| format!("Ses çıkış yapılandırma hatası: {e}"))?;

    let stream_config = cpal::StreamConfig {
        channels: 2,
        sample_rate: cpal::SampleRate(target_sample_rate.max(8_000)),
        buffer_size: cpal::BufferSize::Default,
    };

    let err_fn = |err| warn!(%err, "cpal output stream error");

    let build_cfg = if device
        .supported_output_configs()
        .map(|mut cfgs| {
            cfgs.any(|c| {
                c.channels() == 2
                    && c.min_sample_rate().0 <= target_sample_rate
                    && c.max_sample_rate().0 >= target_sample_rate
            })
        })
        .unwrap_or(false)
    {
        stream_config
    } else {
        default_cfg.into()
    };

    let actual_rate = build_cfg.sample_rate.0;
    let rb = HeapRb::<f32>::new(actual_rate as usize * 4);
    let (prod, mut cons) = rb.split();
    let channels = build_cfg.channels as usize;
    let mut resampler = StereoResampler::new();
    let mut analyzer = SpectrumAnalyzer::new(actual_rate as f32);

    // Smooth equal-power fade-in envelope on stream start (15ms micro de-click in gapless 0s mode,
    // or half the configured crossfade window when crossfade > 0s).
    let initial_xfade = crossfade_secs.load(Ordering::Relaxed) as f32;
    let mut fade_in_pos: u64 = 0;
    let mut fade_in_total: u64 = if initial_xfade > 0.0 {
        ((actual_rate as f32 * initial_xfade * 0.5).round() as u64).max(1)
    } else {
        ((actual_rate as f32 * 0.015).round() as u64).max(1)
    };

    let stream = device
        .build_output_stream(
            &build_cfg,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                if !is_playing.load(Ordering::Relaxed) {
                    data.fill(0.0);
                    rms_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
                    if visualizer.is_enabled() {
                        visualizer.decay_idle(0.86);
                    }
                    return;
                }

                if dsp_reset_atomic.swap(false, Ordering::AcqRel) {
                    resampler.reset();
                    analyzer.reset();
                    fade_in_pos = 0;
                    fade_in_total = ((actual_rate as f32 * 0.015).round() as u64).max(1);
                    if let Ok(mut guard) = dsp.try_lock() {
                        guard.reset_state();
                    }
                }

                let effect = PlaybackEffect::from_u8(effect_atomic.load(Ordering::Relaxed));
                let target_speed = if effect == PlaybackEffect::Normal {
                    1.0_f64
                } else {
                    f32::from_bits(speed_ratio_bits.load(Ordering::Relaxed)).clamp(0.75, 1.35)
                        as f64
                };

                // Equal-power fade-out gain near end-of-track when crossfade > 0s
                let xfade_s = crossfade_secs.load(Ordering::Relaxed) as u64;
                let fade_out_gain = if xfade_s > 0 {
                    let dur_ms = duration_ms.load(Ordering::Relaxed);
                    let pos_ms = position_ms.load(Ordering::Relaxed);
                    let xfade_ms = xfade_s * 1000;
                    if dur_ms > xfade_ms + 2000 && pos_ms < dur_ms {
                        let rem_ms = dur_ms.saturating_sub(pos_ms);
                        if rem_ms < xfade_ms {
                            let t = (rem_ms as f32 / xfade_ms as f32).clamp(0.0, 1.0);
                            (t * std::f32::consts::FRAC_PI_2).sin()
                        } else {
                            1.0
                        }
                    } else {
                        1.0
                    }
                } else {
                    1.0
                };

                if channels == 2 {
                    resampler.process_pull(data, target_speed, || {
                        let l = cons.try_pop()?;
                        let r = cons.try_pop().unwrap_or(l);
                        Some((l, r))
                    });
                    if let Ok(mut guard) = dsp.try_lock() {
                        guard.process_interleaved_with_effect(data, effect);
                        rms_bits.store(guard.rms_level().to_bits(), Ordering::Relaxed);
                    }
                    if fade_in_pos < fade_in_total || fade_out_gain < 0.999 {
                        for frame in data.as_chunks_mut::<2>().0 {
                            let in_gain = if fade_in_pos < fade_in_total {
                                let t = fade_in_pos as f32 / fade_in_total as f32;
                                fade_in_pos += 1;
                                (t * std::f32::consts::FRAC_PI_2).sin()
                            } else {
                                1.0
                            };
                            let env = in_gain * fade_out_gain;
                            frame[0] *= env;
                            frame[1] *= env;
                        }
                    }
                    analyzer.push_interleaved(data, &visualizer);
                } else {
                    let mut stereo = [0.0_f32; 2];
                    for frame in data.chunks_mut(channels) {
                        resampler.process_pull(&mut stereo, target_speed, || {
                            let l = cons.try_pop()?;
                            let r = cons.try_pop().unwrap_or(l);
                            Some((l, r))
                        });
                        if let Ok(mut guard) = dsp.try_lock() {
                            guard.process_interleaved_with_effect(&mut stereo, effect);
                        }
                        if fade_in_pos < fade_in_total || fade_out_gain < 0.999 {
                            let in_gain = if fade_in_pos < fade_in_total {
                                let t = fade_in_pos as f32 / fade_in_total as f32;
                                fade_in_pos += 1;
                                (t * std::f32::consts::FRAC_PI_2).sin()
                            } else {
                                1.0
                            };
                            let env = in_gain * fade_out_gain;
                            stereo[0] *= env;
                            stereo[1] *= env;
                        }
                        analyzer.push_interleaved(&stereo, &visualizer);
                        if let Some(ch0) = frame.first_mut() {
                            *ch0 = stereo[0];
                        }
                        if let Some(ch1) = frame.get_mut(1) {
                            *ch1 = stereo[1];
                        }
                        for extra in frame.iter_mut().skip(2) {
                            *extra = 0.0;
                        }
                    }
                }
            },
            err_fn,
            None,
        )
        .map_err(|e| format!("cpal ses akışı oluşturulamadı: {e}"))?;

    Ok((stream, prod, actual_rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_44100_to_48000_cleanly() {
        let input: Vec<f32> = (0..441 * 2).map(|i| (i as f32 * 0.01).sin()).collect();
        let output = resample_stereo_linear(&input, 44_100, 48_000);
        assert_eq!(output.len() / 2, 480);
        assert!(output.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn parses_http_content_range_total_length() {
        assert_eq!(
            parse_content_range_total("bytes 0-2097151/4182016"),
            Some(4_182_016)
        );
        assert_eq!(parse_content_range_total("bytes 0-1023/*"), None);
    }

    #[test]
    fn candidate_fallback_survives_403_and_decode_failure_on_earlier_candidates() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        // Build a valid 44.1 kHz stereo WAV (> 100 KiB) for candidate #2
        let frames = 44_100usize; // ~176 KiB
        let data_bytes = (frames * 4) as u32;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&44_100u32.to_le_bytes());
        wav.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..frames {
            let s = ((i as f32 * 0.05).sin() * 10_000.0) as i16;
            wav.extend_from_slice(&s.to_le_bytes());
            wav.extend_from_slice(&s.to_le_bytes());
        }

        let corrupt = vec![0xDEu8; 128 * 1024];
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let done = Arc::new(AtomicBool::new(false));
        let done_c = Arc::clone(&done);
        listener.set_nonblocking(true).expect("nonblocking");

        let wav_srv = wav.clone();
        let server = thread::spawn(move || {
            while !done_c.load(Ordering::Acquire) {
                let (mut sock, _) = match listener.accept() {
                    Ok(p) => p,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(_) => break,
                };
                let _ = sock.set_nonblocking(false);
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /cand0 ") {
                    let _ = sock.write_all(
                        b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                } else if req.starts_with("GET /cand1 ") {
                    let total = corrupt.len();
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/mp4\r\nContent-Range: bytes 0-{}/{total}\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n",
                        total - 1
                    );
                    let _ = sock.write_all(hdr.as_bytes());
                    let _ = sock.write_all(&corrupt);
                } else {
                    let total = wav_srv.len();
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/wav\r\nContent-Range: bytes 0-{}/{total}\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n",
                        total - 1
                    );
                    let _ = sock.write_all(hdr.as_bytes());
                    let _ = sock.write_all(&wav_srv);
                }
            }
        });

        let candidates = vec![
            HttpStreamSpec {
                url: format!("http://{addr}/cand0"),
                mime_type: "audio/mp4".into(),
                user_agent: "TestUA/1.0".into(),
                extra_headers: Vec::new(),
                content_length: None,
            },
            HttpStreamSpec {
                url: format!("http://{addr}/cand1"),
                mime_type: "audio/mp4".into(),
                user_agent: "TestUA/1.0".into(),
                extra_headers: Vec::new(),
                content_length: None,
            },
            HttpStreamSpec {
                url: format!("http://{addr}/cand2"),
                mime_type: "audio/wav".into(),
                user_agent: "TestUA/1.0".into(),
                extra_headers: Vec::new(),
                content_length: Some(wav.len() as u64),
            },
        ];

        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (chosen_idx, mut dec) = open_first_playable_candidate(candidates, &cancel_flag, None)
            .expect("fallback to cand2");
        assert_eq!(chosen_idx, 2);
        assert!(!cancel_flag.load(Ordering::Acquire));
        assert_eq!(dec.info.sample_rate, 44_100);
        assert!(dec.next_stereo_pcm().expect("decode").is_some());

        drop(dec);
        done.store(true, Ordering::Release);
        let _ = server.join();
    }

    #[test]
    fn prefetched_stream_hands_off_with_single_http_request() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::AtomicUsize;

        let frames = 22_050usize; // ~88 KiB stereo WAV
        let data_bytes = (frames * 4) as u32;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&44_100u32.to_le_bytes());
        wav.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..frames {
            let s = ((i as f32 * 0.04).sin() * 9_000.0) as i16;
            wav.extend_from_slice(&s.to_le_bytes());
            wav.extend_from_slice(&s.to_le_bytes());
        }

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let requests = Arc::new(AtomicUsize::new(0));
        let requests_srv = Arc::clone(&requests);
        let done = Arc::new(AtomicBool::new(false));
        let done_srv = Arc::clone(&done);
        listener.set_nonblocking(true).expect("nonblocking");
        let wav_srv = wav.clone();

        let server = thread::spawn(move || {
            while !done_srv.load(Ordering::Acquire) {
                let (mut sock, _) = match listener.accept() {
                    Ok(p) => p,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(_) => break,
                };
                let _ = sock.set_nonblocking(false);
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf);
                requests_srv.fetch_add(1, Ordering::SeqCst);
                let total = wav_srv.len();
                let hdr = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/wav\r\nContent-Range: bytes 0-{}/{total}\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n",
                    total - 1
                );
                let _ = sock.write_all(hdr.as_bytes());
                let _ = sock.write_all(&wav_srv);
            }
        });

        let spec = HttpStreamSpec {
            url: format!("http://{addr}/next-track"),
            mime_type: "audio/wav".into(),
            user_agent: "TestUA/1.0".into(),
            extra_headers: Vec::new(),
            content_length: Some(wav.len() as u64),
        };

        let slot: Arc<Mutex<Option<PrefetchedSource>>> = Arc::new(Mutex::new(None));
        let pref_cancel = Arc::new(AtomicBool::new(false));
        let pref_src =
            ProgressiveHttpSource::start_background(spec.clone(), Arc::clone(&pref_cancel))
                .expect("start prefetch");
        pref_src
            .wait_prebuffered(INITIAL_PREBUFFER_BYTES)
            .expect("prebuffer finishes");
        *slot.lock().unwrap() = Some(PrefetchedSource {
            url: spec.url.clone(),
            source: pref_src,
        });

        let play_cancel = Arc::new(AtomicBool::new(false));
        let (idx, mut dec) =
            open_first_playable_candidate(vec![spec], &play_cancel, Some(&slot))
                .expect("instant handoff");
        assert_eq!(idx, 0);
        assert_eq!(dec.info.sample_rate, 44_100);
        assert!(dec.next_stereo_pcm().expect("decode").is_some());
        // Proves zero duplicate HTTP requests were sent on handoff!
        assert_eq!(requests.load(Ordering::SeqCst), 1);

        drop(dec);
        done.store(true, Ordering::Release);
        let _ = server.join();
    }
}
