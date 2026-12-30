//! Audio for speech recognition: 16 kHz mono resampling, WAV decoding for
//! files/tests, and cross-platform microphone capture (cpal: WASAPI on
//! Windows, CoreAudio on macOS, ALSA on Linux).
use super::SttError;
use std::f64::consts::PI;

pub const SAMPLE_RATE: u32 = 16_000;

/// Streaming band-limited resampler (windowed sinc, Blackman window).
///
/// Output is mono `f32`; the caller supplies input at `in_rate`. The filter
/// cutoff follows `min(1, out_rate / in_rate)` so downsampling rejects
/// frequencies above the new Nyquist instead of aliasing them.
pub struct Resampler {
    in_rate: u32,
    out_rate: u32,
    samples: Vec<f32>,
    /// Absolute input index of `samples[0]`.
    base: i64,
    /// Total input samples pushed.
    total: i64,
    /// Absolute index of the next output sample.
    next_out: i64,
    step: f64,
    cutoff: f64,
    equal: bool,
}

const HALF_TAPS: i64 = 8;
const TAPS: i64 = HALF_TAPS * 2;

impl Resampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        let in_rate = in_rate.max(1);
        let out_rate = out_rate.max(1);
        Self {
            in_rate,
            out_rate,
            samples: Vec::new(),
            base: 0,
            total: 0,
            next_out: 0,
            step: in_rate as f64 / out_rate as f64,
            cutoff: (out_rate as f64 / in_rate as f64).min(1.0) * 0.94,
            equal: in_rate == out_rate,
        }
    }

    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }
        if self.equal {
            out.extend_from_slice(input);
            self.total += input.len() as i64;
            self.base = self.total;
            self.next_out = self.total;
            return;
        }
        self.samples.extend_from_slice(input);
        self.total += input.len() as i64;
        self.emit(out, false);
        self.trim();
    }

    /// Flush the tail (zero-padding beyond the end) and reset the stream.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        if self.equal {
            return;
        }
        self.emit(out, true);
        self.samples.clear();
        self.base = self.total;
    }

    fn emit(&mut self, out: &mut Vec<f32>, flush: bool) {
        let limit = (self.total as f64 * self.out_rate as f64 / self.in_rate as f64).round() as i64;
        loop {
            let p = self.next_out as f64 * self.step;
            let center = p.floor() as i64;
            if !flush && center + HALF_TAPS + 1 > self.total {
                break;
            }
            if flush && self.next_out >= limit {
                break;
            }
            let frac = p - center as f64;
            let mut acc = 0.0f64;
            let mut norm = 0.0f64;
            for tap in 0..TAPS {
                // Offsets cover [-HALF_TAPS + 1, HALF_TAPS].
                let offset = tap - (HALF_TAPS - 1);
                let idx = center + offset;
                let x = offset as f64 - frac; // distance from the output instant
                let w = window(x) * sinc(x * self.cutoff) * self.cutoff;
                if w == 0.0 {
                    continue;
                }
                norm += w;
                if let Some(i) = idx.checked_sub(self.base) {
                    if i >= 0 && (i as usize) < self.samples.len() {
                        acc += self.samples[i as usize] as f64 * w;
                    }
                }
                // Samples outside the pushed range are zeros (flush padding or
                // the implicit silence before the first sample).
            }
            out.push(if norm.abs() > 1e-9 {
                (acc / norm) as f32
            } else {
                0.0
            });
            self.next_out += 1;
        }
    }

    fn trim(&mut self) {
        let next_center = (self.next_out as f64 * self.step).floor() as i64;
        let keep_from = next_center - HALF_TAPS;
        if keep_from > self.base {
            let drop = (keep_from - self.base) as usize;
            let drop = drop.min(self.samples.len());
            self.samples.drain(..drop);
            self.base += drop as i64;
        }
    }
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 {
        1.0
    } else {
        let px = PI * x;
        px.sin() / px
    }
}

fn window(x: f64) -> f64 {
    let half = HALF_TAPS as f64;
    if x.abs() >= half {
        return 0.0;
    }
    let r = PI * x / half;
    0.42 + 0.5 * r.cos() + 0.08 * (2.0 * r).cos()
}

/// Resample a complete mono buffer to 16 kHz.
pub fn resample_to_16k(samples: &[f32], in_rate: u32) -> Vec<f32> {
    if in_rate == SAMPLE_RATE {
        return samples.to_vec();
    }
    let mut resampler = Resampler::new(in_rate, SAMPLE_RATE);
    let mut out = Vec::with_capacity(
        (samples.len() as f64 * SAMPLE_RATE as f64 / in_rate.max(1) as f64).ceil() as usize + 8,
    );
    resampler.push(samples, &mut out);
    resampler.finish(&mut out);
    out
}

/// Decoded mono audio at its original sample rate.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioClip {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

/// Minimal RIFF/WAVE decoder for PCM (8/16/24/32-bit), IEEE float (32/64-bit)
/// and WAVE_FORMAT_EXTENSIBLE, mono or multi-channel (downmixed to mono).
pub fn decode_wav(bytes: &[u8]) -> Result<AudioClip, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Not a RIFF/WAVE file".into());
    }
    let mut pos = 12usize;
    let mut format: Option<(u16, u16, u32, u16)> = None;
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let start = pos + 8;
        let end = start.saturating_add(size).min(bytes.len());
        let chunk = &bytes[start..end];
        match id {
            b"fmt " => {
                if chunk.len() < 16 {
                    return Err("Truncated WAV fmt chunk".into());
                }
                let mut format_tag = u16::from_le_bytes([chunk[0], chunk[1]]);
                let channels = u16::from_le_bytes([chunk[2], chunk[3]]);
                let sample_rate = u32::from_le_bytes(chunk[4..8].try_into().unwrap());
                let bits = u16::from_le_bytes([chunk[14], chunk[15]]);
                if format_tag == 0xfffe {
                    if chunk.len() < 40 {
                        return Err("Truncated WAVE_FORMAT_EXTENSIBLE header".into());
                    }
                    format_tag = u16::from_le_bytes([chunk[24], chunk[25]]);
                }
                format = Some((format_tag, channels, sample_rate, bits));
            }
            b"data" => data = Some(chunk),
            _ => {}
        }
        pos = end + (size & 1);
    }
    let (tag, channels, sample_rate, bits) = format.ok_or("WAV has no fmt chunk")?;
    let data = data.ok_or("WAV has no data chunk")?;
    if channels == 0 || sample_rate == 0 {
        return Err("WAV has an invalid format".into());
    }
    let channels = channels as usize;
    let bytes_per_sample = (bits as usize).div_ceil(8);
    if bytes_per_sample == 0 || !matches!(tag, 1 | 3) {
        return Err(format!(
            "Unsupported WAV encoding (format {tag}, {bits} bits)"
        ));
    }
    let frame_bytes = bytes_per_sample * channels;
    let frames = data.len() / frame_bytes;
    let mut samples = Vec::with_capacity(frames);
    for frame in data.chunks_exact(frame_bytes) {
        let mut sum = 0.0f32;
        for channel in 0..channels {
            let start = channel * bytes_per_sample;
            let slice = &frame[start..start + bytes_per_sample];
            let value = match (tag, bits) {
                (1, 8) => (slice[0] as f32 - 128.0) / 128.0,
                (1, 16) => i16::from_le_bytes([slice[0], slice[1]]) as f32 / 32768.0,
                (1, 24) => {
                    let raw = i32::from_le_bytes([0, slice[0], slice[1], slice[2]]) >> 8;
                    raw as f32 / 8_388_608.0
                }
                (1, 32) => i32::from_le_bytes(slice.try_into().unwrap()) as f32 / 2_147_483_648.0,
                (3, 32) => f32::from_le_bytes(slice.try_into().unwrap()),
                (3, 64) => f64::from_le_bytes(slice.try_into().unwrap()) as f32,
                _ => return Err(format!("Unsupported WAV sample width: {bits} bits")),
            };
            sum += value;
        }
        samples.push(sum / channels as f32);
    }
    Ok(AudioClip {
        samples,
        sample_rate,
    })
}

/// Read a WAV file, downmix and resample to 16 kHz mono.
pub fn load_wav_16k(path: &std::path::Path) -> Result<Vec<f32>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let clip = decode_wav(&bytes)?;
    Ok(resample_to_16k(&clip.samples, clip.sample_rate))
}

// ---------------------------------------------------------------------------
// Microphone capture
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum CaptureEvent {
    /// Mono `f32` samples at the stream's sample rate.
    Samples(Vec<f32>),
    Error(SttError),
}

/// An open microphone stream. Holds the cpal stream alive; drop it to stop
/// capture. Must stay on the thread that opened it (some backends require it).
pub struct CaptureStream {
    _stream: cpal::Stream,
    pub sample_rate: u32,
    pub events: async_channel::Receiver<CaptureEvent>,
    pub device_name: String,
}

fn no_device_message() -> &'static str {
    "No microphone was found. Connect an input device and check your system sound settings."
}

fn map_cpal_error(err: cpal::Error, place: &str) -> SttError {
    use cpal::ErrorKind;
    match err.kind() {
        ErrorKind::PermissionDenied => SttError::PermissionDenied,
        ErrorKind::DeviceNotAvailable | ErrorKind::DeviceBusy | ErrorKind::HostUnavailable => {
            SttError::Capture(format!("{} ({place}: {err})", no_device_message()))
        }
        ErrorKind::UnsupportedOperation | ErrorKind::UnsupportedConfig => SttError::Capture(
            format!("The microphone does not support audio capture ({place}: {err})"),
        ),
        _ => {
            let lower = err.to_string().to_lowercase();
            if lower.contains("permission")
                || lower.contains("denied")
                || lower.contains("access")
                || lower.contains("privacy")
            {
                SttError::PermissionDenied
            } else if lower.contains("no device") || lower.contains("not found") {
                SttError::Capture(no_device_message().into())
            } else {
                SttError::Capture(format!(
                    "Could not start microphone capture ({place}: {err})"
                ))
            }
        }
    }
}

/// Open the default input device and start streaming mono chunks.
pub fn open_capture() -> Result<CaptureStream, SttError> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, Sample, SampleFormat, SizedSample};

    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or_else(|| SttError::Capture(no_device_message().into()))?;
    let device_name = device
        .description()
        .map(|description| description.name().to_string())
        .unwrap_or_else(|_| "Microphone".into());
    let supported = device
        .default_input_config()
        .map_err(|e| map_cpal_error(e, "input configuration"))?;
    let sample_rate = supported.sample_rate();
    let channels = supported.channels() as usize;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let (tx, rx) = async_channel::unbounded::<CaptureEvent>();

    fn build<T>(
        device: &cpal::Device,
        config: &cpal::StreamConfig,
        channels: usize,
        tx: async_channel::Sender<CaptureEvent>,
    ) -> Result<cpal::Stream, cpal::Error>
    where
        T: SizedSample,
        f32: Sample + FromSample<T>,
    {
        let error_tx = tx.clone();
        device.build_input_stream::<T, _, _>(
            *config,
            move |data: &[T], _| {
                if data.is_empty() {
                    return;
                }
                let mut mono = Vec::with_capacity(data.len() / channels.max(1));
                for frame in data.chunks_exact(channels.max(1)) {
                    let mut sum = 0.0f32;
                    for &sample in frame {
                        sum += f32::from_sample(sample);
                    }
                    mono.push(sum / channels.max(1) as f32);
                }
                let _ = tx.try_send(CaptureEvent::Samples(mono));
            },
            move |err| {
                let _ = error_tx.try_send(CaptureEvent::Error(map_cpal_error(err, "stream")));
            },
            None,
        )
    }

    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, &config, channels, tx.clone()),
        SampleFormat::F64 => build::<f64>(&device, &config, channels, tx.clone()),
        SampleFormat::I16 => build::<i16>(&device, &config, channels, tx.clone()),
        SampleFormat::U16 => build::<u16>(&device, &config, channels, tx.clone()),
        SampleFormat::I32 => build::<i32>(&device, &config, channels, tx.clone()),
        SampleFormat::U32 => build::<u32>(&device, &config, channels, tx.clone()),
        SampleFormat::I8 => build::<i8>(&device, &config, channels, tx.clone()),
        SampleFormat::U8 => build::<u8>(&device, &config, channels, tx.clone()),
        other => {
            return Err(SttError::Capture(format!(
                "Unsupported microphone sample format: {other:?}"
            )));
        }
    }
    .map_err(|e| map_cpal_error(e, "build stream"))?;
    stream
        .play()
        .map_err(|e| map_cpal_error(e, "start stream"))?;
    Ok(CaptureStream {
        _stream: stream,
        sample_rate,
        events: rx,
        device_name,
    })
}
