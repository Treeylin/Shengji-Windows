use shengji_domain::{codes, Fault, Id, Incident, Track};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const OUT_RATE: u32 = 48_000;

pub fn track_index(track: Track) -> usize {
    match track {
        Track::Microphone => 0,
        Track::Meeting => 1,
    }
}

struct LinearResampler {
    step: f64,
    phase: f64,
    prev: f32,
}

impl LinearResampler {
    fn new(in_rate: u32) -> Self {
        Self {
            step: in_rate as f64 / OUT_RATE as f64,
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

pub struct SharedHealth {
    pub state: Mutex<String>,
    pub peak_bits: AtomicU32,
    pub frames: AtomicU64,
    pub last_frame_ms: AtomicI64,
    pub dropped: AtomicU64,
    pub write_error: Mutex<Option<String>>,
    pub exists: AtomicBool,
    pub last_signal_frames: AtomicU64,
}

impl SharedHealth {
    fn new(state: &str) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(state.to_string()),
            peak_bits: AtomicU32::new(0),
            frames: AtomicU64::new(0),
            last_frame_ms: AtomicI64::new(0),
            dropped: AtomicU64::new(0),
            write_error: Mutex::new(None),
            exists: AtomicBool::new(false),
            last_signal_frames: AtomicU64::new(0),
        })
    }
    fn set_state(&self, state: &str) {
        *self.state.lock().unwrap() = state.to_string();
    }
    fn get_state(&self) -> String {
        self.state.lock().unwrap().clone()
    }
    fn peak(&self) -> f32 {
        f32::from_bits(self.peak_bits.load(Ordering::Relaxed))
    }
    fn set_peak(&self, value: f32) {
        self.peak_bits
            .store(value.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

enum WriterCmd {
    Chunk {
        samples: Vec<f32>,
        rate: u32,
        channels: u16,
        silent: bool,
    },
    SetOffset {
        frames: u64,
    },
    PadTo {
        frames: u64,
        ack: std::sync::mpsc::Sender<Result<u64, String>>,
    },
    Finish {
        ack: std::sync::mpsc::Sender<Result<u64, String>>,
    },
}

struct WriterHandle {
    tx: SyncSender<WriterCmd>,
    join: Option<JoinHandle<()>>,
}

fn spawn_writer(
    path: &Path,
    health: Arc<SharedHealth>,
) -> Result<WriterHandle, Fault> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法创建录音目录：{e}")))?;
    }
    let file = std::fs::File::create(path)
        .map_err(|e| Fault::new(codes::DISK_FULL, format!("无法创建录音文件 {}：{e}", path.display())))?;
    health.exists.store(true, Ordering::SeqCst);
    let (tx, rx) = sync_channel::<WriterCmd>(256);
    let join = std::thread::Builder::new()
        .name(format!("sj-writer-{}", path.file_name().unwrap_or_default().to_string_lossy()))
        .spawn(move || {
            use std::io::Write;
            let mut file = std::io::BufWriter::with_capacity(256 * 1024, file);
            let mut written: u64 = 0;
            let mut resampler: Option<(u32, LinearResampler)> = None;
            let mut silent_frames: u64 = 0;
            loop {
                match rx.recv() {
                    Ok(WriterCmd::Chunk {
                        samples,
                        rate,
                        channels,
                        silent: _silent,
                    }) => {
                        let ch = channels.max(1) as usize;
                        let mut mono = Vec::with_capacity(samples.len() / ch);
                        for frame in samples.chunks_exact(ch) {
                            let sum: f32 = frame.iter().sum();
                            mono.push(sum / ch as f32);
                        }
                        let mut peak = 0.0f32;
                        for s in &mono {
                            let a = s.abs();
                            if a > peak {
                                peak = a;
                            }
                        }
                        health.peak_bits.store(peak.to_bits(), Ordering::Relaxed);
                        if peak > 0.0008 {
                            health
                                .last_signal_frames
                                .store(written + mono.len() as u64, Ordering::Relaxed);
                            silent_frames = 0;
                            if health.get_state() == "silent" {
                                health.set_state("live");
                            }
                        } else {
                            silent_frames += mono.len() as u64;
                        }
                        let out: crate::recorder::Resampled = {
                            if rate == OUT_RATE {
                                Resampled::Owned(mono)
                            } else {
                                match resampler.as_mut() {
                                    Some((r, res)) if *r == rate => {
                                        let mut buf = Vec::with_capacity(
                                            (mono.len() as f64 * OUT_RATE as f64 / rate as f64)
                                                as usize
                                                + 8,
                                        );
                                        res.process(&mono, &mut buf);
                                        Resampled::Owned(buf)
                                    }
                                    _ => {
                                        let mut res = LinearResampler::new(rate);
                                        let mut buf = Vec::with_capacity(
                                            (mono.len() as f64 * OUT_RATE as f64 / rate as f64)
                                                as usize
                                                + 8,
                                        );
                                        res.process(&mono, &mut buf);
                                        resampler = Some((rate, res));
                                        Resampled::Owned(buf)
                                    }
                                }
                            }
                        };
                        let data = out.as_slice();
                        let mut bytes = Vec::with_capacity(data.len() * 2);
                        for &s in data {
                            let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                            bytes.extend_from_slice(&v.to_le_bytes());
                        }
                        if !bytes.is_empty() {
                            if let Err(err) = file.write_all(&bytes) {
                                *health.write_error.lock().unwrap() =
                                    Some(format!("写入录音失败：{err}"));
                                health.set_state("failed");
                                continue;
                            }
                            written += data.len() as u64;
                            health.frames.store(written, Ordering::Relaxed);
                            health
                                .last_frame_ms
                                .store((written as i64) * 1000 / OUT_RATE as i64, Ordering::Relaxed);
                            if silent_frames > OUT_RATE as u64 * 3 / 2 && peak <= 0.0008 {
                                let st = health.get_state();
                                if st == "live" || st == "silent" {
                                    health.set_state("silent");
                                }
                            }
                        }
                    }
                    Ok(WriterCmd::SetOffset { frames }) => {
                        if frames > written {
                            if let Err(err) = write_silence(&mut file, frames - written) {
                                *health.write_error.lock().unwrap() = Some(err);
                                health.set_state("failed");
                            } else {
                                written = frames;
                                health.frames.store(written, Ordering::Relaxed);
                                health
                                    .last_frame_ms
                                    .store((written as i64) * 1000 / 48, Ordering::Relaxed);
                            }
                        }
                    }
                    Ok(WriterCmd::PadTo { frames, ack }) => {
                        let result = if frames > written {
                            match write_silence(&mut file, frames - written) {
                                Ok(()) => {
                                    written = frames;
                                    health.frames.store(written, Ordering::Relaxed);
                                    Ok(written)
                                }
                                Err(e) => Err(e),
                            }
                        } else {
                            Ok(written)
                        };
                        let _ = ack.send(result);
                    }
                    Ok(WriterCmd::Finish { ack }) => {
                        let result = file
                            .flush()
                            .map_err(|e| format!("刷新录音文件失败：{e}"))
                            .and_then(|_| {
                                file.get_ref()
                                    .sync_all()
                                    .map_err(|e| format!("同步录音文件失败：{e}"))
                            })
                            .map(|_| written);
                        let _ = ack.send(result);
                        break;
                    }
                    Err(_) => break,
                }
            }
        })
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法启动录音写线程：{e}")))?;
    Ok(WriterHandle {
        tx,
        join: Some(join),
    })
}

pub enum Resampled {
    Owned(Vec<f32>),
}

impl Resampled {
    fn as_slice(&self) -> &[f32] {
        match self {
            Resampled::Owned(v) => v,
        }
    }
}

fn write_silence(file: &mut std::io::BufWriter<std::fs::File>, frames: u64) -> Result<(), String> {
    use std::io::Write;
    let bytes = frames * 2;
    let zeros = vec![0u8; 64 * 1024];
    let mut left = bytes;
    while left > 0 {
        let n = left.min(zeros.len() as u64) as usize;
        file.write_all(&zeros[..n])
            .map_err(|e| format!("写入静音补齐失败：{e}"))?;
        left -= n as u64;
    }
    Ok(())
}

fn finish_writer(mut writer: WriterHandle) -> Result<u64, Fault> {
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = writer.tx.send(WriterCmd::Finish { ack: tx });
    let result = rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|_| Fault::new(codes::WORKER_DIED, "录音写线程没有响应"))?;
    if let Some(join) = writer.join.take() {
        let _ = join.join();
    }
    result.map_err(|e| Fault::new(codes::DISK_FULL, e))
}

fn pad_writer(writer: &WriterHandle, frames: u64) -> Result<u64, Fault> {
    let (tx, rx) = std::sync::mpsc::channel();
    writer
        .tx
        .send(WriterCmd::PadTo { frames, ack: tx })
        .map_err(|_| Fault::new(codes::WORKER_DIED, "录音写线程已结束"))?;
    rx.recv_timeout(Duration::from_secs(10))
        .map_err(|_| Fault::new(codes::WORKER_DIED, "补齐录音文件超时"))?
        .map_err(|e| Fault::new(codes::DISK_FULL, e))
}

#[derive(Clone, Debug)]
pub struct TrackSnapshot {
    pub track: Track,
    pub state: String,
    pub peak: f32,
    pub frames: u64,
    pub last_frame_ms: i64,
    pub exists: bool,
}

#[derive(Clone, Debug)]
pub struct RecorderSnapshot {
    pub elapsed_ms: i64,
    pub streams: Vec<TrackSnapshot>,
    pub incidents: Vec<Incident>,
}

#[derive(Clone, Debug)]
pub struct RecorderStop {
    pub duration_ms: i64,
    pub mic_frames: u64,
    pub meeting_frames: u64,
    pub meeting_exists: bool,
    pub incidents: Vec<Incident>,
}

struct MicControl {
    stop: Arc<AtomicBool>,
    reconnect: Arc<AtomicBool>,
}

pub struct Recorder {
    root: PathBuf,
    meeting_id: String,
    t0: Instant,
    mic_health: Arc<SharedHealth>,
    meeting_health: Arc<SharedHealth>,
    mic_writer: Mutex<Option<WriterHandle>>,
    mic_thread: Mutex<Option<JoinHandle<()>>>,
    meeting_thread: Mutex<Option<JoinHandle<MeetingThreadResult>>>,
    mic_control: MicControl,
    meeting_stop: Arc<AtomicBool>,
    meeting_reconnect: Arc<AtomicBool>,
    incidents: Arc<Mutex<Vec<Incident>>>,
    stop_requested: AtomicBool,
    stop_frames: Arc<AtomicU64>,
    target_names: Vec<String>,
}

struct MeetingThreadResult {
    frames: u64,
    exists: bool,
    error: Option<String>,
}

impl Recorder {
    pub fn start(
        root: &Path,
        meeting_id: &str,
        target_names: Vec<String>,
    ) -> Result<Arc<Self>, Fault> {
        let meeting_dir = root.join("Meetings").join(meeting_id);
        std::fs::create_dir_all(&meeting_dir)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法创建会议目录：{e}")))?;
        let mic_health = SharedHealth::new("starting");
        let meeting_health = SharedHealth::new("waiting");
        let mic_writer = spawn_writer(&meeting_dir.join("microphone.pcm"), mic_health.clone())?;
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), Fault>>();
        let t0 = Instant::now();
        let mic_stop = Arc::new(AtomicBool::new(false));
        let mic_reconnect = Arc::new(AtomicBool::new(false));
        let incidents: Arc<Mutex<Vec<Incident>>> = Arc::new(Mutex::new(Vec::new()));
        let mic_tx = mic_writer.tx.clone();
        let mic_health_thread = mic_health.clone();
        let mic_stop_thread = mic_stop.clone();
        let mic_reconnect_thread = mic_reconnect.clone();
        let mic_incidents = incidents.clone();
        let mic_thread = std::thread::Builder::new()
            .name("sj-mic-capture".into())
            .spawn(move || {
                mic_capture_thread(
                    mic_tx,
                    mic_health_thread,
                    mic_stop_thread,
                    mic_reconnect_thread,
                    mic_incidents,
                    t0,
                    ready_tx,
                )
            })
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法启动麦克风线程：{e}")))?;

        match ready_rx.recv_timeout(Duration::from_secs(8)) {
            Ok(Ok(())) => {}
            Ok(Err(fault)) => {
                mic_stop.store(true, Ordering::SeqCst);
                let _ = mic_thread.join();
                let _ = finish_writer(mic_writer);
                return Err(fault);
            }
            Err(_) => {
                mic_stop.store(true, Ordering::SeqCst);
                let _ = mic_thread.join();
                let _ = finish_writer(mic_writer);
                return Err(Fault::new(codes::DEVICE_GONE, "麦克风没有在预期时间内启动，请检查设备后重试。"));
            }
        }

        let meeting_stop = Arc::new(AtomicBool::new(false));
        let meeting_reconnect = Arc::new(AtomicBool::new(false));
        let meeting_health_thread = meeting_health.clone();
        let meeting_tx_health = meeting_health_thread.clone();
        let meeting_incidents = incidents.clone();
        let mt_stop = meeting_stop.clone();
        let mt_reconnect = meeting_reconnect.clone();
        let root_thread = root.to_path_buf();
        let meeting_id_thread = meeting_id.to_string();
        let stop_frames_ref = Arc::new(AtomicU64::new(0));
        let stop_frames_thread = stop_frames_ref.clone();
        let target_names_thread = target_names.clone();
        let meeting_thread = std::thread::Builder::new()
            .name("sj-meeting-capture".into())
            .spawn(move || {
                meeting_capture_thread(
                    root_thread,
                    meeting_id_thread,
                    target_names_thread,
                    meeting_health_thread,
                    meeting_tx_health,
                    mt_stop,
                    mt_reconnect,
                    meeting_incidents,
                    t0,
                    stop_frames_thread,
                )
            })
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法启动会议声音线程：{e}")))?;

        Ok(Arc::new(Self {
            root: root.to_path_buf(),
            meeting_id: meeting_id.to_string(),
            t0,
            mic_health,
            meeting_health,
            mic_writer: Mutex::new(Some(mic_writer)),
            mic_thread: Mutex::new(Some(mic_thread)),
            meeting_thread: Mutex::new(Some(meeting_thread)),
            mic_control: MicControl {
                stop: mic_stop,
                reconnect: mic_reconnect,
            },
            meeting_stop,
            meeting_reconnect,
            incidents,
            stop_requested: AtomicBool::new(false),
            stop_frames: stop_frames_ref,
            target_names,
        }))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn meeting_id(&self) -> &str {
        &self.meeting_id
    }
    pub fn started_at(&self) -> Instant {
        self.t0
    }
    pub fn elapsed_ms(&self) -> i64 {
        if self.stop_requested.load(Ordering::SeqCst) {
            return (self.stop_frames.load(Ordering::SeqCst) * 1000 / OUT_RATE as u64) as i64;
        }
        self.t0.elapsed().as_millis() as i64
    }
    pub fn reconnect(&self, track: Track) {
        match track {
            Track::Microphone => self.mic_control.reconnect.store(true, Ordering::SeqCst),
            Track::Meeting => self.meeting_reconnect.store(true, Ordering::SeqCst),
        }
    }
    pub fn is_recording(&self) -> bool {
        !self.stop_requested.load(Ordering::SeqCst)
    }
    pub fn target_names(&self) -> &[String] {
        &self.target_names
    }
    pub fn snapshot(&self) -> RecorderSnapshot {
        let streams = vec![
            TrackSnapshot {
                track: Track::Microphone,
                state: self.mic_health.get_state(),
                peak: self.mic_health.peak(),
                frames: self.mic_health.frames.load(Ordering::Relaxed),
                last_frame_ms: self.mic_health.last_frame_ms.load(Ordering::Relaxed),
                exists: self.mic_health.exists.load(Ordering::Relaxed),
            },
            TrackSnapshot {
                track: Track::Meeting,
                state: self.meeting_health.get_state(),
                peak: self.meeting_health.peak(),
                frames: self.meeting_health.frames.load(Ordering::Relaxed),
                last_frame_ms: self.meeting_health.last_frame_ms.load(Ordering::Relaxed),
                exists: self.meeting_health.exists.load(Ordering::Relaxed),
            },
        ];
        RecorderSnapshot {
            elapsed_ms: self.elapsed_ms(),
            streams,
            incidents: self.incidents.lock().unwrap().clone(),
        }
    }

    pub fn stop(&self, forced_duration_ms: Option<i64>) -> Result<RecorderStop, Fault> {
        if self.stop_requested.load(Ordering::SeqCst) {
            return Err(Fault::new(codes::BUSY, "录音正在保存，请稍候。"));
        }
        let target_ms = forced_duration_ms.unwrap_or_else(|| self.t0.elapsed().as_millis() as i64);
        self.stop_requested.store(true, Ordering::SeqCst);
        let target_frames = ((target_ms.max(0) as u64) * OUT_RATE as u64) / 1000;
        self.stop_frames.store(target_frames, Ordering::SeqCst);
        self.mic_control.stop.store(true, Ordering::SeqCst);
        self.meeting_stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.mic_thread.lock().unwrap().take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.meeting_thread.lock().unwrap().take() {
            let _ = handle.join();
        }
        let mic_writer = self.mic_writer.lock().unwrap().take();
        let mic_frames = if let Some(writer) = mic_writer {
            let frames = pad_writer(&writer, target_frames)?;
            let _ = finish_writer(writer)?;
            frames
        } else {
            0
        };
        let meeting_frames = self.meeting_health.frames.load(Ordering::Relaxed);
        let meeting_exists = self.meeting_health.exists.load(Ordering::Relaxed);
        let duration_ms = (target_frames * 1000 / OUT_RATE as u64) as i64;
        let mut incidents = self.incidents.lock().unwrap().clone();
        for incident in incidents.iter_mut() {
            if incident.end_ms.is_none() {
                incident.end_ms = Some(duration_ms.max(incident.start_ms));
            }
        }
        Ok(RecorderStop {
            duration_ms,
            mic_frames: target_frames.max(mic_frames),
            meeting_frames: if meeting_exists {
                target_frames.max(meeting_frames)
            } else {
                0
            },
            meeting_exists,
            incidents,
        })
    }
}

fn push_open_incident(incidents: &Arc<Mutex<Vec<Incident>>>, track: Track, start_ms: i64, reason: &str) {
    incidents.lock().unwrap().push(Incident {
        id: shengji_domain::new_id(),
        track,
        start_ms: start_ms.max(0),
        end_ms: None,
        reason: reason.to_string(),
    });
}

fn close_open_incidents(
    incidents: &Arc<Mutex<Vec<Incident>>>,
    track: Track,
    end_ms: i64,
) {
    for inc in incidents.lock().unwrap().iter_mut() {
        if inc.track == track && inc.end_ms.is_none() {
            inc.end_ms = Some(end_ms.max(inc.start_ms));
        }
    }
}

fn mic_capture_thread(
    tx: SyncSender<WriterCmd>,
    health: Arc<SharedHealth>,
    stop: Arc<AtomicBool>,
    reconnect: Arc<AtomicBool>,
    incidents: Arc<Mutex<Vec<Incident>>>,
    t0: Instant,
    ready: std::sync::mpsc::Sender<Result<(), Fault>>,
) {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let mut initial = true;
    let mut backoff_ms = 500u64;
    let mut pending_incident_start: Option<i64> = None;
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let device = match host.default_input_device() {
            Some(d) => d,
            None => {
                if initial {
                    let _ = ready.send(Err(Fault::new(
                        codes::DEVICE_GONE,
                        "没有可用的麦克风。请检查设备是否连接，或系统是否允许应用访问麦克风。",
                    )));
                    return;
                }
                health.set_state("failed");
                std::thread::sleep(Duration::from_millis(backoff_ms));
                backoff_ms = (backoff_ms * 2).min(8000);
                continue;
            }
        };
        let device_name = device.name().unwrap_or_default();
        let config = match device.default_input_config() {
            Ok(c) => c,
            Err(e) => {
                let fault = Fault::new(
                    codes::DEVICE_GONE,
                    format!("无法读取麦克风格式：{e}。请检查麦克风是否被占用。"),
                );
                if initial {
                    let _ = ready.send(Err(fault));
                    return;
                }
                health.set_state("reconnecting");
                std::thread::sleep(Duration::from_millis(backoff_ms));
                backoff_ms = (backoff_ms * 2).min(8000);
                continue;
            }
        };
        let sample_format = config.sample_format();
        let stream_config: cpal::StreamConfig = config.into();
        let rate = stream_config.sample_rate.0;
        let channels = stream_config.channels;
        let tx_cb = tx.clone();
        let health_cb = health.clone();
        let stream_error = Arc::new(AtomicBool::new(false));
        let stream_error_cb = stream_error.clone();
        let result = match sample_format {
            cpal::SampleFormat::F32 => device.build_input_stream(
                &stream_config,
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    send_chunk(&tx_cb, &health_cb, data.to_vec(), rate, channels, false);
                },
                move |_err| {
                    stream_error_cb.store(true, Ordering::SeqCst);
                },
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                &stream_config,
                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                    let samples: Vec<f32> = data.iter().map(|s| *s as f32 / 32768.0).collect();
                    send_chunk(&tx_cb, &health_cb, samples, rate, channels, false);
                },
                move |_err| {
                    stream_error_cb.store(true, Ordering::SeqCst);
                },
                None,
            ),
            cpal::SampleFormat::U16 => device.build_input_stream(
                &stream_config,
                move |data: &[u16], _: &cpal::InputCallbackInfo| {
                    let samples: Vec<f32> =
                        data.iter().map(|s| (*s as f32 - 32768.0) / 32768.0).collect();
                    send_chunk(&tx_cb, &health_cb, samples, rate, channels, false);
                },
                move |_err| {
                    stream_error_cb.store(true, Ordering::SeqCst);
                },
                None,
            ),
            other => {
                if initial {
                    let _ = ready.send(Err(Fault::new(
                        codes::UNSUPPORTED_MEDIA,
                        format!("麦克风采样格式 {other:?} 暂不支持。"),
                    )));
                    return;
                }
                Err(cpal::BuildStreamError::BackendSpecific {
                    err: cpal::BackendSpecificError {
                        description: format!("unsupported sample format {other:?}"),
                    },
                })
            }
        };
        let stream = match result {
            Ok(s) => s,
            Err(e) => {
                if initial {
                    let _ = ready.send(Err(Fault::new(
                        codes::PERMISSION_DENIED,
                        format!("无法打开麦克风：{e}。请检查系统隐私设置中的麦克风权限。"),
                    )));
                    return;
                }
                health.set_state("reconnecting");
                if pending_incident_start.is_none() {
                    pending_incident_start = Some(t0.elapsed().as_millis() as i64);
                    push_open_incident(&incidents, Track::Microphone, pending_incident_start.unwrap(), "麦克风暂时不可用");
                }
                std::thread::sleep(Duration::from_millis(backoff_ms));
                backoff_ms = (backoff_ms * 2).min(8000);
                continue;
            }
        };
        if let Err(e) = stream.play() {
            if initial {
                let _ = ready.send(Err(Fault::new(
                    codes::PERMISSION_DENIED,
                    format!("无法开始采集麦克风：{e}"),
                )));
                return;
            }
            health.set_state("reconnecting");
            std::thread::sleep(Duration::from_millis(backoff_ms));
            backoff_ms = (backoff_ms * 2).min(8000);
            continue;
        }
        health.set_state("live");
        if initial {
            initial = false;
            let _ = ready.send(Ok(()));
        }
        backoff_ms = 500;
        if let Some(start) = pending_incident_start.take() {
            close_open_incidents(&incidents, Track::Microphone, t0.elapsed().as_millis() as i64);
            if start >= 0 && t0.elapsed().as_millis() as i64 <= start {
                // zero-length gap; still retained for diagnostics
            }
        }
        loop {
            if stop.load(Ordering::SeqCst) {
                drop(stream);
                return;
            }
            if reconnect.swap(false, Ordering::SeqCst) {
                drop(stream);
                health.set_state("reconnecting");
                let start = t0.elapsed().as_millis() as i64;
                push_open_incident(&incidents, Track::Microphone, start, "手动重连麦克风");
                break;
            }
            if stream_error.swap(false, Ordering::SeqCst) {
                drop(stream);
                health.set_state("reconnecting");
                let start = t0.elapsed().as_millis() as i64;
                push_open_incident(&incidents, Track::Microphone, start, "麦克风输入中断");
                break;
            }
            if let Some(write_err) = health.write_error.lock().unwrap().clone() {
                health.set_state("failed");
                let _ = write_err;
                drop(stream);
                return;
            }
            let current = host
                .default_input_device()
                .and_then(|d| d.name().ok())
                .unwrap_or_default();
            if !current.is_empty() && current != device_name {
                drop(stream);
                health.set_state("reconnecting");
                let start = t0.elapsed().as_millis() as i64;
                push_open_incident(&incidents, Track::Microphone, start, &format!("输入设备切换：{device_name} → {current}"));
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

fn send_chunk(
    tx: &SyncSender<WriterCmd>,
    health: &Arc<SharedHealth>,
    samples: Vec<f32>,
    rate: u32,
    channels: u16,
    silent: bool,
) {
    match tx.try_send(WriterCmd::Chunk {
        samples,
        rate,
        channels,
        silent,
    }) {
        Ok(()) => {}
        Err(std::sync::mpsc::TrySendError::Full(_)) => {
            health.dropped.fetch_add(1, Ordering::Relaxed);
        }
        Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {}
    }
}

fn meeting_capture_thread(
    root: PathBuf,
    meeting_id: String,
    target_names: Vec<String>,
    health: Arc<SharedHealth>,
    writer_health: Arc<SharedHealth>,
    stop: Arc<AtomicBool>,
    reconnect: Arc<AtomicBool>,
    incidents: Arc<Mutex<Vec<Incident>>>,
    t0: Instant,
    stop_frames: Arc<AtomicU64>,
) -> MeetingThreadResult {
    crate::win::system::init_com_mta();
    let path = root
        .join("Meetings")
        .join(&meeting_id)
        .join("meeting.pcm");
    let mut writer: Option<WriterHandle> = None;
    let mut backoff_ms = 500u64;
    let mut pending_incident: Option<i64> = None;
    let mut last_error: Option<String> = None;
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if reconnect.swap(false, Ordering::SeqCst) {
            if health.get_state() != "waiting" {
                health.set_state("reconnecting");
                let now = t0.elapsed().as_millis() as i64;
                pending_incident = Some(now);
                push_open_incident(&incidents, Track::Meeting, now, "手动重连会议声音");
            }
        }
        let target = find_target(&target_names);
        let Some(target) = target else {
            if health.get_state() == "live" || health.get_state() == "silent" || health.get_state() == "connecting" {
                let now = t0.elapsed().as_millis() as i64;
                health.set_state("waiting");
                if pending_incident.is_none() {
                    pending_incident = Some(now);
                    push_open_incident(&incidents, Track::Meeting, now, "会议进程离开，等待重新接入");
                }
            } else {
                health.set_state("waiting");
            }
            std::thread::sleep(Duration::from_millis(500));
            continue;
        };
        health.set_state("connecting");
        let start_offset = (t0.elapsed().as_millis() as u64 * OUT_RATE as u64) / 1000;
        if writer.is_none() {
            match spawn_writer(&path, writer_health.clone()) {
                Ok(w) => {
                    let _ = w.tx.send(WriterCmd::SetOffset {
                        frames: start_offset,
                    });
                    writer = Some(w);
                }
                Err(e) => {
                    last_error = Some(e.message.clone());
                    health.set_state("failed");
                    std::thread::sleep(Duration::from_millis(1000));
                    continue;
                }
            }
        } else if let Some(w) = writer.as_ref() {
            let _ = w.tx.send(WriterCmd::SetOffset {
                frames: start_offset,
            });
        }
        let writer_tx = writer.as_ref().unwrap().tx.clone();
        let result = capture_process_audio(
            target.root_pid,
            target.created,
            &writer_tx,
            &health,
            &stop,
            t0,
        );
        match result {
            Ok(()) => {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                health.set_state("waiting");
                let now = t0.elapsed().as_millis() as i64;
                push_open_incident(&incidents, Track::Meeting, now, "会议声音流中断");
                pending_incident = Some(now);
                backoff_ms = 500;
                std::thread::sleep(Duration::from_millis(300));
            }
            Err(fault) => {
                last_error = Some(fault.message.clone());
                health.set_state("reconnecting");
                let now = t0.elapsed().as_millis() as i64;
                if pending_incident.is_none() {
                    pending_incident = Some(now);
                    push_open_incident(&incidents, Track::Meeting, now, &fault.message);
                }
                if let Some(start) = pending_incident {
                    let _ = start;
                }
                // Process loopback becomes available once audio is actually rendered;
                // keep retrying while the target process tree exists.
                std::thread::sleep(Duration::from_millis(backoff_ms));
                backoff_ms = (backoff_ms * 2).min(8000);
            }
        }
    }
    let meeting_exists = writer_health.exists.load(Ordering::SeqCst);
    if let Some(w) = writer {
        let target_frames = stop_frames.load(Ordering::SeqCst);
        let _ = pad_writer(&w, target_frames);
        let _ = finish_writer(w);
    }
    let frames = writer_health.frames.load(Ordering::Relaxed);
    if meeting_exists {
        close_open_incidents(&incidents, Track::Meeting, (frames * 1000 / OUT_RATE as u64) as i64);
    }
    MeetingThreadResult {
        frames,
        exists: meeting_exists,
        error: last_error,
    }
}

fn find_target(names: &[String]) -> Option<crate::win::system::TargetProcess> {
    crate::win::system::find_process_tree(names)
}

#[cfg(windows)]
fn capture_process_audio(
    pid: u32,
    created: Option<u64>,
    writer: &SyncSender<WriterCmd>,
    health: &Arc<SharedHealth>,
    stop: &Arc<AtomicBool>,
    t0: Instant,
) -> Result<(), Fault> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Media::Audio::{
        ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
        IActivateAudioInterfaceCompletionHandler, IAudioCaptureClient, IAudioClient,
        AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
        AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, AUDCLNT_BUFFERFLAGS_SILENT,
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
        AUDCLNT_STREAMFLAGS_LOOPBACK, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
        VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX, WAVE_FORMAT_PCM,
    };
    use windows::Win32::System::Com::BLOB;
    use windows::Win32::System::Com::StructuredStorage::{
        PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
    };
    use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
    use windows::Win32::System::Variant::VT_BLOB;
    use windows::core::{IUnknown, Interface, Ref};

    #[windows::core::implement(IActivateAudioInterfaceCompletionHandler)]
    struct ActivationHandler {
        event: HANDLE,
    }
    impl windows::Win32::Media::Audio::IActivateAudioInterfaceCompletionHandler_Impl for ActivationHandler_Impl {
        fn ActivateCompleted(&self, _op: Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
            unsafe {
                let _ = SetEvent(self.event);
            }
            Ok(())
        }
    }

    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };
    let mut pv = PROPVARIANT::default();
    unsafe {
        pv.Anonymous = PROPVARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB {
                        cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                        pBlobData: &mut params as *mut _ as *mut u8,
                    },
                },
            }),
        };
    }
    // PROPVARIANT's Rust destructor calls PropVariantClear, which would try to
    // free the stack-backed VT_BLOB pointer and corrupt the heap. The API only
    // reads this value during activation, so suppress the destructor.
    let pv = std::mem::ManuallyDrop::new(pv);
    let activation_event = unsafe {
        CreateEventW(None, false, false, None)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法创建音频激活事件：{e}")))?
    };
    let handler: IActivateAudioInterfaceCompletionHandler = ActivationHandler {
        event: activation_event,
    }
    .into();
    let operation = unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*pv as *const PROPVARIANT),
            &handler,
        )
    }
    .map_err(|e| Fault::new(codes::SOURCE_UNAVAILABLE, format!("无法激活会议声音采集：{e}")))?;
    let wait = unsafe { WaitForSingleObject(activation_event, 3000) };
    if wait != windows::Win32::Foundation::WAIT_OBJECT_0 {
        let _ = unsafe { CloseHandle(activation_event) };
        return Err(Fault::new(
            codes::SOURCE_UNAVAILABLE,
            "会议声音采集启动超时，请重试。",
        ));
    }
    let _ = unsafe { CloseHandle(activation_event) };
    let mut hr = windows::core::HRESULT(0);
    let mut unknown: Option<IUnknown> = None;
    unsafe {
        operation.GetActivateResult(&mut hr, &mut unknown).map_err(|e| {
            Fault::new(codes::SOURCE_UNAVAILABLE, format!("读取会议声音采集结果失败：{e}"))
        })?;
    }
    if hr.is_err() {
        return Err(Fault::new(
            if hr.0 == windows::Win32::Foundation::E_ACCESSDENIED.0 {
                codes::PERMISSION_DENIED
            } else {
                codes::SOURCE_UNAVAILABLE
            },
            format!("系统拒绝采集目标进程声音（HRESULT 0x{:08X}）。", hr.0 as u32),
        ));
    }
    let client: IAudioClient = unknown
        .take()
        .ok_or_else(|| Fault::new(codes::SOURCE_UNAVAILABLE, "没有得到会议声音采集接口。"))?
        .cast()
        .map_err(|e| Fault::new(codes::SOURCE_UNAVAILABLE, format!("会议声音接口类型不符：{e}")))?;
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 2,
        nSamplesPerSec: 44100,
        nAvgBytesPerSec: 44100 * 4,
        nBlockAlign: 4,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    unsafe {
        client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                200_000,
                0,
                &format,
                None,
            )
            .map_err(|e| Fault::new(codes::SOURCE_UNAVAILABLE, format!("初始化会议声音采集失败：{e}")))?;
    }
    let event = unsafe {
        CreateEventW(None, false, false, None)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法创建采集事件：{e}")))?
    };
    unsafe {
        client
            .SetEventHandle(event)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法绑定采集事件：{e}")))?;
    }
    let capture: IAudioCaptureClient = unsafe {
        client
            .GetService()
            .map_err(|e| Fault::new(codes::SOURCE_UNAVAILABLE, format!("无法取得会议声音捕获服务：{e}")))?
    };
    unsafe {
        client
            .Start()
            .map_err(|e| Fault::new(codes::SOURCE_UNAVAILABLE, format!("无法启动会议声音采集：{e}")))?;
    }
    health.set_state("live");
    let mut last_check = Instant::now();
    let mut last_frames = health.frames.load(Ordering::Relaxed);
    let mut last_packet = Instant::now();
    let result = 'capture: loop {
        if stop.load(Ordering::SeqCst) {
            break Ok(());
        }
        unsafe {
            let _ = WaitForSingleObject(event, 100);
        }
        let mut got_audio = false;
        loop {
            let packet = unsafe { capture.GetNextPacketSize() };
            let packet = match packet {
                Ok(p) => p,
                Err(e) => break 'capture Err(Fault::new(codes::SOURCE_UNAVAILABLE, format!("读取会议声音数据包失败：{e}"))),
            };
            if packet == 0 {
                break;
            }
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            if let Err(e) = unsafe {
                capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)
            } {
                break 'capture Err(Fault::new(codes::SOURCE_UNAVAILABLE, format!("读取会议声音缓冲失败：{e}")));
            }
            let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
            let mut samples = Vec::with_capacity(frames as usize * 2);
            if silent || data.is_null() {
                samples.resize(frames as usize * 2, 0.0);
            } else {
                let bytes = unsafe { std::slice::from_raw_parts(data, frames as usize * 4) };
                for chunk in bytes.chunks_exact(2) {
                    let v = i16::from_le_bytes([chunk[0], chunk[1]]);
                    samples.push(v as f32 / 32768.0);
                }
            }
            let _ = unsafe { capture.ReleaseBuffer(frames) };
            got_audio = true;
            send_chunk(writer, health, samples, 44100, 2, silent);
        }
        if got_audio {
            last_packet = Instant::now();
        }
        if last_check.elapsed() >= Duration::from_millis(1000) {
            last_check = Instant::now();
            let still = match crate::win::system::process_by_pid(pid) {
                Some(p) => {
                    if let (Some(a), Some(b)) = (p.created, created) {
                        a == b
                    } else {
                        true
                    }
                }
                None => false,
            };
            if !still {
                break Ok(());
            }
            let frames = health.frames.load(Ordering::Relaxed);
            if frames == last_frames && last_packet.elapsed() >= Duration::from_millis(2500) {
                if health.get_state() == "live" {
                    health.set_state("silent");
                }
            }
            last_frames = frames;
        }
    };
    unsafe {
        let _ = client.Stop();
    }
    drop(capture);
    drop(client);
    unsafe {
        let _ = CloseHandle(event);
    }
    drop(operation);
    drop(handler);
    result.map(|_| {
        let _ = t0;
    })
}

#[cfg(not(windows))]
fn capture_process_audio(
    _pid: u32,
    _created: Option<u64>,
    _writer: &SyncSender<WriterCmd>,
    _health: &Arc<SharedHealth>,
    _stop: &Arc<AtomicBool>,
    _t0: Instant,
) -> Result<(), Fault> {
    Err(Fault::new(codes::UNSUPPORTED, "会议进程声音仅支持 Windows。"))
}
