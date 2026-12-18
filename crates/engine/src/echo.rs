//! Dual-track echo de-duplication and transcript paragraph grouping.
//!
//! This is the Windows (Rust) port of the build-66 `TranscriptEcho` algorithm and
//! the build-59 `TranscriptParagraph` paragraph merge rule, as specified in
//! `docs/specs/echo.md`.
//!
//! # Scope
//!
//! * [`dedupe_segments`] is `TranscriptEcho.removeDuplicates(in:meeting:)`.
//!   It snapshots the input rows, clears `hidden_echo` (Mac `echoDuplicate`),
//!   aligns every microphone segment against the meeting track, applies the
//!   text cover (`covers`), acoustic, protection and ownership gates, and in a
//!   second pass commits the hide decisions. It **never** modifies `raw`,
//!   `display`, start/end times, row order, speaker ids or PCM files. The only
//!   fields written are `hidden_echo` (Mac `echoDuplicate`), `possible_echo`, and
//!   the reset of `possible_echo` on the microphone row of a `keepMic` decision.
//!   `manual_text`, `speaker_override`, `needs_review` (Mac
//!   `priorEditsNeedReview`) and `restored` (Mac `echoRestored`) are read-only
//!   protection flags.
//! * [`paragraph_groups`] is the `TranscriptParagraph.join/startsTurn` merge
//!   rule over the visible rows (`!is_hidden_echo`), returning index groups into
//!   the input slice.
//! * [`covers`] exposes the text-cover decision for tests and callers that need
//!   to pre-screen without audio.
//! * [`align_segment`], [`corroborates_segment`] and [`cosine_similarity`] are
//!   diagnostic helpers mirroring `EchoAudio.align`, `EchoAudio.corroborates`
//!   and `VoiceprintRecognition.similarity`. They are used by the fixture tests
//!   and are useful for logging; production code normally only needs
//!   [`dedupe_segments`].
//!
//! `flagRepeatedSpeech` (the text-only pre-screen called from
//! `SpeakerDiarization.assign`) lives outside `TranscriptEcho` and is not
//! performed here; callers may set `possible_echo` before calling
//! [`dedupe_segments`] and the flags are preserved (Mac 66 only clears
//! `echoDuplicate`, not `possibleEcho`).
//!
//! # Deliberate differences from the Mac 66 implementation
//!
//! 1. **Voiceprint second pass.** `dedupe_segments` has no embedding worker in
//!    its signature. The full second-pass logic (temporary `[M, R]` clips,
//!    `needs_voice`, `ambiguous`, cosine floors 0.50/0.33) is implemented in
//!    [`dedupe_segments_with`] behind [`VoiceprintExtractor`]. When no
//!    extractor is supplied, or it fails / returns fewer than two vectors, Mac's
//!    `try? ?? []` path would still let non-`needs_voice` ambiguous candidates
//!    through. We intentionally stay conservative: **any ambiguous candidate
//!    without two comparable vectors is kept visible** (both lines stay,
//!    `possible_echo` remains true). Matches that are not ambiguous are
//!    unaffected. The 12 s fixture echo is not ambiguous and is still hidden.
//! 2. **Character vs grapheme.** `covers`, `words`, `critical`, the 300-character
//!    paragraph limit and `text.count` use Unicode extended grapheme clusters
//!    via `unicode-segmentation`, approximating Swift `Character`. Letters are
//!    detected with `char::is_alphabetic`. Rust exposes no Unicode
//!    `Numeric_Type`, so `isNumber` is `char::is_numeric()` plus an explicit
//!    CJK numeral set (`两` is deliberately **not** numeric, matching Swift and
//!    the spec); a multi-scalar grapheme is considered numeric when any scalar
//!    is. Multi-scalar case folding (`to_lowercase`) is applied per grapheme.
//! 3. **Insertion diff in `covers`.** Swift's `CollectionDifference` uses Myers'
//!    algorithm with its own tie-breaking. We derive insertion offsets from an
//!    LCS traceback; this can choose different equal-length edit scripts. The
//!    "more than two consecutive insertions" rejection is preserved; when the
//!    two scripts disagree the LCS choice is not guaranteed to be the more
//!    lenient one, but every rejection keeps both rows (conservative).
//! 4. **Spec example inconsistency.** `docs/specs/echo.md` §7.3 lists
//!    `我们讨论一下方案` / `我们讨论一下办法` as `Some(false)`. Under §2.3's
//!    literal algorithm the edit distance is 2 while the allowed budget for an
//!    8-grapheme `a` is `min(9, 8/8) = 1`, so the algorithm returns `None`.
//!    The one-character substitution `方案` / `方法` is the example that
//!    actually yields `Some(false)` and is covered by the tests.
//! 5. **Floating point.** The FFT and the stored frame features (`bands`,
//!    `flux`, `volume`) are `f32`, matching vDSP's single-precision FFT. FFT
//!    input is not normalised (rustfft's forward transform is unnormalised
//!    like vDSP), the Hann window denominator is 319 and the real input is
//!    zero-padded to 512 points. Power/band sums, `align`'s flux dot products,
//!    envelope sums and `corroborates` statistics are accumulated in `f64`
//!    (per §6.5) before being compared/cast to `f32`. The fixture measurements
//!    are documented in `tests/echo_fixture.rs`.
//! 6. **Speaker confirmation.** `Speaker.confirmed` is taken as the Windows
//!    equivalent of Mac `isConfirmedName` (the importer stores `confirmed =
//!    isConfirmedName`), with the placeholder-name guard (`^说话人\s*\d+$`,
//!    `待确认`) re-applied defensively. The Mac fallback
//!    `confirmedByUser ?? (voiceMatch == nil && voiceMatchDeclined != true)`
//!    cannot be reconstructed from `shengji_domain::Speaker`, so callers must
//!    populate `confirmed` using the import rules.
//! 7. **No cancellation token.** The Windows API has no `TranscriptionRun`
//!    handle. The caller runs this inside the post-meeting job's blocking stage
//!    and owns cancellation/transaction boundaries.
//! 8. **Safety caps.** `align_segment`/`corroborates_segment` reject spans or
//!    clips far outside the candidate limits (45 s segment, ±1.6 s search) to
//!    bound memory; no valid dedupe candidate is affected. PCM is read in
//!    bounded pages (at most ~1500–2400 frames, ≤ ~4.6 MB of PCM per track,
//!    streamed in 16-frame chunks) and 8 kHz corroboration blocks are read on
//!    demand; a two-hour track is never loaded wholly into memory.
//! 9. **`possible_echo` is not recomputed from scratch.** Like Mac 66, only
//!    `hidden_echo` is cleared at the start of a run. `possible_echo` set by an
//!    earlier run, or by the text pre-screen, survives except when a `keepMic`
//!    decision resets the microphone row.
//! 10. **PCM format precondition.** Raw PCM has no header, so this API cannot
//!     inspect `tracks.sample_rate` / `tracks.channels`; callers must only pass
//!     48 kHz mono s16le tracks (spec §6.6) and fail closed, i.e. skip dedupe,
//!     when the track metadata says otherwise.

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use shengji_domain::{codes, EchoExcerpt, Fault, Segment, Speaker, Track};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

// ---------------------------------------------------------------------------
// Public report and diagnostic types
// ---------------------------------------------------------------------------

/// Result of a [`dedupe_segments`] / [`dedupe_segments_with`] run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DedupeReport {
    /// Number of rows hidden by this run (`hidden_echo` was set to `true`).
    /// A single run never hides the same row twice.
    pub hidden: usize,
    /// Microphone candidates that passed the text, acoustic and corroboration
    /// gates and entered the second pass (Mac's "detected" count).
    pub candidates: usize,
    /// Number of rows whose `possible_echo` is `true` after the run (includes
    /// candidates rejected later, e.g. by voiceprint or protection gates).
    pub possible: usize,
}

/// Acoustic alignment result, mirroring Mac `TranscriptEcho.Match`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlignMatch {
    /// Delay of the meeting track relative to the microphone track, in
    /// seconds (positive means the meeting track is later). A 12 s fixture
    /// echo returns `-0.24`.
    pub delay: f64,
    /// The same delay in 20 ms frames.
    pub delay_frames: i64,
    /// Mean flux dot product at the best shift (Mac `peak`).
    pub peak: f32,
    /// Pearson correlation of the two `volume` envelopes (Mac `energy`).
    pub energy: f32,
    /// `false` when the excess-energy or 30-frame local-flux checks fail.
    pub consistent: bool,
    /// Microphone track is unclipped, `peak > 0.35`, and is cleaner than the
    /// meeting track by the Mac rule.
    pub cleaner_mic: bool,
    /// Mac 74 `exclusiveMic`: the microphone envelope is not a mixture of the
    /// playback and another local voice (shared envelope + adaptive residual).
    pub exclusive_mic: bool,
}

/// One temporary voiceprint clip `(track, start_frame, end_frame)` at 48 kHz.
/// Mirrors `Voiceprints.Clip`; frames are absolute 48 kHz sample frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EchoClip {
    pub track: Track,
    pub start_frame: i64,
    pub end_frame: i64,
}

/// Batch voiceprint extractor used by the second pass of
/// [`dedupe_segments_with`].
///
/// The extractor receives the deduplicated clip list and returns vectors keyed
/// by clip. Vectors are temporary: they are never registered or persisted.
/// Returning an error is treated like Mac's `try? ?? []` (no vectors), which
/// makes ambiguous candidates stay visible.
pub trait VoiceprintExtractor {
    fn extract(&self, clips: &[EchoClip]) -> Result<Vec<(EchoClip, Vec<f32>)>, Fault>;
}

// ---------------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------------

/// Removes dual-track echo duplicates from `segments` (Mac 66
/// `TranscriptEcho.removeDuplicates`).
///
/// * `speakers` supplies the confirmed names used by the Mac `ownName` /
///   `remoteNames` ownership rules.
/// * `mic_pcm` and `meeting_pcm` are raw 48 kHz mono s16le PCM files. They are
///   only read, never written or truncated.
///
/// Single-track input returns immediately without clearing old `hidden_echo`
/// flags. Otherwise old `hidden_echo` flags are cleared before the audio is
/// opened, matching the Mac order. Missing/unreadable audio, alignment failure
/// and `covers == None` only skip the current microphone row.
///
/// See the module docs for the voiceprint fallback: because no extractor is
/// supplied here, ambiguous candidates are conservatively kept visible.
pub fn dedupe_segments(
    segments: &mut [Segment],
    speakers: &[Speaker],
    mic_pcm: &Path,
    meeting_pcm: &Path,
) -> Result<DedupeReport, Fault> {
    dedupe_segments_with(segments, speakers, mic_pcm, meeting_pcm, None)
}

/// [`dedupe_segments`] with an optional voiceprint extractor for the Mac
/// second-pass cosine check.
///
/// When `voiceprints` is `Some`, clips are collected for ambiguous candidates
/// (`duration >= 2.1 s`, aligned start `>= 0`), extracted in one batch, and
/// compared with cosine floors `0.50` (`needs_voice`) / `0.33` (otherwise). A
/// missing or failed extraction leaves `needs_voice` candidates visible; any
/// other ambiguous candidate without two vectors is also kept visible (see the
/// module docs, difference 1).
pub fn dedupe_segments_with(
    segments: &mut [Segment],
    speakers: &[Speaker],
    mic_pcm: &Path,
    meeting_pcm: &Path,
    voiceprints: Option<&dyn VoiceprintExtractor>,
) -> Result<DedupeReport, Fault> {
    // `rows` is the entry snapshot; decisions read it while flags are written
    // only through `segments`, matching Mac's `rows` / `document.segments`.
    let rows: Vec<Segment> = segments.to_vec();

    let mut remote: Vec<usize> = (0..rows.len())
        .filter(|&i| rows[i].track == Track::Meeting)
        .collect();
    remote.sort_by_key(|&i| rows[i].start_ms);

    let mut mic: Vec<usize> = (0..rows.len())
        .filter(|&i| rows[i].track == Track::Microphone)
        .collect();
    mic.sort_by_key(|&i| rows[i].start_ms);

    // Mac 74: excerpt/paired are per-run derived state and are cleared before
    // any single-track or audio guard. An `echoReviewed` decision survives,
    // so its automatic hidden flag is not cleared below.
    for seg in segments.iter_mut() {
        seg.echo_excerpt = None;
        seg.paired_index = None;
    }

    // Single-track guard: return before clearing old flags (Mac 66 / T8).
    if remote.is_empty() || mic.is_empty() {
        return Ok(DedupeReport {
            hidden: 0,
            candidates: 0,
            possible: segments.iter().filter(|s| s.possible_echo).count(),
        });
    }

    // Clear only the automatic-hide flag; `possible_echo`, `restored`, reviewed
    // decisions and the manual layers are left alone (Mac 74: only rows whose
    // `echoReviewed != true` release the old echoDuplicate).
    for seg in segments.iter_mut() {
        if seg.hidden_echo && seg.echo_reviewed != Some(true) {
            seg.hidden_echo = false;
        }
    }

    // Mac: `let Some(audio) = EchoAudio::open(...) else { return Ok(()) }`.
    // Flags have already been cleared at this point.
    let Some(mut audio) = EchoAudio::open(mic_pcm, meeting_pcm) else {
        return Ok(DedupeReport {
            hidden: 0,
            candidates: 0,
            possible: segments.iter().filter(|s| s.possible_echo).count(),
        });
    };

    let named: HashSet<String> = speakers
        .iter()
        .filter(|s| is_confirmed_name(s))
        .map(|s| s.id.clone())
        .collect();

    let protected = |i: usize| -> bool { is_protected(&rows[i]) };

    let mut candidates: Vec<Candidate> = Vec::new();
    let mut cursor = 0usize;

    for i in mic {
        // Mac: finite start/end, start in [0, 172800), duration in [0.7, 45],
        // and the microphone row itself must not be protected.
        let s = &rows[i];
        let duration_ms = s.end_ms - s.start_ms;
        if !(s.start_ms >= 0
            && s.start_ms < MAX_CANDIDATE_START_MS
            && (MIN_SEGMENT_MS..=MAX_SEGMENT_MS).contains(&duration_ms)
            && !protected(i))
        {
            continue;
        }

        // Nearby meeting rows, sweeping a cursor because `mic` is sorted.
        while cursor < remote.len()
            && rows[remote[cursor]].end_ms < s.start_ms - NEARBY_WINDOW_MS
        {
            cursor += 1;
        }
        let mut nearby: Vec<usize> = Vec::new();
        for &r in &remote[cursor..] {
            if rows[r].start_ms < s.end_ms + NEARBY_WINDOW_MS {
                nearby.push(r);
            } else {
                break;
            }
        }
        if nearby.is_empty() {
            continue;
        }

        let Some(ev) = audio.align_at(s.start_ms, s.end_ms) else {
            continue;
        };
        // The aligned microphone window is `[s.start + delay, s.end + delay]`;
        // a delay of one frame is exactly 20 ms, so integer milliseconds are
        // exact here.
        let aligned_start_ms = s.start_ms + ev.delay_frames * FRAME_MS;
        let aligned_end_ms = s.end_ms + ev.delay_frames * FRAME_MS;

        // Hits overlap the aligned window by more than 0.12 s.
        let hits: Vec<usize> = nearby
            .into_iter()
            .filter(|&r| {
                rows[r].end_ms.min(aligned_end_ms) - rows[r].start_ms.max(aligned_start_ms)
                    > MIN_OVERLAP_MS
            })
            .collect();
        let (Some(&first), Some(&last)) = (hits.first(), hits.last()) else {
            continue;
        };
        // First hit may not start later than aligned start + 0.48 s, last hit
        // may not end earlier than aligned end - 0.48 s.
        if rows[first].start_ms > aligned_start_ms + EDGE_TOLERANCE_MS
            || rows[last].end_ms < aligned_end_ms - EDGE_TOLERANCE_MS
        {
            continue;
        }
        // Protected meeting rows reject the whole candidate. Note `restored`
        // is intentionally not part of this check (Mac only blocks keepMic on a
        // restored first hit via `protected(first)`).
        if hits.iter().any(|&r| blocks_remote_hit(&rows[r])) {
            continue;
        }
        // No gap larger than 0.65 s between consecutive hit rows.
        if hits
            .windows(2)
            .any(|w| rows[w[1]].start_ms - rows[w[0]].end_ms > MAX_HIT_GAP_MS)
        {
            continue;
        }

        let text = words(&s.raw);
        let mut other_text = String::new();
        for &r in &hits {
            other_text.push_str(&rows[r].raw);
        }
        let other = words(&other_text);

        let own_name: Option<&str> = s
            .speaker_id
            .as_deref()
            .filter(|id| named.contains(*id));
        let remote_names: HashSet<String> = hits
            .iter()
            .filter_map(|&r| rows[r].speaker_id.clone())
            .filter(|id| named.contains(id))
            .collect();
        let same_singleton = |names: &HashSet<String>| -> bool {
            own_name.is_some_and(|n| names.len() == 1 && names.contains(n))
        };
        if own_name.is_some() && !remote_names.is_empty() && !same_singleton(&remote_names) {
            continue;
        }
        if remote_names.len() > 1 {
            continue;
        }

        let Some(exact) = covers_words(&text, &other) else {
            continue;
        };
        // Text cover succeeded: mark suspected echo before the acoustic gates,
        // so candidates rejected below keep `possible_echo = true`.
        segments[i].possible_echo = true;

        let short = duration_ms < SHORT_DURATION_MS || text.len() < 5;
        if short && !exact {
            continue;
        }
        let clear = ev.consistent
            && ev.peak >= if short { 0.30 } else if exact { 0.20 } else { 0.27 }
            && ev.energy >= if short { 0.56 } else if exact { 0.42 } else { 0.58 };
        if !clear {
            // Only exact long sentences may fall back to waveform
            // corroboration.
            let corroborated = exact
                && text.len() >= 5
                && ev.energy > 0.32
                && audio.corroborates_at(s.start_ms, s.end_ms, ev.delay);
            if !corroborated {
                continue;
            }
        }

        let single = hits.len() == 1
            && text == other
            && (rows[first].start_ms - aligned_start_ms).abs() <= SINGLE_EDGE_MS
            && (rows[last].end_ms - aligned_end_ms).abs() <= SINGLE_EDGE_MS;
        let same_line = hits.len() == 1
            && text == other
            && (rows[first].start_ms - aligned_start_ms).abs() <= SAME_LINE_EDGE_MS
            && (rows[last].end_ms - aligned_end_ms).abs() <= SAME_LINE_EDGE_MS;
        let keep_mic = !protected(first)
            && remote_names.is_empty()
            && ((single && ev.cleaner_mic) || (same_line && own_name.is_some()));
        // Confirmed local speaker without a matching remote name: only keepMic
        // may hide the meeting row; otherwise do not hide anything.
        if own_name.is_some() && !keep_mic && !same_singleton(&remote_names) {
            continue;
        }
        // Mac 74: matching words or a strong return path cannot rule out local
        // speech on top of playback. Reject ambiguous microphone mixtures; the
        // energy floor is separate from the lower `clear` fallback above.
        if !ev.exclusive_mic || ev.energy < 0.60 {
            continue;
        }

        let ambiguous = clear
            && ((!exact && ev.peak < 0.38) || ev.peak < 0.26 || ev.energy < 0.55);

        let mut clips: Vec<EchoClip> = Vec::new();
        if ambiguous && duration_ms >= VOICEPRINT_MIN_DURATION_MS && aligned_start_ms >= 0 {
            // duration = min(dur - 0.08, 5.0), centred in the segment; mic uses
            // s.start + offset, meeting uses aligned start + offset.
            let dur_sec = duration_ms as f64 / 1000.0;
            let duration = (dur_sec - 0.08).min(5.0);
            let offset = (dur_sec - duration) / 2.0;
            let mic_base = s.start_ms as f64 / 1000.0;
            let remote_base = aligned_start_ms as f64 / 1000.0;
            for track in [Track::Microphone, Track::Meeting] {
                let base = if track == Track::Microphone {
                    mic_base
                } else {
                    remote_base
                };
                let start_frame = ((base + offset) * VOICEPRINT_RATE) as i64;
                let end_frame = start_frame + (duration * VOICEPRINT_RATE) as i64;
                clips.push(EchoClip {
                    track,
                    start_frame,
                    end_frame,
                });
            }
        }
        let needs_voice = !exact && ev.peak < 0.31;

        candidates.push(Candidate {
            mic: i,
            remote: hits,
            hide: if keep_mic { first } else { i },
            clips,
            needs_voice,
            ambiguous,
        });
    }

    let candidate_count = candidates.len();

    // ---- Second pass: temporary voiceprints for ambiguous candidates. ----
    let mut unique: Vec<EchoClip> = candidates
        .iter()
        .flat_map(|c| c.clips.iter().copied())
        .collect();
    unique.sort();
    unique.dedup();
    let mut vectors: HashMap<EchoClip, Vec<f32>> = HashMap::new();
    if let Some(extractor) = voiceprints {
        if !unique.is_empty() {
            // Mac: `voiceprint_extract(...).unwrap_or_default()`; extraction
            // failure is not fatal.
            if let Ok(samples) = extractor.extract(&unique) {
                for (clip, vector) in samples {
                    vectors.insert(clip, vector);
                }
            }
        }
    }

    let mut keep: HashSet<usize> = HashSet::new();
    for item in candidates {
        let pair: Vec<&Vec<f32>> = item
            .clips
            .iter()
            .filter_map(|clip| vectors.get(clip))
            .collect();
        let voice_floor = if item.needs_voice { 0.50 } else { 0.33 };
        if pair.len() == 2 {
            if cosine_similarity(pair[0], pair[1]) < voice_floor {
                continue;
            }
        } else if item.needs_voice || item.ambiguous {
            // Mac would only skip `needs_voice` when extraction failed; we
            // conservatively keep any ambiguous candidate without two vectors
            // (module docs, difference 1).
            continue;
        }

        if keep.contains(&item.hide)
            || item
                .remote
                .iter()
                .any(|&r| is_hidden_echo(&segments[r]))
        {
            continue;
        }
        if item.hide == item.mic {
            // Hiding the microphone row: all hit meeting rows become reserved
            // sources and must not be hidden by a later candidate.
            keep.extend(item.remote.iter().copied());
        } else {
            // Hiding the meeting row(s): keep the mic row and clear its
            // suspected flag.
            keep.insert(item.mic);
            segments[item.mic].possible_echo = false;
        }
        segments[item.hide].possible_echo = true;
        segments[item.hide].hidden_echo = true;
    }

    // Mac 74 compressSharedWords: Qwen word timings can fold only a verified
    // edge of a visible meeting row. Wordless/local transcripts never get a
    // cut here (their excerpt arrays are empty).
    apply_repeated_speech_auto(&rows, segments, speakers, &keep, mic_pcm, meeting_pcm);
    compress_shared_words(&rows, segments, speakers, &keep, mic_pcm, meeting_pcm);

    Ok(DedupeReport {
        hidden: segments.iter().filter(|s| s.hidden_echo).count(),
        candidates: candidate_count,
        possible: segments.iter().filter(|s| s.possible_echo).count(),
    })
}

/// Groups visible transcript rows into paragraphs / speaker turns using the
/// `TranscriptParagraph` merge rule (build 59, unchanged in 66).
///
/// Rows for which [`is_hidden_echo`] is true are skipped: they do not appear in
/// any group and do not start a new turn (Mac `.all`/`.highlights` behaviour).
/// The returned vectors contain indices into `segments` in input order.
///
/// A row joins the current group only when all of the following hold:
///
/// * it does not start a turn (`startsTurn == false`),
/// * its `speaker_id` is `Some` and equals the previous sentence's id,
/// * `start_ms - previous.end_ms < 12_000` (strictly less; overlapping rows and
///   cross-track rows are allowed),
/// * accumulated grapheme count + this row's `display` grapheme count `<= 300`
///   (the accumulated count includes any ASCII join space, so the resulting
///   paragraph may reach 301 before the next check),
/// * the previous `display` does not end with `\n` and this `display` does not
///   start with `\n`.
///
/// `.echoes` (one hidden echo per paragraph) and `.track` (hidden rows join
/// normally) need different visibility handling and are the caller's
/// responsibility.
pub fn paragraph_groups(segments: &[Segment]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut displayed_speaker: Option<String> = None;
    let mut last_in_group: Option<usize> = None;
    let mut accumulated = String::new();
    let mut accumulated_len = 0usize;

    for (i, seg) in segments.iter().enumerate() {
        if is_hidden_echo(seg) {
            // Hidden echo rows neither join nor break/reset the current turn.
            continue;
        }

        // TranscriptTurnHeaders.startsTurn: any visible row whose speaker
        // differs from the displayed speaker resets the turn first; nil
        // speaker rows therefore each start a new turn.
        if seg.speaker_id != displayed_speaker {
            displayed_speaker = None;
        }
        let starts_turn = displayed_speaker.is_none();
        displayed_speaker = seg.speaker_id.clone();

        let incoming_len = grapheme_count(&seg.display);
        let join = if starts_turn {
            false
        } else if let Some(last_idx) = last_in_group {
            let last = &segments[last_idx];
            last.speaker_id.is_some()
                && last.speaker_id == seg.speaker_id
                && seg.start_ms - last.end_ms < PARAGRAPH_MAX_GAP_MS
                && accumulated_len + incoming_len <= PARAGRAPH_MAX_CHARS
                && !last.display.ends_with('\n')
                && !seg.display.starts_with('\n')
        } else {
            false
        };

        if join {
            if join_needs_space(&accumulated, &seg.display) {
                accumulated.push(' ');
                accumulated_len += 1;
            }
            accumulated.push_str(&seg.display);
            accumulated_len += incoming_len;
            if let Some(group) = groups.last_mut() {
                group.push(i);
            }
        } else {
            groups.push(vec![i]);
            accumulated.clear();
            accumulated.push_str(&seg.display);
            accumulated_len = incoming_len;
        }
        last_in_group = Some(i);
    }

    groups
}

/// Mac 66 `isHiddenEcho` / SQL `display_segments.hidden`:
/// `hidden_echo && !restored && !needs_review && manual_text.is_none() &&
/// !speaker_override`.
///
/// `possible_echo` alone never hides a row.
pub fn is_hidden_echo(segment: &Segment) -> bool {
    segment.hidden_echo
        && !segment.restored
        && !segment.needs_review
        && segment.manual_text.is_none()
        && !segment.speaker_override
}

/// Mac `TranscriptEcho.covers` over the normalised word streams.
///
/// Returns `Some(true)` for an exact match or an exact contiguous substring
/// (with optional leading/trailing context in `other`), `Some(false)` for an
/// approximate match that passes the edit budget, `critical` sequence check and
/// at most two consecutive insertions, and `None` when the rows must not be
/// merged. Inputs are lower-cased and filtered to letters/numbers first, so
/// punctuation and whitespace are ignored.
///
/// The budget is `min(9, floor(len(a) / 8))` where `a = words(text)` and
/// `b = words(other)`; lengths are grapheme counts. See the module docs for the
/// LCS approximation of Swift's insertion diff.
pub fn covers(text: &str, other: &str) -> Option<bool> {
    let a = words(text);
    let b = words(other);
    covers_words(&a, &b)
}

/// Runs the Mac `EchoAudio.align` engine for the segment `[start_ms, end_ms]`
/// on the given raw PCM files. Returns `Ok(None)` for a normal alignment
/// rejection (short file, too-short window, low flux) and `Err` only when the
/// PCM cannot be opened.
/// A Mac 74 `TrackReview`: a visible pair of rows that sound like the same
/// passage. `keep_mic` mirrors 74's direction; the UI only uses it to label
/// which row would remain if the user folds the pair.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackReview {
    pub id: usize,
    pub remote: usize,
    pub delay: f64,
    pub keep_mic: bool,
}

fn reviewable_tracks(
    rows: &[Segment],
    speakers: &[Speaker],
    a: usize,
    b: usize,
    keep_mic: bool,
) -> bool {
    if a >= rows.len() || b >= rows.len() {
        return false;
    }
    let (x, y) = (&rows[a], &rows[b]);
    if x.track != Track::Microphone
        || y.track != Track::Meeting
        || x.hidden_echo
        || y.hidden_echo
        || x.protects_review()
        || y.protects_review()
        || x.reviews.as_ref().is_some_and(|r| !r.is_empty())
        || y.reviews.as_ref().is_some_and(|r| !r.is_empty())
        || x.display != x.raw
        || y.display != y.raw
    {
        return false;
    }
    let confirmed: HashSet<&str> = speakers
        .iter()
        .filter(|s| is_confirmed_name(s) || s.r#match.as_deref() == Some("automatic"))
        .map(|s| s.id.as_str())
        .collect();
    let hidden = if keep_mic { y } else { x };
    if let Some(id) = hidden.speaker_id.as_deref() {
        if confirmed.contains(id) && x.speaker_id != y.speaker_id {
            return false;
        }
    }
    true
}

/// Mac 74 `TranscriptEcho.reviewPairs`: candidate path (samePassage +
/// reviewDelay) plus `repeatedSpeech(forReview:)` from Qwen word timings.
pub fn review_pairs(
    rows: &[Segment],
    speakers: &[Speaker],
    mic_pcm: &Path,
    meeting_pcm: &Path,
) -> Result<Vec<TrackReview>, Fault> {
    let remotes: Vec<usize> = (0..rows.len())
        .filter(|&i| rows[i].track == Track::Meeting && !rows[i].hidden_echo)
        .collect();
    if remotes.is_empty() || !rows.iter().any(|s| s.track == Track::Microphone) {
        return Ok(Vec::new());
    }
    let mut audio = open_audio_or_fault(mic_pcm, meeting_pcm)
        .map_err(|_| Fault::new(codes::ASSET_MISSING, "无法读取两条录音音轨。"))?;
    let mut out = Vec::new();
    for i in 0..rows.len() {
        if rows[i].track != Track::Microphone || rows[i].hidden_echo {
            continue;
        }
        let matches: Vec<usize> = remotes
            .iter()
            .copied()
            .filter(|&k| {
                (rows[k].start_ms - rows[i].start_ms).abs() <= 1600
                    && same_passage(&rows[i], &rows[k])
                    && reviewable_tracks(rows, speakers, i, k, false)
            })
            .collect();
        if matches.len() != 1 {
            continue;
        }
        let k = matches[0];
        if let Some(delay) =
            audio.review_delay_at(rows[i].start_ms, rows[i].end_ms, rows[k].start_ms)
        {
            out.push(TrackReview {
                id: i,
                remote: k,
                delay,
                keep_mic: false,
            });
        }
    }
    // Mac 74 `repeatedSpeech(forReview: true)`: a local utterance that later
    // returns through the meeting track. These are review candidates only;
    // automatic folding additionally needs `bidirectionalSupport` and
    // `noIndependentPeaks` plus two nearby corroborating pairs, which are not
    // in this Windows slice yet.
    if let Some(dir) = mic_pcm.parent() {
        let mic_words = track_qwen_words(dir, "microphone");
        let remote_words = track_qwen_words(dir, "meeting");
        if !mic_words.is_empty() && !remote_words.is_empty() {
            for i in 0..rows.len() {
                let a = &rows[i];
                if a.track != Track::Microphone
                    || a.hidden_echo
                    || a.protects_review()
                    || a.shared_edge.is_some()
                    || a.display != a.raw
                    || !(0..=172_800_000).contains(&a.start_ms)
                    || !(2_000..=24_000).contains(&(a.end_ms - a.start_ms))
                {
                    continue;
                }
                let text = words(&a.raw);
                if text.len() < 10 {
                    continue;
                }
                let Some(mic_sentence) = mic_words.get(&a.start_ms) else {
                    continue;
                };
                if tokens_for(a, mic_sentence).is_empty() {
                    continue;
                }
                let candidates: Vec<usize> = remotes
                    .iter()
                    .copied()
                    .filter(|&j| {
                        let b = &rows[j];
                        b.start_ms >= a.start_ms - 1600
                            && b.start_ms <= a.start_ms + 1600
                            && !b.protects_review()
                            && b.shared_edge.is_none()
                            && b.hidden_echo == false
                            && b.display == b.raw
                            && (b.end_ms - b.start_ms - (a.end_ms - a.start_ms)).abs() <= 250
                            && words(&b.raw) == text
                    })
                    .collect();
                if candidates.len() != 1 {
                    continue;
                }
                let j = candidates[0];
                let b = &rows[j];
                let Some(remote_sentence) = remote_words.get(&b.start_ms) else {
                    continue;
                };
                if tokens_for(b, remote_sentence).is_empty() {
                    continue;
                }
                let Some(ev) = audio.align_at(a.start_ms, a.end_ms) else {
                    continue;
                };
                if ev.peak < 0.32
                    || ev.energy < 0.78
                    || !(0.24..=1.5).contains(&ev.delay.abs())
                    || (a.start_ms as f64 + ev.delay * 1000.0 - b.start_ms as f64).abs() > 200.0
                    || (a.end_ms as f64 + ev.delay * 1000.0 - b.end_ms as f64).abs() > 200.0
                {
                    continue;
                }
                let keep_mic = ev.delay > 0.0;
                if !same_passage(a, b) || !reviewable_tracks(rows, speakers, i, j, keep_mic) {
                    continue;
                }
                let u = qwen_ticks(mic_sentence);
                let v = qwen_ticks(remote_sentence);
                if u.len() != text.len() || v.len() != u.len() {
                    continue;
                }
                let mut errors: Vec<f64> = u
                    .iter()
                    .zip(v.iter())
                    .map(|(x, y)| (x + ev.delay - y).abs())
                    .collect();
                errors.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                if errors[errors.len() * 9 / 10] > 0.08 || *errors.last().unwrap_or(&1.0) > 0.18 {
                    continue;
                }
                // Mac replaces an earlier samePassage candidate with the
                // repeatedSpeech candidate (including its keepMic direction).
                out.retain(|p| p.id != i);
                out.push(TrackReview {
                    id: i,
                    remote: j,
                    delay: ev.delay,
                    keep_mic,
                });
            }
        }
    }
    out.sort_by_key(|p| p.id);
    let mut counts: HashMap<usize, usize> = HashMap::new();
    for p in &out {
        *counts.entry(p.remote).or_default() += 1;
    }
    out.retain(|p| counts.get(&p.remote).copied().unwrap_or(0) == 1);
    Ok(out)
}

// ---------------------------------------------------------------------------
// Mac 74 compressSharedWords / EchoExcerpt (Qwen word timing path)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct TimedWord {
    begin_ms: f64,
    end_ms: f64,
    text: String,
    punctuation: Option<String>,
}

#[derive(Clone, Debug)]
struct QwenToken {
    text: String,
    a: f64,
    b: f64,
    /// UTF-16 code-unit offsets into the owning segment's raw text.
    lo: usize,
    hi: usize,
}

fn parse_qwen_word_map(value: &serde_json::Value) -> HashMap<i64, Vec<TimedWord>> {
    let mut map = HashMap::new();
    let Some(transcripts) = value.get("transcripts").and_then(|v| v.as_array()) else {
        return map;
    };
    for transcript in transcripts {
        let Some(sentences) = transcript.get("sentences").and_then(|v| v.as_array()) else {
            continue;
        };
        for sentence in sentences {
            let begin = sentence
                .get("begin_time")
                .and_then(|v| v.as_f64())
                .unwrap_or(-1.0);
            if !(0.0..=172_800_000.0).contains(&begin) {
                continue;
            }
            let words: Vec<TimedWord> = sentence
                .get("words")
                .and_then(|v| v.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|w| {
                            Some(TimedWord {
                                begin_ms: w.get("begin_time")?.as_f64()?,
                                end_ms: w.get("end_time")?.as_f64()?,
                                text: w.get("text")?.as_str()?.to_string(),
                                punctuation: w
                                    .get("punctuation")
                                    .and_then(|v| v.as_str())
                                    .map(str::to_string),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            map.insert(begin.round() as i64, words);
        }
    }
    map
}

fn track_qwen_words(meeting_dir: &Path, track: &str) -> HashMap<i64, Vec<TimedWord>> {
    let Ok(raw) = std::fs::read(meeting_dir.join("Qwen原始转写").join(format!("{track}.json")))
    else {
        return HashMap::new();
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&raw) else {
        return HashMap::new();
    };
    parse_qwen_word_map(&value)
}

fn qwen_ticks(words: &[TimedWord]) -> Vec<f64> {
    words
        .iter()
        .flat_map(|w| {
            let n = words_of_text(&w.text).len();
            std::iter::repeat(w.begin_ms / 1000.0).take(n)
        })
        .collect()
}

fn words_of_text(text: &str) -> Vec<String> {
    words(text)
}

fn tokens_for(segment: &Segment, raw: &[TimedWord]) -> Vec<QwenToken> {
    if raw.is_empty() || raw.len() > 180 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut joined = String::new();
    let mut last_end = -1.0f64;
    for w in raw {
        let a = w.begin_ms / 1000.0;
        let b = w.end_ms / 1000.0;
        if !a.is_finite()
            || !b.is_finite()
            || a < segment.start_ms as f64 / 1000.0 - 0.02
            || b > segment.end_ms as f64 / 1000.0 + 0.02
            || b <= a
            || a < last_end
        {
            return Vec::new();
        }
        last_end = b;
        let lo = joined.encode_utf16().count();
        joined.push_str(&w.text);
        let hi = joined.encode_utf16().count();
        out.push(QwenToken {
            text: w.text.clone(),
            a,
            b,
            lo,
            hi,
        });
        if let Some(p) = &w.punctuation {
            joined.push_str(p);
        }
    }
    if joined != segment.raw {
        return Vec::new();
    }
    out
}

fn utf16_slice(text: &str, start: usize, end: usize) -> Option<String> {
    let units: Vec<u16> = text.encode_utf16().collect();
    if start > end || end > units.len() {
        return None;
    }
    String::from_utf16(&units[start..end]).ok()
}

/// Find a verified prefix or suffix of the *meeting* row whose tokens also
/// appear in the aligned microphone row. This is the 74 `excerpt` edge rule
/// without the spectral `localSupport` mask: callers additionally require
/// `exclusiveMic`, strong energy/peak and exact Qwen word timings. At least
/// one third of the sentence stays as reading context.
fn excerpt_for_pair(
    rows: &[Segment],
    i: usize,
    j: usize,
    x: &[QwenToken],
    y: &[QwenToken],
    lag: f64,
    safe: &[bool],
) -> Option<(usize, usize)> {
    if x.is_empty() || y.is_empty() || safe.is_empty() {
        return None;
    }
    let left = &rows[i];
    let right = &rows[j];
    let raw_len = right.raw.encode_utf16().count();
    let total_words = words(&right.raw).len();
    let base = left.start_ms as f64 / 1000.0 * FRAME_RATE;
    let mut best: Option<(usize, usize, usize)> = None;
    for jj in 0..y.len() {
        let t = &y[jj];
        let options: Vec<usize> = x
            .iter()
            .enumerate()
            .filter(|(_, p)| p.text == t.text && (p.a + lag - t.a).abs() <= 0.11)
            .map(|(idx, _)| idx)
            .collect();
        if options.len() != 1 {
            continue;
        }
        let ii = options[0];
        let max_n = (x.len() - ii).min(y.len() - jj);
        for n in 0..max_n {
            let p = &x[ii + n];
            let q = &y[jj + n];
            if p.text.is_empty()
                || p.text != q.text
                || (p.a + lag - q.a).abs() > 0.11
                || (p.b + lag - q.b).abs() > 0.11
            {
                break;
            }
            if t.a - lag < left.start_ms as f64 / 1000.0 - 0.04
                || q.b - lag > left.end_ms as f64 / 1000.0 + 0.04
            {
                continue;
            }
            // Mac 74 localSupport mask: the frame range spanned by this
            // candidate edge must contain no rejected frame.
            let a = ((x[ii].a.min(t.a - lag) * FRAME_RATE - base).max(0.0)) as usize;
            let b = (((p.b.max(q.b - lag)) * FRAME_RATE - base).ceil().max(0.0) as usize).min(safe.len());
            if a >= b || b <= a || safe[a..b].iter().any(|&ok| !ok) {
                break;
            }
            if b - a < 36 {
                continue;
            }
            if q.b - t.a < 0.72 {
                continue;
            }
            let (span_start, span_end) = (t.lo, q.hi);
            let is_prefix = span_start == 0;
            let is_suffix = utf16_slice(&right.raw, span_end, raw_len)
                .is_some_and(|rest| words(&rest).is_empty());
            if !is_prefix && !is_suffix {
                continue;
            }
            let Some(literal) = utf16_slice(&right.raw, span_start, span_end) else {
                continue;
            };
            let letters = words(&literal).len();
            if letters < 4 || total_words.saturating_sub(letters) < 3 {
                continue;
            }
            if left.raw.matches(&literal).count() != 1 || right.raw.matches(&literal).count() != 1 {
                continue;
            }
            if !left.raw.contains(&literal) {
                continue;
            }
            let better = best.is_none_or(|(bs, be, _)| span_end - span_start > be - bs);
            if better {
                best = Some((span_start, span_end, letters));
            }
        }
    }
    let (start, end, letters) = best?;
    if letters * 3 > total_words * 2 {
        return None;
    }
    Some((start, end))
}

/// Mac 74 `compressSharedWords` (Windows first slice): Qwen word timings +
/// aligned acoustic echo + exact shared edge. Flags are never changed here;
/// only `echo_excerpt` is attached to the visible meeting row.
fn compress_shared_words(
    _rows: &[Segment],
    segments: &mut [Segment],
    speakers: &[Speaker],
    kept: &HashSet<usize>,
    mic_pcm: &Path,
    meeting_pcm: &Path,
) {
    // Mac reads `document.segments` after the main fold pass: a row that was
    // just auto-hidden is no longer eligible for a second, partial fold.
    let rows = segments.to_vec();
    let Some(dir) = mic_pcm.parent() else { return };
    let mic_words = track_qwen_words(dir, "microphone");
    let remote_words = track_qwen_words(dir, "meeting");
    if mic_words.is_empty() || remote_words.is_empty() {
        return;
    }
    let eligible = |s: &Segment| {
        !s.protects_review()
            && !s.hidden_echo
            && s.paired_index.is_none()
            && s.shared_edge.is_none()
            && s.display == s.raw
            && s.reviews.as_ref().is_none_or(|r| r.is_empty())
            && (0..=172_800_000).contains(&s.start_ms)
            && (1_600..=24_000).contains(&(s.end_ms - s.start_ms))
    };
    let fixed: HashSet<&str> = speakers
        .iter()
        .filter(|s| is_confirmed_name(s) || s.r#match.as_deref() == Some("automatic"))
        .map(|s| s.id.as_str())
        .collect();
    let remote_idx: Vec<usize> = (0..rows.len())
        .filter(|&i| {
            rows[i].track == Track::Meeting
                && eligible(&rows[i])
                && !kept.contains(&i)
                && !rows[i]
                    .speaker_id
                    .as_deref()
                    .is_some_and(|sid| fixed.contains(sid))
        })
        .collect();
    if remote_idx.is_empty() {
        return;
    }
    let Some(mut audio) = EchoAudio::open(mic_pcm, meeting_pcm) else {
        return;
    };
    let mut pairs: Vec<(usize, usize, f64, bool)> = Vec::new();
    for i in 0..rows.len() {
        let a = &rows[i];
        if a.track != Track::Microphone || !eligible(a) {
            continue;
        }
        let Some(mic_sentence) = mic_words.get(&a.start_ms) else {
            continue;
        };
        if tokens_for(a, mic_sentence).is_empty() {
            continue;
        }
        let hits: Vec<usize> = remote_idx
            .iter()
            .copied()
            .filter(|&j| {
                let b = &rows[j];
                (b.start_ms - a.start_ms).abs() <= 1600
                    && ((b.end_ms - b.start_ms) - (a.end_ms - a.start_ms)).abs() <= 550
                    && compatible_text(&a.raw, &b.raw)
            })
            .collect();
        if hits.len() != 1 {
            continue;
        }
        let j = hits[0];
        let Some(ev) = audio.align_at(a.start_ms, a.end_ms) else {
            continue;
        };
        if !(0.24..=1.5).contains(&ev.delay.abs())
            || ev.energy < 0.71
            || ev.peak < 0.25
            || !ev.exclusive_mic
        {
            continue;
        }
        let (start, end) = (
            a.start_ms as f64 + ev.delay * 1000.0,
            a.end_ms as f64 + ev.delay * 1000.0,
        );
        if (start - rows[j].start_ms as f64).abs() > 320.0
            || (end - rows[j].end_ms as f64).abs() > 320.0
        {
            continue;
        }
        // A competing visible row on either track makes an edge cut unsafe.
        let overlapping = rows.iter().enumerate().any(|(k, c)| {
            if k == i || k == j {
                return false;
            }
            let (s, e) = (rows[i].start_ms, rows[i].end_ms);
            let (rs, re) = (rows[j].start_ms, rows[j].end_ms);
            if c.track == Track::Microphone {
                c.end_ms.min(e) - c.start_ms.max(s) > 40
            } else if c.track == Track::Meeting {
                c.end_ms.min(re) - c.start_ms.max(rs) > 40
            } else {
                false
            }
        });
        if overlapping {
            continue;
        }
        let exact = words(&a.raw) == words(&rows[j].raw);
        let anchor = (exact && ev.energy >= 0.80 && ev.peak >= 0.32)
            || (words(&a.raw).len() >= 14 && ev.energy >= 0.86 && ev.peak >= 0.37);
        pairs.push((i, j, ev.delay, anchor));
    }
    let all_pairs = pairs.clone();
    pairs.retain(|pair| echo_consensus(*pair, &all_pairs, &rows));
    for (i, j, lag, _) in pairs {
        let Some(safe) = audio.local_support(rows[i].start_ms, rows[i].end_ms, lag) else {
            continue;
        };
        let Some(mw) = mic_words.get(&rows[i].start_ms) else {
            continue;
        };
        let Some(rw) = remote_words.get(&rows[j].start_ms) else {
            continue;
        };
        let x = tokens_for(&rows[i], mw);
        let y = tokens_for(&rows[j], rw);
        if let Some((start, end)) = excerpt_for_pair(&rows, i, j, &x, &y, lag, &safe) {
            segments[j].echo_excerpt = Some(EchoExcerpt {
                original: i,
                start,
                end,
                source_time_ms: rows[i].start_ms,
            });
        }
    }
}

/// Mac 74 `TranscriptEcho.consensus`: the tested event must not vote for
/// itself; at least two other distinct, anchored, same-direction pairs 2–120s
/// away must agree after median/MAD tolerance (≤0.16s, floor 0.08s).
fn echo_consensus(
    item: (usize, usize, f64, bool),
    all: &[(usize, usize, f64, bool)],
    rows: &[Segment],
) -> bool {
    let at = rows[item.0].start_ms;
    let mut used: HashSet<Vec<String>> = HashSet::new();
    used.insert(words(&rows[item.0].raw));
    let mut near: Vec<&(usize, usize, f64, bool)> = all
        .iter()
        .filter(|p| {
            if !p.3 || p.1 == item.1 || p.2 * item.2 <= 0.0 {
                return false;
            }
            let dt = (rows[p.0].start_ms - at).unsigned_abs();
            (2_000..=120_000).contains(&dt)
        })
        .collect();
    near.sort_by_key(|p| (rows[p.0].start_ms - at).unsigned_abs());
    let mut lags: Vec<f64> = Vec::new();
    for p in near {
        if used.insert(words(&rows[p.0].raw)) {
            lags.push(p.2);
            if lags.len() == 7 {
                break;
            }
        }
    }
    if lags.len() < 2 {
        return false;
    }
    lags.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = (lags[(lags.len() - 1) / 2] + lags[lags.len() / 2]) / 2.0;
    let mut deviations: Vec<f64> = lags.iter().map(|l| (l - median).abs()).collect();
    deviations.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mad = deviations[deviations.len() / 2];
    let tolerance = 0.16f64.min((2.5 * mad).max(0.08));
    (item.2 - median).abs() <= tolerance
        && lags.iter().filter(|l| (*l - item.2).abs() <= tolerance).count() >= 2
}

/// Mac 74 `repeatedSpeech` automatic branch (after the main echo fold and
/// before `compressSharedWords`). A local utterance that returns through the
/// meeting track is folded only when strict evidence and at least two nearby,
/// distinct, same-direction events corroborate the delay. The earlier row
/// keeps both playback targets via `paired_index`; the later row is restorable.
fn apply_repeated_speech_auto(
    rows: &[Segment],
    segments: &mut [Segment],
    speakers: &[Speaker],
    keep: &HashSet<usize>,
    mic_pcm: &Path,
    meeting_pcm: &Path,
) {
    let Some(dir) = mic_pcm.parent() else { return };
    let mic_words = track_qwen_words(dir, "microphone");
    let remote_words = track_qwen_words(dir, "meeting");
    if mic_words.is_empty() || remote_words.is_empty() {
        return;
    }
    let Some(mut audio) = EchoAudio::open(mic_pcm, meeting_pcm) else {
        return;
    };
    let remote_indices: Vec<usize> = (0..rows.len())
        .filter(|&i| rows[i].track == Track::Meeting)
        .collect();
    let mut matches: Vec<(usize, usize, f64, bool)> = Vec::new();
    for i in 0..rows.len() {
        let a = &rows[i];
        if a.track != Track::Microphone
            || a.protects_review()
            || a.shared_edge.is_some()
            || a.display != a.raw
            || !(0..=172_800_000).contains(&a.start_ms)
            || !(2_000..=24_000).contains(&(a.end_ms - a.start_ms))
        {
            continue;
        }
        let text = words(&a.raw);
        if text.len() < 10 {
            continue;
        }
        let Some(mic_sentence) = mic_words.get(&a.start_ms) else {
            continue;
        };
        if tokens_for(a, mic_sentence).is_empty() {
            continue;
        }
        let candidates: Vec<usize> = remote_indices
            .iter()
            .copied()
            .filter(|&j| {
                let b = &rows[j];
                (b.start_ms - a.start_ms).abs() <= 1600
                    && !b.protects_review()
                    && b.shared_edge.is_none()
                    && b.display == b.raw
                    && ((b.end_ms - b.start_ms) - (a.end_ms - a.start_ms)).abs() <= 250
                    && words(&b.raw) == text
            })
            .collect();
        if candidates.len() != 1 {
            continue;
        }
        let j = candidates[0];
        let b = &rows[j];
        let Some(remote_sentence) = remote_words.get(&b.start_ms) else {
            continue;
        };
        if tokens_for(b, remote_sentence).is_empty() {
            continue;
        }
        let Some(ev) = audio.align_at(a.start_ms, a.end_ms) else {
            continue;
        };
        if ev.peak < 0.32
            || ev.energy < 0.78
            || !(0.24..=1.5).contains(&ev.delay.abs())
            || (a.start_ms as f64 + ev.delay * 1000.0 - b.start_ms as f64).abs() > 200.0
            || (a.end_ms as f64 + ev.delay * 1000.0 - b.end_ms as f64).abs() > 200.0
        {
            continue;
        }
        let u = qwen_ticks(mic_sentence);
        let v = qwen_ticks(remote_sentence);
        if u.len() != text.len() || v.len() != u.len() {
            continue;
        }
        let mut errors: Vec<f64> = u
            .iter()
            .zip(v.iter())
            .map(|(x, y)| (x + ev.delay - y).abs())
            .collect();
        errors.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        if errors[errors.len() * 9 / 10] > 0.08 || *errors.last().unwrap_or(&1.0) > 0.18 {
            continue;
        }
        let competing = rows.iter().enumerate().any(|(k, c)| {
            if k == i || k == j {
                return false;
            }
            let (s, e) = if c.track == Track::Microphone {
                (a.start_ms, a.end_ms)
            } else if c.track == Track::Meeting {
                (b.start_ms, b.end_ms)
            } else {
                return false;
            };
            c.end_ms.min(e) - c.start_ms.max(s) > 40
        });
        let strict = !competing
            && ev.energy >= 0.85
            && ev.peak >= 0.35
            && audio.bidirectional_support(a.start_ms, a.end_ms, ev.delay)
            && audio.no_independent_peaks(a.start_ms, a.end_ms, ev.delay);
        matches.push((i, j, ev.delay, strict));
    }
    let mut counts: HashMap<usize, usize> = HashMap::new();
    for (_, j, _, _) in &matches {
        *counts.entry(*j).or_default() += 1;
    }
    for &(i, j, shift, strict) in &matches {
        if !strict || counts.get(&j).copied().unwrap_or(0) != 1 {
            continue;
        }
        let nearby = matches
            .iter()
            .filter(|&&(mi, mj, ms, _)| {
                mj != j
                    && counts.get(&mj).copied().unwrap_or(0) == 1
                    && {
                        let dt = (rows[mi].start_ms - rows[i].start_ms).unsigned_abs() as f64 / 1000.0;
                        (2.0..=120.0).contains(&dt)
                    }
                    && (ms - shift).abs() <= 0.16
                    && words(&rows[mi].raw) != words(&rows[i].raw)
            })
            .count();
        if nearby < 2 {
            continue;
        }
        let later = if shift > 0.0 { j } else { i };
        let earlier = if shift > 0.0 { i } else { j };
        if segments[earlier].hidden_echo
            || segments[later].hidden_echo
            || keep.contains(&later)
            || segments[i].protects_review()
            || segments[j].protects_review()
            || segments[earlier].paired_index.is_some()
            || segments[later].reviews.as_ref().is_some_and(|r| !r.is_empty())
        {
            continue;
        }
        if let Some(sid) = segments[later].speaker_id.as_deref() {
            if let Some(sp) = speakers.iter().find(|s| s.id == sid) {
                let generic = sp.name == "待确认" || sp.name.starts_with("说话人");
                if sp.confirmed || !generic {
                    continue;
                }
            }
        }
        segments[earlier].paired_index = Some(later);
        segments[earlier].possible_echo = false;
        segments[later].possible_echo = true;
        segments[later].hidden_echo = true;
    }
}

pub fn align_segment(
    mic_pcm: &Path,
    meeting_pcm: &Path,
    start_ms: i64,
    end_ms: i64,
) -> Result<Option<AlignMatch>, Fault> {
    let mut audio = open_audio_or_fault(mic_pcm, meeting_pcm)?;
    Ok(audio.align_at(start_ms, end_ms))
}

/// Runs Mac `EchoAudio.corroborates` for `[start_ms, end_ms]` with the given
/// alignment delay (seconds). `Err` only when the PCM cannot be opened; short
/// reads and undersized windows return `Ok(false)`.
pub fn corroborates_segment(
    mic_pcm: &Path,
    meeting_pcm: &Path,
    start_ms: i64,
    end_ms: i64,
    delay: f64,
) -> Result<bool, Fault> {
    let mut audio = open_audio_or_fault(mic_pcm, meeting_pcm)?;
    Ok(audio.corroborates_at(start_ms, end_ms, delay))
}

/// Mac 74 `TranscriptEcho.samePassage`: similar text only opens the acoustic
/// comparison (it never authorizes suppression). Windows uses the loaded row
/// fields, so a row with pending reviews or manual changes is excluded here
/// and again by `reviewable_tracks`.
pub fn same_passage(x: &Segment, y: &Segment) -> bool {
    let (u, v) = (x.end_ms - x.start_ms, y.end_ms - y.start_ms);
    if x.track != Track::Microphone
        || y.track != Track::Meeting
        || u < 1500
        || v < 1500
        || u > 25_000
        || v > 25_000
        || (x.start_ms - y.start_ms).abs() > 1600
        || (u - v).abs() > 1200.min((u.max(v) as f64 * 0.25) as i64)
        || x.end_ms.min(y.end_ms) - x.start_ms.max(y.start_ms) < 1200
    {
        return false;
    }
    let (left, right) = (words(&x.raw), words(&y.raw));
    if left.len().min(right.len()) < 10 || left.len().max(right.len()) > 200 {
        return false;
    }
    if critical(&left) != critical(&right) {
        return false;
    }
    // Swift `Array(left).difference(from: Array(right)).count` is the number
    // of removals + insertions, i.e. len(a)+len(b)-2*LCS.
    let m = left.len();
    let n = right.len();
    let mut dp = vec![0u16; (m + 1) * (n + 1)];
    for i in 1..=m {
        for j in 1..=n {
            dp[i * (n + 1) + j] = if left[i - 1] == right[j - 1] {
                dp[(i - 1) * (n + 1) + j - 1] + 1
            } else {
                dp[(i - 1) * (n + 1) + j].max(dp[i * (n + 1) + j - 1])
            };
        }
    }
    let lcs = dp[m * (n + 1) + n] as usize;
    let differences = m + n - 2 * lcs;
    differences * 10 <= m + n && differences <= 6
}

fn compact_letters(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphabetic() || c.is_numeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Mac 74 `compressSharedWords` candidate gate (`compatible`). A small edit
/// distance opens comparison only; conflicting digits, negations, quantities
/// or directional words veto it, and the edited token itself is never folded.
pub fn compatible_text(left_raw: &str, right_raw: &str) -> bool {
    let left = compact_letters(left_raw);
    let right = compact_letters(right_raw);
    let lc = left.chars().count();
    let rc = right.chars().count();
    if lc.min(rc) < 9 || lc.max(rc) > 120 || lc.abs_diff(rc) > 2 {
        return false;
    }
    if left == right {
        return true;
    }
    const RESERVED: &str = "不没无未非别禁止否免拒减负少多增降上下前后左右零〇一二三四五六七八九十百千万亿两点半元块折年月日时分秒倍";
    let keys = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_numeric() || c.is_ascii() || RESERVED.contains(*c))
            .collect()
    };
    if keys(&left) != keys(&right) {
        return false;
    }
    let a: Vec<char> = left.chars().collect();
    let b: Vec<char> = right.chars().collect();
    let mut d: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut next = vec![i + 1];
        for j in 0..b.len() {
            next.push(
                (d[j] + usize::from(ca != &b[j]))
                    .min(next[j] + 1)
                    .min(d[j + 1] + 1),
            );
        }
        d = next;
    }
    d[b.len()] <= 2.min(lc.min(rc) / 9)
}

/// Cosine similarity for temporary voiceprints, mirroring Mac
/// `VoiceprintRecognition.similarity`: empty, mismatched-length, non-finite or
/// zero vectors return `-1.0`.
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return -1.0;
    }
    let mut dot = 0.0f64;
    let mut na = 0.0f64;
    let mut nb = 0.0f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        if !x.is_finite() || !y.is_finite() {
            return -1.0;
        }
        let x = x as f64;
        let y = y as f64;
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if !dot.is_finite() || !na.is_finite() || !nb.is_finite() {
        return -1.0;
    }
    let den = na.sqrt() * nb.sqrt();
    if den <= 0.0 {
        return -1.0;
    }
    (dot / den) as f32
}

// ---------------------------------------------------------------------------
// Candidate / protection helpers
// ---------------------------------------------------------------------------

struct Candidate {
    mic: usize,
    remote: Vec<usize>,
    hide: usize,
    clips: Vec<EchoClip>,
    needs_voice: bool,
    ambiguous: bool,
}

/// Mac's `protected` closure: manual text, speaker override, prior-edit review
/// or manual echo restore. A protected microphone row is never a candidate.
fn is_protected(segment: &Segment) -> bool {
    segment.manual_text.is_some()
        || segment.speaker_override
        || segment.needs_review
        || segment.restored
        || segment.echo_reviewed == Some(true)
        || segment.shared_edge == Some(false)
}

/// Meeting rows that reject the whole candidate when hit. Mac 74 checks the
/// same `protected` closure for every hit (including restored rows), so this is
/// no longer narrower than `is_protected`.
fn blocks_remote_hit(segment: &Segment) -> bool {
    is_protected(segment)
}

/// Windows equivalent of Mac `Speaker.isConfirmedName`: `confirmed` is
/// authoritative (the importer maps it from `isConfirmedName`); the placeholder
/// name guard is re-applied defensively.
fn is_confirmed_name(speaker: &Speaker) -> bool {
    if !speaker.confirmed {
        return false;
    }
    let name = speaker.name.as_str();
    if name == "待确认" {
        return false;
    }
    !is_placeholder_speaker_name(name)
}

/// Matches `^说话人\s*\d+$` (Swift regex). The spec's regex is applied to the
/// raw name, so we do not trim the prefix.
fn is_placeholder_speaker_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("说话人") else {
        return false;
    };
    let mut has_digit = false;
    for c in rest.chars() {
        if c.is_whitespace() {
            continue;
        }
        if c.is_numeric() {
            has_digit = true;
            continue;
        }
        return false;
    }
    has_digit
}

// ---------------------------------------------------------------------------
// covers / words / critical
// ---------------------------------------------------------------------------

/// Chinese numerals that Swift's `Character.isNumber` (Unicode Numeric_Type)
/// treats as numbers. `两` is intentionally absent: per the spec it is not
/// numeric even though it is a letter. Financial and rare numerals are included
/// so boundary guards fail closed; they are also alphabetic so `words` keeps
/// them regardless.
const CJK_NUMERALS: &str = "零〇一二三四五六七八九十百千万亿壹贰叁肆伍陆柒捌玖拾佰仟萬億廿卅卌";

/// Characters that make a difference "critical" for approximate covers.
const CRITICAL_CJK: &str = "不无非没别未否莫勿禁停只需能要应得取消改年月日周时点元万亿百分前后上下增减";

/// Negation characters checked immediately before an approximate match in
/// `other` (Mac's `first > 0` guard).
const NEGATION_PREFIX: &str = "不没无未别非勿";

fn is_number_char(c: char) -> bool {
    c.is_numeric() || CJK_NUMERALS.contains(c)
}

/// Swift `Character.isNumber` approximation: numeric if any scalar is numeric
/// or in the CJK numeral set.
fn grapheme_is_number(g: &str) -> bool {
    g.chars().any(is_number_char)
}

/// Swift `words(t) = t.lowercased().filter { isLetter || isNumber }` at
/// grapheme granularity.
fn words(text: &str) -> Vec<String> {
    text.graphemes(true)
        .map(|g| g.to_lowercase())
        .filter(|g| {
            g.chars()
                .any(|c| c.is_alphabetic() || is_number_char(c))
        })
        .collect()
}

fn grapheme_is_critical(g: &str) -> bool {
    grapheme_is_number(g)
        || g.is_ascii()
        || {
            let mut chars = g.chars();
            matches!((chars.next(), chars.next()), (Some(c), None) if CRITICAL_CJK.contains(c))
        }
}

fn critical(graphemes: &[String]) -> Vec<&str> {
    graphemes
        .iter()
        .filter(|g| grapheme_is_critical(g))
        .map(|g| g.as_str())
        .collect()
}

fn single_char_in(g: &str, set: &str) -> bool {
    let mut chars = g.chars();
    matches!((chars.next(), chars.next()), (Some(c), None) if set.contains(c))
}

/// Exact translation of the `covers` pseudocode in `docs/specs/echo.md` §2.3,
/// with `a = words(text)` and `b = words(other)`.
fn covers_words(a: &[String], b: &[String]) -> Option<bool> {
    if !(3..=400).contains(&a.len()) || !(3..=600).contains(&b.len()) {
        return None;
    }
    if a == b {
        return Some(true);
    }
    if a.len() < 5 {
        return None;
    }

    // Semi-global edit distance: leading/trailing content of `b` is free.
    // `origins[j]` records where the alignment of `b[..=j]` begins in `b`.
    let mut cost: Vec<i32> = vec![0; b.len() + 1];
    let mut origins: Vec<usize> = (0..=b.len()).collect();
    for (i, c) in a.iter().enumerate() {
        let mut prev = cost[0];
        let mut origin = origins[0];
        cost[0] = i as i32 + 1;
        for j in 1..=b.len() {
            let old = cost[j];
            let start = origins[j];
            let mut value = prev + if c == &b[j - 1] { 0 } else { 1 };
            let mut from = origin;
            if old + 1 < value {
                value = old + 1;
                from = start;
            }
            if cost[j - 1] + 1 < value {
                value = cost[j - 1] + 1;
                from = origins[j - 1];
            }
            cost[j] = value;
            origins[j] = from;
            prev = old;
            origin = start;
        }
    }

    // Ties pick the smallest end index, matching `min_by_key` in Swift (first
    // minimum) and the spec comment "并列取最小下标".
    let mut end = 0usize;
    let mut min_cost = cost[0];
    for (j, &value) in cost.iter().enumerate().skip(1) {
        if value < min_cost {
            min_cost = value;
            end = j;
        }
    }
    let budget = 9.min((a.len() / 8) as i32);
    if min_cost > budget {
        return None;
    }

    let first = origins[end];
    if first > 0 {
        // A negation character immediately before the matched span in `other`
        // changes the meaning; reject.
        let prev = b[first - 1].as_str();
        if single_char_in(prev, NEGATION_PREFIX) {
            return None;
        }
        // Truncated leading number: both the preceding char in `other` and the
        // first char of `text` are numbers.
        if grapheme_is_number(prev) && grapheme_is_number(&a[0]) {
            return None;
        }
    }
    // Truncated trailing number.
    if end < b.len()
        && grapheme_is_number(&b[end])
        && grapheme_is_number(&a[a.len() - 1])
    {
        return None;
    }

    // Exact contiguous substring (possibly with extra context on either side).
    if min_cost == 0 {
        return Some(true);
    }

    let part = &b[first..end];
    if critical(part) != critical(a) {
        return None;
    }

    // Reject three or more consecutive inserted characters. Swift's
    // `a.difference(from: part)` is approximated by an LCS traceback; see the
    // module docs.
    let mut last = -5i64;
    let mut run = 0i64;
    for idx in insertion_offsets(a, part) {
        run = if last + 1 == idx as i64 { run + 1 } else { 1 };
        if run > 2 {
            return None;
        }
        last = idx as i64;
    }
    Some(false)
}

/// Insertion offsets transforming `part` into `a` (indices in the final `a`),
/// using an LCS traceback. Ties prefer marking `a` characters as insertions.
fn insertion_offsets(a: &[String], part: &[String]) -> Vec<usize> {
    let n = a.len();
    let m = part.len();
    let stride = m + 1;
    // dp[i][j] = LCS length of a[i..] and part[j..]; graphemes are at most 400.
    let mut dp = vec![0u16; (n + 1) * stride];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i * stride + j] = if a[i] == part[j] {
                dp[(i + 1) * stride + j + 1] + 1
            } else {
                dp[(i + 1) * stride + j].max(dp[i * stride + j + 1])
            };
        }
    }
    let mut insertions = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if a[i] == part[j] {
            i += 1;
            j += 1;
        } else if dp[(i + 1) * stride + j] >= dp[i * stride + j + 1] {
            insertions.push(i);
            i += 1;
        } else {
            j += 1;
        }
    }
    while i < n {
        insertions.push(i);
        i += 1;
    }
    insertions
}

// ---------------------------------------------------------------------------
// Paragraph helpers
// ---------------------------------------------------------------------------

const PARAGRAPH_MAX_GAP_MS: i64 = 12_000;
const PARAGRAPH_MAX_CHARS: usize = 300;

fn grapheme_count(text: &str) -> usize {
    text.graphemes(true).count()
}

fn ascii_single_char(g: &str) -> Option<char> {
    if !g.is_ascii() {
        return None;
    }
    let mut chars = g.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

/// Swift `append` spacing rule: add one space only when the last grapheme of
/// the accumulated text and the first grapheme of the new text are both ASCII,
/// the left one is alphanumeric or one of `.,!?;:` and the right one is
/// alphanumeric. Note that `shengji_domain::text::join_text` is intentionally
/// not used here (it also treats quotes/brackets as boundary punctuation).
fn join_needs_space(left: &str, right: &str) -> bool {
    let Some(left_g) = left.graphemes(true).next_back() else {
        return false;
    };
    let Some(right_g) = right.graphemes(true).next() else {
        return false;
    };
    let Some(left_c) = ascii_single_char(left_g) else {
        return false;
    };
    let Some(right_c) = ascii_single_char(right_g) else {
        return false;
    };
    let left_ok = left_c.is_ascii_alphanumeric() || matches!(left_c, '.' | ',' | '!' | '?' | ';' | ':');
    let right_ok = right_c.is_ascii_alphanumeric();
    left_ok && right_ok
}

// ---------------------------------------------------------------------------
// Candidate thresholds
// ---------------------------------------------------------------------------

const MAX_CANDIDATE_START_MS: i64 = 172_800_000;
const MIN_SEGMENT_MS: i64 = 700;
const MAX_SEGMENT_MS: i64 = 45_000;
/// Upper bound for the diagnostic helpers (all real candidates end below
/// 172_800_000 + 45_000 ms; this only keeps arithmetic far from overflow).
const MAX_DIAGNOSTIC_END_MS: i64 = 200_000_000;
const NEARBY_WINDOW_MS: i64 = 1_850;
const MIN_OVERLAP_MS: i64 = 120;
const EDGE_TOLERANCE_MS: i64 = 480;
const MAX_HIT_GAP_MS: i64 = 650;
const SHORT_DURATION_MS: i64 = 1_200;
const SINGLE_EDGE_MS: i64 = 300;
const SAME_LINE_EDGE_MS: i64 = 500;
const VOICEPRINT_MIN_DURATION_MS: i64 = 2_100;
const VOICEPRINT_RATE: f64 = 48_000.0;

// ---------------------------------------------------------------------------
// PCM feature extraction and alignment (Mac EchoAudio)
// ---------------------------------------------------------------------------

const FRAME_SAMPLES: usize = 960; // 20 ms at 48 kHz
const FRAME_MS: i64 = 20;
const FRAME_BYTES: usize = FRAME_SAMPLES * 2;
const FRAME_RATE: f64 = 50.0; // frames per second
const DOWNSAMPLED: usize = 320; // 3x box-decimated 16 kHz samples per frame
const FFT_SIZE: usize = 512;
const BAND_COUNT: usize = 16;
const BAND_BINS: usize = 12;
const BAND_START_BIN: usize = 3;
const CLIPPED_PEAK: f32 = 31_900.0;
const BAND_SCALE: f64 = 1600.0;
const FLUX_EPS: f64 = 0.18;
const VOLUME_POWER_FRAME: f64 = 320.0;
const VOLUME_DIVISOR: f64 = 40.0;
const ALIGN_RADIUS_FRAMES: i64 = 80; // +/- 1.6 s
const ALIGN_PAGE_MIN_FRAMES: i64 = 1500;
const ALIGN_MIN_FRAMES: i64 = 34; // 0.68 s
const ALIGN_MAX_SPAN_FRAMES: i64 = 9_000; // safety cap (~180 s)
const ALIGN_MAX_PAGE_FRAMES: i64 = 10_000;
const FLUX_FLOOR: f64 = 0.14;

const EXCESS_RUN: i32 = 12;
const BLOCK_FRAMES: i64 = 30;
const ACTIVE_MIN: i32 = 11;
const BLOCK_FLUX_MIN: f64 = 1.5;
const LOCAL_FLUX_MIN: f64 = 1.5;
const ACTIVE_VOLUME_FLOOR: f64 = 1.6;
const ACTIVE_VOLUME_DELTA: f64 = 1.65;
const CROSS_TRACK_DIP: f64 = 3.5;

const CORROBORATE_RATE: f64 = 8_000.0;
const CORROBORATE_BLOCK: usize = 1024;
const CORROBORATE_LAG_MAX: usize = 800;
const CORROBORATE_ENERGY_FLOOR: f64 = 36_864.0;
const CORROBORATE_STRONG: f64 = 0.55 * 0.55;
const CORROBORATE_MATCH: f64 = 0.32 * 0.32;
const CORROBORATE_GAP_LIMIT: usize = 9;
const CORROBORATE_MIN_FRAMES: usize = 4096;
const CORROBORATE_MAX_FRAMES: usize = 480_000; // safety cap (~60 s)

/// Per-frame features for one 20 ms frame.
struct Frame {
    bands: [f32; BAND_COUNT],
    flux: [f32; BAND_COUNT],
    volume: f32,
    clipped: bool,
}

fn dot_flux(a: &[f32; BAND_COUNT], b: &[f32; BAND_COUNT]) -> f64 {
    let mut sum = 0.0f64;
    for i in 0..BAND_COUNT {
        sum += a[i] as f64 * b[i] as f64;
    }
    sum
}

struct FeatureExtractor {
    fft: Arc<dyn Fft<f32>>,
    window: [f32; DOWNSAMPLED],
}

impl FeatureExtractor {
    fn new() -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let mut window = [0.0f32; DOWNSAMPLED];
        for (n, w) in window.iter_mut().enumerate() {
            // Mac window: 0.5 - 0.5 * cos(2*pi*n/319), n = 0..319.
            let phase =
                2.0 * std::f64::consts::PI * n as f64 / (DOWNSAMPLED as f64 - 1.0);
            *w = (0.5 - 0.5 * phase.cos()) as f32;
        }
        Self { fft, window }
    }

    /// Builds the features of one frame from 1920 raw s16le bytes.
    fn frame(&self, bytes: &[u8]) -> Frame {
        debug_assert_eq!(bytes.len(), FRAME_BYTES);
        let mut v = [0.0f32; DOWNSAMPLED];
        let mut peak = 0.0f32;
        for (n, slot) in v.iter_mut().enumerate() {
            let i = n * 3;
            let mut sum = 0i32;
            for k in 0..3 {
                let off = (i + k) * 2;
                // s16le; accumulate in i32 because three i16 values can exceed
                // i16 range before the /3 decimation.
                sum += i16::from_le_bytes([bytes[off], bytes[off + 1]]) as i32;
            }
            let value = sum as f32 / 3.0;
            *slot = value;
            let abs = value.abs();
            if abs > peak {
                peak = abs;
            }
        }
        let mut power = 0.0f64;
        for &x in &v {
            power += x as f64 * x as f64;
        }
        let volume = ((power / VOLUME_POWER_FRAME).sqrt() / VOLUME_DIVISOR).ln_1p() as f32;

        // 512-point unnormalised forward FFT of the Hann-windowed 320 samples
        // (real[320..512] = 0).
        let mut buffer = [Complex::new(0.0f32, 0.0f32); FFT_SIZE];
        for n in 0..DOWNSAMPLED {
            buffer[n] = Complex::new(v[n] * self.window[n], 0.0);
        }
        self.fft.process(&mut buffer);

        let mut bands = [0.0f32; BAND_COUNT];
        for (b, band) in bands.iter_mut().enumerate() {
            let start = BAND_START_BIN + b * BAND_BINS;
            let mut sum = 0.0f64;
            for k in start..start + BAND_BINS {
                let c = buffer[k];
                sum += c.re as f64 * c.re as f64 + c.im as f64 * c.im as f64;
            }
            // bands[b] = ln(1 + sqrt(sum) / 1600)
            *band = ((sum.sqrt() / BAND_SCALE).ln_1p()) as f32;
        }

        Frame {
            bands,
            flux: [0.0f32; BAND_COUNT],
            volume,
            clipped: peak >= CLIPPED_PEAK,
        }
    }
}

/// Reads at most `count` complete frames starting at `base` and computes
/// features. Short reads simply produce fewer frames; partial trailing frames
/// are ignored. Flux is computed per page with a two-frame history, so the
/// first two frames of a page have zero flux, matching Mac `read`.
fn read_frames(file: &mut File, base: i64, count: i64, extractor: &FeatureExtractor) -> Vec<Frame> {
    if base < 0 || count <= 0 {
        return Vec::new();
    }
    let Some(byte_offset) = (base as u64).checked_mul(FRAME_BYTES as u64) else {
        return Vec::new();
    };
    if file.seek(SeekFrom::Start(byte_offset)).is_err() {
        return Vec::new();
    }
    const CHUNK_FRAMES: usize = 16;
    let mut chunk = vec![0u8; CHUNK_FRAMES * FRAME_BYTES];
    let mut frames: Vec<Frame> = Vec::with_capacity(count.min(ALIGN_MAX_PAGE_FRAMES) as usize);
    let mut remaining = count;
    while remaining > 0 {
        let want_frames = remaining.min(CHUNK_FRAMES as i64) as usize;
        let want_bytes = want_frames * FRAME_BYTES;
        let mut got = 0usize;
        while got < want_bytes {
            match file.read(&mut chunk[got..want_bytes]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(_) => break,
            }
        }
        let complete = got / FRAME_BYTES;
        for f in 0..complete {
            let start = f * FRAME_BYTES;
            frames.push(extractor.frame(&chunk[start..start + FRAME_BYTES]));
        }
        if got < want_bytes {
            break;
        }
        remaining -= want_frames as i64;
    }
    compute_flux(&mut frames);
    frames
}

/// Computes `flux` and `volume` after all raw frames of a page exist.
/// `volume` is already computed in `FeatureExtractor::frame`.
fn compute_flux(frames: &mut [Frame]) {
    for i in 0..frames.len() {
        if i < 2 {
            frames[i].flux = [0.0f32; BAND_COUNT];
            continue;
        }
        let mut delta = [0.0f32; BAND_COUNT];
        let mut energy = 0.0f64;
        for b in 0..BAND_COUNT {
            let d = frames[i].bands[b] - frames[i - 2].bands[b];
            delta[b] = d;
            energy += d as f64 * d as f64;
        }
        let denom = energy.sqrt() + FLUX_EPS;
        for b in 0..BAND_COUNT {
            frames[i].flux[b] = (delta[b] as f64 / denom) as f32;
        }
    }
}

fn read_differences(file: &mut File, frame: usize, length: usize) -> Option<Vec<f64>> {
    // One 8 kHz frame = 6 samples at 48 kHz = 12 bytes.
    const BYTES_PER_8K_FRAME: u64 = 12;
    let byte_offset = (frame as u64).checked_mul(BYTES_PER_8K_FRAME)?;
    file.seek(SeekFrom::Start(byte_offset)).ok()?;
    let sample_frames = length.checked_add(1)?;
    let bytes = sample_frames.checked_mul(BYTES_PER_8K_FRAME as usize)?;
    let mut raw = vec![0u8; bytes];
    let mut got = 0usize;
    while got < bytes {
        match file.read(&mut raw[got..]) {
            Ok(0) => return None,
            Ok(n) => got += n,
            Err(_) => return None,
        }
    }
    let mut sums = Vec::with_capacity(sample_frames);
    for i in 0..sample_frames {
        let base = i * 12;
        let mut sum = 0i64;
        for j in 0..6 {
            let off = base + j * 2;
            sum += i16::from_le_bytes([raw[off], raw[off + 1]]) as i64;
        }
        sums.push(sum);
    }
    let mut out = Vec::with_capacity(length);
    for i in 1..sample_frames {
        // 6-sample box high-pass, scaled by 1/6.
        out.push((sums[i] - sums[i - 1]) as f64 / 6.0);
    }
    Some(out)
}

/// Read `frames` 20 ms frames from a 48 kHz mono s16le PCM and average each
/// group of six samples into the 8 kHz analysis copy (Mac 74 mixedPlayback).
fn read_pcm_downsampled(file: &mut File, first_frame: i64, frames: usize) -> Option<Vec<f32>> {
    if first_frame < 0 {
        return None;
    }
    file.seek(SeekFrom::Start(first_frame as u64 * 1920)).ok()?;
    let mut raw = vec![0u8; frames.checked_mul(1920)?];
    file.read_exact(&mut raw).ok()?;
    let mut out = Vec::with_capacity(frames * 160);
    for i in 0..frames * 160 {
        let mut sum = 0f32;
        for k in 0..6 {
            let off = (i * 6 + k) * 2;
            sum += i16::from_le_bytes([raw[off], raw[off + 1]]) as f32;
        }
        out.push(sum / 6.0);
    }
    Some(out)
}

/// Mac 74 `EchoAudio.isolatedPeaks` band builder: 960-point tapered 1024 FFT
/// (triplet average at 16 kHz), 156 bins starting at bin 5, RMS-normalised.
fn isolated_peak_bands(file: &mut File, pos: i64, length: usize) -> Option<Vec<f32>> {
    if pos < 0 || length < 12 || length > 1201 {
        return None;
    }
    file.seek(SeekFrom::Start(pos as u64 * 1920)).ok()?;
    let mut raw = vec![0u8; length.checked_mul(1920)?];
    file.read_exact(&mut raw).ok()?;
    const BINS: usize = 156;
    const FFT: usize = 1024;
    let count = length - 2;
    let taper: Vec<f32> = (0..960)
        .map(|i| (0.5 - 0.5 * ((i as f64) * 2.0 * std::f64::consts::PI / 959.0).cos()) as f32)
        .collect();
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT);
    let mut buffer = vec![Complex::new(0.0f32, 0.0f32); FFT];
    let mut out = vec![0.0f32; BINS * count];
    for frame in 0..count {
        for k in 0..960 {
            let j = frame * 960 + 3 * k;
            let at = |idx: usize| i16::from_le_bytes([raw[idx * 2], raw[idx * 2 + 1]]) as f32;
            let value = (at(j) + at(j + 1) + at(j + 2)) / 3.0;
            buffer[k] = Complex::new(value * taper[k], 0.0);
        }
        for k in 960..FFT {
            buffer[k] = Complex::new(0.0, 0.0);
        }
        fft.process(&mut buffer);
        for k in 0..BINS {
            out[frame * BINS + k] = buffer[k + 5].norm();
        }
    }
    let scale = (out.iter().map(|v| v * v).sum::<f32>() / out.len() as f32).sqrt();
    if scale <= 1.0 {
        return None;
    }
    for v in &mut out {
        *v /= scale;
    }
    Some(out)
}

/// Mac 74 `EchoAudio.residualSpeech`: fit a short adaptive FIR on two disjoint
/// halves of the aligned 8 kHz copy, then measure the other half before
/// adapting. True means local residual speech (a likely interjection) remains.
fn residual_speech(x: &[f32], y: &[f32], lag: i64, level: f64) -> bool {
    const TAPS: i64 = 20;
    const BLOCK: usize = 320;
    let lo = TAPS.max(TAPS - lag);
    let hi = (x.len() as i64).min(y.len() as i64 - lag - TAPS);
    if hi - lo < (BLOCK as i64) * 3 {
        return true;
    }
    let centre = TAPS / 2;
    let fit = |from: i64, to: i64, mut w: [f32; 20]| -> [f32; 20] {
        for i in from..to {
            let mut energy = 40000f32;
            let mut prediction = 0f32;
            for k in 0..TAPS {
                let v = y[(i + lag + centre - k) as usize];
                energy += v * v;
                prediction += w[k as usize] * v;
            }
            if energy <= 80000.0 {
                continue;
            }
            let correction = 0.38 * (x[i as usize] - prediction) / energy;
            for k in 0..TAPS {
                w[k as usize] += correction * y[(i + lag + centre - k) as usize];
            }
        }
        w
    };
    let mut weights = [0f32; 20];
    weights[centre as usize] = level.clamp(-4.0, 4.0) as f32;
    let mid = lo + (((hi - lo) / BLOCK as i64) / 2) * BLOCK as i64;
    let early = fit(lo, mid, weights);
    let late = fit(mid, hi, weights);
    if early.iter().chain(late.iter()).any(|v| !v.is_finite() || v.abs() >= 5.0) {
        return true;
    }
    weights = late;
    let mut max_energy = 0f64;
    let mut from = lo;
    while from < hi {
        let to = (from + BLOCK as i64).min(hi);
        let mut p = 0f64;
        for i in from..to {
            let v = x[i as usize] as f64;
            p += v * v;
        }
        max_energy = max_energy.max(p);
        from = to;
    }
    let power_floor = 80.0 * 80.0 * BLOCK as f64;
    let mut total = 0f64;
    let mut residual = 0f64;
    let mut active = 0usize;
    let mut run = 0usize;
    let mut from = lo;
    while from < hi {
        let to = (from + BLOCK as i64).min(hi);
        if from == mid {
            weights = early;
        }
        let mut p = 0f64;
        let mut r = 0f64;
        let mut q = 0f64;
        for i in from..to {
            let mut prediction = 0f32;
            for j in 0..TAPS {
                prediction += weights[j as usize] * y[(i + lag + centre - j) as usize];
            }
            let e = x[i as usize] as f64 - prediction as f64;
            let xv = x[i as usize] as f64;
            let yv = y[(i + lag) as usize] as f64;
            p += xv * xv;
            r += e * e;
            q += yv * yv;
        }
        if p <= power_floor.max(max_energy * 0.0025) {
            run = 0;
            from = to;
            continue;
        }
        total += p;
        residual += r;
        active += 1;
        if r > p * 0.04 || q < 1.0 {
            run += 1;
            if run >= 2 || r > max_energy * 0.04 {
                return true;
            }
            from = to;
            continue;
        }
        run = 0;
        for i in from..to {
            let mut prediction = 0f32;
            let mut energy = 10000f32;
            for j in 0..TAPS {
                let v = y[(i + lag + centre - j) as usize];
                prediction += weights[j as usize] * v;
                energy += v * v;
            }
            let step = 0.12 * (x[i as usize] - prediction) / energy;
            for j in 0..TAPS {
                weights[j as usize] += step * y[(i + lag + centre - j) as usize];
            }
        }
        from = to;
    }
    active < 3 || !residual.is_finite() || residual > total * 0.02
}

struct EchoAudio {
    mic: File,
    meeting: File,
    extractor: FeatureExtractor,
    page_mic: Vec<Frame>,
    page_meeting: Vec<Frame>,
    base: i64,
}

impl EchoAudio {
    fn open(mic_pcm: &Path, meeting_pcm: &Path) -> Option<Self> {
        let mic = File::open(mic_pcm).ok()?;
        let meeting = File::open(meeting_pcm).ok()?;
        Some(Self {
            mic,
            meeting,
            extractor: FeatureExtractor::new(),
            page_mic: Vec::new(),
            page_meeting: Vec::new(),
            base: -1,
        })
    }

    /// Loads a page when the current one cannot cover `[first - 80, last + 80]`.
    /// Returns `false` when the required page exceeds the safety cap.
    fn ensure_page(&mut self, first: i64, last: i64) -> bool {
        let needs_reload = self.base < 0
            || ((first - ALIGN_RADIUS_FRAMES < self.base) && self.base != 0)
            || (last + ALIGN_RADIUS_FRAMES > self.base + self.page_mic.len() as i64);
        if !needs_reload {
            return true;
        }
        let base = (first - ALIGN_RADIUS_FRAMES - 3).max(0);
        let count = ALIGN_PAGE_MIN_FRAMES.max(last - base + ALIGN_RADIUS_FRAMES + 3);
        if count > ALIGN_MAX_PAGE_FRAMES {
            return false;
        }
        // Disjoint field borrows: files and the immutable extractor.
        let a = read_frames(&mut self.mic, base, count, &self.extractor);
        let b = read_frames(&mut self.meeting, base, count, &self.extractor);
        self.page_mic = a;
        self.page_meeting = b;
        self.base = base;
        true
    }

    /// Mac `EchoAudio.align`. `start_ms`/`end_ms` are segment times; returns
    /// `None` for the same rejection cases as Mac (short window, short file,
    /// low flux, degenerate envelope).
    fn align_at(&mut self, start_ms: i64, end_ms: i64) -> Option<AlignMatch> {
        if start_ms < 0 || end_ms <= start_ms || end_ms > MAX_DIAGNOSTIC_END_MS {
            return None;
        }
        // Mac computes frame indexes from seconds: Int(s.start * 50.0).
        let start = start_ms as f64 / 1000.0;
        let end = end_ms as f64 / 1000.0;
        let first = (start * FRAME_RATE) as i64;
        let last = (end * FRAME_RATE) as i64;
        if last < first || last.saturating_sub(first) > ALIGN_MAX_SPAN_FRAMES {
            return None;
        }
        if !self.ensure_page(first, last) {
            return None;
        }
        let l = first - self.base;
        let r = last - self.base;
        let a_len = self.page_mic.len() as i64;
        let b_len = self.page_meeting.len() as i64;
        if l < 0 || r > a_len || r - l < ALIGN_MIN_FRAMES {
            return None;
        }
        // Mac: lo = max(-RADIUS, -l), hi = min(RADIUS, b.len() - r).
        let lo = (-ALIGN_RADIUS_FRAMES).max(-l);
        let hi = ALIGN_RADIUS_FRAMES.min(b_len - r);
        if lo > hi {
            return None;
        }

        let a = &self.page_mic;
        let b = &self.page_meeting;

        // Flux dot-product search over +/- 80 frames (±1.6 s).
        let mut best = 0.0f64;
        let mut delay = 0i64;
        for shift in lo..=hi {
            let mut sum = 0.0f64;
            for j in l..r {
                let aj = &a[j as usize];
                let bj = &b[(j + shift) as usize];
                sum += dot_flux(&aj.flux, &bj.flux);
            }
            let score = sum / (r - l) as f64;
            if score > best {
                best = score;
                delay = shift;
            }
        }
        if best < FLUX_FLOOR {
            return None;
        }

        // Envelope correlation over the aligned window. loud/reference are the
        // maxima; floors are the minima.
        let mut loud = f64::MIN;
        let mut reference = f64::MIN;
        for j in l..r {
            loud = loud.max(a[j as usize].volume as f64);
            reference = reference.max(b[(j + delay) as usize].volume as f64);
        }
        let active_threshold = ACTIVE_VOLUME_FLOOR.max(loud - ACTIVE_VOLUME_DELTA);
        let mut x = 0.0f64;
        let mut y = 0.0f64;
        let mut xx = 0.0f64;
        let mut yy = 0.0f64;
        let mut xy = 0.0f64;
        let mut floor_a = loud;
        let mut floor_b = reference;
        let mut clip_a = 0i32;
        let mut clip_b = 0i32;
        let mut excess = 0i32;
        let mut active = 0i32;
        let mut block = 0.0f64;
        let mut consistent = true;
        for j in l..r {
            let p = &a[j as usize];
            let q = &b[(j + delay) as usize];
            let pv = p.volume as f64;
            let qv = q.volume as f64;
            x += pv;
            y += qv;
            xx += pv * pv;
            yy += qv * qv;
            xy += pv * qv;
            floor_a = floor_a.min(pv);
            floor_b = floor_b.min(qv);
            if p.clipped {
                clip_a += 1;
            }
            if q.clipped {
                clip_b += 1;
            }
            if pv > active_threshold && qv < reference - CROSS_TRACK_DIP {
                excess += 1;
            } else {
                excess = 0;
            }
            block += dot_flux(&p.flux, &q.flux);
            if pv > active_threshold {
                active += 1;
            }
            if excess >= EXCESS_RUN {
                consistent = false;
            }
            if (j - l + 1) % BLOCK_FRAMES == 0 || j + 1 == r {
                if active >= ACTIVE_MIN && block < BLOCK_FLUX_MIN {
                    let begin = j - ((j - l) % BLOCK_FRAMES);
                    let mut matched = false;
                    let shift_lo = (delay - 2).max(lo);
                    let shift_hi = (delay + 2).min(hi);
                    for sh in shift_lo..=shift_hi {
                        let mut local = 0.0f64;
                        for k in begin..=j {
                            let ak = &a[k as usize];
                            let bk = &b[(k + sh) as usize];
                            local += dot_flux(&ak.flux, &bk.flux);
                        }
                        if local >= LOCAL_FLUX_MIN {
                            matched = true;
                            break;
                        }
                    }
                    if !matched {
                        consistent = false;
                    }
                }
                block = 0.0;
                active = 0;
            }
        }

        let n = (r - l) as f64;
        let var_a = (xx - x * x / n).max(0.0);
        let var_b = (yy - y * y / n).max(0.0);
        let den = (var_a * var_b).sqrt();
        if den <= 0.001 {
            return None;
        }
        let energy = (xy - x * y / n) / den;

        // Mac: cleanerMic = clipA == 0 && best > 0.35 && (clipB >= 3 ||
        // ((loud - floorA) > (reference - floorB + 1.6) && loud > 3.0)).
        let cleaner_mic = clip_a == 0
            && best > 0.35
            && (clip_b >= 3
                || ((loud - floor_a) > (reference - floor_b + 1.6) && loud > 3.0));

        let exclusive_mic = self.shared_envelope(l, r, delay, true);
        Some(AlignMatch {
            delay: delay as f64 / FRAME_RATE,
            delay_frames: delay,
            peak: best as f32,
            energy: energy as f32,
            consistent,
            cleaner_mic,
            exclusive_mic,
        })
    }

    /// Mac 74 `sharedEnvelope`: both envelopes must move together and have no
    /// sustained local-only peak, otherwise the mic may contain an interjection.
    /// `review_delay_at` is Mac 74 `reviewDelay`: a narrower ±0.2 s search around
    /// the expected start offset, with band-spectrum correlation and the shared
    /// envelope / three-thirds checks. It only proposes a listening pair.
    fn review_delay_at(
        &mut self,
        local_start_ms: i64,
        local_end_ms: i64,
        remote_start_ms: i64,
    ) -> Option<f64> {
        let first = (local_start_ms as f64 / 1000.0 * FRAME_RATE).round() as i64;
        let last = (local_end_ms as f64 / 1000.0 * FRAME_RATE).round() as i64;
        if first < 0 || last - first < 75 {
            return None;
        }
        if !self.ensure_page(first, last) {
            return None;
        }
        let l = first - self.base;
        let r = last - self.base;
        let radius = ALIGN_RADIUS_FRAMES;
        let expected =
            ((remote_start_ms - local_start_ms) as f64 / 1000.0 * FRAME_RATE).round() as i64;
        let lo = (-radius).max(-l).max(expected - 10);
        let hi = radius
            .min(self.page_meeting.len() as i64 - r)
            .min(expected + 10);
        if l < 0 || r > self.page_mic.len() as i64 || lo > hi {
            return None;
        }
        let n = (r - l) as f64;
        let mut mean = [0f64; BAND_COUNT];
        let mut energy = [0f64; BAND_COUNT];
        for i in l as usize..r as usize {
            for k in 0..BAND_COUNT {
                let v = self.page_mic[i].bands[k] as f64;
                mean[k] += v;
                energy[k] += v * v;
            }
        }
        let mut var_x = [0f64; BAND_COUNT];
        for k in 0..BAND_COUNT {
            mean[k] /= n;
            var_x[k] = energy[k] - mean[k] * mean[k] * n;
        }
        if var_x.iter().sum::<f64>() <= 0.01 * n {
            return None;
        }
        let mut best = 0f64;
        let mut shift = 0i64;
        for offset in lo..=hi {
            let mut sum = [0f64; BAND_COUNT];
            let mut sq = [0f64; BAND_COUNT];
            let mut cross = [0f64; BAND_COUNT];
            for i in l as usize..r as usize {
                let xb = &self.page_mic[i].bands;
                let yb = &self.page_meeting[(i as i64 + offset) as usize].bands;
                for k in 0..BAND_COUNT {
                    let y = yb[k] as f64;
                    sum[k] += y;
                    sq[k] += y * y;
                    cross[k] += y * xb[k] as f64;
                }
            }
            let mut score = 0f64;
            for k in 0..BAND_COUNT {
                let num = cross[k] - mean[k] * sum[k] / n;
                let var_y = sq[k] - sum[k] * sum[k] / n;
                score += num / (var_x[k].max(0.0) * var_y.max(0.0) + 0.0001 * n * n).sqrt();
            }
            score /= BAND_COUNT as f64;
            if score > best {
                best = score;
                shift = offset;
            }
        }
        if best < 0.56 || !self.shared_envelope(l, r, shift, false) {
            return None;
        }
        for part in 0..3 {
            let start = l + (r - l) * part / 3;
            let stop = l + (r - l) * (part + 1) / 3;
            let mut sx = [0f64; BAND_COUNT];
            let mut sy = [0f64; BAND_COUNT];
            let mut sxx = [0f64; BAND_COUNT];
            let mut syy = [0f64; BAND_COUNT];
            let mut sxy = [0f64; BAND_COUNT];
            for i in start as usize..stop as usize {
                let xb = &self.page_mic[i].bands;
                let yb = &self.page_meeting[(i as i64 + shift) as usize].bands;
                for k in 0..BAND_COUNT {
                    let x = xb[k] as f64;
                    let y = yb[k] as f64;
                    sx[k] += x;
                    sy[k] += y;
                    sxx[k] += x * x;
                    syy[k] += y * y;
                    sxy[k] += x * y;
                }
            }
            let length = (stop - start) as f64;
            let mut dx = [0f64; BAND_COUNT];
            let mut dy = [0f64; BAND_COUNT];
            let mut dxy = [0f64; BAND_COUNT];
            for k in 0..BAND_COUNT {
                dx[k] = sxx[k] - sx[k] * sx[k] / length;
                dy[k] = syy[k] - sy[k] * sy[k] / length;
                dxy[k] = sxy[k] - sx[k] * sy[k] / length;
            }
            let norm = (dx.iter().sum::<f64>() * dy.iter().sum::<f64>()).sqrt();
            if norm <= 0.001 || dxy.iter().sum::<f64>() / norm < 0.32 {
                return None;
            }
        }
        Some(shift as f64 / FRAME_RATE)
    }

    /// Mac 74 `sharedEnvelope`: both envelopes must move together and have no
    /// sustained local-only peak, otherwise the mic may contain an interjection.
    /// Mac 74 `EchoAudio.bidirectionalSupport`: after clock alignment, both
    /// directions must show the same acoustic event (at least 100 frames,
    /// 10th-percentile gates, no 3-frame unmatched run, 12-frame band support
    /// ≥ 0.75 throughout). Used as strict evidence for repeated speech.
    fn bidirectional_support(&mut self, start_ms: i64, end_ms: i64, delay: f64) -> bool {
        let first = (start_ms as f64 / 1000.0 * FRAME_RATE) as i64;
        let last = (end_ms as f64 / 1000.0 * FRAME_RATE) as i64;
        let offset = (delay * FRAME_RATE).round() as i64;
        if first < 0 || last <= first || last - first < 100 || first + offset < 0 {
            return false;
        }
        let lo = first.min(first + offset);
        let hi = last.max(last + offset);
        if !self.ensure_page(lo, hi) {
            return false;
        }
        let base = self.base;
        let l = (first - base) as usize;
        let r = (last - base) as usize;
        let shift = offset.unsigned_abs() as usize;
        let (xl, xr, yl, yr) = if offset >= 0 {
            (l, r, l + shift, r + shift)
        } else {
            (l + shift, r + shift, l, r)
        };
        if xr > self.page_mic.len() || yr > self.page_meeting.len() {
            return false;
        }
        if self.mixed_playback(first, last, offset, true) {
            return false;
        }
        let (x, y) = (&self.page_mic[xl..xr], &self.page_meeting[yl..yr]);
        let n = x.len();
        let clear = |a: &[Frame], b: &[Frame]| -> bool {
            let mut va: Vec<f32> = a.iter().map(|f| f.volume).collect();
            let mut vb: Vec<f32> = b.iter().map(|f| f.volume).collect();
            va.sort_by(|u, v| u.partial_cmp(v).unwrap_or(std::cmp::Ordering::Equal));
            vb.sort_by(|u, v| u.partial_cmp(v).unwrap_or(std::cmp::Ordering::Equal));
            let pa = va[9 * n / 10];
            let pb = vb[9 * n / 10];
            let mut active = 0usize;
            let mut unmatched = 0usize;
            let mut run = 0usize;
            for i in 0..n {
                if a[i].volume <= 1.25f32.max(pa - 1.7) {
                    run = 0;
                    continue;
                }
                active += 1;
                let mut other = 0.0f32;
                for j in i.saturating_sub(2)..=i.saturating_add(2).min(n - 1) {
                    other = other.max(b[j].volume);
                }
                if a[i].volume - pa > other - pb + 1.5 {
                    run += 1;
                    unmatched += 1;
                    if run >= 3 {
                        return false;
                    }
                } else {
                    run = 0;
                }
            }
            active > 0 && unmatched * 50 <= active
        };
        if !clear(x, y) || !clear(y, x) {
            return false;
        }
        let normalize = |frames: &[Frame]| -> Vec<[f32; BAND_COUNT]> {
            let mut avg = [0.0f32; BAND_COUNT];
            let mut energy = [0.0f32; BAND_COUNT];
            for f in frames {
                for j in 0..BAND_COUNT {
                    avg[j] += f.bands[j];
                    energy[j] += f.bands[j] * f.bands[j];
                }
            }
            let mut scale = [0.0f32; BAND_COUNT];
            for j in 0..BAND_COUNT {
                avg[j] /= n as f32;
                let var = (energy[j] / n as f32 - avg[j] * avg[j]).max(0.0);
                scale[j] = 1.0 / (var.sqrt() + 0.05);
            }
            frames
                .iter()
                .map(|f| {
                    let mut out = [0.0f32; BAND_COUNT];
                    for j in 0..BAND_COUNT {
                        out[j] = (f.bands[j] - avg[j]) * scale[j];
                    }
                    out
                })
                .collect()
        };
        let (u, v) = (normalize(x), normalize(y));
        let support = |start: usize, end: usize| -> f32 {
            let mut xx = 0.0f32;
            let mut yy = 0.0f32;
            let mut xy = 0.0f32;
            for i in start..end {
                for j in 0..BAND_COUNT {
                    xx += u[i][j] * u[i][j];
                    yy += v[i][j] * v[i][j];
                    xy += u[i][j] * v[i][j];
                }
            }
            xy / (xx * yy).max(0.0001).sqrt()
        };
        if support(0, n) < 0.78 {
            return false;
        }
        for i in 0..=(n - 12) {
            if support(i, i + 12) < 0.75 {
                return false;
            }
        }
        true
    }

    /// Mac 74 `EchoAudio.isolatedPeaks`: narrow spectral peaks present on only
    /// one input. Large means an independent voice is likely present.
    fn isolated_peaks(&mut self, start: i64, length: usize, shift: i64) -> Option<Vec<f32>> {
        if start < 0 || start + shift < 0 || !(12..=1201).contains(&length) {
            return None;
        }
        let x = isolated_peak_bands(&mut self.mic, start, length)?;
        let y = isolated_peak_bands(&mut self.meeting, start + shift, length)?;
        const BINS: usize = 156;
        let count = length - 2;
        let mut excess = vec![0.0f32; count];
        for i in 0..count {
            let mut l = 0.0f32;
            let mut r = 0.0f32;
            for j in 0..BINS {
                let k = i * BINS + j;
                let prev = if i > 0 { (i - 1) * BINS + j } else { k };
                let next = if i + 1 < count { (i + 1) * BINS + j } else { k };
                let xmax = x[k].max(x[prev]).max(x[next]);
                let ymax = y[k].max(y[prev]).max(y[next]);
                let u = (x[k] - 6.0 * ymax).max(0.0);
                let v = (y[k] - 6.0 * xmax).max(0.0);
                l += u * u;
                r += v * v;
            }
            excess[i] = (l.max(r) / BINS as f32).sqrt();
        }
        Some(excess)
    }

    /// Mac 74 `EchoAudio.noIndependentPeaks`: no narrowband independent peak
    /// above 0.14 across the aligned segment.
    fn no_independent_peaks(&mut self, start_ms: i64, end_ms: i64, delay: f64) -> bool {
        let start = (start_ms as f64 / 1000.0 * FRAME_RATE) as i64;
        let end = (end_ms as f64 / 1000.0 * FRAME_RATE) as i64;
        let n = end - start;
        if n < 12 {
            return false;
        }
        let shift = (delay * FRAME_RATE).round() as i64;
        let Some(peaks) = self.isolated_peaks(start, n as usize, shift) else {
            return false;
        };
        peaks.iter().all(|&p| p < 0.14)
    }

    /// Mac 74 `EchoAudio.localSupport`: per-frame safety mask for an excerpt.
    /// Rejects narrowband peaks >0.085 (±12 frames), clipped / envelope
    /// outliers ±4, and any 12-frame band correlation below 0.61 (±5).
    fn local_support(&mut self, start_ms: i64, end_ms: i64, delay: f64) -> Option<Vec<bool>> {
        let first = (start_ms as f64 / 1000.0 * FRAME_RATE) as i64;
        let last = (end_ms as f64 / 1000.0 * FRAME_RATE) as i64;
        let n = last - first;
        let offset = (delay * FRAME_RATE).round() as i64;
        if first < 0 || n < 80 || first + offset < 0 {
            return None;
        }
        if !self.ensure_page(first.min(first + offset), last.max(last + offset)) {
            return None;
        }
        let base = self.base;
        let l = (first - base) as usize;
        let m = (first + offset - base) as usize;
        let n = n as usize;
        if l + n > self.page_mic.len() || m + n > self.page_meeting.len() {
            return None;
        }
        if self.mixed_playback(first, last, offset, true) {
            return None;
        }
        let peaks = self.isolated_peaks(first, n, offset)?;
        let x = &self.page_mic[l..l + n];
        let y = &self.page_meeting[m..m + n];
        let normalize = |frames: &[Frame]| -> Vec<[f32; BAND_COUNT]> {
            let mut mean = [0.0f32; BAND_COUNT];
            for f in frames {
                for j in 0..BAND_COUNT {
                    mean[j] += f.bands[j];
                }
            }
            for v in &mut mean {
                *v /= n as f32;
            }
            let mut variance = [0.0f32; BAND_COUNT];
            for f in frames {
                for j in 0..BAND_COUNT {
                    let d = f.bands[j] - mean[j];
                    variance[j] += d * d;
                }
            }
            for v in &mut variance {
                *v = (*v / n as f32).max(0.0).sqrt() + 0.05;
            }
            frames
                .iter()
                .map(|f| {
                    let mut out = [0.0f32; BAND_COUNT];
                    for j in 0..BAND_COUNT {
                        out[j] = (f.bands[j] - mean[j]) / variance[j];
                    }
                    out
                })
                .collect()
        };
        let (u, v) = (normalize(x), normalize(y));
        let mut mask = vec![true; n];
        let reject = |mask: &mut Vec<bool>, i: usize, margin: usize| {
            let s = i.saturating_sub(margin);
            let e = (i + margin).min(n - 1);
            for j in s..=e {
                mask[j] = false;
            }
        };
        for i in 0..peaks.len() {
            if peaks[i] > 0.085 {
                reject(&mut mask, i + 1, 12);
            }
        }
        let mut diff: Vec<f32> = x.iter().zip(y.iter()).map(|(a, b)| a.volume - b.volume).collect();
        diff.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let baseline = diff[n / 2];
        for i in 0..n {
            if x[i].clipped || y[i].clipped || (x[i].volume - y[i].volume - baseline).abs() > 1.9 {
                reject(&mut mask, i, 4);
            }
        }
        for i in 0..=(n - 12) {
            let mut xx = 0.0f32;
            let mut yy = 0.0f32;
            let mut xy = 0.0f32;
            for j in i..(i + 12) {
                for k in 0..BAND_COUNT {
                    xx += u[j][k] * u[j][k];
                    yy += v[j][k] * v[j][k];
                    xy += u[j][k] * v[j][k];
                }
            }
            if xy < 0.61 * (0.0001f32.max(xx * yy)).sqrt() {
                reject(&mut mask, i + 6, 5);
            }
        }
        Some(mask)
    }

    fn shared_envelope(&mut self, l: i64, r: i64, shift: i64, automatic: bool) -> bool {
        let n = (r - l) as usize;
        if n == 0
            || l < 0
            || r > self.page_mic.len() as i64
            || l + shift < 0
            || r + shift > self.page_meeting.len() as i64
        {
            return false;
        }
        let x: Vec<f32> = self.page_mic[l as usize..r as usize]
            .iter()
            .map(|f| f.volume)
            .collect();
        let y: Vec<f32> = self.page_meeting[(l + shift) as usize..(r + shift) as usize]
            .iter()
            .map(|f| f.volume)
            .collect();
        let mut sx = x.clone();
        sx.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mut sy = y.clone();
        sy.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let px = sx[9 * n / 10];
        let py = sy[9 * n / 10];
        let mx = x.iter().sum::<f32>() / n as f32;
        let my = y.iter().sum::<f32>() / n as f32;
        let mut xx = 0f32;
        let mut xy = 0f32;
        let mut yy = 0f32;
        let mut active = 0usize;
        let mut unmatched = 0usize;
        let mut run = 0usize;
        let limit = if automatic { 8 } else { 12 };
        for i in 0..n {
            let u = x[i] - mx;
            let v = y[i] - my;
            xx += u * u;
            xy += u * v;
            yy += v * v;
            if x[i] > 1.25f32.max(px - 1.7) {
                active += 1;
                let lo = i.saturating_sub(2);
                let hi = (i + 2).min(n - 1);
                let nearby = y[lo..=hi].iter().cloned().fold(0f32, f32::max);
                if x[i] - px > nearby - py + 1.5 {
                    unmatched += 1;
                    run += 1;
                    if run >= limit {
                        return false;
                    }
                    continue;
                }
            }
            run = 0;
        }
        if active == 0
            || xx * yy <= 0.0001
            || unmatched * 100 >= active * if automatic { 5 } else { 8 }
        {
            return false;
        }
        if xy / (xx * yy).sqrt() < if automatic { 0.60 } else { 0.45 } {
            return false;
        }
        !self.mixed_playback(l + self.base, r + self.base, shift, false)
    }

    /// Mac 74 `mixedPlayback`: align the 8 kHz envelopes at a fine lag and
    /// reject only when the adaptive residual has no independent local voice.
    fn mixed_playback(
        &mut self,
        start: i64,
        stop: i64,
        shift: i64,
        strong_direct_only: bool,
    ) -> bool {
        let frames = (stop - start).max(0) as usize;
        if frames <= 2 {
            return true;
        }
        let Some(x) = read_pcm_downsampled(&mut self.mic, start, frames) else {
            return true;
        };
        let Some(y) = read_pcm_downsampled(&mut self.meeting, start + shift, frames) else {
            return true;
        };
        if x.is_empty() || x.len() != y.len() {
            return true;
        }
        let margin = 96usize;
        if x.len() <= 2 * margin {
            return true;
        }
        let n = x.len() - 2 * margin;
        let mut sums = vec![0f64; 2 * margin + 1];
        for i in 0..=2 * margin {
            let mut s = 0f64;
            for j in 0..n {
                s += x[margin + j] as f64 * y[i + j] as f64;
            }
            sums[i] = s;
        }
        let xx: f64 = (0..n).map(|j| x[margin + j] as f64 * x[margin + j] as f64).sum();
        let mut yy: f64 = (0..n).map(|j| y[j] as f64 * y[j] as f64).sum();
        let mut best = 0f64;
        let mut gain = 0f64;
        let mut lag = 0i64;
        for i in 0..=2 * margin {
            if i > 0 {
                let add = y[n + i - 1] as f64;
                let drop = y[i - 1] as f64;
                yy += add * add - drop * drop;
            }
            let cross = sums[i];
            let power = cross * cross / (xx * yy).max(1.0);
            if power > best {
                best = power;
                gain = cross / yy.max(1.0);
                lag = i as i64 - margin as i64;
            }
        }
        if strong_direct_only && best < 0.80 * 0.80 {
            return false;
        }
        if best < 0.38 * 0.38 {
            return false;
        }
        residual_speech(&x, &y, lag, gain)
    }

    /// Mac `EchoAudio.corroborates` (only used for exact long sentences when
    /// the acoustic gates are not clear). Waveform correlation at 8 kHz over
    /// ±50 ms (800 8 kHz frames), in 1024-frame blocks with energy smoothing.
    fn corroborates_at(&mut self, start_ms: i64, end_ms: i64, delay: f64) -> bool {
        let start = start_ms as f64 / 1000.0;
        let end = end_ms as f64 / 1000.0;
        if start_ms < 0
            || end_ms <= start_ms
            || end_ms > MAX_DIAGNOSTIC_END_MS
            || end - start > 60.0
        {
            return false;
        }
        let count = ((end - start) * CORROBORATE_RATE) as usize;
        let offset = (start * CORROBORATE_RATE) as usize;
        let other = offset as i64 + (delay * CORROBORATE_RATE).round() as i64 - 400;
        if other < 0 || count < CORROBORATE_MIN_FRAMES || count > CORROBORATE_MAX_FRAMES {
            return false;
        }
        let Some(x) = read_differences(&mut self.mic, offset, count) else {
            return false;
        };
        let Some(y) = read_differences(&mut self.meeting, other as usize, count + 800) else {
            return false;
        };
        if x.len() != count || y.len() != count + 800 {
            return false;
        }

        let blocks = count / CORROBORATE_BLOCK;
        let mut strong = 0usize;
        let mut matched = 0usize;
        let mut gap = 0usize;
        for block in 0..blocks {
            let k = block * CORROBORATE_BLOCK;
            let mut left = CORROBORATE_ENERGY_FLOOR;
            let mut right = CORROBORATE_ENERGY_FLOOR;
            for j in 0..CORROBORATE_BLOCK {
                left += x[k + j] * x[k + j];
                right += y[k + j] * y[k + j];
            }
            let mut peak = 0.0f64;
            for lag in 0..=CORROBORATE_LAG_MAX {
                if lag > 0 {
                    // Slide the 1024-sample window by one 8 kHz frame.
                    let entering = y[k + lag + CORROBORATE_BLOCK - 1];
                    let leaving = y[k + lag - 1];
                    right += entering * entering - leaving * leaving;
                }
                let mut corr = 0.0f64;
                let xs = &x[k..k + CORROBORATE_BLOCK];
                let ys = &y[k + lag..k + lag + CORROBORATE_BLOCK];
                for j in 0..CORROBORATE_BLOCK {
                    corr += xs[j] * ys[j];
                }
                let value = corr * corr / (left * right);
                if value > peak {
                    peak = value;
                }
            }
            if peak > CORROBORATE_STRONG {
                strong += 1;
            }
            if peak > CORROBORATE_MATCH {
                matched += 1;
                gap = 0;
            } else {
                gap += 1;
            }
            if gap >= CORROBORATE_GAP_LIMIT {
                return false;
            }
        }
        strong >= 2 && matched * 5 >= blocks * 2
    }
}

fn open_audio_or_fault(mic_pcm: &Path, meeting_pcm: &Path) -> Result<EchoAudio, Fault> {
    EchoAudio::open(mic_pcm, meeting_pcm).ok_or_else(|| {
        Fault::new(
            codes::ASSET_MISSING,
            format!(
                "无法读取双轨 PCM：{} / {}",
                mic_pcm.display(),
                meeting_pcm.display()
            ),
        )
    })
}

#[cfg(test)]
mod internal_tests {
    use super::*;

    #[test]
    fn number_semantics_match_swift_numeric_type_approximation() {
        assert!(is_number_char('三'));
        assert!(is_number_char('万'));
        assert!(is_number_char('〇'));
        assert!(is_number_char('5'));
        assert!(!is_number_char('两'));
        assert!(!is_number_char('周'));
        assert!(!is_number_char('a'));
    }

    #[test]
    fn placeholder_speaker_names_are_rejected() {
        assert!(is_placeholder_speaker_name("说话人 1"));
        assert!(is_placeholder_speaker_name("说话人12"));
        assert!(!is_placeholder_speaker_name("林晨"));
        assert!(!is_placeholder_speaker_name("说话人"));
        assert!(!is_placeholder_speaker_name("说话人A"));
    }

    #[test]
    fn cosine_similarity_invalid_inputs_return_minus_one() {
        assert_eq!(cosine_similarity(&[], &[]), -1.0);
        assert_eq!(cosine_similarity(&[1.0], &[1.0, 2.0]), -1.0);
        assert_eq!(cosine_similarity(&[0.0, 0.0], &[1.0, 2.0]), -1.0);
        assert_eq!(cosine_similarity(&[f32::NAN], &[1.0]), -1.0);
        assert!((cosine_similarity(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!((cosine_similarity(&[1.0, 0.0], &[0.0, 1.0])).abs() < 1e-6);
    }

    #[test]
    fn join_spacing_uses_only_swift_boundary_punctuation() {
        assert!(join_needs_space("hello", "world"));
        assert!(!join_needs_space("你好", "Hello"));
        assert!(!join_needs_space("hello", "你好"));
        assert!(join_needs_space("word.", "A"));
        assert!(join_needs_space("A", "1"));
        assert!(!join_needs_space("A", "."));
        assert!(!join_needs_space("\"", "A"));
        assert!(!join_needs_space("", "A"));
        assert!(!join_needs_space("A", ""));
    }

    fn excerpt_seg(track: Track, start_ms: i64, end_ms: i64, text: &str, id: &str, ordinal: i64) -> Segment {
        Segment {
            id: id.into(),
            ordinal,
            track,
            start_ms,
            end_ms,
            raw: text.into(),
            display: text.into(),
            speaker_id: Some("sp-1".into()),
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

    fn timed_chars(text: &str, start_ms: f64, step_ms: f64, shift_after: Option<(usize, f64)>) -> Vec<TimedWord> {
        text.chars()
            .enumerate()
            .map(|(i, ch)| {
                let begin = start_ms + i as f64 * step_ms
                    + shift_after.filter(|(at, _)| i >= *at).map(|(_, s)| s).unwrap_or(0.0);
                TimedWord {
                    begin_ms: begin,
                    end_ms: begin + step_ms - 5.0,
                    text: ch.to_string(),
                    punctuation: None,
                }
            })
            .collect()
    }

    #[test]
    fn tokens_and_excerpt_fold_only_a_verified_timed_prefix() {
        let prefix = "这批样机由许宁负责寄出";
        let context = "接着大家开始讨论";
        let text = format!("{prefix}{context}");
        let rows = vec![
            excerpt_seg(Track::Meeting, 12_000, 14_900, &text, "seg-1", 1),
            excerpt_seg(Track::Microphone, 12_240, 15_140, &text, "seg-2", 2),
        ];
        let remote = timed_chars(&text, 12_000.0, 100.0, Some((prefix.chars().count(), 250.0)));
        let mic = timed_chars(&text, 12_240.0, 100.0, None);
        let x = tokens_for(&rows[1], &mic);
        let y = tokens_for(&rows[0], &remote);
        assert_eq!(x.len(), text.chars().count());
        assert_eq!(y.len(), text.chars().count());
        let safe = vec![true; 240];
        let found = excerpt_for_pair(&rows, 1, 0, &x, &y, -0.24, &safe).expect("prefix excerpt");
        assert_eq!(found, (0, prefix.encode_utf16().count()));
        let literal = utf16_slice(&rows[0].raw, found.0, found.1).unwrap();
        assert_eq!(literal, prefix);
        assert!(words(&literal).len() >= 4);
        // A token gap beyond the 110 ms alignment tolerance ends the edge; the
        // remaining context stays visible (at least one third).
        assert!(text.chars().count() - prefix.chars().count() >= 3);
    }

    #[test]
    fn tokens_reject_missing_or_mismatched_word_timestamps() {
        let rows = vec![excerpt_seg(Track::Microphone, 12_240, 15_140, "甲乙丙", "seg-1", 1)];
        let bad_range = timed_chars("甲乙丙", 11_000.0, 100.0, None);
        assert!(tokens_for(&rows[0], &bad_range).is_empty());
        let bad_text = timed_chars("甲乙丁", 12_240.0, 100.0, None);
        assert!(tokens_for(&rows[0], &bad_text).is_empty());
    }

    fn fixture_wav_pcm(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name);
        let bytes = std::fs::read(path).expect("fixture wav");
        let pos = bytes
            .windows(4)
            .position(|w| w == b"data")
            .expect("data chunk");
        let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        bytes[pos + 8..pos + 8 + len].to_vec()
    }

    #[test]
    fn compress_shared_words_reads_qwen_words_and_sets_valid_excerpt() {
        let texts = [
            "这批样机由许宁负责寄出接着大家开始讨论",
            "下周三上午请大家准备材料然后一起开会",
            "今天的会议到此结束感谢各位同事参加",
        ];
        let dir = tempfile::tempdir().unwrap();
        let mut mic_raw = Vec::new();
        let mut meeting_raw = Vec::new();
        for _ in 0..3 {
            mic_raw.extend_from_slice(&fixture_wav_pcm("echo-mic.wav"));
            meeting_raw.extend_from_slice(&fixture_wav_pcm("echo-remote.wav"));
        }
        let mic_pcm = dir.path().join("microphone.pcm");
        let meeting_pcm = dir.path().join("meeting.pcm");
        std::fs::write(&mic_pcm, mic_raw).unwrap();
        std::fs::write(&meeting_pcm, meeting_raw).unwrap();
        let qdir = dir.path().join("Qwen原始转写");
        std::fs::create_dir_all(&qdir).unwrap();
        let mut mic_sentences = Vec::new();
        let mut remote_sentences = Vec::new();
        let mut rows = Vec::new();
        let mut ends = Vec::new();
        for (k, text) in texts.iter().enumerate() {
            let start = 12_000 + 28_000 * k as i64;
            let mic_start = start + 240;
            let prefix_len = text.chars().count() - 8;
            let prefix: String = text.chars().take(prefix_len).collect();
            ends.push((prefix.encode_utf16().count(), text.chars().skip(prefix_len).collect::<String>()));
            let make = |begin: f64, words: Vec<TimedWord>, text: &str| -> serde_json::Value {
                serde_json::json!({
                    "begin_time": begin,
                    "end_time": begin + 1900.0,
                    "text": text,
                    "words": words.iter().map(|w| serde_json::json!({
                        "begin_time": w.begin_ms,
                        "end_time": w.end_ms,
                        "text": w.text,
                        "punctuation": ""
                    })).collect::<Vec<_>>()
                })
            };
            mic_sentences.push(make(mic_start as f64, timed_chars(text, mic_start as f64, 100.0, None), text));
            remote_sentences.push(make(start as f64, timed_chars(text, start as f64, 100.0, Some((prefix_len, 250.0))), text));
            rows.push(excerpt_seg(Track::Meeting, start, start + 2900, text, &format!("mtg-{k}"), (2 * k + 1) as i64));
            rows.push(excerpt_seg(Track::Microphone, mic_start, mic_start + 2900, text, &format!("mic-{k}"), (2 * k + 2) as i64));
        }
        std::fs::write(qdir.join("microphone.json"), serde_json::json!({"transcripts":[{"sentences": mic_sentences}]}).to_string()).unwrap();
        std::fs::write(qdir.join("meeting.json"), serde_json::json!({"transcripts":[{"sentences": remote_sentences}]}).to_string()).unwrap();
        let mut segments = rows.clone();
        compress_shared_words(&rows, &mut segments, &[], &HashSet::new(), &mic_pcm, &meeting_pcm);
        for k in 0..3 {
            let mtg = 2 * k;
            let mic = 2 * k + 1;
            let excerpt = segments[mtg].echo_excerpt.as_ref().expect("excerpt on meeting row");
            assert_eq!(excerpt.original, mic);
            assert_eq!((excerpt.start, excerpt.end), (0, ends[k].0));
            assert_eq!(excerpt.source_time_ms, 12_240 + 28_000 * k as i64);
            assert!(segments[mtg].hidden_echo == false && segments[mic].hidden_echo == false);
            assert_eq!(segments[mtg].reading_text(), format!("…{}", ends[k].1));
        }
        // Mac 74 skips confirmed/automatic named speakers and rows in `kept`.
        let fixed = vec![Speaker {
            id: "sp-1".into(),
            name: "许宁".into(),
            confirmed: true,
            r#match: None,
            profile_id: None,
        }];
        let mut guarded = rows.clone();
        compress_shared_words(&rows, &mut guarded, &fixed, &HashSet::new(), &mic_pcm, &meeting_pcm);
        assert!(guarded.iter().all(|s| s.echo_excerpt.is_none()), "fixed speaker must not receive excerpt");
        let mut kept_rows = rows.clone();
        let kept: HashSet<usize> = [0usize].into_iter().collect();
        compress_shared_words(&rows, &mut kept_rows, &[], &kept, &mic_pcm, &meeting_pcm);
        assert!(kept_rows[0].echo_excerpt.is_none(), "kept meeting row must not receive excerpt");
        assert!(kept_rows.iter().all(|s| s.echo_excerpt.is_none()), "removing one of three pairs also leaves too few corroborating neighbours");
    }

    #[test]
    fn repeated_speech_for_review_uses_qwen_ticks_and_respects_reviewable_tracks() {
        let text = "这批样机由许宁负责寄出接着大家开始讨论";
        let dir = tempfile::tempdir().unwrap();
        // Local-first: the microphone is the original at 12.0 s, meeting echo at 12.24 s.
        std::fs::write(dir.path().join("microphone.pcm"), fixture_wav_pcm("echo-remote.wav")).unwrap();
        std::fs::write(dir.path().join("meeting.pcm"), fixture_wav_pcm("echo-mic.wav")).unwrap();
        let qdir = dir.path().join("Qwen原始转写");
        std::fs::create_dir_all(&qdir).unwrap();
        let sentence = |start: f64, words: Vec<TimedWord>| {
            serde_json::json!({
                "transcripts": [{"sentences": [{
                    "begin_time": start,
                    "end_time": start + 1900.0,
                    "text": text,
                    "words": words.iter().map(|w| serde_json::json!({
                        "begin_time": w.begin_ms,
                        "end_time": w.end_ms,
                        "text": w.text,
                        "punctuation": ""
                    })).collect::<Vec<_>>()
                }]}]
            })
        };
        std::fs::write(
            qdir.join("microphone.json"),
            sentence(12_000.0, timed_chars(text, 12_000.0, 100.0, None)).to_string(),
        )
        .unwrap();
        std::fs::write(
            qdir.join("meeting.json"),
            sentence(12_240.0, timed_chars(text, 12_240.0, 100.0, None)).to_string(),
        )
        .unwrap();
        let mut rows = vec![
            excerpt_seg(Track::Meeting, 12_240, 15_140, &text, "seg-1", 1),
            excerpt_seg(Track::Microphone, 12_000, 14_900, &text, "seg-2", 2),
        ];
        rows[0].speaker_id = Some("sp-2".into());
        let speakers = vec![
            Speaker {
                id: "sp-1".into(),
                name: "许宁".into(),
                confirmed: false,
                r#match: None,
                profile_id: None,
            },
            Speaker {
                id: "sp-2".into(),
                name: "林晨".into(),
                confirmed: false,
                r#match: None,
                profile_id: None,
            },
        ];
        let pairs = review_pairs(
            &rows,
            &speakers,
            &dir.path().join("microphone.pcm"),
            &dir.path().join("meeting.pcm"),
        )
        .unwrap();
        assert_eq!(pairs.len(), 1, "Qwen ticks provide the repeated review pair");
        assert_eq!((pairs[0].id, pairs[0].remote), (1, 0));
        assert!((pairs[0].delay - 0.24).abs() < 0.05, "delay {}", pairs[0].delay);
        assert!(pairs[0].keep_mic, "local-first repeated speech keeps the microphone row");
        // Confirmed different names on both sides block reviewableTracks and samePassage.
        let mut named = speakers.clone();
        named[0].confirmed = true;
        named[1].confirmed = true;
        let blocked = review_pairs(
            &rows,
            &named,
            &dir.path().join("microphone.pcm"),
            &dir.path().join("meeting.pcm"),
        )
        .unwrap();
        assert!(blocked.is_empty(), "confirmed different speakers must not receive a review pair");
    }

    #[test]
    fn bidirectional_support_accepts_the_echo_fixture() {
        let dir = tempfile::tempdir().unwrap();
        let mic = dir.path().join("microphone.pcm");
        let meeting = dir.path().join("meeting.pcm");
        std::fs::write(&mic, fixture_wav_pcm("echo-mic.wav")).unwrap();
        std::fs::write(&meeting, fixture_wav_pcm("echo-remote.wav")).unwrap();
        let mut audio = EchoAudio::open(&mic, &meeting).unwrap();
        assert!(audio.bidirectional_support(12_240, 15_140, -0.24));
        assert!(!audio.bidirectional_support(12_240, 15_140, 0.9), "wrong delay must fail");
    }

    #[test]
    fn no_independent_peaks_accepts_the_echo_fixture() {
        let dir = tempfile::tempdir().unwrap();
        let mic = dir.path().join("microphone.pcm");
        let meeting = dir.path().join("meeting.pcm");
        std::fs::write(&mic, fixture_wav_pcm("echo-mic.wav")).unwrap();
        std::fs::write(&meeting, fixture_wav_pcm("echo-remote.wav")).unwrap();
        let mut audio = EchoAudio::open(&mic, &meeting).unwrap();
        assert!(audio.no_independent_peaks(12_240, 15_140, -0.24));
        assert!(!audio.no_independent_peaks(12_240, 15_140, 0.9), "misaligned spectra must not pass");
    }

    #[test]
    fn local_support_accepts_the_echo_fixture() {
        let dir = tempfile::tempdir().unwrap();
        let mic = dir.path().join("microphone.pcm");
        let meeting = dir.path().join("meeting.pcm");
        std::fs::write(&mic, fixture_wav_pcm("echo-mic.wav")).unwrap();
        std::fs::write(&meeting, fixture_wav_pcm("echo-remote.wav")).unwrap();
        let mut audio = EchoAudio::open(&mic, &meeting).unwrap();
        let safe = audio.local_support(12_240, 15_140, -0.24).expect("mask");
        let passed = safe.iter().filter(|&&b| b).count();
        assert!(passed * 2 > safe.len(), "safe {passed}/{}", safe.len());
        assert!(audio.local_support(12_240, 15_140, 0.9).is_none() || !audio.local_support(12_240, 15_140, 0.9).unwrap().iter().any(|&b| b));
    }

    #[test]
    fn compatible_opens_small_edits_but_vetoes_changed_numbers() {
        assert!(compatible_text(
            "这批样机由许宁负责寄出接着大家开始讨论",
            "这批样机由许宁负责寄出接着大家开始讨论"
        ));
        assert!(compatible_text(
            "这批样机由许宁负责寄出接着大家开始讨论",
            "这批样机由许宁负责寄出接着大家开始谈论"
        ));
        assert!(!compatible_text("这批样机由许宁负责寄出预算300元", "这批样机由许宁负责寄出预算400元"));
        assert!(!compatible_text("预算300元", "预算400元"), "short or digit-changing pairs must not open");
        assert!(!compatible_text("这批样机由许宁负责寄出接着大家开始讨论", "短句"));
    }

    #[test]
    fn repeated_speech_auto_folds_three_strict_corroborated_pairs() {
        let texts = [
            "这批样机由许宁负责寄出接着大家开始讨论",
            "下周三上午请大家准备材料然后一起开会",
            "今天的会议到此结束感谢各位同事参加",
        ];
        let dir = tempfile::tempdir().unwrap();
        let mic_pcm = dir.path().join("microphone.pcm");
        let meeting_pcm = dir.path().join("meeting.pcm");
        // Local-first direction: microphone has the original speech; the
        // network track carries the later echo (+0.24 s).
        let mic_unit = fixture_wav_pcm("echo-remote.wav");
        let meeting_unit = fixture_wav_pcm("echo-mic.wav");
        let mut mic_raw = Vec::new();
        let mut meeting_raw = Vec::new();
        for _ in 0..3 {
            mic_raw.extend_from_slice(&mic_unit);
            meeting_raw.extend_from_slice(&meeting_unit);
        }
        std::fs::write(&mic_pcm, mic_raw).unwrap();
        std::fs::write(&meeting_pcm, meeting_raw).unwrap();
        let qdir = dir.path().join("Qwen原始转写");
        std::fs::create_dir_all(&qdir).unwrap();
        let sentence = |text: &str, start: f64| -> serde_json::Value {
            let words = timed_chars(text, start, 100.0, None);
            serde_json::json!({
                "begin_time": start,
                "end_time": start + 1900.0,
                "text": text,
                "words": words.iter().map(|w| serde_json::json!({
                    "begin_time": w.begin_ms,
                    "end_time": w.end_ms,
                    "text": w.text,
                    "punctuation": ""
                })).collect::<Vec<_>>()
            })
        };
        let mut mic_sentences = Vec::new();
        let mut meeting_sentences = Vec::new();
        let mut rows = Vec::new();
        for (k, text) in texts.iter().enumerate() {
            let start = 12_000 + 28_000 * k as i64;
            mic_sentences.push(sentence(text, start as f64));
            meeting_sentences.push(sentence(text, (start + 240) as f64));
            rows.push(excerpt_seg(Track::Microphone, start, start + 2900, text, &format!("mic-{k}"), (2 * k + 1) as i64));
            rows.push(excerpt_seg(Track::Meeting, start + 240, start + 3140, text, &format!("mtg-{k}"), (2 * k + 2) as i64));
        }
        std::fs::write(qdir.join("microphone.json"), serde_json::json!({"transcripts":[{"sentences": mic_sentences}]}).to_string()).unwrap();
        std::fs::write(qdir.join("meeting.json"), serde_json::json!({"transcripts":[{"sentences": meeting_sentences}]}).to_string()).unwrap();
        let speakers = vec![Speaker {
            id: "sp-1".into(),
            name: "说话人 1".into(),
            confirmed: false,
            r#match: None,
            profile_id: None,
        }];
        let mut segments = rows.clone();
        apply_repeated_speech_auto(&rows, &mut segments, &speakers, &HashSet::new(), &mic_pcm, &meeting_pcm);
        for k in 0..3 {
            let mic = 2 * k;
            let mtg = 2 * k + 1;
            assert!(!segments[mic].hidden_echo);
            assert_eq!(segments[mic].paired_index, Some(mtg), "earlier local row carries both playback targets");
            assert!(segments[mtg].hidden_echo, "later repeated row is folded");
            assert!(segments[mtg].possible_echo);
            assert_eq!(segments[mic].possible_echo, false);
        }
    }
}
