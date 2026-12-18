use shengji_domain::Track;
use shengji_platform::recorder::Recorder;
use std::time::Duration;

fn main() {
    let root = std::env::args()
        .nth(1)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("shengji-rec-test"));
    let target = std::env::args().nth(2).map(|s| vec![s]).unwrap_or_default();
    std::fs::create_dir_all(&root).unwrap();
    let rec = match Recorder::start(&root, "probe", target) {
        Ok(r) => r,
        Err(f) => {
            println!("START_FAILED {} {}", f.code, f.message);
            return;
        }
    };
    for i in 0..10 {
        std::thread::sleep(Duration::from_millis(500));
        let snap = rec.snapshot();
        println!(
            "t={}ms state={:?}/{:?} peak={:.4}/{:.4} frames={}/{}",
            snap.elapsed_ms,
            snap.streams[0].state,
            snap.streams[1].state,
            snap.streams[0].peak,
            snap.streams[1].peak,
            snap.streams[0].frames,
            snap.streams[1].frames
        );
        if i == 4 {
            rec.reconnect(Track::Microphone);
        }
    }
    match rec.stop(None) {
        Ok(stop) => {
            println!(
                "STOPPED duration={}mic={}meeting={}exists={} incidents={}",
                stop.duration_ms,
                stop.mic_frames,
                stop.meeting_frames,
                stop.meeting_exists,
                stop.incidents.len()
            );
        }
        Err(f) => println!("STOP_FAILED {} {}", f.code, f.message),
    }
}

