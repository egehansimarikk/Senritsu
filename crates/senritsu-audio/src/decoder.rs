use std::io::Cursor;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DecodeError {
    #[error("Symphonia error: {0}")]
    Symphonia(#[from] SymphoniaError),
    #[error("No supported audio track found in media container")]
    NoAudioTrack,
}

/// Decoded audio track metadata extracted by Symphonia.
#[derive(Debug, Clone)]
pub struct DecodedTrackInfo {
    pub sample_rate: u32,
    pub channels: usize,
    pub duration_secs: Option<f64>,
}

/// Stateful pure-Rust audio stream decoder backed by `symphonia`.
pub struct StreamDecoder {
    format: Box<dyn symphonia::core::formats::FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::Decoder>,
    track_id: u32,
    pub info: DecodedTrackInfo,
}

impl StreamDecoder {
    pub fn from_bytes(bytes: Vec<u8>, mime_hint: Option<&str>) -> Result<Self, DecodeError> {
        let cursor = Cursor::new(bytes);
        Self::from_media_source(Box::new(cursor), mime_hint)
    }

    /// Probes and initializes a decoder directly over any seekable `MediaSource`
    /// (such as `ProgressiveHttpSource`), allowing playback to begin as soon as
    /// container headers and initial audio frames are buffered.
    pub fn from_media_source(
        source: Box<dyn MediaSource>,
        mime_hint: Option<&str>,
    ) -> Result<Self, DecodeError> {
        let mss = MediaSourceStream::new(source, Default::default());

        let mut hint = Hint::new();
        if let Some(mime) = mime_hint {
            if mime.contains("mp4") || mime.contains("m4a") {
                hint.with_extension("m4a");
            } else if mime.contains("webm") {
                hint.with_extension("webm");
            } else if mime.contains("ogg") {
                hint.with_extension("ogg");
            } else if mime.contains("mpeg") {
                hint.with_extension("mp3");
            } else if mime.contains("flac") {
                hint.with_extension("flac");
            }
        }

        let probed = symphonia::default::get_probe().format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )?;

        let format = probed.format;
        // Prefer an explicit audio track (sample_rate / channels present) so muxed video/mp4
        // fallback streams (e.g. itag=18) cleanly pick the AAC audio track over H.264 video.
        let track = format
            .tracks()
            .iter()
            .find(|t| {
                t.codec_params.codec != CODEC_TYPE_NULL
                    && (t.codec_params.sample_rate.is_some() || t.codec_params.channels.is_some())
            })
            .or_else(|| {
                format
                    .tracks()
                    .iter()
                    .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            })
            .ok_or(DecodeError::NoAudioTrack)?;

        let track_id = track.id;
        let sample_rate = track.codec_params.sample_rate.unwrap_or(48_000);
        let channels = track
            .codec_params
            .channels
            .map(|c| c.count())
            .unwrap_or(2)
            .max(1);

        let duration_secs = match (track.codec_params.n_frames, track.codec_params.time_base) {
            (Some(frames), Some(tb)) => {
                let time = tb.calc_time(frames);
                Some(time.seconds as f64 + time.frac)
            }
            (Some(frames), None) => Some(frames as f64 / sample_rate as f64),
            _ => None,
        };

        let decoder =
            symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())?;

        Ok(Self {
            format,
            decoder,
            track_id,
            info: DecodedTrackInfo {
                sample_rate,
                channels,
                duration_secs,
            },
        })
    }

    pub fn seek_seconds(&mut self, secs: f64) -> Result<(), DecodeError> {
        let whole = secs.max(0.0).trunc() as u64;
        let frac = secs.max(0.0).fract();
        self.format.seek(
            SeekMode::Coarse,
            SeekTo::Time {
                time: Time::new(whole, frac),
                track_id: Some(self.track_id),
            },
        )?;
        self.decoder.reset();
        Ok(())
    }

    /// Decodes the next packet into interleaved stereo `f32` PCM samples.
    /// Returns `Ok(None)` cleanly upon end-of-stream.
    pub fn next_stereo_pcm(&mut self) -> Result<Option<Vec<f32>>, DecodeError> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(None);
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(e) => return Err(DecodeError::Symphonia(e)),
            };

            if packet.track_id() != self.track_id {
                continue;
            }

            let decoded = match self.decoder.decode(&packet) {
                Ok(d) => d,
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(e) => return Err(DecodeError::Symphonia(e)),
            };

            let spec = *decoded.spec();
            let channels = spec.channels.count().max(1);
            let mut sample_buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            sample_buf.copy_interleaved_ref(decoded);
            let raw = sample_buf.samples();

            if channels == 2 {
                return Ok(Some(raw.to_vec()));
            } else if channels == 1 {
                let mut stereo = Vec::with_capacity(raw.len() * 2);
                for &s in raw {
                    stereo.push(s);
                    stereo.push(s);
                }
                return Ok(Some(stereo));
            } else {
                // Downmix multi-channel audio cleanly to stereo
                let mut stereo = Vec::with_capacity((raw.len() / channels) * 2);
                for frame in raw.chunks_exact(channels) {
                    stereo.push(frame[0]);
                    stereo.push(frame[1]);
                }
                return Ok(Some(stereo));
            }
        }
    }
}
