use shengji_domain::{codes, Fault, Id, Track};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

const SRC_RATE: f64 = 48_000.0;

#[derive(Clone, Debug)]
pub struct PlayerView {
    pub id: Id,
    pub meeting_id: Id,
    pub track: Track,
    pub position_ms: i64,
    pub playing: bool,
    pub duration_ms: i64,
    pub tour_index: Option<usize>,
}

struct Shared {
    loaded: bool,
    player_id: String,
    meeting_id: String,
    track: Track,
    duration_ms: i64,
    frames: u64,
    pcm: Option<Arc<memmap2::Mmap>>,
    src_pos: f64,
    playing: bool,
    segments: Vec<(f64, f64)>,
    segment_index: usize,
    tour_index: Option<usize>,
    out_rate: u32,
    channels: u16,
    stream_broken: Arc<AtomicBool>,
}

impl Shared {
    fn empty() -> Self {
        Self {
            loaded: false,
            player_id: String::new(),
            meeting_id: String::new(),
            track: Track::Microphone,
            duration_ms: 0,
            frames: 0,
            pcm: None,
            src_pos: 0.0,
            playing: false,
            segments: Vec::new(),
            segment_index: 0,
            tour_index: None,
            out_rate: 48_000,
            channels: 2,
            stream_broken: Arc::new(AtomicBool::new(false)),
        }
    }
    fn view(&self) -> Option<PlayerView> {
        if !self.loaded {
            return None;
        }
        Some(PlayerView {
            id: self.player_id.clone(),
            meeting_id: self.meeting_id.clone(),
            track: self.track,
            position_ms: ((self.src_pos / SRC_RATE) * 1000.0).round().clamp(0.0, self.duration_ms as f64) as i64,
            playing: self.playing,
            duration_ms: self.duration_ms,
            tour_index: self.tour_index,
        })
    }
}

enum Cmd {
    Start {
        player_id: String,
        meeting_id: String,
        track: Track,
        path: PathBuf,
        duration_ms: i64,
        position_ms: i64,
        stop_ms: Option<i64>,
        reply: Sender<Result<PlayerView, Fault>>,
    },
    Toggle {
        playing: bool,
        reply: Sender<Result<PlayerView, Fault>>,
    },
    SwitchTrack {
        path: PathBuf,
        track: Track,
        duration_ms: i64,
        reply: Sender<Result<PlayerView, Fault>>,
    },
    Seek {
        position_ms: i64,
        reply: Sender<Result<PlayerView, Fault>>,
    },
    Tour {
        segments: Vec<(i64, i64)>,
        index: Option<usize>,
        playing: bool,
        reply: Sender<Result<PlayerView, Fault>>,
    },
    Shutdown,
}

enum AnyStream {
    F32(cpal::Stream),
    I16(cpal::Stream),
    U16(cpal::Stream),
}

pub struct PlaybackEngine {
    tx: Sender<Cmd>,
    shared: Arc<Mutex<Shared>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

unsafe impl Send for PlaybackEngine {}
unsafe impl Sync for PlaybackEngine {}

impl PlaybackEngine {
    pub fn new() -> Arc<Self> {
        let shared = Arc::new(Mutex::new(Shared::empty()));
        let (tx, rx) = channel::<Cmd>();
        let shared_thread = shared.clone();
        let thread = std::thread::Builder::new()
            .name("sj-playback".into())
            .spawn(move || {
                playback_thread(rx, shared_thread);
            })
            .ok();
        Arc::new(Self {
            tx,
            shared,
            thread: Mutex::new(thread),
        })
    }

    fn call<T>(&self, make: impl FnOnce(Sender<Result<T, Fault>>) -> Cmd) -> Result<T, Fault> {
        let (reply, rx) = channel();
        self.tx
            .send(make(reply))
            .map_err(|_| Fault::new(codes::WORKER_DIED, "播放器已停止"))?;
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .map_err(|_| Fault::new(codes::WORKER_DIED, "播放器没有响应"))?
    }

    pub fn start(
        &self,
        player_id: &str,
        meeting_id: &str,
        track: Track,
        path: &Path,
        duration_ms: i64,
        position_ms: i64,
        stop_ms: Option<i64>,
    ) -> Result<PlayerView, Fault> {
        self.call(move |reply| Cmd::Start {
            player_id: player_id.to_string(),
            meeting_id: meeting_id.to_string(),
            track,
            path: path.to_path_buf(),
            duration_ms,
            position_ms,
            stop_ms,
            reply,
        })
    }

    pub fn toggle(&self, playing: bool) -> Result<PlayerView, Fault> {
        self.call(move |reply| Cmd::Toggle { playing, reply })
    }

    pub fn switch_track(
        &self,
        path: &Path,
        track: Track,
        duration_ms: i64,
    ) -> Result<PlayerView, Fault> {
        self.call(move |reply| Cmd::SwitchTrack {
            path: path.to_path_buf(),
            track,
            duration_ms,
            reply,
        })
    }

    pub fn seek(&self, position_ms: i64) -> Result<PlayerView, Fault> {
        self.call(move |reply| Cmd::Seek { position_ms, reply })
    }

    pub fn tour(
        &self,
        segments: Vec<(i64, i64)>,
        index: Option<usize>,
        playing: bool,
    ) -> Result<PlayerView, Fault> {
        self.call(move |reply| Cmd::Tour {
            segments,
            index,
            playing,
            reply,
        })
    }

    pub fn status(&self) -> Option<PlayerView> {
        self.shared.lock().unwrap().view()
    }

    pub fn rebuild_stream(&self) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.stream_broken.store(true, Ordering::SeqCst);
        }
    }
}

impl Drop for PlaybackEngine {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Shutdown);
        if let Some(handle) = self.thread.lock().unwrap().take() {
            let _ = handle.join();
        }
    }
}

fn load_mmap(path: &Path) -> Result<(Arc<memmap2::Mmap>, u64), Fault> {
    let file = std::fs::File::open(path)
        .map_err(|e| Fault::new(codes::ASSET_MISSING, format!("无法打开录音音轨 {}：{e}", path.display())))?;
    let len = file
        .metadata()
        .map_err(|e| Fault::new(codes::ASSET_MISSING, format!("无法读取音轨大小：{e}")))?
        .len();
    let frames = len / 2;
    if frames == 0 {
        return Err(Fault::new(codes::ASSET_MISSING, "这条音轨没有可播放的声音。"));
    }
    let mmap = unsafe { memmap2::MmapOptions::new().map(&file) }
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法映射音轨：{e}")))?;
    Ok((Arc::new(mmap), frames))
}

fn playback_thread(rx: std::sync::mpsc::Receiver<Cmd>, shared: Arc<Mutex<Shared>>) {
    use cpal::traits::HostTrait;
    let mut stream: Option<AnyStream> = None;
    let host = cpal::default_host();
    let device = host.default_output_device();
    let mut device_error: Option<String> = if device.is_none() {
        Some("没有可用的音频输出设备。".to_string())
    } else {
        None
    };
    if let Some(device) = device.as_ref() {
        let shared_build = shared.clone();
        stream = build_output(device, &shared_build).ok();
        if stream.is_none() {
            device_error = Some("无法初始化音频输出，请检查输出设备。".to_string());
        }
    }
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Cmd::Shutdown => break,
            Cmd::Start {
                player_id,
                meeting_id,
                track,
                path,
                duration_ms,
                position_ms,
                stop_ms,
                reply,
            } => {
                if stream.is_none() {
                    if let Some(device) = device.as_ref() {
                        let shared_build = shared.clone();
                        stream = build_output(device, &shared_build).ok();
                        if stream.is_some() {
                            device_error = None;
                        }
                    }
                }
                if stream.is_none() {
                    let _ = reply.send(Err(Fault::new(
                        codes::SOURCE_UNAVAILABLE,
                        device_error.clone().unwrap_or_else(|| "没有可用的音频输出设备。".to_string()),
                    )));
                    continue;
                }
                let result = (|| -> Result<PlayerView, Fault> {
                    let (mmap, frames) = load_mmap(&path)?;
                    let real_duration = (frames as i64) * 1000 / 48_000;
                    let duration = duration_ms
                        .min(real_duration)
                        .max(1);
                    let mut s = shared.lock().unwrap();
                    s.loaded = true;
                    s.player_id = player_id;
                    s.meeting_id = meeting_id;
                    s.track = track;
                    s.duration_ms = duration;
                    s.frames = frames;
                    s.pcm = Some(mmap);
                    let mut pos = position_ms.max(0).min(duration) as f64 * SRC_RATE / 1000.0;
                    if pos >= frames as f64 {
                        pos = 0.0;
                    }
                    let end = match stop_ms {
                        Some(stop) if stop > (pos * 1000.0 / SRC_RATE) as i64 => {
                            (stop.min(duration) as f64 * SRC_RATE / 1000.0).min(frames as f64)
                        }
                        _ => frames as f64,
                    };
                    s.src_pos = pos;
                    s.segments = vec![(pos, end.max(pos + 1.0))];
                    s.segment_index = 1;
                    s.playing = true;
                    s.tour_index = None;
                    Ok(s.view().unwrap())
                })();
                let _ = reply.send(result);
            }
            Cmd::Toggle { playing, reply } => {
                let result = (|| -> Result<PlayerView, Fault> {
                    let mut s = shared.lock().unwrap();
                    if !s.loaded {
                        return Err(Fault::new(codes::NOT_FOUND, "当前没有可播放的会议音轨。"));
                    }
                    if playing {
                        if s.segments.is_empty() {
                            return Err(Fault::new(codes::NOT_FOUND, "没有可播放的片段。"));
                        }
                        let last_end = s.segments.last().map(|x| x.1).unwrap_or(0.0);
                        if s.segment_index + 1 >= s.segments.len() && s.src_pos >= last_end - 0.5 {
                            s.segment_index = 0;
                            s.src_pos = s.segments[0].0;
                        }
                    }
                    s.playing = playing;
                    Ok(s.view().unwrap())
                })();
                let _ = reply.send(result);
            }
            Cmd::SwitchTrack {
                path,
                track,
                duration_ms,
                reply,
            } => {
                let result = (|| -> Result<PlayerView, Fault> {
                    let (mmap, frames) = load_mmap(&path)?;
                    let real_duration = (frames as i64) * 1000 / 48_000;
                    let duration = duration_ms.min(real_duration).max(1);
                    let mut s = shared.lock().unwrap();
                    if !s.loaded {
                        return Err(Fault::new(codes::NOT_FOUND, "当前没有可切换的会议音轨。"));
                    }
                    let old_pos_ms = s.src_pos / SRC_RATE * 1000.0;
                    s.track = track;
                    s.duration_ms = duration;
                    s.frames = frames;
                    s.pcm = Some(mmap);
                    s.src_pos = (old_pos_ms.min(duration as f64) * SRC_RATE / 1000.0).min(frames as f64);
                    s.segments = vec![(s.src_pos, frames as f64)];
                    s.segment_index = 0;
                    s.tour_index = None;
                    Ok(s.view().unwrap())
                })();
                let _ = reply.send(result);
            }
            Cmd::Seek { position_ms, reply } => {
                let result = (|| -> Result<PlayerView, Fault> {
                    let mut s = shared.lock().unwrap();
                    if !s.loaded {
                        return Err(Fault::new(codes::NOT_FOUND, "当前没有可定位的会议音轨。"));
                    }
                    let pos_ms = position_ms.clamp(0, s.duration_ms);
                    s.src_pos = (pos_ms as f64 * SRC_RATE / 1000.0).min(s.frames as f64);
                    s.segments = vec![(s.src_pos, s.frames as f64)];
                    s.segment_index = 0;
                    s.tour_index = None;
                    Ok(s.view().unwrap())
                })();
                let _ = reply.send(result);
            }
            Cmd::Tour {
                segments,
                index,
                playing,
                reply,
            } => {
                let result = (|| -> Result<PlayerView, Fault> {
                    let mut s = shared.lock().unwrap();
                    if !s.loaded {
                        return Err(Fault::new(codes::NOT_FOUND, "当前没有可播放的会议音轨。"));
                    }
                    match index {
                        None => {
                            s.tour_index = None;
                            s.playing = playing;
                            s.segments = vec![(s.src_pos, s.frames as f64)];
                            s.segment_index = 0;
                        }
                        Some(idx) => {
                            if segments.is_empty() {
                                return Err(Fault::new(codes::NOT_FOUND, "没有可巡听的标记。"));
                            }
                            let idx = idx.min(segments.len() - 1);
                            s.tour_index = Some(idx);
                            s.segments = segments
                                .into_iter()
                                .map(|(a, b)| {
                                    (
                                        (a.max(0) as f64 * SRC_RATE / 1000.0).min(s.frames as f64),
                                        (b.max(0) as f64 * SRC_RATE / 1000.0).min(s.frames as f64),
                                    )
                                })
                                .collect();
                            s.segment_index = idx;
                            s.src_pos = s.segments[idx].0;
                            s.playing = playing;
                        }
                    }
                    Ok(s.view().unwrap())
                })();
                let _ = reply.send(result);
            }
        }
    }
    drop(stream);
}

fn build_output(device: &cpal::Device, shared: &Arc<Mutex<Shared>>) -> Result<AnyStream, String> {
    use cpal::traits::{DeviceTrait, StreamTrait};
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    {
        let mut s = shared.lock().unwrap();
        s.out_rate = config.sample_rate.0;
        s.channels = config.channels;
        s.stream_broken.store(false, Ordering::SeqCst);
    }
    let shared_cb = shared.clone();
    let err_cb = {
        let shared = shared.clone();
        move |_err| {
            shared.lock().unwrap().stream_broken.store(true, Ordering::SeqCst);
        }
    };
    let stream = match format {
        cpal::SampleFormat::F32 => {
            let shared = shared_cb.clone();
            device
                .build_output_stream(
                    &config,
                    move |data: &mut [f32], _| {
                        fill_f32(data, &shared);
                    },
                    err_cb,
                    None,
                )
                .map_err(|e| e.to_string())
                .map(AnyStream::F32)?
        }
        cpal::SampleFormat::I16 => {
            let shared = shared_cb.clone();
            device
                .build_output_stream(
                    &config,
                    move |data: &mut [i16], _| {
                        fill_i16(data, &shared);
                    },
                    err_cb,
                    None,
                )
                .map_err(|e| e.to_string())
                .map(AnyStream::I16)?
        }
        cpal::SampleFormat::U16 => {
            let shared = shared_cb.clone();
            device
                .build_output_stream(
                    &config,
                    move |data: &mut [u16], _| {
                        fill_u16(data, &shared);
                    },
                    err_cb,
                    None,
                )
                .map_err(|e| e.to_string())
                .map(AnyStream::U16)?
        }
        other => return Err(format!("输出设备采样格式 {other:?} 暂不支持")),
    };
    match &stream {
        AnyStream::F32(s) => s.play().map_err(|e| e.to_string())?,
        AnyStream::I16(s) => s.play().map_err(|e| e.to_string())?,
        AnyStream::U16(s) => s.play().map_err(|e| e.to_string())?,
    }
    Ok(stream)
}

fn read_sample(pcm: &memmap2::Mmap, frames: u64, pos: f64) -> f32 {
    if pos < 0.0 {
        return 0.0;
    }
    let idx = pos.floor() as u64;
    if idx >= frames {
        return 0.0;
    }
    let frac = (pos - idx as f64) as f32;
    let a = i16::from_le_bytes([pcm[idx as usize * 2], pcm[idx as usize * 2 + 1]]) as f32 / 32768.0;
    let b = if idx + 1 < frames {
        i16::from_le_bytes([pcm[(idx as usize + 1) * 2], pcm[(idx as usize + 1) * 2 + 1]]) as f32 / 32768.0
    } else {
        0.0
    };
    a + (b - a) * frac
}

fn fill_f32(data: &mut [f32], shared: &Arc<Mutex<Shared>>) {
    let mut s = shared.lock().unwrap();
    let channels = s.channels.max(1) as usize;
    let step = SRC_RATE / s.out_rate.max(1) as f64;
    for frame in data.chunks_exact_mut(channels) {
        let mut v = 0.0f32;
        if s.playing {
            let pcm_opt = s.pcm.clone();
            if let Some(pcm) = pcm_opt.as_ref() {
                if s.segments.is_empty() {
                    s.playing = false;
                } else {
                    let seg = s.segments[s.segment_index.min(s.segments.len() - 1)];
                    if s.src_pos >= seg.1 {
                        if s.segment_index + 1 < s.segments.len() {
                            s.segment_index += 1;
                            if s.tour_index.is_some() {
                                s.tour_index = Some(s.segment_index);
                            }
                            s.src_pos = s.segments[s.segment_index].0;
                        } else {
                            s.src_pos = seg.1;
                            s.playing = false;
                        }
                    }
                    if s.playing {
                        v = read_sample(pcm, s.frames, s.src_pos);
                        s.src_pos += step;
                    }
                }
            } else {
                s.playing = false;
            }
        }
        for c in frame.iter_mut() {
            *c = v;
        }
    }
}

fn fill_i16(data: &mut [i16], shared: &Arc<Mutex<Shared>>) {
    let len = data.len();
    let mut f = vec![0.0f32; len];
    fill_f32(&mut f, shared);
    for (d, v) in data.iter_mut().zip(f) {
        *d = (v.clamp(-1.0, 1.0) * 32767.0) as i16;
    }
}

fn fill_u16(data: &mut [u16], shared: &Arc<Mutex<Shared>>) {
    let len = data.len();
    let mut f = vec![0.0f32; len];
    fill_f32(&mut f, shared);
    for (d, v) in data.iter_mut().zip(f) {
        *d = (((v.clamp(-1.0, 1.0) + 1.0) * 0.5) * 65535.0) as u16;
    }
}
