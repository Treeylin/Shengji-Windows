use crate::resources::{asset_installed, asset_def, Resources};
use crate::util::{io_fault, sec_to_ms};
use regex::Regex;
use shengji_domain::{codes, Fault, Model, Track};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug)]
pub struct AsrSegment {
    pub track: Track,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct DiarSegment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub speaker: usize,
}

fn no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
}

fn run_cli(exe: &Path, args: &[String]) -> Result<(bool, String, String), Fault> {
    if !exe.exists() {
        return Err(Fault::new(
            codes::MODEL_MISSING,
            format!("离线转写组件缺失：{}", exe.file_name().unwrap_or_default().to_string_lossy()),
        ));
    }
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    no_window(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法启动离线转写组件：{e}")))?;
    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(mut out) = child.stdout.take() {
        let mut buf = Vec::new();
        let _ = out.read_to_end(&mut buf);
        stdout = String::from_utf8_lossy(&buf).to_string();
    }
    if let Some(mut err) = child.stderr.take() {
        let mut buf = Vec::new();
        let _ = err.read_to_end(&mut buf);
        stderr = String::from_utf8_lossy(&buf).to_string();
    }
    let status = child
        .wait()
        .map_err(|e| Fault::new(codes::INTERNAL, format!("等待离线转写组件失败：{e}")))?;
    Ok((status.success(), stdout, stderr))
}

/// Converts 48 kHz mono s16le PCM to a 16 kHz mono WAV by a box filter of
/// three samples (48k / 16k = 3). The result is only used for local inference.
pub fn pcm48_to_wav16(pcm: &Path, wav: &Path) -> Result<u64, Fault> {
    let data = std::fs::read(pcm)
        .map_err(|e| Fault::new(codes::ASSET_MISSING, format!("无法读取音轨 {}：{e}", pcm.display())))?;
    let samples = data.len() / 2;
    let mut out = Vec::with_capacity(samples / 3 + 1);
    let mut i = 0;
    while i + 2 < samples {
        let a = i16::from_le_bytes([data[i * 2], data[i * 2 + 1]]) as i32;
        let b = i16::from_le_bytes([data[(i + 1) * 2], data[(i + 1) * 2 + 1]]) as i32;
        let c = i16::from_le_bytes([data[(i + 2) * 2], data[(i + 2) * 2 + 1]]) as i32;
        out.push(((a + b + c) / 3) as i16);
        i += 3;
    }
    write_wav_i16(wav, 16_000, &out)?;
    Ok(out.len() as u64)
}

pub fn write_wav_i16(path: &Path, sample_rate: u32, samples: &[i16]) -> Result<(), Fault> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(io_fault)?;
    }
    let data_len = (samples.len() * 2) as u32;
    let mut file = std::fs::File::create(path)
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法创建临时音频：{e}")))?;
    let mut header = Vec::with_capacity(44);
    header.extend_from_slice(b"RIFF");
    header.extend_from_slice(&(36 + data_len).to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&sample_rate.to_le_bytes());
    header.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    header.extend_from_slice(&2u16.to_le_bytes());
    header.extend_from_slice(&16u16.to_le_bytes());
    header.extend_from_slice(b"data");
    header.extend_from_slice(&data_len.to_le_bytes());
    file.write_all(&header)
        .map_err(|e| Fault::new(codes::INTERNAL, format!("写入临时音频失败：{e}")))?;
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    file.write_all(&bytes)
        .map_err(|e| Fault::new(codes::INTERNAL, format!("写入临时音频失败：{e}")))?;
    Ok(())
}

pub fn mix_pcm48_to_wav16(a: &Path, b: Option<&Path>, wav: &Path) -> Result<(), Fault> {
    let da = std::fs::read(a).unwrap_or_default();
    let db = b.and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
    let n = da.len().max(db.len());
    let frames = n / 2;
    let mut out = Vec::with_capacity(frames / 3 + 1);
    let mut i = 0;
    while i + 2 < frames {
        let mut sum = 0i32;
        for k in 0..3 {
            let idx = (i + k) * 2;
            let va = if idx + 1 < da.len() {
                i16::from_le_bytes([da[idx], da[idx + 1]]) as i32
            } else {
                0
            };
            let vb = if idx + 1 < db.len() {
                i16::from_le_bytes([db[idx], db[idx + 1]]) as i32
            } else {
                0
            };
            sum += (va + vb).clamp(-32768, 32767);
        }
        out.push((sum / 3) as i16);
        i += 3;
    }
    write_wav_i16(wav, 16_000, &out)
}

fn split_sentences(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        current.push(ch);
        if matches!(ch, '。' | '！' | '？' | '!' | '?') {
            let trimmed = current.trim().to_string();
            if !trimmed.is_empty() {
                out.push(trimmed);
            }
            current.clear();
        }
    }
    let trimmed = current.trim().to_string();
    if !trimmed.is_empty() {
        out.push(trimmed);
    }
    if out.is_empty() && !text.trim().is_empty() {
        out.push(text.trim().to_string());
    }
    out
}

fn sentence_time_ranges(start_ms: i64, end_ms: i64, sentences: &[String]) -> Vec<(i64, i64)> {
    if sentences.is_empty() {
        return Vec::new();
    }
    let counts: Vec<usize> = sentences
        .iter()
        .map(|s| s.graphemes(true).count().max(1))
        .collect();
    let total: usize = counts.iter().sum();
    let span = (end_ms - start_ms).max(sentences.len() as i64);
    let mut out = Vec::with_capacity(sentences.len());
    let mut acc = 0usize;
    let mut cursor = start_ms;
    for (idx, count) in counts.iter().enumerate() {
        acc += *count;
        let next = if idx + 1 == sentences.len() {
            end_ms
        } else {
            start_ms + (span * acc as i64 / total as i64).max((idx + 1) as i64)
        };
        let next = next.clamp(cursor + 1, end_ms.max(cursor + 1));
        out.push((cursor, next));
        cursor = next;
    }
    out
}

pub fn transcribe_track(
    track: Track,
    pcm: &Path,
    model: Model,
    resources: &Resources,
    models_root: &Path,
    temp_dir: &Path,
    threads: u32,
) -> Result<Vec<AsrSegment>, Fault> {
    std::fs::create_dir_all(temp_dir).map_err(io_fault)?;
    let wav = temp_dir.join(format!("{}-16k.wav", track.as_str()));
    let frames = pcm48_to_wav16(pcm, &wav)?;
    if frames == 0 {
        return Err(Fault::new(codes::NO_SPEECH, "这条音轨没有可转写的声音。"));
    }
    let exe = resources.sherpa_bin("sherpa-onnx-vad-with-offline-asr.exe");
    let mut args: Vec<String> = Vec::new();
    match model {
        Model::SenseVoice => {
            let model_path = resources.sense_voice_model();
            let tokens = resources.sense_voice_tokens();
            if !model_path.exists() || !tokens.exists() {
                return Err(Fault::new(codes::MODEL_MISSING, "内置 SenseVoice 模型缺失，请重新安装声迹。"));
            }
            args.push(format!("--tokens={}", tokens.display()));
            args.push(format!("--sense-voice-model={}", model_path.display()));
            args.push("--sense-voice-language=zh".into());
            args.push("--sense-voice-use-itn=true".into());
        }
        Model::FireRed => {
            let dir = asset_def("fireRed")
                .and_then(|d| asset_installed(models_root, d))
                .ok_or_else(|| Fault::new(codes::MODEL_MISSING, "请先下载 FireRedASR2 模型。"))?;
            args.push(format!("--tokens={}", dir.join("tokens.txt").display()));
            args.push(format!("--fire-red-asr-encoder={}", dir.join("encoder.int8.onnx").display()));
            args.push(format!("--fire-red-asr-decoder={}", dir.join("decoder.int8.onnx").display()));
        }
        Model::Qwen => {
            return Err(Fault::new(codes::UNSUPPORTED, "云端转写不通过离线引擎执行。"));
        }
    }
    args.push(format!("--silero-vad-model={}", resources.silero_vad().display()));
    args.push(format!("--num-threads={}", threads.max(1)));
    args.push(wav.display().to_string());
    let (ok, stdout, stderr) = run_cli(&exe, &args)?;
    if !ok {
        let detail = stderr.lines().last().unwrap_or("离线引擎退出异常").to_string();
        return Err(Fault::new(codes::INTERNAL, format!("本机转写失败：{detail}")));
    }
    let re = Regex::new(r"^\s*([0-9]+(?:\.[0-9]+)?)\s*--\s*([0-9]+(?:\.[0-9]+)?):\s*(.*)$").unwrap();
    let mut segments = Vec::new();
    for line in stdout.lines() {
        if let Some(caps) = re.captures(line) {
            let start = caps[1].parse::<f64>().unwrap_or(0.0);
            let end = caps[2].parse::<f64>().unwrap_or(start);
            let text = caps[3].trim().to_string();
            if text.is_empty() {
                continue;
            }
            let start_ms = sec_to_ms(start).max(0);
            let end_ms = sec_to_ms(end).max(start_ms + 1);
            let sentences = split_sentences(&text);
            let ranges = sentence_time_ranges(start_ms, end_ms, &sentences);
            for (sentence, (a, b)) in sentences.into_iter().zip(ranges) {
                segments.push(AsrSegment {
                    track,
                    start_ms: a,
                    end_ms: b.max(a + 1),
                    text: sentence,
                });
            }
        }
    }
    if segments.is_empty() {
        return Err(Fault::new(codes::NO_SPEECH, "未检测到可转写的语音。"));
    }
    Ok(segments)
}

pub fn diarize(
    mic_pcm: &Path,
    meeting_pcm: Option<&Path>,
    resources: &Resources,
    temp_dir: &Path,
) -> Result<Vec<DiarSegment>, Fault> {
    std::fs::create_dir_all(temp_dir).map_err(io_fault)?;
    let segmentation = resources.speaker_segmentation();
    let embedding = resources.speaker_embedding();
    if !segmentation.exists() || !embedding.exists() {
        return Err(Fault::new(
            codes::MODEL_MISSING,
            "分人模型缺失，无法识别说话人。",
        ));
    }
    let wav = temp_dir.join("diarization-16k.wav");
    let meeting_bytes = meeting_pcm;
    match meeting_bytes {
        Some(m) => {
            // mix tracks with halving to avoid clipping
            let da = std::fs::read(mic_pcm).unwrap_or_default();
            let db = std::fs::read(m).unwrap_or_default();
            let n = da.len().max(db.len()) / 2;
            let mut out = Vec::with_capacity(n / 3 + 1);
            let mut i = 0;
            while i + 2 < n {
                let mut sum = 0i32;
                for k in 0..3 {
                    let idx = (i + k) * 2;
                    let va = if idx + 1 < da.len() {
                        i16::from_le_bytes([da[idx], da[idx + 1]]) as i32
                    } else {
                        0
                    };
                    let vb = if idx + 1 < db.len() {
                        i16::from_le_bytes([db[idx], db[idx + 1]]) as i32
                    } else {
                        0
                    };
                    sum += (va + vb) / 2;
                }
                out.push((sum / 3) as i16);
                i += 3;
            }
            write_wav_i16(&wav, 16_000, &out)?;
        }
        None => {
            pcm48_to_wav16(mic_pcm, &wav)?;
        }
    }
    let exe = resources.sherpa_bin("sherpa-onnx-offline-speaker-diarization.exe");
    let args: Vec<String> = vec![
        format!("--segmentation.pyannote-model={}", segmentation.display()),
        format!("--embedding.model={}", embedding.display()),
        format!("--clustering.cluster-threshold=0.5"),
        "--min-duration-on=0.3".into(),
        "--min-duration-off=0.5".into(),
        wav.display().to_string(),
    ];
    let (ok, stdout, stderr) = run_cli(&exe, &args)?;
    if !ok {
        let detail = stderr.lines().last().unwrap_or("分人组件退出异常").to_string();
        return Err(Fault::new(codes::INTERNAL, format!("本机说话人识别失败：{detail}")));
    }
    let re = Regex::new(r"^\s*([0-9]+(?:\.[0-9]+)?)\s*--\s*([0-9]+(?:\.[0-9]+)?)\s+speaker_(\d+)\s*$").unwrap();
    let mut out = Vec::new();
    for line in stdout.lines() {
        if let Some(caps) = re.captures(line) {
            let start = caps[1].parse::<f64>().unwrap_or(0.0);
            let end = caps[2].parse::<f64>().unwrap_or(start);
            let speaker = caps[3].parse::<usize>().unwrap_or(0);
            if end > start {
                out.push(DiarSegment {
                    start_ms: sec_to_ms(start).max(0),
                    end_ms: sec_to_ms(end).max(sec_to_ms(start) + 1),
                    speaker,
                });
            }
        }
    }
    Ok(out)
}

/// Assigns ASR segments to diarization speakers using the build 59/66 coverage
/// rule (>=50% overlap and an 18% lead over the runner-up).
pub fn assign_speakers(segments: &mut [AsrSegment], diar: &[DiarSegment]) -> Vec<usize> {
    let mut speakers: Vec<usize> = Vec::new();
    for seg in segments.iter() {
        let mut overlaps: std::collections::BTreeMap<usize, i64> = std::collections::BTreeMap::new();
        for d in diar {
            let a = seg.start_ms.max(d.start_ms);
            let b = seg.end_ms.min(d.end_ms);
            if b > a {
                *overlaps.entry(d.speaker).or_default() += b - a;
            }
        }
        let mut values: Vec<(usize, i64)> = overlaps.into_iter().collect();
        values.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        if let Some((best, amount)) = values.first().copied() {
            let length = (seg.end_ms - seg.start_ms).max(1);
            let lead = values.get(1).map(|x| x.1).unwrap_or(0);
            if amount * 2 >= length && (amount - lead) * 100 >= length * 18 {
                speakers.push(best);
                continue;
            }
        }
        speakers.push(usize::MAX);
    }
    speakers
}

/// Splits ASR chunks at clear diarization turn changes. SenseVoice's VAD often
/// merges two short speaker turns into one chunk; the meeting transcript must
/// preserve the turn boundary so each sentence gets its own speaker.
pub fn split_by_diarization(segments: &mut Vec<AsrSegment>, diar: &[DiarSegment]) {
    use unicode_segmentation::UnicodeSegmentation;
    let mut out: Vec<AsrSegment> = Vec::with_capacity(segments.len());
    for seg in segments.drain(..) {
        let dur = (seg.end_ms - seg.start_ms).max(1);
        let mut clips: Vec<(i64, i64, usize)> = diar
            .iter()
            .filter_map(|d| {
                let a = d.start_ms.max(seg.start_ms);
                let b = d.end_ms.min(seg.end_ms);
                if b - a >= 200 {
                    Some((a, b, d.speaker))
                } else {
                    None
                }
            })
            .collect();
        clips.sort_by_key(|c| c.0);
        let mut groups: Vec<(i64, i64, usize)> = Vec::new();
        for clip in clips {
            if let Some(last) = groups.last_mut() {
                if last.2 == clip.2 && clip.0 <= last.1 + 600 {
                    last.1 = last.1.max(clip.1);
                    continue;
                }
            }
            groups.push(clip);
        }
        // Only split when every turn is substantial; otherwise small diarization
        // flickers would fragment readable sentences.
        if groups.len() < 2
            || groups.iter().any(|(a, b, _)| b - a < 300)
            || groups.iter().map(|(a, b, _)| b - a).sum::<i64>() * 2 < dur
        {
            out.push(seg);
            continue;
        }
        let mut boundaries: Vec<i64> = Vec::new();
        for w in groups.windows(2) {
            let prev_end = w[0].1;
            let next_start = w[1].0;
            let b = if next_start > prev_end {
                (prev_end + next_start) / 2
            } else {
                next_start
            };
            let b = b.clamp(seg.start_ms + 1, seg.end_ms - 1);
            if boundaries.last().map(|last| b > *last + 50).unwrap_or(true) {
                boundaries.push(b);
            }
        }
        if boundaries.is_empty() {
            out.push(seg);
            continue;
        }
        let graphemes: Vec<&str> = seg.text.graphemes(true).collect();
        if graphemes.len() < boundaries.len() + 2 {
            out.push(seg);
            continue;
        }
        let mut pieces: Vec<AsrSegment> = Vec::new();
        let mut start = seg.start_ms;
        let mut prev_char = 0usize;
        for (i, boundary) in boundaries.iter().enumerate() {
            let ratio = (*boundary - seg.start_ms) as f64 / dur as f64;
            let end_char = ((ratio * graphemes.len() as f64).round() as usize)
                .clamp(prev_char + 1, graphemes.len().saturating_sub(boundaries.len() - i));
            let mut text = graphemes[prev_char..end_char].concat();
            text = text.trim().to_string();
            if text.ends_with('，') || text.ends_with(',') || text.ends_with('、') {
                text.pop();
                text.push('。');
            }
            if !text.is_empty() {
                pieces.push(AsrSegment {
                    track: seg.track,
                    start_ms: start,
                    end_ms: *boundary,
                    text,
                });
            }
            start = *boundary;
            prev_char = end_char;
        }
        let tail = graphemes[prev_char..].concat().trim().to_string();
        if !tail.is_empty() {
            pieces.push(AsrSegment {
                track: seg.track,
                start_ms: start,
                end_ms: seg.end_ms,
                text: tail,
            });
        }
        if pieces.len() >= 2 {
            out.extend(pieces);
        } else {
            out.push(seg);
        }
    }
    *segments = out;
}
