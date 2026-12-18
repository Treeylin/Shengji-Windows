use crate::glossary;
use crate::echo::cosine_similarity;
use crate::resources::sha256_file;
use crate::service::{Engine, EnrollmentRuntime};
use crate::util::*;
use crate::voice_embed::{cosine, normalize, VoiceEmbedder};
use rusqlite::{params, OptionalExtension};
use shengji_domain as domain;
use shengji_domain::types::*;
use shengji_domain::{codes, Fault};
use shengji_store::emit_tx;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Clip {
    pub track: Track,
    pub start_frame: u64,
    pub end_frame: u64,
}

impl Clip {
    pub fn seconds(&self) -> f64 {
        (self.end_frame.saturating_sub(self.start_frame)) as f64 / 48000.0
    }
}

pub fn clip_quality(samples: &[i16]) -> Option<f32> {
    if samples.is_empty() {
        return None;
    }
    let mut sum_sq = 0f64;
    let mut clipped = 0usize;
    let mut active = 0usize;
    for &s in samples {
        let v = s as f64 / 32768.0;
        sum_sq += v * v;
        if s.abs() >= 32700 {
            clipped += 1;
        }
        if s.abs() >= 491 {
            active += 1;
        }
    }
    let rms = (sum_sq / samples.len() as f64).sqrt();
    if rms < 0.012 {
        return None;
    }
    if clipped * 100 > samples.len() {
        return None;
    }
    if active * 12 < samples.len() {
        return None;
    }
    Some(rms as f32)
}

pub fn read_clip(path: &std::path::Path, start_frame: u64, end_frame: u64) -> Result<Vec<i16>, Fault> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)
        .map_err(|e| Fault::new(codes::ASSET_MISSING, format!("无法读取音轨：{e}")))?;
    file.seek(SeekFrom::Start(start_frame * 2)).map_err(io_fault)?;
    let len = (end_frame.saturating_sub(start_frame)) * 2;
    let mut buf = vec![0u8; len as usize];
    file.read_exact(&mut buf).map_err(io_fault)?;
    let mut out = Vec::with_capacity(buf.len() / 2);
    for c in buf.chunks_exact(2) {
        out.push(i16::from_le_bytes([c[0], c[1]]));
    }
    Ok(out)
}

fn overlaps_other(candidate: &domain::Segment, others: &[domain::Segment], track: Track) -> bool {
    let c0 = candidate.start_ms;
    let c1 = candidate.end_ms;
    others.iter().any(|o| {
        o.track == track
            && o.speaker_id != candidate.speaker_id
            && (o.end_ms.min(c1) - o.start_ms.max(c0)) > 180
    })
}

pub fn clips_for_speaker(
    segments: &[domain::Segment],
    speaker_id: &str,
    meeting_id: &str,
    root: &std::path::Path,
) -> Vec<Clip> {
    let mut selected: Vec<domain::Segment> = Vec::new();
    let meeting_segments: Vec<&domain::Segment> =
        segments.iter().filter(|s| s.track == Track::Meeting).collect();
    let mut candidates: Vec<&domain::Segment> = segments
        .iter()
        .filter(|s| {
            s.speaker_id.as_deref() == Some(speaker_id)
                && !s.possible_echo
                && !s.hidden_echo
                && s.end_ms > s.start_ms
                && s.start_ms >= 0
                && s.end_ms <= 48 * 3600 * 1000
                && (s.end_ms - s.start_ms) >= 2550
        })
        .collect();
    candidates.sort_by(|a, b| (b.end_ms - b.start_ms).cmp(&(a.end_ms - a.start_ms)));
    let mut per_track: BTreeMap<Track, usize> = BTreeMap::new();
    for cand in candidates {
        if per_track.get(&cand.track).copied().unwrap_or(0) >= 3 || selected.len() >= 6 {
            continue;
        }
        if overlaps_other(cand, segments, cand.track) {
            continue;
        }
        if cand.track == Track::Microphone
            && meeting_segments.iter().any(|m| {
                (m.end_ms.min(cand.end_ms) - m.start_ms.max(cand.start_ms)) > 180
            })
        {
            continue;
        }
        if selected.iter().any(|s| {
            s.track == cand.track
                && (s.end_ms.min(cand.end_ms) - s.start_ms.max(cand.start_ms)) > 180
        }) {
            continue;
        }
        *per_track.entry(cand.track).or_default() += 1;
        selected.push(cand.clone());
    }
    let _ = (meeting_id, root);
    let mut clips = Vec::new();
    for seg in selected {
        let start = ((seg.start_ms + 150).max(0) as u64) * 48;
        let end = ((seg.end_ms - 150).max(0) as u64) * 48;
        if end <= start {
            continue;
        }
        if end - start >= 6 * 48000 {
            let mid = start + (end - start) / 2;
            let a_end = (start + 5 * 48000).min(mid);
            let b_end = (mid + 5 * 48000).min(end);
            if a_end > start + 2 * 48000 {
                clips.push(Clip { track: seg.track, start_frame: start, end_frame: a_end });
            }
            if b_end > mid + 2 * 48000 {
                clips.push(Clip { track: seg.track, start_frame: mid, end_frame: b_end });
            }
        } else if end - start >= 2 * 48000 {
            clips.push(Clip { track: seg.track, start_frame: start, end_frame: end });
        }
    }
    clips
}

fn pcm_path(engine: &Engine, meeting_id: &str, track: Track) -> PathBuf {
    engine.store.pcm_path(meeting_id, track)
}

pub fn embed_clip(embedder: &VoiceEmbedder, samples: &[i16]) -> Result<Vec<f32>, Fault> {
    embedder.embed_pcm48(samples)
}

pub fn model_version(resources: &crate::resources::Resources) -> String {
    sha256_file(&resources.speaker_embedding()).unwrap_or_default()
}

pub fn protect_vector(v: &[f32]) -> Result<Vec<u8>, Fault> {
    let mut bytes = Vec::with_capacity(v.len() * 4);
    for x in v {
        bytes.extend_from_slice(&x.to_le_bytes());
    }
    shengji_platform::system::protect_bytes(&bytes)
}

pub fn unprotect_vector(bytes: &[u8]) -> Result<Vec<f32>, Fault> {
    let raw = shengji_platform::system::unprotect_bytes(bytes)?;
    let mut out = Vec::with_capacity(raw.len() / 4);
    for c in raw.chunks_exact(4) {
        out.push(f32::from_le_bytes([c[0], c[1], c[2], c[3]]));
    }
    Ok(normalize(out))
}

// ---------------------------------------------------------------------------
// Voiceprint candidate matching (docs/specs/speech.md §2.7)
//
// The Windows build ships a different speaker model than the Mac reference
// (3D-Speaker ERes2Net vs Community-1), so the Mac thresholds are kept only as
// a conservative "candidate, never automatic" gate until calibrated. These
// pure functions contain the scoring/selection rules so they can be tested
// without the model; `Engine::voice_candidate_decisions` loads clips, profile
// samples and vectors and calls them.
// ---------------------------------------------------------------------------

/// Per-query minimum similarity for a candidate.
pub const VOICE_CANDIDATE_TOP_AVERAGED: f32 = 0.66;
pub const VOICE_CANDIDATE_QUERY_MIN: f32 = 0.60;
pub const VOICE_CANDIDATE_LEAD: f32 = 0.06;
/// Cross-track comparisons lose this much similarity (Mac `score` rule).
pub const VOICE_TRACK_PENALTY: f32 = 0.05;

#[derive(Clone, Debug)]
pub struct VoiceQueryVector {
    pub track: Track,
    pub vector: Vec<f32>,
}

#[derive(Clone, Debug)]
pub struct VoiceProfileSampleVector {
    pub origin_id: String,
    pub track: Track,
    pub start_frame: Option<i64>,
    pub end_frame: Option<i64>,
    pub vector: Vec<f32>,
}

#[derive(Clone, Debug)]
pub struct VoiceProfileVectors {
    pub id: String,
    pub name: String,
    pub samples: Vec<VoiceProfileSampleVector>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VoiceProfileScore {
    pub profile_id: String,
    pub profile_name: String,
    /// Mean over query clips of the best (track-penalised) similarity to this
    /// profile's samples (the "档案强度").
    pub average: f32,
    /// Lowest per-query best similarity (逐查询最低).
    pub min_query: f32,
    /// Mean lead over the runner-up profile across query clips (领先第二名平均).
    pub lead: f32,
    pub query_count: usize,
    pub per_query: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VoiceCandidate {
    pub speaker_id: String,
    pub profile_id: String,
    pub profile_name: String,
    pub average: f32,
    pub min_query: f32,
    pub lead: f32,
    pub query_count: usize,
    /// Mac 74 automatic branch: at least two mutually consistent query clips,
    /// two independently verified sample groups and an independent-group lead.
    pub automatic: bool,
}

#[derive(Clone, Debug)]
pub struct SpeakerVoiceDecision {
    pub speaker_id: String,
    /// `Some` only when the profile passed every candidate gate, was not
    /// occupied by a confirmed/automatic name and was uniquely hit.
    pub candidate: Option<VoiceCandidate>,
    /// Best-scoring profile regardless of thresholds (diagnostics/tests).
    pub top: Option<VoiceProfileScore>,
    pub query_count: usize,
}

/// Computes per-profile strength, per-query minimum and lead for one speaker's
/// query clips. Profiles without samples, or with samples of a different
/// vector dimension, are skipped (never truncated/padded).
pub fn score_voice_profiles(
    queries: &[VoiceQueryVector],
    profiles: &[VoiceProfileVectors],
) -> Vec<VoiceProfileScore> {
    if queries.is_empty() {
        return Vec::new();
    }
    // per_profile[pi][qi] = best score of profile pi for query qi
    let mut per_profile: Vec<Option<Vec<f32>>> = Vec::with_capacity(profiles.len());
    for profile in profiles {
        if profile.samples.is_empty() {
            per_profile.push(None);
            continue;
        }
        let mut compatible = true;
        let mut values: Vec<f32> = Vec::with_capacity(queries.len());
        for query in queries {
            let mut best = f32::NEG_INFINITY;
            for sample in &profile.samples {
                if sample.vector.len() != query.vector.len() {
                    compatible = false;
                    break;
                }
                let similarity = cosine(&query.vector, &sample.vector)
                    - if query.track == sample.track {
                        0.0
                    } else {
                        VOICE_TRACK_PENALTY
                    };
                if similarity > best {
                    best = similarity;
                }
            }
            if !compatible {
                break;
            }
            values.push(best);
        }
        if compatible {
            per_profile.push(Some(values));
        } else {
            per_profile.push(None);
        }
    }
    let mut out = Vec::new();
    for (pi, profile) in profiles.iter().enumerate() {
        let Some(values) = per_profile[pi].as_ref() else {
            continue;
        };
        let average = values.iter().sum::<f32>() / values.len() as f32;
        let min_query = values
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min);
        let mut lead_sum = 0.0f32;
        for qi in 0..queries.len() {
            let mut other_best = 0.0f32;
            for (pj, other) in per_profile.iter().enumerate() {
                if pj == pi {
                    continue;
                }
                if let Some(other_values) = other {
                    other_best = other_best.max(other_values[qi]);
                }
            }
            if values[qi] >= other_best - 1e-6 {
                lead_sum += (values[qi] - other_best).max(0.0);
            }
        }
        out.push(VoiceProfileScore {
            profile_id: profile.id.clone(),
            profile_name: profile.name.clone(),
            average,
            min_query,
            lead: lead_sum / queries.len() as f32,
            query_count: queries.len(),
            per_query: values.clone(),
        });
    }
    out
}

/// Returns the strongest profile for one speaker if it passes every candidate
/// gate: average >= 0.66, per-query minimum >= 0.60, lead >= 0.06, and the
/// profile name is not already occupied (confirmed or automatic name).
pub fn qualified_voice_match(
    scores: &[VoiceProfileScore],
    occupied_names: &HashSet<String>,
) -> Option<VoiceProfileScore> {
    let top = best_profile_score(scores)?.clone();
    if top.average < VOICE_CANDIDATE_TOP_AVERAGED
        || top.min_query < VOICE_CANDIDATE_QUERY_MIN
        || top.lead < VOICE_CANDIDATE_LEAD
    {
        return None;
    }
    if occupied_names.contains(&top.profile_name) {
        return None;
    }
    Some(top)
}

fn best_profile_score(scores: &[VoiceProfileScore]) -> Option<&VoiceProfileScore> {
    scores.iter().max_by(|a, b| {
        a.average
            .partial_cmp(&b.average)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.profile_id.cmp(&a.profile_id))
    })
}

/// Applies the per-speaker gate and the unique-profile rule: if two or more
/// candidate speakers hit the same profile, all of them are discarded (one
/// profile cannot be two people in one meeting).
pub fn select_voice_candidates(
    inputs: &[(String, Vec<VoiceProfileScore>)],
    occupied_names: &HashSet<String>,
) -> Vec<VoiceCandidate> {
    let mut tentative: Vec<VoiceCandidate> = Vec::new();
    for (speaker_id, scores) in inputs {
        if let Some(top) = qualified_voice_match(scores, occupied_names) {
            tentative.push(VoiceCandidate {
                speaker_id: speaker_id.clone(),
                profile_id: top.profile_id,
                profile_name: top.profile_name,
                average: top.average,
                min_query: top.min_query,
                lead: top.lead,
                query_count: top.query_count,
                automatic: false,
            });
        }
    }
    let mut hits: HashMap<String, usize> = HashMap::new();
    for candidate in &tentative {
        *hits.entry(candidate.profile_id.clone()).or_default() += 1;
    }
    tentative
        .into_iter()
        .filter(|candidate| hits.get(&candidate.profile_id) == Some(&1))
        .collect()
}

/// Speaker rows that may receive a candidate: unconfirmed, not rejected, not
/// manual/automatic, and either without a voice match or with a recomputable
/// candidate match. Confirmed/manual/rejected rows are never overwritten.
pub fn speaker_is_voice_candidate(speaker: &Speaker) -> bool {
    !speaker.confirmed
        && matches!(speaker.r#match.as_deref(), None | Some("candidate"))
}

fn voice_track_score(a: &VoiceQueryVector, b: &VoiceQueryVector) -> f32 {
    let s = cosine_similarity(&a.vector, &b.vector);
    if s < 0.0 {
        s
    } else if a.track == b.track {
        s
    } else {
        s - VOICE_TRACK_PENALTY
    }
}

fn sample_track_score(q: &VoiceQueryVector, s: &VoiceProfileSampleVector) -> f32 {
    let sim = cosine_similarity(&q.vector, &s.vector);
    if sim < 0.0 {
        sim
    } else if q.track == s.track {
        sim
    } else {
        sim - VOICE_TRACK_PENALTY
    }
}

/// Mac 74 `verifiedSamples`: within the same recording, same track,
/// non-overlapping clips with similarity ≥0.68 form a pair; two pairs from
/// different recordings that corroborate straight or crossed (≥0.76) make
/// all four samples trusted.
fn voice_verified_samples(samples: &[VoiceProfileSampleVector]) -> Vec<usize> {
    let n = samples.len();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            let a = &samples[i];
            let b = &samples[j];
            if a.origin_id != b.origin_id || a.track != b.track {
                continue;
            }
            let (Some(as_), Some(ae), Some(bs), Some(be)) =
                (a.start_frame, a.end_frame, b.start_frame, b.end_frame)
            else {
                continue;
            };
            if as_ < be && bs < ae {
                continue;
            }
            if cosine_similarity(&a.vector, &b.vector) >= 0.68 {
                pairs.push((i, j));
            }
        }
    }
    let mut verified: HashSet<usize> = HashSet::new();
    for (pi, left) in pairs.iter().enumerate() {
        for right in pairs.iter().skip(pi + 1) {
            let (a, b, c, d) = (
                &samples[left.0],
                &samples[left.1],
                &samples[right.0],
                &samples[right.1],
            );
            if a.origin_id == c.origin_id {
                continue;
            }
            let score = |x: &VoiceProfileSampleVector, y: &VoiceProfileSampleVector| {
                let sim = cosine_similarity(&x.vector, &y.vector);
                if sim < 0.0 {
                    sim
                } else if x.track == y.track {
                    sim
                } else {
                    sim - VOICE_TRACK_PENALTY
                }
            };
            let straight = score(a, c) >= 0.76 && score(b, d) >= 0.76;
            let crossed = score(a, d) >= 0.76 && score(b, c) >= 0.76;
            if straight || crossed {
                verified.insert(left.0);
                verified.insert(left.1);
                verified.insert(right.0);
                verified.insert(right.1);
            }
        }
    }
    let mut out: Vec<usize> = verified.into_iter().collect();
    out.sort_unstable();
    out
}

/// Mac 74 `Voiceprints.match` automatic branch only. Suggested matches stay
/// in the existing candidate state until the full hint/background logic is
/// ported. Requires ≥2 mutually consistent query clips, ≥2 independently
/// verified sample groups (mean ≥0.83, weakest ≥0.76, lead ≥0.13).
fn voice_automatic(
    queries: &[VoiceQueryVector],
    profile: &VoiceProfileVectors,
    top: &VoiceProfileScore,
) -> bool {
    if queries.len() < 2 {
        return false;
    }
    for i in 0..queries.len() {
        for j in i + 1..queries.len() {
            if voice_track_score(&queries[i], &queries[j]) < 0.68 {
                return false;
            }
        }
    }
    let verified = voice_verified_samples(&profile.samples);
    if verified.len() < 4 {
        return false;
    }
    let mut groups: HashMap<&str, Vec<&VoiceProfileSampleVector>> = HashMap::new();
    for index in verified {
        let sample = &profile.samples[index];
        groups.entry(sample.origin_id.as_str()).or_default().push(sample);
    }
    let runner_up = (top.average - top.lead).max(0.0);
    let independent = groups
        .values()
        .filter(|group| {
            let mut mean = 0.0f32;
            let mut weakest = f32::INFINITY;
            for q in queries {
                let best = group
                    .iter()
                    .map(|s| sample_track_score(q, s))
                    .fold(-1.0f32, f32::max);
                mean += best;
                weakest = weakest.min(best);
            }
            mean /= queries.len() as f32;
            mean >= 0.83 && weakest >= 0.76 && mean - runner_up >= 0.13
        })
        .count();
    independent >= 2
}

/// Copies selected candidates onto in-memory speakers before a new Doc is
/// persisted (initial transcription path). Names/confirmed are never changed.
pub fn apply_speaker_voice_decisions(speakers: &mut [Speaker], decisions: &[SpeakerVoiceDecision]) {
    for decision in decisions {
        if let Some(candidate) = &decision.candidate {
            if let Some(speaker) = speakers
                .iter_mut()
                .find(|s| s.id == decision.speaker_id && speaker_is_voice_candidate(s))
            {
                speaker.r#match = Some(if candidate.automatic { "automatic" } else { "candidate" }.into());
                if candidate.automatic {
                    speaker.name = candidate.profile_name.clone();
                }
                speaker.profile_id = Some(candidate.profile_id.clone());
            }
        }
    }
}

fn generic_speaker_name(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed == "待确认"
        || regex::Regex::new(r"^说话人\s*\d+$").map(|r| r.is_match(trimmed)).unwrap_or(false)
}

impl Engine {
    fn voice_consent_ok(&self, consent_id: Option<&str>) -> Result<(), Fault> {
        let ok = match consent_id {
            Some(id) => self.consent_valid(id, "voice", "")?,
            None => self.has_valid_consent("voice", "")?,
        };
        if ok {
            Ok(())
        } else {
            Err(Fault::new(codes::NO_CONSENT, "声纹样本只在本机使用，需要本人明确同意后才能采集或关联。"))
        }
    }

    pub fn voice_list(&self) -> Result<Vec<Profile>, Fault> {
        self.store.read(|conn| {
            let mut stmt = conn
                .prepare("SELECT p.id,p.name,p.verified,p.model_version,(SELECT count(*) FROM samples s WHERE s.profile_id=p.id) FROM profiles p ORDER BY p.name")
                .map_err(db_fault)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(Profile {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        verified: r.get::<_, i64>(2)? != 0,
                        model_version: r.get(3)?,
                        sample_count: r.get::<_, i64>(4)?.max(0) as usize,
                    })
                })
                .map_err(db_fault)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_fault)?;
            Ok(rows)
        })
    }

    pub fn voice_bind(
        &self,
        version_id: &str,
        segment_ids: &[String],
        profile_id: &str,
        consent_id: &str,
    ) -> Result<Doc, Fault> {
        self.voice_consent_ok(Some(consent_id))?;
        if segment_ids.is_empty() {
            return Err(Fault::new(codes::INVALID_REQUEST, "请选择要关联的发言。"));
        }
        let (profile_name, _) = self.store.read(|conn| {
            let row: Option<(String, String)> = conn
                .query_row(
                    "SELECT name,model_version FROM profiles WHERE id=?1",
                    params![profile_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(db_fault)?;
            row.ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到所选声纹档案。"))
        })?;
        self.store.tx(|tx| {
            let doc = load_doc(tx, version_id)?
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这份逐字稿。"))?;
            let segments = load_segments(tx, version_id)?;
            let mut speakers: HashSet<String> = HashSet::new();
            for sid in segment_ids {
                let seg = segments
                    .iter()
                    .find(|s| &s.id == sid)
                    .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到所选的段落。"))?;
                let speaker = seg.speaker_id.clone().ok_or_else(|| {
                    Fault::new(codes::INVALID_REQUEST, "待确认的段落没有可关联的说话人。")
                })?;
                speakers.insert(speaker);
            }
            if speakers.len() != 1 {
                return Err(Fault::new(
                    codes::INVALID_REQUEST,
                    "所选发言不属于同一位说话人，请选择同一人的片段。",
                ));
            }
            let speaker_id = speakers.into_iter().next().unwrap();
            tx.execute(
                "UPDATE speakers SET name=?1, confirmed=1, match_state='manual', profile_id=?2 WHERE doc_id=?3 AND id=?4",
                params![profile_name, profile_id, version_id, speaker_id],
            )
            .map_err(db_fault)?;
            let _doc = doc;
            let doc = bump_doc(tx, version_id)?;
            emit_tx(
                tx,
                "voice.changed",
                Some(&doc.meeting_id),
                None,
                None,
                Some(doc.revision),
                serde_json::json!({"profileId": profile_id, "speakerId": speaker_id}),
            )?;
            Ok(doc)
        })
    }

    pub fn voice_review(
        &self,
        version_id: &str,
        speaker_id: &str,
        profile_id: &str,
        accept: bool,
    ) -> Result<Doc, Fault> {
        let profile_name: Option<String> = self.store.read(|conn| {
            conn.query_row(
                "SELECT name FROM profiles WHERE id=?1",
                params![profile_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_fault)
        })?;
        self.store.tx(|tx| {
            let _doc = load_doc(tx, version_id)?
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这份逐字稿。"))?;
            if accept {
                let name = profile_name
                    .clone()
                    .ok_or_else(|| Fault::new(codes::NOT_FOUND, "声纹档案已不存在。"))?;
                tx.execute(
                    "UPDATE speakers SET name=?1, confirmed=1, match_state='manual', profile_id=?2 WHERE doc_id=?3 AND id=?4",
                    params![name, profile_id, version_id, speaker_id],
                )
                .map_err(db_fault)?;
            } else {
                tx.execute(
                    "UPDATE speakers SET confirmed=0, match_state='rejected', profile_id=NULL WHERE doc_id=?1 AND id=?2",
                    params![version_id, speaker_id],
                )
                .map_err(db_fault)?;
            }
            let doc = bump_doc(tx, version_id)?;
            emit_tx(
                tx,
                "voice.changed",
                Some(&doc.meeting_id),
                None,
                None,
                Some(doc.revision),
                serde_json::json!({"speakerId": speaker_id, "accept": accept}),
            )?;
            Ok(doc)
        })
    }

    pub fn voice_learn(&self, version_id: &str, speaker_id: &str, consent_id: &str) -> Result<Profile, Fault> {
        self.voice_consent_ok(Some(consent_id))?;
        let (doc, speaker, segments) = self.store.read(|conn| {
            let doc = load_doc(conn, version_id)?
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这份逐字稿。"))?;
            let speakers = load_speakers(conn, version_id)?;
            let speaker = speakers
                .into_iter()
                .find(|s| s.id == speaker_id)
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这位说话人。"))?;
            let segments = load_segments(conn, version_id)?;
            Ok((doc, speaker, segments))
        })?;
        if !speaker.confirmed || generic_speaker_name(&speaker.name) {
            return Err(Fault::new(
                codes::INVALID_REQUEST,
                "请先确认说话人姓名，再记住声音。",
            ));
        }
        let embedder = VoiceEmbedder::load(&self.resources)?;
        let clips = clips_for_speaker(&segments, speaker_id, &doc.meeting_id, self.root());
        if clips.is_empty() {
            return Err(Fault::new(
                codes::NO_SPEECH,
                "没有足够一致、清晰的独立发言片段，未保存声纹。",
            ));
        }
        let mut vectors_by_track: BTreeMap<Track, Vec<(Clip, Vec<f32>, f32)>> = BTreeMap::new();
        for clip in clips {
            let path = pcm_path(self, &doc.meeting_id, clip.track);
            let samples = match read_clip(&path, clip.start_frame, clip.end_frame) {
                Ok(s) => s,
                Err(_) => continue,
            };
            let Some(quality) = clip_quality(&samples) else { continue };
            if let Ok(vec) = embed_clip(&embedder, &samples) {
                vectors_by_track.entry(clip.track).or_default().push((clip, vec, quality));
            }
        }
        let mut accepted: Vec<(Clip, Vec<f32>, f32)> = Vec::new();
        for (_, list) in vectors_by_track {
            if list.len() < 2 {
                continue;
            }
            let consistent = list
                .iter()
                .enumerate()
                .all(|(i, (_, a, _))| list.iter().skip(i + 1).all(|(_, b, _)| cosine(a, b) >= 0.68));
            if consistent {
                accepted.extend(list);
            }
        }
        if accepted.is_empty() {
            return Err(Fault::new(
                codes::NO_SPEECH,
                "没有足够一致、清晰的独立发言片段，未保存声纹。",
            ));
        }
        let version = model_version(&self.resources);
        let now = domain::now_iso();
        let profile_id = speaker.profile_id.clone().unwrap_or_else(domain::new_id);
        self.store.tx(|tx| {
            let exists: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM profiles WHERE id=?1",
                    params![profile_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_fault)?;
            if exists.is_none() {
                tx.execute(
                    "INSERT INTO profiles(id,name,model_version,verified,consent_at) VALUES(?1,?2,?3,0,?4)",
                    params![profile_id, speaker.name, version, now],
                )
                .map_err(db_fault)?;
            } else {
                tx.execute(
                    "UPDATE profiles SET name=?1, consent_at=?2 WHERE id=?3",
                    params![speaker.name, now, profile_id],
                )
                .map_err(db_fault)?;
            }
            for (clip, vector, quality) in accepted {
                let protected = protect_vector(&vector)?;
                tx.execute(
                    "INSERT OR REPLACE INTO samples(id,profile_id,origin_id,track,start_frame,end_frame,protected_vector,quality) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                    params![
                        domain::new_id(),
                        profile_id,
                        doc.meeting_id,
                        clip.track.as_str(),
                        clip.start_frame as i64,
                        clip.end_frame as i64,
                        protected,
                        quality
                    ],
                )
                .map_err(db_fault)?;
            }
            tx.execute(
                "UPDATE speakers SET profile_id=?1, match_state='manual' WHERE doc_id=?2 AND id=?3",
                params![profile_id, version_id, speaker_id],
            )
            .map_err(db_fault)?;
            tx.execute(
                "UPDATE docs SET revision=revision+1 WHERE id=?1",
                params![version_id],
            )
            .map_err(db_fault)?;
            emit_tx(
                tx,
                "voice.changed",
                Some(&doc.meeting_id),
                None,
                None,
                None,
                serde_json::json!({"profileId": profile_id, "speakerId": speaker_id}),
            )?;
            Ok(())
        })?;
        let count: usize = self.store.read(|conn| {
            conn.query_row(
                "SELECT count(*) FROM samples WHERE profile_id=?1",
                params![profile_id],
                |r| r.get::<_, i64>(0),
            )
            .map_err(db_fault)
            .map(|n| n as usize)
        })?;
        Ok(Profile {
            id: profile_id,
            name: speaker.name,
            verified: false,
            sample_count: count,
            model_version: version,
        })
    }

    pub fn voice_forget(&self, profile_id: &str, confirm: bool) -> Result<Ack, Fault> {
        if !confirm {
            return Err(Fault::new(codes::NO_CONSENT, "删除本机声纹前需要确认。"));
        }
        self.store.tx(|tx| {
            let name: Option<String> = tx
                .query_row(
                    "SELECT name FROM profiles WHERE id=?1",
                    params![profile_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_fault)?;
            let _ = name;
            tx.execute("DELETE FROM profiles WHERE id=?1", params![profile_id])
                .map_err(db_fault)?;
            tx.execute(
                "UPDATE speakers SET profile_id=NULL WHERE profile_id=?1",
                params![profile_id],
            )
            .map_err(db_fault)?;
            tx.execute(
                "UPDATE consents SET revoked_at=?1 WHERE purpose='voice' AND (target=?2 OR target='voiceprint') AND revoked_at IS NULL",
                params![domain::now_iso(), profile_id],
            )
            .map_err(db_fault)?;
            emit_tx(
                tx,
                "voice.changed",
                None,
                None,
                None,
                None,
                serde_json::json!({"profileId": profile_id, "removed": true}),
            )?;
            Ok(())
        })?;
        Ok(Ack { accepted: true })
    }

    pub fn voice_enroll(
        self: &Arc<Self>,
        action: &str,
        name: Option<&str>,
        consent_id: Option<&str>,
    ) -> Result<Enrollment, Fault> {
        match action {
            "status" => Ok(self.enrollment_snapshot()),
            "cancel" => {
                if let Some(state) = self.enroll.lock().as_ref() {
                    state.cancel.store(true, Ordering::SeqCst);
                }
                Ok(self.enrollment_snapshot())
            }
            "start" => {
                if let Some(state) = self.enroll.lock().as_ref() {
                    if state.active {
                        return Err(Fault::new(codes::BUSY, "正在录入声纹，请稍候。"));
                    }
                }
                if self.recording.lock().is_some() {
                    return Err(Fault::new(codes::BUSY, "正在录音时不能录入声纹。"));
                }
                let name = name.unwrap_or("").trim().to_string();
                if name.is_empty() || name.chars().count() > 50 {
                    return Err(Fault::new(codes::INVALID_REQUEST, "请输入 1–50 字的声纹名称。"));
                }
                self.voice_consent_ok(consent_id)?;
                let consent_id = consent_id.unwrap_or("").to_string();
                let cancel = Arc::new(AtomicBool::new(false));
                {
                    let mut guard = self.enroll.lock();
                    *guard = Some(EnrollmentRuntime {
                        active: true,
                        started: Instant::now(),
                        cancel: cancel.clone(),
                        error: None,
                        name: name.clone(),
                        consent_id,
                    });
                }
                let engine = self.clone();
                std::thread::Builder::new()
                    .name("sj-voice-enroll".into())
                    .spawn(move || {
                        let result = enroll_thread(&engine, &name, &cancel);
                        let mut guard = engine.enroll.lock();
                        if let Some(state) = guard.as_mut() {
                            state.active = false;
                            state.error = result.err();
                        }
                    })
                    .map_err(|e| Fault::new(codes::INTERNAL, format!("无法启动声纹录入：{e}")))?;
                Ok(self.enrollment_snapshot())
            }
            _ => Err(Fault::new(codes::INVALID_REQUEST, "未知的声纹录入操作。")),
        }
    }

    fn enrollment_snapshot(&self) -> Enrollment {
        match self.enroll.lock().as_ref() {
            Some(state) => Enrollment {
                active: state.active,
                elapsed_ms: if state.active { state.started.elapsed().as_millis() as i64 } else { 0 },
                error: state.error.clone(),
            },
            None => Enrollment { active: false, elapsed_ms: 0, error: None },
        }
    }

    // ------------------------------------------------------------------
    // Glossary
    // ------------------------------------------------------------------
    pub fn glossary_list(&self) -> Result<Catalog, Fault> {
        self.store.read(glossary::catalog)
    }

    pub fn glossary_category(&self, action: &str, name: &str, confirm: Option<bool>) -> Result<Catalog, Fault> {
        self.store.tx(|tx| {
            match action {
                "add" => glossary::create_category(tx, name)?,
                "remove" => {
                    if confirm != Some(true) {
                        return Err(Fault::new(codes::NO_CONSENT, "删除分类前需要确认。"));
                    }
                    glossary::remove_category(tx, name)?;
                }
                _ => return Err(Fault::new(codes::INVALID_REQUEST, "未知的分类操作。")),
            }
            glossary::emit_changed(tx, "glossary.changed")?;
            Ok(())
        })?;
        self.glossary_list()
    }

    pub fn glossary_save(&self, action: &str, item: Term, confirm: Option<bool>) -> Result<Catalog, Fault> {
        self.store.tx(|tx| {
            match action {
                "save" => {
                    glossary::save_term(tx, &item)?;
                }
                "remove" => {
                    if confirm != Some(true) {
                        return Err(Fault::new(codes::NO_CONSENT, "删除术语前需要确认。"));
                    }
                    let id = item
                        .id
                        .as_deref()
                        .ok_or_else(|| Fault::new(codes::INVALID_REQUEST, "缺少要删除的术语。"))?;
                    glossary::remove_term(tx, id)?;
                }
                _ => return Err(Fault::new(codes::INVALID_REQUEST, "未知的术语操作。")),
            }
            glossary::emit_changed(tx, "glossary.changed")?;
            Ok(())
        })?;
        self.glossary_list()
    }

    pub fn glossary_stage(&self, file_grant: &str) -> Result<Batch, Fault> {
        let path = self.resolve_grant(file_grant, "glossary")?;
        let bytes = std::fs::read(&path).map_err(io_fault)?;
        let (entries, mut conflicts) = glossary::parse_import(&bytes)?;
        let categories: HashSet<String> = self
            .store
            .read(|conn| {
                let mut stmt = conn.prepare("SELECT name FROM categories").map_err(db_fault)?;
                let rows = stmt
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(db_fault)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(db_fault)?;
                Ok(rows.into_iter().collect())
            })?;
        let mut valid = Vec::new();
        let mut seen = HashSet::new();
        for entry in entries {
            let category = if entry.category.trim().is_empty() {
                "行业专业术语".to_string()
            } else {
                entry.category.trim().to_string()
            };
            if !categories.contains(&category) {
                conflicts.push(format!("请先新增「{}」分类，再导入其中的术语。", category));
                continue;
            }
            if !seen.insert(glossary::normalized(&entry.standard)) {
                conflicts.push(format!("术语「{}」在文件中重复，已合并。", entry.standard));
                continue;
            }
            valid.push(entry);
        }
        let id = domain::new_id();
        let payload = serde_json::json!({
            "entries": valid,
            "conflicts": conflicts,
            "createdAt": domain::now_iso(),
        });
        let batch = Batch {
            id: id.clone(),
            count: valid.len(),
            conflicts: conflicts.clone(),
            entries: valid,
        };
        self.store.tx(|tx| {
            tx.execute(
                "INSERT INTO term_batches(id,state,created_at,payload_json) VALUES(?1,'pending',?2,?3)",
                params![id, domain::now_iso(), payload.to_string()],
            )
            .map_err(db_fault)?;
            emit_tx(
                tx,
                "glossary.pending",
                None,
                None,
                None,
                None,
                serde_json::json!({"batchId": id, "count": batch.count}),
            )?;
            Ok(())
        })?;
        Ok(batch)
    }

    pub fn glossary_review(&self, batch_id: &str, apply: bool) -> Result<Catalog, Fault> {
        self.store.tx(|tx| {
            let row: Option<(String, String)> = tx
                .query_row(
                    "SELECT state,payload_json FROM term_batches WHERE id=?1",
                    params![batch_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(db_fault)?;
            let (state, payload) = row.ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这个待审批次。"))?;
            if state != "pending" {
                return Err(Fault::new(codes::BUSY, "这个批次已经处理过。"));
            }
            if apply {
                let v: serde_json::Value = serde_json::from_str(&payload)
                    .map_err(|_| Fault::new(codes::INTERNAL, "待审批次已损坏。"))?;
                let entries: Vec<Term> = v
                    .get("entries")
                    .cloned()
                    .and_then(|e| serde_json::from_value(e).ok())
                    .unwrap_or_default();
                glossary::merge_terms(tx, &entries)?;
                tx.execute(
                    "UPDATE term_batches SET state='applied' WHERE id=?1",
                    params![batch_id],
                )
                .map_err(db_fault)?;
            } else {
                tx.execute(
                    "UPDATE term_batches SET state='rejected' WHERE id=?1",
                    params![batch_id],
                )
                .map_err(db_fault)?;
            }
            glossary::emit_changed(tx, "glossary.changed")?;
            Ok(())
        })?;
        self.glossary_list()
    }

    pub fn glossary_learn(&self, term_id: &str, alias: &str, confirmed: bool) -> Result<Catalog, Fault> {
        let alias = alias.trim();
        if alias.is_empty() || alias.chars().count() > 100 || alias.contains('\n') {
            return Err(Fault::new(codes::INVALID_REQUEST, "别名请输入 1–100 个字。"));
        }
        self.store.tx(|tx| {
            let row: Option<Term> = tx
                .query_row(
                    "SELECT t.id,t.standard,t.variants_json,t.aliases_json,t.confirmed_json,t.note,t.policy,c.name FROM terms t LEFT JOIN categories c ON c.id=t.category_id WHERE t.id=?1",
                    params![term_id],
                    |r| {
                        Ok(Term {
                            id: Some(r.get(0)?),
                            standard: r.get(1)?,
                            variants: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
                            aliases: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(),
                            confirmed_aliases: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
                            note: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                            policy: r.get(6)?,
                            category: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                        })
                    },
                )
                .optional()
                .map_err(db_fault)?;
            let mut term = row.ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这个术语。"))?;
            let key = glossary::normalized(alias);
            if key == glossary::normalized(&term.standard) {
                return Err(Fault::new(codes::INVALID_REQUEST, "别名不能与标准写法相同。"));
            }
            term.aliases.retain(|a| glossary::normalized(a) != key);
            term.confirmed_aliases.retain(|a| glossary::normalized(a) != key);
            if confirmed {
                term.confirmed_aliases.push(alias.to_string());
            } else {
                term.aliases.push(alias.to_string());
            }
            glossary::save_term(tx, &term)?;
            glossary::emit_changed(tx, "glossary.changed")?;
            Ok(())
        })?;
        self.glossary_list()
    }

    /// Computes conservative voiceprint candidates for the eligible speakers
    /// of one meeting (`speech.md` §2.7). Query clips come from the current
    /// segments via the same non-echo/non-overlap clip selection used when
    /// learning a profile; profile samples from the same meeting are excluded
    /// to prevent the same recording from proving itself.
    ///
    /// Only metadata is updated by the caller: this function reads profiles,
    /// samples and PCM and never writes samples, profiles or confirmation.
    ///
    /// Mac 74 automatic branch: two query clips that agree with each other,
    /// plus at least two sample groups independently corroborated across
    /// different recordings (each group mean ≥0.83, weakest ≥0.76 and a
    /// ≥0.13 lead over the runner-up profile). Wall-clock/frame overlap is
    /// required for verified sample pairs; missing frame metadata falls back
    /// to the existing candidate-only path.
    pub fn voice_candidate_decisions(
        &self,
        meeting_id: &str,
        speakers: &[Speaker],
        segments: &[Segment],
    ) -> Result<Vec<SpeakerVoiceDecision>, Fault> {
        let eligible: Vec<&Speaker> = speakers
            .iter()
            .filter(|s| speaker_is_voice_candidate(s))
            .collect();
        if eligible.is_empty() {
            return Ok(Vec::new());
        }
        let clear_all = || -> Vec<SpeakerVoiceDecision> {
            eligible
                .iter()
                .map(|s| SpeakerVoiceDecision {
                    speaker_id: s.id.clone(),
                    candidate: None,
                    top: None,
                    query_count: 0,
                })
                .collect()
        };
        let current_version = model_version(&self.resources);
        let profile_rows: Vec<(String, String, String)> = self.store.read(|conn| {
            let mut stmt = conn
                .prepare("SELECT id,name,model_version FROM profiles ORDER BY name,id")
                .map_err(db_fault)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(db_fault)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(db_fault)?);
            }
            Ok(out)
        })?;
        let profile_meta: Vec<(String, String)> = profile_rows
            .into_iter()
            .filter(|(_, _, version)| version == &current_version)
            .map(|(id, name, _)| (id, name))
            .collect();
        if profile_meta.is_empty() {
            // No profile compatible with this embedding model: clearing stale
            // candidates does not require loading the model.
            return Ok(clear_all());
        }
        let embedder = VoiceEmbedder::load(&self.resources)?;
        let dim = embedder.dim();
        let loaded: Vec<VoiceProfileVectors> = self.store.read(|conn| {
            let mut out = Vec::new();
            for (id, name) in &profile_meta {
                let mut stmt = conn
                    .prepare(
                    "SELECT origin_id,track,start_frame,end_frame,protected_vector FROM samples WHERE profile_id=?1 ORDER BY rowid",
                    )
                    .map_err(db_fault)?;
                let rows = stmt
                    .query_map(params![id], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, Option<String>>(1)?,
                            r.get::<_, Option<i64>>(2)?,
                            r.get::<_, Option<i64>>(3)?,
                            r.get::<_, Vec<u8>>(4)?,
                        ))
                    })
                    .map_err(db_fault)?;
                let mut samples = Vec::new();
                let mut compatible = true;
                for row in rows {
                    let (origin, track, start_frame, end_frame, blob) = row.map_err(db_fault)?;
                    // Same-meeting samples never count as evidence for a
                    // candidate in that meeting.
                    if origin == meeting_id {
                        continue;
                    }
                    let Some(track) = track.as_deref().and_then(Track::parse) else {
                        continue;
                    };
                    match unprotect_vector(&blob) {
                        Ok(vector) => {
                            if vector.len() != dim {
                                compatible = false;
                                break;
                            }
                            samples.push(VoiceProfileSampleVector {
                                origin_id: origin,
                                track,
                                start_frame,
                                end_frame,
                                vector,
                            });
                        }
                        Err(_) => {
                            compatible = false;
                            break;
                        }
                    }
                }
                if compatible && !samples.is_empty() {
                    out.push(VoiceProfileVectors {
                        id: id.clone(),
                        name: name.clone(),
                        samples,
                    });
                }
            }
            Ok(out)
        })?;
        if loaded.is_empty() {
            return Ok(clear_all());
        }
        let occupied: HashSet<String> = speakers
            .iter()
            .filter(|s| s.confirmed || s.r#match.as_deref() == Some("automatic"))
            .map(|s| s.name.clone())
            .collect();
        let mut inputs: Vec<(String, Vec<VoiceProfileScore>)> = Vec::new();
        let mut query_sets: HashMap<String, Vec<VoiceQueryVector>> = HashMap::new();
        let mut query_counts: HashMap<String, usize> = HashMap::new();
        let mut tops: HashMap<String, VoiceProfileScore> = HashMap::new();
        for speaker in &eligible {
            let clips = clips_for_speaker(segments, &speaker.id, meeting_id, self.root());
            let mut queries: Vec<VoiceQueryVector> = Vec::new();
            for clip in clips {
                let path = pcm_path(self, meeting_id, clip.track);
                let samples = match read_clip(&path, clip.start_frame, clip.end_frame) {
                    Ok(samples) => samples,
                    Err(_) => continue,
                };
                if clip_quality(&samples).is_none() {
                    continue;
                }
                if let Ok(vector) = embed_clip(&embedder, &samples) {
                    queries.push(VoiceQueryVector {
                        track: clip.track,
                        vector,
                    });
                }
            }
            query_counts.insert(speaker.id.clone(), queries.len());
            if queries.is_empty() {
                continue;
            }
            let scores = score_voice_profiles(&queries, &loaded);
            if let Some(top) = best_profile_score(&scores) {
                tops.insert(speaker.id.clone(), top.clone());
            }
            query_sets.insert(speaker.id.clone(), queries);
            inputs.push((speaker.id.clone(), scores));
        }
        let mut selected = select_voice_candidates(&inputs, &occupied);
        let mut automatic_ids: HashSet<String> = HashSet::new();
        for (speaker_id, scores) in &inputs {
            let (Some(queries), Some(top)) = (query_sets.get(speaker_id), best_profile_score(scores))
            else {
                continue;
            };
            if let Some(profile) = loaded.iter().find(|p| p.id == top.profile_id) {
                if voice_automatic(queries, profile, top) {
                    automatic_ids.insert(speaker_id.clone());
                }
            }
        }
        for candidate in &mut selected {
            if automatic_ids.contains(&candidate.speaker_id) {
                candidate.automatic = true;
            }
        }
        let selected_map: HashMap<String, VoiceCandidate> = selected
            .into_iter()
            .map(|candidate| (candidate.speaker_id.clone(), candidate))
            .collect();
        let mut decisions = Vec::new();
        for speaker in eligible {
            decisions.push(SpeakerVoiceDecision {
                speaker_id: speaker.id.clone(),
                candidate: selected_map.get(&speaker.id).cloned(),
                top: tops.get(&speaker.id).cloned(),
                query_count: query_counts.get(&speaker.id).copied().unwrap_or(0),
            });
        }
        Ok(decisions)
    }
}

fn bump_doc(tx: &rusqlite::Transaction, doc_id: &str) -> Result<Doc, Fault> {
    tx.execute(
        "UPDATE docs SET revision=revision+1 WHERE id=?1",
        params![doc_id],
    )
    .map_err(db_fault)?;
    load_doc(tx, doc_id)?.ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这份逐字稿。"))
}

fn enroll_thread(engine: &Arc<Engine>, name: &str, cancel: &Arc<AtomicBool>) -> Result<(), Fault> {
    let temp_root = engine.store.temp_dir().join(format!("enroll-{}", domain::new_id()));
    let rec = match shengji_platform::recorder::Recorder::start(&temp_root, "enroll", Vec::new()) {
        Ok(r) => r,
        Err(fault) => return Err(fault),
    };
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(15_000) {
        if cancel.load(Ordering::SeqCst) {
            let _ = rec.stop(None);
            let _ = std::fs::remove_dir_all(&temp_root);
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let stop = rec.stop(None)?;
    if stop.duration_ms < 14_500 {
        let _ = std::fs::remove_dir_all(&temp_root);
        return Err(Fault::new(codes::NO_SPEECH, "没有录到完整的声纹样本，请重试。"));
    }
    let pcm_path = temp_root.join("Meetings").join("enroll").join("microphone.pcm");
    let embedder = VoiceEmbedder::load(&engine.resources)?;
    let windows = [(350u64, 4800u64), (5000, 9800), (10000, 14500)];
    let mut vectors = Vec::new();
    for (a, b) in windows {
        let samples = read_clip(&pcm_path, a * 48, b * 48)?;
        if clip_quality(&samples).is_none() {
            continue;
        }
        if let Ok(v) = embedder.embed_pcm48(&samples) {
            vectors.push((a, b, v));
        }
        if cancel.load(Ordering::SeqCst) {
            let _ = std::fs::remove_dir_all(&temp_root);
            return Ok(());
        }
    }
    if vectors.len() < 2
        || !vectors
            .iter()
            .enumerate()
            .all(|(i, (_, _, a))| vectors.iter().skip(i + 1).all(|(_, _, b)| cosine(a, b) >= 0.68))
    {
        let _ = std::fs::remove_dir_all(&temp_root);
        return Err(Fault::new(
            codes::NO_SPEECH,
            "没有足够一致、清晰的独立发言片段，未保存声纹。",
        ));
    }
    let profile_id = domain::new_id();
    let version = model_version(&engine.resources);
    let now = domain::now_iso();
    engine.store.tx(|tx| {
        tx.execute(
            "INSERT INTO profiles(id,name,model_version,verified,consent_at) VALUES(?1,?2,?3,0,?4)",
            params![profile_id, name, version, now],
        )
        .map_err(db_fault)?;
        for (a, b, vector) in &vectors {
            let protected = protect_vector(vector)?;
            tx.execute(
                "INSERT INTO samples(id,profile_id,origin_id,track,start_frame,end_frame,protected_vector,quality) VALUES(?1,?2,?3,'microphone',?4,?5,?6,0.0)",
                params![
                    domain::new_id(),
                    profile_id,
                    "enroll",
                    (*a * 48) as i64,
                    (*b * 48) as i64,
                    protected
                ],
            )
            .map_err(db_fault)?;
        }
        emit_tx(
            tx,
            "voice.changed",
            None,
            None,
            None,
            None,
            serde_json::json!({"profileId": profile_id, "enrolled": true}),
        )?;
        Ok(())
    })?;
    let _ = std::fs::remove_dir_all(&temp_root);
    Ok(())
}

#[cfg(test)]
mod voice_candidate_unit_tests {
    use super::*;

    fn query(track: Track, vector: &[f32]) -> VoiceQueryVector {
        VoiceQueryVector {
            track,
            vector: vector.to_vec(),
        }
    }

    fn profile(id: &str, name: &str, samples: &[(Track, &[f32])]) -> VoiceProfileVectors {
        VoiceProfileVectors {
            id: id.to_string(),
            name: name.to_string(),
            samples: samples
                .iter()
                .map(|(track, vector)| VoiceProfileSampleVector {
                    origin_id: id.to_string(),
                    track: *track,
                    start_frame: None,
                    end_frame: None,
                    vector: vector.to_vec(),
                })
                .collect(),
        }
    }

    fn unit(cos: f32) -> Vec<f32> {
        vec![cos, (1.0 - cos * cos).max(0.0).sqrt()]
    }

    fn unit3(cos: f32) -> Vec<f32> {
        vec![cos, (1.0 - cos * cos).max(0.0).sqrt(), 0.0]
    }

    fn score(id: &str, name: &str, average: f32, min_query: f32, lead: f32) -> VoiceProfileScore {
        VoiceProfileScore {
            profile_id: id.to_string(),
            profile_name: name.to_string(),
            average,
            min_query,
            lead,
            query_count: 1,
            per_query: vec![average],
        }
    }

    #[test]
    fn score_uses_track_penalty_and_best_sample_per_query() {
        // Same voice sample: same track keeps cosine 1.0, other track loses 0.05.
        let query_mic = query(Track::Microphone, &[1.0, 0.0]);
        let same = profile("same", "同轨", &[(Track::Microphone, &[1.0, 0.0])]);
        let cross = profile("cross", "跨轨", &[(Track::Meeting, &[1.0, 0.0])]);
        let scores = score_voice_profiles(&[query_mic.clone()], &[same, cross]);
        let same = scores.iter().find(|s| s.profile_id == "same").unwrap();
        let cross = scores.iter().find(|s| s.profile_id == "cross").unwrap();
        assert!((same.average - 1.0).abs() < 1e-5, "same track score: {same:?}");
        assert!(
            (cross.average - (1.0 - VOICE_TRACK_PENALTY)).abs() < 1e-5,
            "cross track score must lose 0.05: {cross:?}"
        );
        // A same-track 0.98 sample beats a cross-track 1.0 sample (1.0 - 0.05).
        let best_of_two = profile(
            "best",
            "多样本",
            &[
                (Track::Meeting, &[1.0, 0.0]),
                (Track::Microphone, &unit(0.98)),
            ],
        );
        let scores = score_voice_profiles(&[query_mic], &[best_of_two]);
        let best = &scores[0];
        assert!(
            (best.average - 0.98).abs() < 1e-5,
            "best sample on the same track must win: {best:?}"
        );
        assert!((best.lead - 0.98).abs() < 1e-5, "single profile lead: {best:?}");
        // Average over multiple queries; minimum of per-query bests.
        let queries = [
            query(Track::Microphone, &[1.0, 0.0]),
            query(Track::Microphone, &[0.0, 1.0]),
        ];
        let multi = profile(
            "multi",
            "多查询",
            &[
                (Track::Microphone, &unit(0.80)),
                (Track::Microphone, &[0.0, 1.0]),
            ],
        );
        let scores = score_voice_profiles(&queries, &[multi]);
        let multi = &scores[0];
        assert!((multi.average - 0.90).abs() < 1e-5, "average: {multi:?}");
        assert!((multi.min_query - 0.80).abs() < 1e-5, "per-query minimum: {multi:?}");
        assert_eq!(multi.query_count, 2);
    }

    #[test]
    fn candidate_gates_enforce_average_minimum_and_lead() {
        let occupied = HashSet::new();
        // Exact gate values pass (>=).
        let pass = score(
            "p",
            "档案",
            VOICE_CANDIDATE_TOP_AVERAGED,
            VOICE_CANDIDATE_QUERY_MIN,
            VOICE_CANDIDATE_LEAD,
        );
        assert!(qualified_voice_match(&[pass], &occupied).is_some());
        // Any one gate below its threshold fails.
        for (average, min_query, lead) in [
            (0.65, 0.70, 0.20),
            (0.75, 0.55, 0.20),
            (0.75, 0.70, 0.03),
        ] {
            let failing = score("p", "档案", average, min_query, lead);
            assert!(
                qualified_voice_match(&[failing], &occupied).is_none(),
                "gate should fail for avg={average} min={min_query} lead={lead}"
            );
        }
        // Occupied (confirmed/automatic) name rejects the candidate.
        let ok = score("p", "林晨", 0.80, 0.70, 0.20);
        let occupied: HashSet<String> = ["林晨".to_string()].into_iter().collect();
        assert!(qualified_voice_match(&[ok.clone()], &occupied).is_none());

        // Vector-level checks: average, per-query minimum and lead.
        let q = query(Track::Microphone, &[1.0, 0.0]);
        let low_avg = profile("low", "低平均", &[(Track::Microphone, &unit(0.65))]);
        assert!(qualified_voice_match(
            &score_voice_profiles(&[q.clone()], &[low_avg]),
            &occupied
        )
        .is_none());

        let queries = [
            query(Track::Microphone, &[1.0, 0.0, 0.0]),
            query(Track::Microphone, &[0.0, 1.0, 0.0]),
        ];
        let uneven = profile(
            "uneven",
            "最低不足",
            &[
                (Track::Microphone, &[0.80, 0.0, 0.60]),
                (Track::Microphone, &[0.0, 0.55, 0.83516465]),
            ],
        );
        let uneven_scores = score_voice_profiles(&queries, &[uneven]);
        assert!((uneven_scores[0].average - 0.675).abs() < 1e-4, "{uneven_scores:?}");
        assert!((uneven_scores[0].min_query - 0.55).abs() < 1e-4, "{uneven_scores:?}");
        assert!(
            qualified_voice_match(&uneven_scores, &occupied).is_none(),
            "per-query minimum below 0.60 must fail: {uneven_scores:?}"
        );

        let q = query(Track::Microphone, &[1.0, 0.0, 0.0]);
        let top = profile("a", "甲", &[(Track::Microphone, &unit3(0.80))]);
        let close = profile("b", "乙", &[(Track::Microphone, &unit3(0.77))]);
        let close_scores = score_voice_profiles(&[q.clone()], &[top.clone(), close]);
        let a = close_scores.iter().find(|s| s.profile_id == "a").unwrap();
        assert!((a.lead - 0.03).abs() < 1e-5, "lead: {a:?}");
        assert!(
            qualified_voice_match(&close_scores, &occupied).is_none(),
            "lead below 0.06 must fail: {close_scores:?}"
        );
        let clear = profile("b", "乙", &[(Track::Microphone, &unit3(0.70))]);
        let clear_scores = score_voice_profiles(&[q], &[top, clear]);
        let matched = qualified_voice_match(&clear_scores, &occupied).expect("clear winner");
        assert_eq!(matched.profile_id, "a");
        assert!((matched.lead - 0.10).abs() < 1e-5, "lead: {matched:?}");
    }

    #[test]
    fn scoring_skips_incompatible_dimensions() {
        let queries = [query(Track::Microphone, &[1.0, 0.0])];
        let wrong_dim = profile("wrong", "维度不符", &[(Track::Microphone, &[1.0, 0.0, 0.0, 0.0])]);
        let good = profile("good", "正常", &[(Track::Microphone, &[1.0, 0.0])]);
        let scores = score_voice_profiles(&queries, &[wrong_dim, good]);
        assert_eq!(scores.len(), 1, "incompatible profile must be skipped: {scores:?}");
        assert_eq!(scores[0].profile_id, "good");
    }

    #[test]
    fn selection_respects_occupied_names_and_unique_profile_hits() {
        let occupied = HashSet::new();
        let p1 = score("p1", "林晨", 0.90, 0.80, 0.10);
        let p2 = score("p2", "许宁", 0.88, 0.80, 0.10);
        // Two speakers both hit p1 -> both dropped.
        let inputs = vec![
            ("sp-1".to_string(), vec![p1.clone()]),
            ("sp-2".to_string(), vec![p1.clone()]),
        ];
        assert!(select_voice_candidates(&inputs, &occupied).is_empty());
        // One hits p1, the other p2 -> both kept.
        let inputs = vec![
            ("sp-1".to_string(), vec![p1.clone()]),
            ("sp-2".to_string(), vec![p2.clone()]),
        ];
        let selected = select_voice_candidates(&inputs, &occupied);
        assert_eq!(selected.len(), 2, "{selected:?}");
        assert_eq!(selected[0].profile_id, "p1");
        assert_eq!(selected[1].profile_id, "p2");
        // Three speakers: p1 collision drops only the p1 pair; p3 survives.
        let p3 = score("p3", "周蕾", 0.85, 0.80, 0.10);
        let inputs = vec![
            ("sp-1".to_string(), vec![p1.clone()]),
            ("sp-2".to_string(), vec![p1, p2]),
            ("sp-3".to_string(), vec![p3]),
        ];
        let selected = select_voice_candidates(&inputs, &occupied);
        assert_eq!(selected.len(), 1, "{selected:?}");
        assert_eq!(selected[0].speaker_id, "sp-3");
        assert_eq!(selected[0].profile_id, "p3");
        // Occupied name drops the only candidate.
        let occupied: HashSet<String> = ["林晨".to_string()].into_iter().collect();
        let inputs = vec![("sp-1".to_string(), vec![score("p1", "林晨", 0.95, 0.90, 0.20)])];
        assert!(select_voice_candidates(&inputs, &occupied).is_empty());
        // A strong runner-up never replaces a failed top profile (only the
        // strongest profile is eligible for the candidate label).
        let inputs = vec![(
            "sp-1".to_string(),
            vec![
                score("p1", "林晨", 0.65, 0.65, 0.20),
                score("p2", "许宁", 0.60, 0.60, 0.05),
            ],
        )];
        assert!(select_voice_candidates(&inputs, &HashSet::new()).is_empty());
    }

    #[test]
    fn applying_decisions_never_overwrites_confirmed_manual_or_rejected() {
        let mut speakers = vec![
            Speaker {
                id: "sp-1".into(),
                name: "说话人 1".into(),
                confirmed: false,
                r#match: None,
                profile_id: None,
            },
            Speaker {
                id: "sp-2".into(),
                name: "林晨".into(),
                confirmed: true,
                r#match: Some("manual".into()),
                profile_id: Some("p-old".into()),
            },
            Speaker {
                id: "sp-3".into(),
                name: "说话人 3".into(),
                confirmed: false,
                r#match: Some("rejected".into()),
                profile_id: None,
            },
            Speaker {
                id: "sp-4".into(),
                name: "说话人 4".into(),
                confirmed: false,
                r#match: Some("candidate".into()),
                profile_id: Some("p-old".into()),
            },
        ];
        let decision = |speaker_id: &str| SpeakerVoiceDecision {
            speaker_id: speaker_id.to_string(),
            candidate: Some(VoiceCandidate {
                speaker_id: speaker_id.to_string(),
                profile_id: "p-new".into(),
                profile_name: "新档案".into(),
                average: 0.9,
                min_query: 0.8,
                lead: 0.2,
                query_count: 2,
                automatic: false,
            }),
            top: None,
            query_count: 2,
        };
        apply_speaker_voice_decisions(
            &mut speakers,
            &[
                decision("sp-1"),
                decision("sp-2"),
                decision("sp-3"),
                decision("sp-4"),
            ],
        );
        assert_eq!(speakers[0].r#match.as_deref(), Some("candidate"));
        assert_eq!(speakers[0].profile_id.as_deref(), Some("p-new"));
        assert_eq!(speakers[0].name, "说话人 1", "candidate must not rename the speaker");
        assert!(!speakers[0].confirmed);
        assert_eq!(speakers[1].r#match.as_deref(), Some("manual"));
        assert_eq!(speakers[1].profile_id.as_deref(), Some("p-old"));
        assert_eq!(speakers[1].name, "林晨");
        assert_eq!(speakers[2].r#match.as_deref(), Some("rejected"));
        assert_eq!(speakers[2].profile_id, None);
        assert_eq!(speakers[3].r#match.as_deref(), Some("candidate"));
        assert_eq!(speakers[3].profile_id.as_deref(), Some("p-new"));
    }

    #[test]
    fn candidate_eligibility_matches_unconfirmed_only() {
        let speaker = |confirmed, matched: Option<&str>| Speaker {
            id: "sp".into(),
            name: "说话人 1".into(),
            confirmed,
            r#match: matched.map(str::to_string),
            profile_id: None,
        };
        assert!(speaker_is_voice_candidate(&speaker(false, None)));
        assert!(speaker_is_voice_candidate(&speaker(false, Some("candidate"))));
        assert!(!speaker_is_voice_candidate(&speaker(true, None)));
        assert!(!speaker_is_voice_candidate(&speaker(false, Some("rejected"))));
        assert!(!speaker_is_voice_candidate(&speaker(false, Some("manual"))));
        assert!(!speaker_is_voice_candidate(&speaker(false, Some("automatic"))));
    }

    #[test]
    fn automatic_requires_two_verified_groups_and_consistent_queries() {
        let sample = |origin: &str, start: i64| VoiceProfileSampleVector {
            origin_id: origin.into(),
            track: Track::Microphone,
            start_frame: Some(start),
            end_frame: Some(start + 100),
            vector: unit(0.99),
        };
        let profile = VoiceProfileVectors {
            id: "p-1".into(),
            name: "许宁".into(),
            samples: vec![
                sample("m1", 0),
                sample("m1", 200),
                sample("m2", 0),
                sample("m2", 200),
            ],
        };
        let queries = vec![
            VoiceQueryVector {
                track: Track::Microphone,
                vector: unit(0.99),
            },
            VoiceQueryVector {
                track: Track::Microphone,
                vector: unit(0.99),
            },
        ];
        let top = VoiceProfileScore {
            profile_id: "p-1".into(),
            profile_name: "许宁".into(),
            average: 1.0,
            min_query: 0.99,
            lead: 0.5,
            query_count: 2,
            per_query: vec![1.0, 1.0],
        };
        assert!(voice_automatic(&queries, &profile, &top));
        assert!(!voice_automatic(&queries[..1], &profile, &top), "one query cannot be automatic");
        let one_origin = VoiceProfileVectors {
            id: "p-1".into(),
            name: "许宁".into(),
            samples: vec![sample("m1", 0), sample("m1", 200)],
        };
        assert!(!voice_automatic(&queries, &one_origin, &top), "one origin is not independently verified");
        let mut speakers = vec![Speaker {
            id: "sp".into(),
            name: "说话人 1".into(),
            confirmed: false,
            r#match: None,
            profile_id: None,
        }];
        let candidate = VoiceCandidate {
            speaker_id: "sp".into(),
            profile_id: "p-1".into(),
            profile_name: "许宁".into(),
            average: 1.0,
            min_query: 0.99,
            lead: 0.5,
            query_count: 2,
            automatic: true,
        };
        apply_speaker_voice_decisions(
            &mut speakers,
            &[SpeakerVoiceDecision {
                speaker_id: "sp".into(),
                candidate: Some(candidate),
                top: None,
                query_count: 2,
            }],
        );
        assert_eq!(speakers[0].r#match.as_deref(), Some("automatic"));
        assert_eq!(speakers[0].name, "许宁", "automatic branch applies the profile name");
        assert!(!speakers[0].confirmed);
        assert_eq!(speakers[0].profile_id.as_deref(), Some("p-1"));
    }
}
