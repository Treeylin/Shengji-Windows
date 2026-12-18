use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let freq: f32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(440.0);
    let secs: f32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(5.0);
    let host = cpal::default_host();
    let device = match host.default_output_device() {
        Some(d) => d,
        None => {
            println!("NO_OUTPUT_DEVICE");
            return;
        }
    };
    let supported = device.default_output_config().expect("default output config");
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let channels = config.channels as usize;
    let sample_rate = config.sample_rate.0 as f32;
    let done = Arc::new(AtomicBool::new(false));
    let done_cb = done.clone();
    let started = Instant::now();
    let phase = Arc::new(std::sync::Mutex::new(0.0f32));
    let phase_cb = phase.clone();
    let err_fn = |e| eprintln!("stream error: {e}");
    let stream = match format {
        cpal::SampleFormat::F32 => device
            .build_output_stream(
                &config,
                move |data: &mut [f32], _| {
                    let mut ph = phase_cb.lock().unwrap();
                    for frame in data.chunks_mut(channels) {
                        *ph += 2.0 * std::f32::consts::PI * freq / sample_rate;
                        if *ph > std::f32::consts::PI * 2.0 {
                            *ph -= std::f32::consts::PI * 2.0;
                        }
                        let v = ph.sin() * 0.25;
                        for c in frame.iter_mut() {
                            *c = v;
                        }
                    }
                    if started.elapsed().as_secs_f32() > secs {
                        done_cb.store(true, Ordering::SeqCst);
                    }
                },
                err_fn,
                None,
            )
            .expect("build f32 stream"),
        cpal::SampleFormat::I16 => device
            .build_output_stream(
                &config,
                move |data: &mut [i16], _| {
                    let mut ph = phase_cb.lock().unwrap();
                    for frame in data.chunks_mut(channels) {
                        *ph += 2.0 * std::f32::consts::PI * freq / sample_rate;
                        if *ph > std::f32::consts::PI * 2.0 {
                            *ph -= std::f32::consts::PI * 2.0;
                        }
                        let v = (ph.sin() * 0.25 * 32767.0) as i16;
                        for c in frame.iter_mut() {
                            *c = v;
                        }
                    }
                    if started.elapsed().as_secs_f32() > secs {
                        done_cb.store(true, Ordering::SeqCst);
                    }
                },
                err_fn,
                None,
            )
            .expect("build i16 stream"),
        other => {
            println!("UNSUPPORTED_FORMAT {other:?}");
            return;
        }
    };
    stream.play().expect("play");
    println!("PLAYING {freq}Hz for {secs}s on {sample_rate}Hz {channels}ch");
    while !done.load(Ordering::SeqCst) {
        if started.elapsed().as_secs_f32() > secs + 2.0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    drop(stream);
}

