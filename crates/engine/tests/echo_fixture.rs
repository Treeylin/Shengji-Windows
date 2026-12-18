//! Fixture and unit tests for `engine::echo` (dual-track echo dedupe and
//! paragraph grouping).
//!
//! The audio cases use the real 48 kHz mono s16le recordings in
//! `fixtures/echo-mic.wav` / `fixtures/echo-remote.wav` and the eight segments
//! in `fixtures/expected.json`. The WAV files are parsed here (header chunks are
//! stripped) and written as raw `.pcm` files into a temporary directory because
//! the engine consumes the recorder's raw PCM layout. The original WAV files
//! and the stripped PCM files are never modified by the algorithms.
//!
//! Fixture semantics (README.md / expected.json):
//! * 8 s: two independent utterances (mic: "等等，收件地址由我来核对。",
//!   meeting: "夜间模式下，指示灯亮度降低一半。") must both survive.
//! * 12 s: the same sentence arrives on the meeting track at 12.0–14.9 s and
//!   about 240 ms later on the microphone at 12.24–15.14 s. Only one copy is
//!   shown; the microphone copy is hidden and both PCM tracks stay intact.

use serde::Deserialize;
use shengji_domain::{codes, EchoExcerpt, Segment, Speaker, Track};
use shengji_engine::echo::{
    align_segment, corroborates_segment, covers, dedupe_segments, is_hidden_echo,
    paragraph_groups, review_pairs, same_passage,
};
use std::path::{Path, PathBuf};

const M_8_TEXT: &str = "等等，收件地址由我来核对。";
const R_8_TEXT: &str = "夜间模式下，指示灯亮度降低一半。";
const ECHO_TEXT: &str = "这批样机，许宁负责，周五寄出。";
const DATE_WED_TEXT: &str = "下周三下午我们开会确认这份设计方案。";

// ---------------------------------------------------------------------------
// Fixture helpers
// ---------------------------------------------------------------------------

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
}

/// Parses a RIFF/WAVE file, verifies 48 kHz / mono / PCM s16le and returns the
/// raw `data` chunk bytes (i.e. the content of the recorder's `.pcm` file).
fn read_wav_pcm(name: &str) -> Vec<u8> {
    let path = fixtures_dir().join(name);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    assert!(bytes.len() >= 44, "{} is too short for a WAV", path.display());
    assert_eq!(&bytes[0..4], b"RIFF", "{} is not RIFF", path.display());
    assert_eq!(&bytes[8..12], b"WAVE", "{} is not WAVE", path.display());
    let mut pos = 12usize;
    let mut fmt_seen = false;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = pos + 8;
        assert!(body + size <= bytes.len(), "truncated chunk in {}", path.display());
        if id == b"fmt " {
            assert!(size >= 16, "fmt chunk too short in {}", path.display());
            let format = u16::from_le_bytes([bytes[body], bytes[body + 1]]);
            let channels = u16::from_le_bytes([bytes[body + 2], bytes[body + 3]]);
            let rate = u32::from_le_bytes(bytes[body + 4..body + 8].try_into().unwrap());
            let bits = u16::from_le_bytes([bytes[body + 14], bytes[body + 15]]);
            assert_eq!((format, channels, rate, bits), (1, 1, 48_000, 16), "unexpected WAV format");
            fmt_seen = true;
        } else if id == b"data" {
            assert!(fmt_seen, "data chunk before fmt in {}", path.display());
            return bytes[body..body + size].to_vec();
        }
        pos = body + size + (size & 1);
    }
    panic!("no data chunk in {}", path.display());
}

struct FixtureAudio {
    _dir: tempfile::TempDir,
    mic: PathBuf,
    meeting: PathBuf,
    mic_raw: Vec<u8>,
    meeting_raw: Vec<u8>,
}

/// Strips the WAV headers of both fixture tracks and writes raw PCM files.
fn fixture_audio() -> FixtureAudio {
    let mic_raw = read_wav_pcm("echo-mic.wav");
    let meeting_raw = read_wav_pcm("echo-remote.wav");
    // 28 s * 48 kHz * 2 bytes = 2,688,000 bytes per track.
    assert_eq!(mic_raw.len(), 2_688_000);
    assert_eq!(meeting_raw.len(), 2_688_000);
    let dir = tempfile::tempdir().expect("tempdir");
    let mic = dir.path().join("microphone.pcm");
    let meeting = dir.path().join("meeting.pcm");
    std::fs::write(&mic, &mic_raw).expect("write mic pcm");
    std::fs::write(&meeting, &meeting_raw).expect("write meeting pcm");
    FixtureAudio {
        _dir: dir,
        mic,
        meeting,
        mic_raw,
        meeting_raw,
    }
}

#[derive(Debug, Deserialize)]
struct ExpectedFile {
    segments: Vec<ExpectedSegment>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExpectedSegment {
    start: f64,
    end: f64,
    // fixtures/expected.json spells this `speakerID` (not `speakerId`).
    #[serde(rename = "speakerID", alias = "speakerId")]
    speaker_id: String,
    text: String,
    track: String,
}

fn expected_segments() -> Vec<Segment> {
    let path = fixtures_dir().join("expected.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    let file: ExpectedFile = serde_json::from_str(&text).expect("expected.json");
    assert_eq!(file.segments.len(), 8, "fixture gold has eight segments");
    file.segments
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            let start_ms = (s.start * 1000.0).round() as i64;
            let end_ms = (s.end * 1000.0).round() as i64;
            let track = Track::parse(&s.track).expect("known track");
            Segment {
                id: format!("seg-{}", i + 1),
                ordinal: i as i64 + 1,
                track,
                start_ms,
                end_ms,
                raw: s.text.clone(),
                display: s.text,
                speaker_id: Some(s.speaker_id),
                manual_text: None,
                speaker_override: false,
                hidden_echo: false,
                possible_echo: false,
                restored: false,
                needs_review: false,
                reviews: None,
                echo_excerpt: None,
                paired_index: None,
                shared_edge: None,
                echo_reviewed: None,
            }
        })
        .collect()
}

/// Expected 8 segments plus the two microphone rows from the fixture scenario:
/// the independent 8 s interjection and the delayed 12 s echo copy. Rows are in
/// transcript (start-time) order; the 8 s meeting row stays before the 8 s mic
/// row because the sort is stable.
fn base_timeline() -> Vec<Segment> {
    let mut segments = expected_segments();
    segments.push(segment(
        Track::Microphone,
        8_000,
        10_100,
        M_8_TEXT,
        Some("b"),
    ));
    segments.push(segment(
        Track::Microphone,
        12_240,
        15_140,
        ECHO_TEXT,
        Some("b"),
    ));
    segments.sort_by_key(|s| s.start_ms);
    renumber(&mut segments);
    segments
}

fn segment(
    track: Track,
    start_ms: i64,
    end_ms: i64,
    text: &str,
    speaker: Option<&str>,
) -> Segment {
    Segment {
        id: String::new(),
        ordinal: 0,
        track,
        start_ms,
        end_ms,
        raw: text.to_string(),
        display: text.to_string(),
        speaker_id: speaker.map(str::to_string),
        manual_text: None,
        speaker_override: false,
        hidden_echo: false,
        possible_echo: false,
        restored: false,
        needs_review: false,
        reviews: None,
        echo_excerpt: None,
        paired_index: None,
        shared_edge: None,
        echo_reviewed: None,
    }
}

fn renumber(segments: &mut [Segment]) {
    for (i, seg) in segments.iter_mut().enumerate() {
        seg.ordinal = i as i64 + 1;
        seg.id = format!("seg-{}", i + 1);
    }
}

fn speaker(id: &str, name: &str, confirmed: bool) -> Speaker {
    Speaker {
        id: id.to_string(),
        name: name.to_string(),
        confirmed,
        r#match: None,
        profile_id: None,
    }
}

/// Mirrors the offline `transcribe` order: echo runs before `matchNames`, so
/// the diarized speakers do not carry confirmed names yet.
fn unconfirmed_speakers() -> Vec<Speaker> {
    vec![
        speaker("a", "说话人 1", false),
        speaker("b", "说话人 2", false),
    ]
}

fn confirmed_speakers() -> Vec<Speaker> {
    vec![speaker("a", "林晨", true), speaker("b", "许宁", true)]
}

/// The two rows involved in the 12 s echo: R 12.0–14.9 and M 12.24–15.14.
fn echo_pair(remote_text: &str, mic_text: &str) -> Vec<Segment> {
    let mut segs = vec![
        segment(Track::Meeting, 12_000, 14_900, remote_text, Some("a")),
        segment(Track::Microphone, 12_240, 15_140, mic_text, Some("b")),
    ];
    renumber(&mut segs);
    segs
}

/// Everything dedupe must never change. `hidden_echo` / `possible_echo` are
/// checked separately because those are the only fields it may write.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RowSnapshot {
    id: String,
    ordinal: i64,
    track: Track,
    start_ms: i64,
    end_ms: i64,
    raw: String,
    display: String,
    speaker_id: Option<String>,
    manual_text: Option<String>,
    speaker_override: bool,
    needs_review: bool,
    restored: bool,
}

fn snapshot(segments: &[Segment]) -> Vec<RowSnapshot> {
    segments
        .iter()
        .map(|s| RowSnapshot {
            id: s.id.clone(),
            ordinal: s.ordinal,
            track: s.track,
            start_ms: s.start_ms,
            end_ms: s.end_ms,
            raw: s.raw.clone(),
            display: s.display.clone(),
            speaker_id: s.speaker_id.clone(),
            manual_text: s.manual_text.clone(),
            speaker_override: s.speaker_override,
            needs_review: s.needs_review,
            restored: s.restored,
        })
        .collect()
}

fn find_segment(segments: &[Segment], track: Track, start_ms: i64) -> usize {
    segments
        .iter()
        .position(|s| s.track == track && s.start_ms == start_ms)
        .unwrap_or_else(|| panic!("no {track:?} row starting at {start_ms} ms"))
}

fn pcm_bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

fn write_i16_pcm(path: &Path, samples: &[i16]) {
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, bytes).unwrap_or_else(|e| panic!("cannot write {}: {e}", path.display()));
}

// ---------------------------------------------------------------------------
// E1: real 12 s echo — hide the delayed mic copy, keep both tracks' PCM
// ---------------------------------------------------------------------------

#[test]
fn fixture_12s_echo_hides_only_the_mic_copy_and_keeps_pcm() {
    let audio = fixture_audio();
    let mut segments = base_timeline();
    let speakers = unconfirmed_speakers();
    let before = snapshot(&segments);

    let report = dedupe_segments(&mut segments, &speakers, &audio.mic, &audio.meeting)
        .expect("dedupe returns Ok");
    assert_eq!(report.hidden, 1, "exactly one row (M 12.24) must be hidden");
    assert_eq!(report.candidates, 1, "only the 12 s echo passes the first pass");
    assert_eq!(report.possible, 1, "M 12.24 is the only suspected echo");

    let echo_idx = find_segment(&segments, Track::Microphone, 12_240);
    let remote_idx = find_segment(&segments, Track::Meeting, 12_000);
    let mic8_idx = find_segment(&segments, Track::Microphone, 8_000);
    let remote8_idx = find_segment(&segments, Track::Meeting, 8_000);

    // Base timeline order is R0, M2.45, R5, R8, M8, R12, M12.24, M15.4, R18.4,
    // R21; the delayed echo copy is the seventh row.
    assert_eq!(echo_idx, 6, "timeline order must stay untouched");
    assert_eq!(remote_idx, 5);

    let hidden: Vec<usize> = (0..segments.len())
        .filter(|&i| segments[i].hidden_echo)
        .collect();
    assert_eq!(hidden, vec![echo_idx], "only the delayed mic copy is hidden");
    assert!(segments[echo_idx].possible_echo, "hidden echo keeps possibleEcho");
    assert!(is_hidden_echo(&segments[echo_idx]));
    assert!(!segments[echo_idx].restored);
    assert!(!segments[echo_idx].needs_review);
    assert!(segments[echo_idx].manual_text.is_none());
    assert!(!segments[echo_idx].speaker_override);

    // The meeting copy stays visible and untouched by the echo marker.
    assert!(!segments[remote_idx].hidden_echo);
    assert!(!segments[remote_idx].possible_echo);
    assert!(!is_hidden_echo(&segments[remote_idx]));

    // E2: the 8 s independent utterances (both different texts) survive.
    assert!(!segments[mic8_idx].hidden_echo);
    assert!(!segments[mic8_idx].possible_echo);
    assert!(!segments[remote8_idx].hidden_echo);
    assert!(!segments[remote8_idx].possible_echo);

    // "display once": 10 rows, one hidden, 9 visible, including both 8 s rows
    // and the meeting copy of the 12 s sentence.
    let visible: Vec<usize> = (0..segments.len())
        .filter(|&i| !is_hidden_echo(&segments[i]))
        .collect();
    assert_eq!(visible.len(), segments.len() - 1);
    assert!(visible.contains(&mic8_idx));
    assert!(visible.contains(&remote8_idx));
    assert!(visible.contains(&remote_idx));
    assert!(!visible.contains(&echo_idx));

    // Raw/display text, times, order and speaker ids are never rewritten.
    assert_eq!(snapshot(&segments), before, "dedupe changed immutable row fields");

    // Neither PCM file may be truncated, rewritten or otherwise altered.
    assert_eq!(pcm_bytes(&audio.mic), audio.mic_raw, "microphone PCM changed");
    assert_eq!(
        pcm_bytes(&audio.meeting),
        audio.meeting_raw,
        "meeting PCM changed"
    );
    assert_eq!(pcm_bytes(&audio.mic).len(), 2_688_000);
    assert_eq!(pcm_bytes(&audio.meeting).len(), 2_688_000);

    // A second run clears and recomputes `hidden_echo`, reaching the same state
    // (idempotent; possibleEcho is not reset, matching Mac 66).
    let report2 = dedupe_segments(&mut segments, &speakers, &audio.mic, &audio.meeting)
        .expect("second dedupe returns Ok");
    assert_eq!(report2.hidden, 1);
    assert_eq!(report2.candidates, 1);
    assert_eq!(report2.possible, 1);
    let hidden2: Vec<usize> = (0..segments.len())
        .filter(|&i| segments[i].hidden_echo)
        .collect();
    assert_eq!(hidden2, vec![echo_idx]);
    assert_eq!(snapshot(&segments), before);
    assert_eq!(pcm_bytes(&audio.mic), audio.mic_raw);
    assert_eq!(pcm_bytes(&audio.meeting), audio.meeting_raw);
}

// ---------------------------------------------------------------------------
// E2 / E3: 8 s independent speech and same text over different audio
// ---------------------------------------------------------------------------

#[test]
fn fixture_8s_independent_speech_is_kept() {
    let audio = fixture_audio();
    let mut segments = vec![
        segment(Track::Meeting, 8_000, 11_340, R_8_TEXT, Some("a")),
        segment(Track::Microphone, 8_000, 10_100, M_8_TEXT, Some("b")),
    ];
    renumber(&mut segments);
    let before = snapshot(&segments);

    let report = dedupe_segments(
        &mut segments,
        &unconfirmed_speakers(),
        &audio.mic,
        &audio.meeting,
    )
    .expect("dedupe returns Ok");
    assert_eq!(report.hidden, 0);
    assert_eq!(report.candidates, 0, "covers must reject before the candidate list");
    assert_eq!(report.possible, 0, "covers=None must not even mark possibleEcho");
    assert!(segments.iter().all(|s| !s.hidden_echo && !s.possible_echo));
    assert_eq!(snapshot(&segments), before);

    // Align itself does produce a pseudo match at 8 s, but the text gate rejects
    // it first (spec §7.1: peak ≈ 0.17, energy ≈ -0.02, consistent = false).
    let align = align_segment(&audio.mic, &audio.meeting, 8_000, 10_100)
        .expect("align returns Ok")
        .expect("8 s windows still produce a low-flux pseudo match");
    // Actual Rust run: peak=0.1681, energy=-0.0184, delay=1.160 s (58 frames).
    // This matches the §7.1 reference (peak ≈ 0.17, energy ≈ -0.02).
    assert!(
        (0.14..=0.20).contains(&align.peak),
        "8 s pseudo-match peak {} (reference ≈0.17)",
        align.peak
    );
    assert!(
        (-0.06..=0.02).contains(&align.energy),
        "8 s pseudo-match energy {} (reference ≈-0.02)",
        align.energy
    );
    assert!(!align.consistent, "8 s independent speech is not consistent");
    assert!(!align.cleaner_mic);
    assert!(align.delay_frames.abs() <= 80);

    assert_eq!(covers(M_8_TEXT, R_8_TEXT), None);
}

#[test]
fn fixture_8s_same_text_over_different_audio_is_possible_but_not_hidden() {
    // E3: even if the ASR copy is identical, the 8 s audio is independent.
    // `covers` succeeds, so possibleEcho is marked, but the acoustic gates fail
    // and the row must stay visible.
    let audio = fixture_audio();
    let mut segments = vec![
        segment(Track::Meeting, 8_000, 11_340, M_8_TEXT, Some("a")),
        segment(Track::Microphone, 8_000, 10_100, M_8_TEXT, Some("b")),
    ];
    renumber(&mut segments);
    let before = snapshot(&segments);

    let report = dedupe_segments(
        &mut segments,
        &unconfirmed_speakers(),
        &audio.mic,
        &audio.meeting,
    )
    .expect("dedupe returns Ok");
    assert_eq!(report.hidden, 0);
    assert_eq!(report.candidates, 0, "clear/corroboration gate rejects the candidate");
    assert_eq!(report.possible, 1, "possibleEcho is recorded before the audio gates");
    let mic_idx = find_segment(&segments, Track::Microphone, 8_000);
    let remote_idx = find_segment(&segments, Track::Meeting, 8_000);
    assert!(!segments[mic_idx].hidden_echo);
    assert!(segments[mic_idx].possible_echo);
    assert!(!segments[remote_idx].hidden_echo);
    assert!(!segments[remote_idx].possible_echo);
    assert!(!is_hidden_echo(&segments[mic_idx]));
    assert_eq!(snapshot(&segments), before);
}

// ---------------------------------------------------------------------------
// Negative / number conflicts
// ---------------------------------------------------------------------------

#[test]
fn negative_and_number_conflicts_do_not_hide() {
    let audio = fixture_audio();
    let speakers = unconfirmed_speakers();
    let appended = format!("{ECHO_TEXT}我不同意。");
    let negated = format!("不{ECHO_TEXT}");
    let date_thu = DATE_WED_TEXT.replace("周三", "周四");
    let num50 = "发给客户15台样机。".replace("15", "50");
    let cases: Vec<(&str, String, String)> = vec![
        ("date 周三 vs 周四", DATE_WED_TEXT.to_string(), date_thu),
        ("negation prefix 不", ECHO_TEXT.to_string(), negated),
        ("appended 我不同意", ECHO_TEXT.to_string(), appended),
        ("numbers 15 vs 50", "发给客户15台样机。".to_string(), num50),
    ];

    for (name, remote_text, mic_text) in cases {
        // The audio at 12 s is identical in every case; only the text differs.
        // Alignment still succeeds, so this isolates the `covers` gate.
        let mut segments = echo_pair(&remote_text, &mic_text);
        let before = snapshot(&segments);
        assert_eq!(
            covers(&mic_text, &remote_text),
            None,
            "{name}: covers must reject"
        );
        let report = dedupe_segments(&mut segments, &speakers, &audio.mic, &audio.meeting)
            .expect("dedupe returns Ok");
        assert_eq!(report.hidden, 0, "{name}: must not hide");
        assert_eq!(report.candidates, 0, "{name}: no candidate");
        assert_eq!(report.possible, 0, "{name}: covers=None leaves possibleEcho false");
        assert!(
            segments.iter().all(|s| !s.hidden_echo && !s.possible_echo),
            "{name}: flags must stay clear"
        );
        assert_eq!(snapshot(&segments), before, "{name}: rows changed");
    }
}

// ---------------------------------------------------------------------------
// Manual layers, review, restore
// ---------------------------------------------------------------------------

#[test]
fn manual_layers_protect_rows_from_hiding() {
    let audio = fixture_audio();
    let speakers = unconfirmed_speakers();

    // The microphone row itself is protected: it is skipped before alignment,
    // so possibleEcho is not touched either.
    let mic_protections: [(&str, fn(&mut Segment)); 3] = [
        ("manual_text", |s| s.manual_text = Some("人工改稿".into())),
        ("speaker_override", |s| s.speaker_override = true),
        ("needs_review", |s| s.needs_review = true),
    ];
    for (name, mutate) in mic_protections {
        let mut segments = echo_pair(ECHO_TEXT, ECHO_TEXT);
        mutate(&mut segments[1]);
        let before = snapshot(&segments);
        let report = dedupe_segments(&mut segments, &speakers, &audio.mic, &audio.meeting)
            .expect("dedupe returns Ok");
        assert_eq!(report.hidden, 0, "{name}: protected mic row must not be hidden");
        assert_eq!(report.candidates, 0, "{name}: no candidate for a protected mic row");
        assert_eq!(report.possible, 0, "{name}: protected rows are skipped before covers");
        assert!(!segments[1].hidden_echo, "{name}: hidden flag");
        assert!(!segments[1].possible_echo, "{name}: possible flag");
        assert_eq!(snapshot(&segments), before, "{name}: manual fields changed");
    }

    // E7: a manually restored echo (`restored` = echoRestored). The stale
    // auto-hide flag is cleared, the old possibleEcho is retained, and the row
    // is visible.
    {
        let mut segments = echo_pair(ECHO_TEXT, ECHO_TEXT);
        segments[1].restored = true;
        segments[1].hidden_echo = true;
        segments[1].possible_echo = true;
        let before = snapshot(&segments);
        let report = dedupe_segments(&mut segments, &speakers, &audio.mic, &audio.meeting)
            .expect("dedupe returns Ok");
        assert_eq!(report.hidden, 0);
        assert_eq!(report.candidates, 0);
        assert_eq!(report.possible, 1, "restored row keeps its old possibleEcho");
        assert!(!segments[1].hidden_echo, "auto-hide flag is cleared for the restored row");
        assert!(segments[1].possible_echo, "possibleEcho is not cleared by a rerun");
        assert!(segments[1].restored, "restored flag must be preserved");
        assert!(!is_hidden_echo(&segments[1]), "restored rows are visible");
        assert_eq!(snapshot(&segments), before);
    }

    // Meeting hits with a manual layer reject the candidate before `covers`
    // runs (Mac order), so the mic row is not even marked possible.
    let remote_protections: [(&str, fn(&mut Segment)); 3] = [
        ("remote manual_text", |s| s.manual_text = Some("远端手工稿".into())),
        ("remote speaker_override", |s| s.speaker_override = true),
        ("remote needs_review", |s| s.needs_review = true),
    ];
    for (name, mutate) in remote_protections {
        let mut segments = echo_pair(ECHO_TEXT, ECHO_TEXT);
        mutate(&mut segments[0]);
        let before = snapshot(&segments);
        let report = dedupe_segments(&mut segments, &speakers, &audio.mic, &audio.meeting)
            .expect("dedupe returns Ok");
        assert_eq!(report.hidden, 0, "{name}: protected meeting row blocks hiding");
        assert_eq!(report.candidates, 0, "{name}: no candidate");
        assert_eq!(report.possible, 0, "{name}: rejected before covers, so no possibleEcho");
        assert!(!segments[0].hidden_echo && !segments[1].hidden_echo);
        assert!(!segments[1].possible_echo);
        assert_eq!(snapshot(&segments), before, "{name}: rows changed");
    }

    // Mac 74: every hit is checked with the `protected` closure, and that
    // closure includes `restored`. A restored meeting row therefore rejects
    // the whole candidate before `covers` sets possibleEcho.
    {
        let mut segments = echo_pair(ECHO_TEXT, ECHO_TEXT);
        segments[0].restored = true;
        let before = snapshot(&segments);
        let report = dedupe_segments(&mut segments, &speakers, &audio.mic, &audio.meeting)
            .expect("dedupe returns Ok");
        assert_eq!(report.hidden, 0);
        assert_eq!(report.candidates, 0);
        assert!(!segments[1].hidden_echo);
        assert!(!segments[1].possible_echo);
        assert!(!segments[0].hidden_echo);
        assert!(segments[0].restored);
        assert_eq!(snapshot(&segments), before);
    }
}

// ---------------------------------------------------------------------------
// Confirmed speakers and keepMic
// ---------------------------------------------------------------------------

#[test]
fn confirmed_speaker_ownership_rules() {
    let audio = fixture_audio();
    let speakers = confirmed_speakers();

    // Both sides have a confirmed, different name: never merge.
    {
        let mut segments = echo_pair(ECHO_TEXT, ECHO_TEXT); // R speaker a, M speaker b
        let before = snapshot(&segments);
        let report = dedupe_segments(&mut segments, &speakers, &audio.mic, &audio.meeting)
            .expect("dedupe returns Ok");
        assert_eq!(report.hidden, 0);
        assert_eq!(report.candidates, 0);
        assert_eq!(report.possible, 0, "ownership check runs before covers");
        assert!(segments.iter().all(|s| !s.hidden_echo && !s.possible_echo));
        assert_eq!(snapshot(&segments), before);
    }

    // Same confirmed speaker on both tracks: the mic copy is hidden as usual.
    {
        let mut segments = echo_pair(ECHO_TEXT, ECHO_TEXT);
        segments[1].speaker_id = Some("a".into());
        let before = snapshot(&segments);
        let report = dedupe_segments(&mut segments, &speakers, &audio.mic, &audio.meeting)
            .expect("dedupe returns Ok");
        assert_eq!(report.hidden, 1);
        assert_eq!(report.candidates, 1);
        assert_eq!(report.possible, 1);
        assert!(segments[1].hidden_echo && segments[1].possible_echo);
        assert!(!segments[0].hidden_echo && !segments[0].possible_echo);
        assert_eq!(snapshot(&segments), before);
    }

    // keepMic: mic row has a confirmed name and the meeting hit has no
    // confirmed name; same single line -> hide the meeting row, keep the mic
    // row, and reset its possibleEcho to false (Mac line 126).
    {
        let mut segments = echo_pair(ECHO_TEXT, ECHO_TEXT);
        segments[0].speaker_id = None;
        segments[1].speaker_id = Some("a".into());
        let before = snapshot(&segments);
        let report = dedupe_segments(&mut segments, &speakers, &audio.mic, &audio.meeting)
            .expect("dedupe returns Ok");
        assert_eq!(report.hidden, 1);
        assert_eq!(report.candidates, 1);
        assert_eq!(report.possible, 1);
        assert!(segments[0].hidden_echo, "meeting row is the keepMic hide target");
        assert!(segments[0].possible_echo);
        assert!(!segments[1].hidden_echo);
        assert!(!segments[1].possible_echo, "keepMic resets the mic possibleEcho");
        assert!(is_hidden_echo(&segments[0]));
        assert!(!is_hidden_echo(&segments[1]));
        assert_eq!(snapshot(&segments), before);
    }

    // Mac 74: a restored meeting hit is protected, so the candidate is rejected
    // before covers; the mic row is neither hidden nor marked possibleEcho.
    {
        let mut segments = echo_pair(ECHO_TEXT, ECHO_TEXT);
        segments[0].speaker_id = None;
        segments[0].restored = true;
        segments[1].speaker_id = Some("a".into());
        let before = snapshot(&segments);
        let report = dedupe_segments(&mut segments, &speakers, &audio.mic, &audio.meeting)
            .expect("dedupe returns Ok");
        assert_eq!(report.hidden, 0);
        assert_eq!(report.candidates, 0);
        assert_eq!(report.possible, 0, "74 protected(hit) rejects before covers");
        assert!(!segments[0].hidden_echo && !segments[1].hidden_echo);
        assert!(!segments[1].possible_echo);
        assert!(!segments[0].possible_echo);
        assert_eq!(snapshot(&segments), before);
    }
}

#[test]
fn split_remote_rows_and_gap_rules() {
    let audio = fixture_audio();

    // E4: the meeting sentence is split across two rows with matching text; the
    // mic copy is hidden when the audio aligns and the rows are close enough.
    {
        let mut segments = vec![
            segment(Track::Meeting, 12_000, 12_800, "这批样机，许宁负责，", Some("a")),
            segment(Track::Meeting, 12_800, 14_900, "周五寄出。", Some("a")),
            segment(Track::Microphone, 12_240, 15_140, ECHO_TEXT, None),
        ];
        renumber(&mut segments);
        let before = snapshot(&segments);
        let report = dedupe_segments(
            &mut segments,
            &unconfirmed_speakers(),
            &audio.mic,
            &audio.meeting,
        )
        .expect("dedupe returns Ok");
        assert_eq!(report.hidden, 1);
        assert_eq!(report.candidates, 1);
        assert_eq!(report.possible, 1);
        assert!(segments[2].hidden_echo);
        assert!(segments[2].possible_echo);
        assert!(!segments[0].hidden_echo && !segments[1].hidden_echo);
        assert_eq!(snapshot(&segments), before);
    }

    // E5: the two hit rows are separated by > 0.65 s -> candidate rejected
    // before covers; the mic row is not marked possible.
    {
        let mut segments = vec![
            segment(Track::Meeting, 12_000, 12_800, "这批样机，", Some("a")),
            segment(Track::Meeting, 13_600, 14_900, "许宁负责，周五寄出。", Some("a")),
            segment(Track::Microphone, 12_240, 15_140, ECHO_TEXT, None),
        ];
        renumber(&mut segments);
        let before = snapshot(&segments);
        let report = dedupe_segments(
            &mut segments,
            &unconfirmed_speakers(),
            &audio.mic,
            &audio.meeting,
        )
        .expect("dedupe returns Ok");
        assert_eq!(report.hidden, 0, "a >0.65 s hit gap must reject the candidate");
        assert_eq!(report.candidates, 0);
        assert_eq!(report.possible, 0);
        assert!(segments.iter().all(|s| !s.hidden_echo && !s.possible_echo));
        assert_eq!(snapshot(&segments), before);
    }

    // Remote hits carrying two different confirmed names -> never merge.
    {
        let mut segments = vec![
            segment(Track::Meeting, 12_000, 12_800, "这批样机，许宁负责，", Some("a")),
            segment(Track::Meeting, 12_800, 14_900, "周五寄出。", Some("b")),
            segment(Track::Microphone, 12_240, 15_140, ECHO_TEXT, None),
        ];
        renumber(&mut segments);
        let before = snapshot(&segments);
        let report = dedupe_segments(
            &mut segments,
            &confirmed_speakers(),
            &audio.mic,
            &audio.meeting,
        )
        .expect("dedupe returns Ok");
        assert_eq!(report.hidden, 0, "two confirmed remote names reject the candidate");
        assert_eq!(report.candidates, 0);
        assert_eq!(report.possible, 0);
        assert!(segments.iter().all(|s| !s.hidden_echo && !s.possible_echo));
        assert_eq!(snapshot(&segments), before);
    }
}

#[test]
fn echo_reviewed_survives_rerun_while_derived_echo_fields_clear() {
    // Mac 74: a rerun clears echoExcerpt/pairedIndex before the audio guard,
    // but keeps echoDuplicate for rows whose echoReviewed is true. A reviewed
    // row is protected from being re-hidden by a new candidate.
    let speakers = unconfirmed_speakers();
    let mut segments = echo_pair(ECHO_TEXT, ECHO_TEXT);
    segments[1].hidden_echo = true;
    segments[1].possible_echo = true;
    segments[1].echo_reviewed = Some(true);
    segments[0].paired_index = Some(1);
    segments[1].echo_excerpt = Some(EchoExcerpt {
        original: 0,
        start: 1,
        end: 3,
        source_time_ms: 12_000,
    });
    let report = dedupe_segments(
        &mut segments,
        &speakers,
        std::path::Path::new("missing-mic-74.pcm"),
        std::path::Path::new("missing-meeting-74.pcm"),
    )
    .expect("dedupe returns Ok with missing audio");
    assert_eq!(report.hidden, 0);
    assert!(segments[1].hidden_echo, "reviewed hidden row must survive rerun");
    assert!(segments[1].possible_echo);
    assert_eq!(segments[1].echo_reviewed, Some(true));
    assert!(segments[1].echo_excerpt.is_none(), "derived excerpt clears on rerun");
    assert!(segments[0].paired_index.is_none(), "derived paired clears on rerun");

    let mut unreviewed = echo_pair(ECHO_TEXT, ECHO_TEXT);
    unreviewed[1].hidden_echo = true;
    let _ = dedupe_segments(
        &mut unreviewed,
        &speakers,
        std::path::Path::new("missing-mic-74.pcm"),
        std::path::Path::new("missing-meeting-74.pcm"),
    )
    .expect("dedupe returns Ok with missing audio");
    assert!(!unreviewed[1].hidden_echo, "unreviewed auto-hidden row clears on rerun");
}

#[test]
fn local_energy_on_the_microphone_blocks_echo_folding_exclusive_mic() {
    // Mac 74 `exclusiveMic`: matching words plus a clean return path is not
    // enough when the mic may contain another local source. Add a synthetic
    // local 440 Hz signal over the 12 s echo and verify the acoustic guard
    // (not the text cover) keeps the rows visible.
    let audio = fixture_audio();
    let base = align_segment(&audio.mic, &audio.meeting, 12_240, 15_140)
        .expect("align")
        .expect("match");
    assert!(base.exclusive_mic, "clean 12 s echo must be exclusive mic");

    let mut mic = audio.mic_raw.clone();
    let start = (12.24 * 48_000.0) as usize;
    let len = (2.8 * 48_000.0) as usize;
    for i in 0..len {
        let off = (start + i) * 2;
        let old = i16::from_le_bytes([mic[off], mic[off + 1]]) as f32;
        let t = i as f32 / 48_000.0;
        let added = (t * 2.0 * std::f32::consts::PI * 440.0).sin() * 6000.0;
        let mixed = (old + added).clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        mic[off..off + 2].copy_from_slice(&mixed.to_le_bytes());
    }
    let modified = audio.mic.with_file_name("microphone-with-local-tone.pcm");
    std::fs::write(&modified, &mic).unwrap();
    let modified_align = align_segment(&modified, &audio.meeting, 12_240, 15_140)
        .expect("align")
        .expect("match still found");
    assert!(
        !modified_align.exclusive_mic,
        "local-only energy must make exclusiveMic false"
    );
    let mut segments = base_timeline();
    let report = dedupe_segments(&mut segments, &unconfirmed_speakers(), &modified, &audio.meeting)
        .expect("dedupe");
    assert_eq!(report.hidden, 0, "mixed microphone must not fold the echo");
    assert!(!segments.iter().any(|s| s.hidden_echo));
}

#[test]
fn review_pairs_finds_the_12s_echo_and_skips_independent_speech() {
    let audio = fixture_audio();
    let rows = base_timeline();
    let pairs = review_pairs(
        &rows,
        &unconfirmed_speakers(),
        &audio.mic,
        &audio.meeting,
    )
    .expect("review pairs");
    eprintln!("review pairs: {pairs:?}");
    let echo = pairs
        .iter()
        .find(|p| rows[p.id].start_ms == 12_240 && rows[p.remote].start_ms == 12_000)
        .unwrap_or_else(|| panic!("missing 12s echo review pair: {pairs:?}"));
    assert!((echo.delay + 0.24).abs() < 0.08, "delay readback: {}", echo.delay);
    assert!(!echo.keep_mic);
    assert!(same_passage(&rows[echo.id], &rows[echo.remote]));
    assert!(
        !pairs.iter().any(|p| rows[p.id].start_ms == 8_000),
        "independent local speech must not be proposed"
    );
}

// ---------------------------------------------------------------------------
// E6: swapped delay with a clipped meeting copy — keep the cleaner microphone
// ---------------------------------------------------------------------------

#[test]
fn swapped_delay_with_clipped_meeting_copy_keeps_the_cleaner_mic() {
    // Built from real fixture speech (the 12.24–15.14 mic echo content):
    //   M 12.0–14.9  : clean copy (no clipping)
    //   R 12.24–15.14: the same audio delayed 240 ms and amplified 4x into
    //                  clipping (>= 3 clipped frames)
    // Mac E6: `single && cleanerMic` must hide the meeting row, keep the mic
    // row visible, and reset the mic row's possibleEcho to false.
    let audio = fixture_audio();
    let source: Vec<i16> = audio
        .mic_raw
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    assert_eq!(source.len(), 1_344_000, "28 s at 48 kHz");
    let speech_start = (12.24_f64 * 48_000.0) as usize;
    let speech_end = (15.14_f64 * 48_000.0) as usize;
    let speech = &source[speech_start..speech_end];
    assert_eq!(speech.len(), 139_200);

    let mut mic_track = vec![0i16; source.len()];
    let mut meeting_track = vec![0i16; source.len()];
    let mic_offset = (12.0_f64 * 48_000.0) as usize;
    let meeting_offset = (12.24_f64 * 48_000.0) as usize;
    mic_track[mic_offset..mic_offset + speech.len()].copy_from_slice(speech);
    for (i, &sample) in speech.iter().enumerate() {
        let amplified = (sample as i32 * 4).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        meeting_track[meeting_offset + i] = amplified;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let mic = dir.path().join("microphone.pcm");
    let meeting = dir.path().join("meeting.pcm");
    write_i16_pcm(&mic, &mic_track);
    write_i16_pcm(&meeting, &meeting_track);

    // Diagnostics for the swapped layout: delay is +0.24 s (meeting later),
    // flux and envelope are high, and the mic is flagged cleaner.
    let align = align_segment(&mic, &meeting, 12_000, 14_900)
        .expect("align returns Ok")
        .expect("synthetic swapped echo must align");
    assert_eq!(align.delay_frames, 12, "meeting copy is 240 ms later");
    assert!(
        (0.20..=0.28).contains(&align.delay),
        "swapped delay {} should be ≈+0.24",
        align.delay
    );
    assert!(align.peak > 0.35, "flux peak {}", align.peak);
    assert!(align.consistent);
    assert!(
        align.cleaner_mic,
        "clipped meeting copy must make cleaner_mic true (peak {}, energy {})",
        align.peak, align.energy
    );

    let mut segments = vec![
        segment(Track::Microphone, 12_000, 14_900, ECHO_TEXT, Some("b")),
        segment(Track::Meeting, 12_240, 15_140, ECHO_TEXT, Some("a")),
    ];
    renumber(&mut segments);
    let before = snapshot(&segments);
    let report = dedupe_segments(
        &mut segments,
        &unconfirmed_speakers(),
        &mic,
        &meeting,
    )
    .expect("dedupe returns Ok");
    assert_eq!(report.hidden, 1, "the meeting copy is the hide target");
    assert_eq!(report.candidates, 1);
    assert_eq!(report.possible, 1);
    assert!(!segments[0].hidden_echo, "clean mic row stays visible");
    assert!(
        !segments[0].possible_echo,
        "keepMic resets the mic possibleEcho"
    );
    assert!(segments[1].hidden_echo, "clipped meeting row is hidden");
    assert!(segments[1].possible_echo);
    assert!(is_hidden_echo(&segments[1]));
    assert!(!is_hidden_echo(&segments[0]));
    assert_eq!(snapshot(&segments), before);
}

// ---------------------------------------------------------------------------
// Single track, missing/shorter audio
// ---------------------------------------------------------------------------

#[test]
fn single_track_returns_early_and_keeps_old_flags() {
    let missing_mic = Path::new("definitely-missing-microphone.pcm");
    let missing_meeting = Path::new("definitely-missing-meeting.pcm");
    let speakers = unconfirmed_speakers();

    // Only meeting rows: early return happens before old echoDuplicate flags are
    // cleared (T8), and no audio is opened.
    let mut meeting_only: Vec<Segment> = expected_segments()
        .into_iter()
        .filter(|s| s.track == Track::Meeting)
        .collect();
    renumber(&mut meeting_only);
    let echo_idx = find_segment(&meeting_only, Track::Meeting, 12_000);
    meeting_only[echo_idx].hidden_echo = true;
    let before = snapshot(&meeting_only);
    let report = dedupe_segments(&mut meeting_only, &speakers, missing_mic, missing_meeting)
        .expect("single-track guard returns Ok");
    assert_eq!(report.hidden, 0);
    assert_eq!(report.candidates, 0);
    assert!(meeting_only[echo_idx].hidden_echo, "old hidden flag must survive single-track guard");
    assert_eq!(snapshot(&meeting_only), before);

    // Only microphone rows: same early return.
    let mut mic_only: Vec<Segment> = expected_segments()
        .into_iter()
        .filter(|s| s.track == Track::Microphone)
        .collect();
    mic_only.push(segment(Track::Microphone, 12_240, 15_140, ECHO_TEXT, Some("b")));
    mic_only.sort_by_key(|s| s.start_ms);
    renumber(&mut mic_only);
    let echo_idx = find_segment(&mic_only, Track::Microphone, 12_240);
    mic_only[echo_idx].hidden_echo = true;
    let before = snapshot(&mic_only);
    let report = dedupe_segments(&mut mic_only, &speakers, missing_mic, missing_meeting)
        .expect("single-track guard returns Ok");
    assert_eq!(report.hidden, 0);
    assert_eq!(report.candidates, 0);
    assert!(mic_only[echo_idx].hidden_echo);
    assert_eq!(snapshot(&mic_only), before);
}

#[test]
fn two_track_missing_or_short_audio_fails_closed() {
    let speakers = unconfirmed_speakers();

    // EchoAudio::open fails after the old hidden flags were cleared. Flags are
    // cleared and no row is hidden (Mac's `open` failure path).
    {
        let mut segments = echo_pair(ECHO_TEXT, ECHO_TEXT);
        segments[1].hidden_echo = true;
        segments[1].possible_echo = true;
        let before = snapshot(&segments);
        let report = dedupe_segments(
            &mut segments,
            &speakers,
            Path::new("definitely-missing-microphone.pcm"),
            Path::new("definitely-missing-meeting.pcm"),
        )
        .expect("missing audio is not a fatal error");
        assert_eq!(report.hidden, 0);
        assert_eq!(report.candidates, 0);
        assert_eq!(report.possible, 1, "possibleEcho survives");
        assert!(!segments[1].hidden_echo, "old hidden flag is cleared before open");
        assert!(segments[1].possible_echo);
        assert_eq!(snapshot(&segments), before);
    }

    // Existing but empty PCM files: align returns None, no panic, no hide.
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let mic = dir.path().join("microphone.pcm");
        let meeting = dir.path().join("meeting.pcm");
        std::fs::write(&mic, b"").unwrap();
        std::fs::write(&meeting, b"").unwrap();
        let mut segments = echo_pair(ECHO_TEXT, ECHO_TEXT);
        segments[1].hidden_echo = true;
        segments[1].possible_echo = true;
        let report = dedupe_segments(&mut segments, &speakers, &mic, &meeting)
            .expect("empty audio is handled");
        assert_eq!(report.hidden, 0);
        assert_eq!(report.candidates, 0);
        assert_eq!(report.possible, 1);
        assert!(!segments[1].hidden_echo);
        assert!(segments[1].possible_echo);
    }

    // Truncated PCM (shorter than the 12 s window) must not panic or hide.
    {
        let audio = fixture_audio();
        let dir = tempfile::tempdir().expect("tempdir");
        let mic = dir.path().join("microphone.pcm");
        let meeting = dir.path().join("meeting.pcm");
        std::fs::write(&mic, &audio.mic_raw[..1000]).unwrap();
        std::fs::write(&meeting, &audio.meeting_raw[..1000]).unwrap();
        let mut segments = echo_pair(ECHO_TEXT, ECHO_TEXT);
        let report = dedupe_segments(&mut segments, &speakers, &mic, &meeting)
            .expect("truncated audio is handled");
        assert_eq!(report.hidden, 0);
        assert_eq!(report.candidates, 0);
        assert!(segments.iter().all(|s| !s.hidden_echo && !s.possible_echo));
    }
}

// ---------------------------------------------------------------------------
// Alignment / corroboration measurements
// ---------------------------------------------------------------------------

#[test]
fn alignment_numbers_match_fixture_baseline() {
    let audio = fixture_audio();

    // 12 s echo: M 12.24–15.14 is 0.24 s later than R 12.0–14.9.
    // Spec §7.1 reference (Mac simulation): delay ≈ -0.24, peak ≈ 0.81,
    // energy ≈ 1.00, consistent = true, cleanerMic = false.
    // Actual Rust run on this fixture: delay=-0.240 s (-12 frames),
    // peak=0.8109, energy=0.9996, consistent=true, cleanerMic=false — the same
    // numbers as the reference, so no Mac/Windows baseline divergence was
    // observed here.
    let echo = align_segment(&audio.mic, &audio.meeting, 12_240, 15_140)
        .expect("align returns Ok")
        .expect("12 s echo must align");
    println!(
        "12 s echo align: delay={:.3}s ({} frames), peak={:.4}, energy={:.4}, consistent={}, cleaner_mic={}",
        echo.delay, echo.delay_frames, echo.peak, echo.energy, echo.consistent, echo.cleaner_mic
    );
    assert_eq!(echo.delay_frames, -12, "delay is twelve 20 ms frames");
    assert!(
        (-0.30..=-0.18).contains(&echo.delay),
        "delay {} is outside the reference range [-0.30, -0.18]",
        echo.delay
    );
    // Reference peak 0.81; keep a ±0.03 band rather than asserting exact
    // equality with a Mac f32 baseline (Rust f32 FFT / f64 accumulation can
    // differ in the last digits). Actual Rust value: 0.8109.
    assert!(
        (0.78..=0.84).contains(&echo.peak),
        "echo peak {} vs reference ≈0.81",
        echo.peak
    );
    assert!(
        (0.98..=1.0001).contains(&echo.energy),
        "echo energy {} vs reference ≈1.00",
        echo.energy
    );
    assert!(echo.consistent, "echo must be consistent");
    assert!(!echo.cleaner_mic, "reference cleanerMic is false");

    // 8 s independent speech: alignment may find a pseudo delay, but with low
    // peak/energy and consistent=false. Spec §7.1: peak ≈ 0.17, energy ≈ -0.02.
    // Actual Rust run: delay=1.160 s (58 frames), peak=0.1681, energy=-0.0184,
    // consistent=false, cleanerMic=false (matches the reference; the pseudo
    // delay is not part of the gold baseline, so only a bounded range and the
    // ±1.6 s search radius are asserted).
    let interjection = align_segment(&audio.mic, &audio.meeting, 8_000, 10_100)
        .expect("align returns Ok")
        .expect("8 s independent speech should still produce a pseudo match");
    println!(
        "8 s interjection align: delay={:.3}s ({} frames), peak={:.4}, energy={:.4}, consistent={}, cleaner_mic={}",
        interjection.delay,
        interjection.delay_frames,
        interjection.peak,
        interjection.energy,
        interjection.consistent,
        interjection.cleaner_mic
    );
    assert!(
        (0.14..=0.20).contains(&interjection.peak),
        "8 s peak {} vs reference ≈0.17",
        interjection.peak
    );
    assert!(
        (-0.06..=0.02).contains(&interjection.energy),
        "8 s energy {} vs reference ≈-0.02",
        interjection.energy
    );
    assert!(!interjection.consistent, "8 s independent speech must not be consistent");
    assert!(!interjection.cleaner_mic);
    assert!(interjection.delay_frames.abs() <= 80);

    // Waveform corroboration (only reached for exact long sentences whose
    // acoustic gates were not clear): the real echo corroborates, the
    // independent 8 s audio does not.
    assert!(
        corroborates_segment(&audio.mic, &audio.meeting, 12_240, 15_140, -0.24)
            .expect("corroborates returns Ok"),
        "12 s echo should corroborate at delay -0.24"
    );
    assert!(
        !corroborates_segment(&audio.mic, &audio.meeting, 8_000, 10_100, 1.16)
            .expect("corroborates returns Ok"),
        "8 s independent speech must not corroborate"
    );

    // Missing audio is reported as ASSET_MISSING by the diagnostic helper.
    let err = align_segment(
        Path::new("definitely-missing-microphone.pcm"),
        Path::new("definitely-missing-meeting.pcm"),
        12_240,
        15_140,
    )
    .expect_err("missing PCM must be an error for the diagnostic helper");
    assert_eq!(err.code, codes::ASSET_MISSING);
}

// ---------------------------------------------------------------------------
// Text covers boundary vectors (spec §7.3)
// ---------------------------------------------------------------------------

#[test]
fn covers_boundary_vectors() {
    // Equal and exact contiguous substring (extra context on either side is
    // allowed because cost == 0).
    assert_eq!(
        covers("这批样机许宁负责周五寄出", "这批样机许宁负责周五寄出"),
        Some(true)
    );
    assert_eq!(
        covers("这批样机许宁负责", "这批样机许宁负责周五寄出"),
        Some(true)
    );
    // Equality is checked before the a.len() >= 5 guard: 3 graphemes equal.
    assert_eq!(covers("下周三", "下周三"), Some(true));
    // Too short (words length 2 < 3) -> None, even when equal.
    assert_eq!(covers("我做", "我做"), None);
    assert_eq!(covers("我做", "我不做"), None);

    // Chinese numerals are numeric: changing 三 to 四 changes the critical
    // sequence -> None.
    let wed = "下周三下午我们开会确认这份设计方案。";
    let thu = "下周四下午我们开会确认这份设计方案。";
    assert_eq!(covers(thu, wed), None);
    assert_eq!(covers("金额是三千，不是三万", "金额是三万"), None);

    // Negation / appended disagreement. The leading 不 lands inside the
    // matched span and changes the critical sequence; the suffix costs 4 edits
    // while the budget for a 21-grapheme `a` is 2.
    let negated = format!("不{wed}");
    assert_eq!(covers(&negated, wed), None);
    let appended = format!("{wed}我不同意");
    assert_eq!(covers(&appended, wed), None);

    // Numbers at either boundary and 15 vs 50.
    assert_eq!(covers("发给客户15台", "发给客户50台"), None);
    assert_eq!(covers("发给客户15", "发给客户150"), None);
    // cost == 0 substring, but the trailing digit outside the span and the
    // last digit of `a` are both numeric -> boundary guard rejects.
    assert_eq!(covers("今天订单数量15", "今天订单数量150"), None);
    // Leading digit outside the span + `a` starting with a digit.
    assert_eq!(covers("50今天订单数量", "150今天订单数量"), None);

    // A negation character immediately before the matched span in `other`.
    assert_eq!(covers("做这个方案", "不做这个方案"), None);

    // Non-critical single-character substitution -> Some(false), passed to
    // audio/voiceprint. `方案` vs `方法` differs in one char, so the budget
    // (min(9, 8/8) = 1) allows it.
    //
    // Spec note: echo.md §7.3 lists `我们讨论一下方案` / `我们讨论一下办法` as
    // Some(false), but under §2.3's algorithm that pair has edit distance 2 and
    // the budget is still 1 (a = 8 graphemes), so it returns None. The table's
    // comment says "单字替换"; `方案`/`方法` is that one-character case. We
    // follow the algorithm and cover both here.
    assert_eq!(covers("我们讨论一下方案", "我们讨论一下方法"), Some(false));
    assert_eq!(covers("我们讨论一下方案", "我们讨论一下办法"), None);

    // Insertion limits: a = len 19 allows 2 insertions (budget 2), a = len 27
    // allows 3 edits (budget 3) but three consecutive insertions are rejected.
    let base = "下周三下午我们开会确认这份设计方案"; // 17 graphemes
    let base_long = "下周三下午我们开会确认这份设计方案并确定后续安排"; // 24 graphemes
    assert_eq!(covers(&format!("{base}啊啊"), base), Some(false));
    assert_eq!(covers(&format!("{base_long}啊啊"), base_long), Some(false));
    assert_eq!(covers(&format!("{base_long}啊啊啊"), base_long), None);
    // Two insertions in the middle are allowed; three are not.
    let mid2 = format!("{}啊啊{}", "下周三下午我们开会", "确认这份设计方案");
    assert_eq!(covers(&mid2, base), Some(false));
    let mid3 = format!(
        "{}啊啊啊{}",
        "下周三下午我们开会", "确认这份设计方案并确定后续安排"
    );
    assert_eq!(covers(&mid3, base_long), None);
    // Three extra chars exceed the budget for a 20-grapheme a (budget 2).
    assert_eq!(covers(&format!("{base}啊啊啊"), base), None);

    // Multi-character non-critical replacement is allowed when the budget
    // covers it (long sentence, cost 2 <= 3).
    let plan_long = base_long.replace("方案", "办法");
    assert_eq!(covers(&plan_long, base_long), Some(false));

    // Length guards: words(text) 3..=400, words(other) 3..=600.
    let long_400 = "字".repeat(400);
    let long_401 = "字".repeat(401);
    let long_601 = "字".repeat(601);
    assert_eq!(covers(&long_401, &long_400), None);
    assert_eq!(covers(&long_400, &long_601), None);
}

// ---------------------------------------------------------------------------
// Paragraph grouping (spec §3)
// ---------------------------------------------------------------------------

fn pseg(speaker: Option<&str>, start_ms: i64, end_ms: i64, display: &str) -> Segment {
    let mut s = segment(Track::Meeting, start_ms, end_ms, display, speaker);
    s.raw = display.to_string();
    s
}

#[test]
fn paragraph_groups_follow_merge_thresholds() {
    // 11.999 s gap joins; 12.0 s gap starts a new paragraph.
    let rows = vec![
        pseg(Some("a"), 0, 1_000, "甲"),
        pseg(Some("a"), 12_999, 14_000, "乙"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0, 1]]);
    let rows = vec![
        pseg(Some("a"), 0, 1_000, "甲"),
        pseg(Some("a"), 13_000, 14_000, "乙"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0], vec![1]]);
    // Negative gaps (overlap) are allowed, including across tracks.
    let rows = vec![
        pseg(Some("a"), 65_000, 70_000, "接着说"),
        pseg(Some("a"), 65_000, 70_000, "补充"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0, 1]]);

    // 300-character limit with the ASCII join space: 148 + 148 (= 297 after
    // the join space), + "bbb" checks 297 + 3 = 300 -> allowed and becomes 301;
    // the next 1-character row sees 301 + 1 > 300 and starts a new paragraph.
    let rows = vec![
        pseg(Some("a"), 0, 1_000, &"a".repeat(148)),
        pseg(Some("a"), 1_000, 2_000, &"a".repeat(148)),
        pseg(Some("a"), 2_000, 3_000, "bbb"),
        pseg(Some("a"), 3_000, 4_000, "c"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0, 1, 2], vec![3]]);
    // 150 + 151 = 301 -> split.
    let rows = vec![
        pseg(Some("a"), 0, 1_000, &"a".repeat(150)),
        pseg(Some("a"), 1_000, 2_000, &"a".repeat(151)),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0], vec![1]]);

    // Newlines at either boundary block merging; an inner newline does not.
    let rows = vec![
        pseg(Some("a"), 0, 1_000, "第一句\n"),
        pseg(Some("a"), 1_000, 2_000, "第二句"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0], vec![1]]);
    let rows = vec![
        pseg(Some("a"), 0, 1_000, "第一句"),
        pseg(Some("a"), 1_000, 2_000, "\n第二句"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0], vec![1]]);
    let rows = vec![
        pseg(Some("a"), 0, 1_000, "第一\n句"),
        pseg(Some("a"), 1_000, 2_000, "第二句"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0, 1]]);

    // Speaker changes and nil speakers. Every nil-speaker row starts a turn.
    let rows = vec![
        pseg(Some("a"), 0, 1_000, "甲"),
        pseg(Some("b"), 1_000, 2_000, "乙"),
        pseg(Some("a"), 2_000, 3_000, "丙"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0], vec![1], vec![2]]);
    let rows = vec![
        pseg(None, 0, 1_000, "甲"),
        pseg(None, 1_000, 2_000, "乙"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0], vec![1]]);
    let rows = vec![
        pseg(Some("a"), 0, 1_000, "甲"),
        pseg(None, 1_000, 2_000, "乙"),
        pseg(Some("a"), 2_000, 3_000, "丙"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0], vec![1], vec![2]]);

    // Empty displayText can join and does not add a space or a newline.
    let rows = vec![
        pseg(Some("a"), 0, 1_000, ""),
        pseg(Some("a"), 1_000, 2_000, "abc"),
        pseg(Some("a"), 2_000, 3_000, "def"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0, 1, 2]]);
}

#[test]
fn paragraph_groups_use_display_text_and_visibility_rules() {
    // P2-style sequence: "接着说" + "补充" + manualText "新稿🙂" + "补充".
    // The 76 s row is a hidden echo with manual_text, so manualText makes it
    // visible again (`isHiddenEcho` requires manualText == nil) and it joins.
    let mut manual_row = pseg(Some("a"), 76_000, 78_000, "新稿🙂");
    manual_row.raw = "旧稿".into();
    manual_row.manual_text = Some("新稿🙂".into());
    manual_row.hidden_echo = true;
    let rows = vec![
        pseg(Some("a"), 65_000, 70_000, "接着说"),
        pseg(Some("a"), 72_000, 75_000, "补充"),
        manual_row,
        pseg(Some("a"), 79_000, 80_000, "补充"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0, 1, 2, 3]]);

    // Hidden echo rows are skipped entirely: they do not appear in any group,
    // do not count toward the 300 limit, and do not break or reset the turn,
    // even if their speaker differs.
    let mut hidden_a = pseg(Some("a"), 1_000, 2_000, "隐藏");
    hidden_a.hidden_echo = true;
    let rows = vec![
        pseg(Some("a"), 0, 1_000, "甲"),
        hidden_a,
        pseg(Some("a"), 2_000, 3_000, "乙"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0, 2]]);

    let mut hidden_b = pseg(Some("b"), 1_000, 2_000, "隐藏");
    hidden_b.hidden_echo = true;
    let rows = vec![
        pseg(Some("a"), 0, 1_000, "甲"),
        hidden_b,
        pseg(Some("a"), 2_000, 3_000, "乙"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0, 2]]);

    // restored / manual_text / needs_review / speaker_override each make an
    // otherwise hidden echo visible again (66 isHiddenEcho semantics).
    let mut rows = Vec::new();
    let protections: [fn(&mut Segment); 4] = [
        |s| s.restored = true,
        |s| s.manual_text = Some("人工恢复".into()),
        |s| s.needs_review = true,
        |s| s.speaker_override = true,
    ];
    for (i, protect) in protections.into_iter().enumerate() {
        let mut row = pseg(Some("a"), i as i64 * 1_000, (i as i64 + 1) * 1_000, "恢复");
        row.hidden_echo = true;
        protect(&mut row);
        rows.push(row);
    }
    assert_eq!(paragraph_groups(&rows), vec![vec![0, 1, 2, 3]]);

    // All rows hidden -> no groups.
    let mut hidden_x = pseg(Some("a"), 0, 1_000, "甲");
    hidden_x.hidden_echo = true;
    let mut hidden_y = pseg(Some("a"), 1_000, 2_000, "乙");
    hidden_y.hidden_echo = true;
    assert!(paragraph_groups(&[hidden_x, hidden_y]).is_empty());
    assert!(paragraph_groups(&[]).is_empty());

    // isHiddenEcho / SQL display_segments.hidden definition.
    let mut row = pseg(Some("a"), 0, 1_000, "甲");
    row.hidden_echo = true;
    assert!(is_hidden_echo(&row));
    row.restored = true;
    assert!(!is_hidden_echo(&row));
    row.restored = false;
    row.manual_text = Some("人工".into());
    assert!(!is_hidden_echo(&row));
    row.manual_text = None;
    row.needs_review = true;
    assert!(!is_hidden_echo(&row));
    row.needs_review = false;
    row.speaker_override = true;
    assert!(!is_hidden_echo(&row));
    row.speaker_override = false;
    row.possible_echo = true;
    assert!(is_hidden_echo(&row), "possibleEcho alone never hides");
}

#[test]
fn paragraph_groups_count_graphemes_not_scalars() {
    // 299 copies of a multi-scalar emoji occupy 299 Swift Characters; with the
    // trailing "x" the paragraph is exactly 300 and must merge. A scalar/byte
    // count would split it at 897/899.
    let emoji = "👩‍💻";
    let rows = vec![
        pseg(Some("a"), 0, 1_000, &emoji.repeat(299)),
        pseg(Some("a"), 1_000, 2_000, "x"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0, 1]]);

    // 300 emoji + 1 grapheme exceeds 300 -> split.
    let rows = vec![
        pseg(Some("a"), 0, 1_000, &emoji.repeat(300)),
        pseg(Some("a"), 1_000, 2_000, "x"),
    ];
    assert_eq!(paragraph_groups(&rows), vec![vec![0], vec![1]]);
}

#[test]
fn paragraph_groups_skip_the_hidden_echo_after_dedupe() {
    // Integration of the two public entry points on the fixture timeline:
    // after the 12 s mic copy is hidden it disappears from the paragraphs and
    // does not reset the turn, while the meeting copy remains a normal row.
    let audio = fixture_audio();
    let mut segments = base_timeline();
    let report = dedupe_segments(
        &mut segments,
        &unconfirmed_speakers(),
        &audio.mic,
        &audio.meeting,
    )
    .expect("dedupe returns Ok");
    assert_eq!(report.hidden, 1);
    let echo_idx = find_segment(&segments, Track::Microphone, 12_240);
    assert!(segments[echo_idx].hidden_echo);

    let groups = paragraph_groups(&segments);
    // Row order: R0 a, M2.45 b, R5 a, R8 a, M8 b, R12 a, [hidden M12.24],
    // M15.4 b, R18.4 a, R21 a.
    assert_eq!(
        groups,
        vec![
            vec![0],
            vec![1],
            vec![2, 3],
            vec![4],
            vec![5],
            vec![7],
            vec![8, 9]
        ]
    );
    assert!(
        groups.iter().flatten().all(|&i| i != echo_idx),
        "the hidden echo row must not appear in any paragraph"
    );
}
