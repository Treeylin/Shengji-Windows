use shengji_domain::{codes, Fault};
use std::io::Write;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

struct StreamingResampler {
    step: f64,
    phase: f64,
    prev: f32,
}

impl StreamingResampler {
    fn new(in_rate: u32) -> Self {
        Self {
            step: in_rate as f64 / 48_000.0,
            phase: 0.0,
            prev: 0.0,
        }
    }
    fn process(&mut self, mono: &[f32], out: &mut Vec<f32>) {
        for &s in mono {
            while self.phase < 1.0 {
                out.push(self.prev + (s - self.prev) * self.phase as f32);
                self.phase += self.step;
            }
            self.phase -= 1.0;
            self.prev = s;
        }
    }
}

/// Decodes a media file (WAV/MP3/M4A/AAC/FLAC/MP4 with audio) into 48 kHz mono
/// s16le PCM at `out_path`, returning the number of output frames.
pub fn decode_to_pcm48(source: &std::path::Path, out_path: &std::path::Path) -> Result<u64, Fault> {
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).map_err(crate::util::io_fault)?;
    }
    let ext = source
        .extension()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let file = std::fs::File::open(source)
        .map_err(|e| Fault::new(codes::UNSUPPORTED_MEDIA, format!("无法打开音频文件：{e}")))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if !ext.is_empty() {
        hint.with_extension(&ext);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| {
            Fault::new(
                codes::UNSUPPORTED_MEDIA,
                format!("无法识别音频格式（受保护、损坏或无音轨）：{e}"),
            )
        })?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .or_else(|| {
            format
                .tracks()
                .iter()
                .find(|t| t.codec_params.codec != symphonia::core::codecs::CODEC_TYPE_NULL)
        })
        .ok_or_else(|| Fault::new(codes::UNSUPPORTED_MEDIA, "这个文件没有音频。"))?;
    let track_id = track.id;
    let codec_params = track.codec_params.clone();
    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|e| {
            Fault::new(
                codes::UNSUPPORTED_MEDIA,
                format!("这个文件的音频编码不受支持：{e}"),
            )
        })?;
    let out = std::fs::File::create(out_path).map_err(crate::util::io_fault)?;
    let mut writer = std::io::BufWriter::with_capacity(256 * 1024, out);
    let mut frames: u64 = 0;
    let mut resampler: Option<(u32, StreamingResampler)> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(symphonia::core::errors::Error::IoError(ref e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(symphonia::core::errors::Error::ResetRequired) => break,
            Err(e) => {
                return Err(Fault::new(
                    codes::UNSUPPORTED_MEDIA,
                    format!("解码音频失败：{e}"),
                ));
            }
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
            Err(e) => {
                return Err(Fault::new(
                    codes::UNSUPPORTED_MEDIA,
                    format!("解码音频失败：{e}"),
                ));
            }
        };
        let spec = *decoded.spec();
        let rate = spec.rate;
        let channels = spec.channels.count().max(1);
        let frames_in = decoded.capacity() as u64;
        let mut sample_buf = SampleBuffer::<f32>::new(frames_in, spec);
        sample_buf.copy_interleaved_ref(decoded);
        let samples = sample_buf.samples();
        let mut mono = Vec::with_capacity(samples.len() / channels);
        for frame in samples.chunks_exact(channels) {
            let sum: f32 = frame.iter().sum();
            mono.push(sum / channels as f32);
        }
        let resampled: Vec<f32> = if rate == 48_000 {
            mono
        } else {
            match resampler.as_mut() {
                Some((r, res)) if *r == rate => {
                    let mut out = Vec::with_capacity(mono.len() * 2);
                    res.process(&mono, &mut out);
                    out
                }
                _ => {
                    let mut res = StreamingResampler::new(rate);
                    let mut out = Vec::with_capacity(mono.len() * 2);
                    res.process(&mono, &mut out);
                    resampler = Some((rate, res));
                    out
                }
            }
        };
        if resampled.is_empty() {
            continue;
        }
        let mut bytes = Vec::with_capacity(resampled.len() * 2);
        for s in resampled {
            let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        writer.write_all(&bytes).map_err(crate::util::io_fault)?;
        frames += (bytes.len() / 2) as u64;
    }
    writer.flush().map_err(crate::util::io_fault)?;
    if frames == 0 {
        return Err(Fault::new(codes::UNSUPPORTED_MEDIA, "这个文件没有音频。"));
    }
    Ok(frames)
}

