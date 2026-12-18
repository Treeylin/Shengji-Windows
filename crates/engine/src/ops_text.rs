use crate::glossary;
use crate::jobs;
use crate::service::Engine;
use crate::util::*;
use rusqlite::{params, OptionalExtension};
use shengji_domain as domain;
use shengji_domain::types::*;
use shengji_domain::{codes, Fault};
use shengji_domain::text::escape_like;
use shengji_store::emit_tx;
use unicode_segmentation::UnicodeSegmentation;

fn require_doc(conn: &rusqlite::Connection, doc_id: &str) -> Result<Doc, Fault> {
    load_doc(conn, doc_id)?.ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这份逐字稿。"))
}

fn bump_doc_revision(tx: &rusqlite::Transaction, doc_id: &str) -> Result<Doc, Fault> {
    let _current: i64 = tx
        .query_row("SELECT revision FROM docs WHERE id=?1", params![doc_id], |r| r.get(0))
        .map_err(|_| Fault::new(codes::NOT_FOUND, "找不到这份逐字稿。"))?;
    tx.execute(
        "UPDATE docs SET revision=revision+1 WHERE id=?1",
        params![doc_id],
    )
    .map_err(db_fault)?;
    load_doc(tx, doc_id)?.ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这份逐字稿。"))
}

fn emit_transcript(tx: &rusqlite::Transaction, doc: &Doc) -> Result<(), Fault> {
    emit_tx(
        tx,
        "transcript.changed",
        Some(&doc.meeting_id),
        None,
        None,
        Some(doc.revision),
        serde_json::json!({"versionId": doc.id, "model": doc.model.as_str()}),
    )?;
    Ok(())
}

pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub fn replace_matches(
    haystack: &str,
    needle: &str,
    replacement: &str,
    case_sensitive: bool,
    whole_words: bool,
) -> (String, usize) {
    if needle.is_empty() {
        return (haystack.to_string(), 0);
    }
    let chars: Vec<char> = haystack.chars().collect();
    let needle_chars: Vec<char> = needle.chars().collect();
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let hay_cmp: Vec<char> = if case_sensitive {
        chars.clone()
    } else {
        chars.iter().map(|c| lower(*c)).collect()
    };
    let needle_cmp: Vec<char> = if case_sensitive {
        needle_chars.clone()
    } else {
        needle_chars.iter().map(|c| lower(*c)).collect()
    };
    let n = needle_cmp.len();
    let mut out = String::new();
    let mut count = 0usize;
    let mut i = 0usize;
    let mut last = 0usize;
    while i + n <= hay_cmp.len() {
        let matched = hay_cmp[i..i + n] == needle_cmp[..];
        let boundary_ok = !whole_words
            || ((i == 0 || !is_word_char(chars[i - 1]))
                && (i + n >= chars.len() || !is_word_char(chars[i + n])));
        if matched && boundary_ok {
            for c in &chars[last..i] {
                out.push(*c);
            }
            out.push_str(replacement);
            count += 1;
            i += n;
            last = i;
        } else {
            i += 1;
        }
    }
    for c in &chars[last..] {
        out.push(*c);
    }
    (out, count)
}

impl Engine {
    pub fn transcript_select(
        &self,
        meeting_id: &str,
        model: Model,
        version_id: Option<&str>,
    ) -> Result<Option<Doc>, Fault> {
        self.store.tx(|conn| {
            let doc = if let Some(id) = version_id {
                let doc = load_doc(conn, id)?;
                match doc {
                    Some(d) if d.meeting_id == meeting_id => Some(d),
                    Some(_) => return Err(Fault::new(codes::WRONG_SCOPE, "逐字稿不属于这场会议。")),
                    None => return Err(Fault::new(codes::NOT_FOUND, "找不到这份逐字稿。")),
                }
            } else {
                let id = active_doc(conn, meeting_id, model.as_str())?;
                match id {
                    Some(id) => load_doc(conn, &id)?,
                    None => None,
                }
            };
            if let Some(d) = &doc {
                // Selecting another model/version is also a read of an old
                // transcript; refresh its derived glossary layer like open.
                refresh_glossary_display(conn, &d.id)?;
            }
            Ok(doc)
        })
    }

    pub fn transcript_history(&self, meeting_id: &str, model: Model) -> Result<Vec<Doc>, Fault> {
        self.store.read(|conn| {
            let mut stmt = conn
                .prepare("SELECT id FROM docs WHERE meeting_id=?1 AND model=?2 ORDER BY revision DESC, created_at DESC")
                .map_err(db_fault)?;
            let ids: Vec<String> = stmt
                .query_map(params![meeting_id, model.as_str()], |r| r.get(0))
                .map_err(db_fault)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_fault)?;
            let mut out = Vec::new();
            for id in ids {
                if let Some(d) = load_doc(conn, &id)? {
                    out.push(d);
                }
            }
            Ok(out)
        })
    }

    pub fn transcript_restore(
        &self,
        meeting_id: &str,
        version_id: &str,
        confirm: bool,
        expected_rev: Option<u64>,
    ) -> Result<Doc, Fault> {
        if !confirm {
            return Err(Fault::new(codes::NO_CONSENT, "恢复上一版前需要确认。"));
        }
        self.store.tx(|tx| {
            let target = require_doc(tx, version_id)?;
            if target.meeting_id != meeting_id {
                return Err(Fault::new(codes::WRONG_SCOPE, "逐字稿不属于这场会议。"));
            }
            let live: i64 = tx
                .query_row(
                    "SELECT count(*) FROM jobs WHERE meeting_id=?1 AND kind IN ('post_meeting','dedupe','proof','reidentify','minutes','import') AND stage NOT IN ('complete','failed','cancelled')",
                    params![meeting_id],
                    |r| r.get(0),
                )
                .map_err(db_fault)?;
            if live > 0 {
                return Err(Fault::new(codes::BUSY, "这场会议正在处理中，暂时不能恢复上一版。"));
            }
            if let Some(rev) = expected_rev {
                let current: Option<i64> = match active_doc(tx, meeting_id, target.model.as_str())? {
                    Some(id) => tx
                        .query_row("SELECT revision FROM docs WHERE id=?1", params![id], |r| r.get(0))
                        .optional()
                        .map_err(db_fault)?,
                    None => None,
                };
                if current != Some(rev as i64) {
                    return Err(Fault::new(codes::STALE_REVISION, "逐字稿已变化，请刷新后重试。"));
                }
            }
            tx.execute(
                "UPDATE docs SET active=0 WHERE meeting_id=?1 AND model=?2",
                params![meeting_id, target.model.as_str()],
            )
            .map_err(db_fault)?;
            tx.execute(
                "UPDATE docs SET active=1 WHERE id=?1",
                params![version_id],
            )
            .map_err(db_fault)?;
            tx.execute(
                "UPDATE archives SET status='pending' WHERE meeting_id=?1",
                params![meeting_id],
            )
            .map_err(db_fault)?;
            let doc = require_doc(tx, version_id)?;
            emit_transcript(tx, &doc)?;
            Ok(doc)
        })
    }

    pub fn transcript_dedupe(&self, meeting_id: &str, version_id: &str) -> Result<Job, Fault> {
        let meeting = self.store.read(|conn| load_meeting(conn, meeting_id))?
            .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这场会议。"))?;
        let doc = self.store.read(|conn| {
            let doc = require_doc(conn, version_id)?;
            if doc.meeting_id != meeting_id {
                return Err(Fault::new(codes::WRONG_SCOPE, "逐字稿不属于这场会议。"));
            }
            Ok(doc)
        })?;
        jobs::create_job(
            &self.store,
            meeting_id,
            "dedupe",
            doc.model,
            Mode::Transcript,
            serde_json::json!({"versionId": version_id}),
            meeting.revision as i64,
        )
    }

    pub fn transcript_echo(
        &self,
        meeting_id: &str,
        version_id: &str,
        segment_id: &str,
        restore: bool,
        expected_rev: Option<u64>,
    ) -> Result<Doc, Fault> {
        self.store.tx(|tx| {
            let doc = require_doc(tx, version_id)?;
            if doc.meeting_id != meeting_id {
                return Err(Fault::new(codes::WRONG_SCOPE, "逐字稿不属于这场会议。"));
            }
            if let Some(rev) = expected_rev {
                if doc.revision != rev {
                    return Err(Fault::new(codes::STALE_REVISION, "逐字稿已变化，请刷新后重试。"));
                }
            }
            let live: i64 = tx
                .query_row(
                    "SELECT count(*) FROM jobs WHERE meeting_id=?1 AND kind IN ('post_meeting','dedupe','proof','reidentify') AND stage NOT IN ('complete','failed','cancelled')",
                    params![meeting_id],
                    |r| r.get(0),
                )
                .map_err(db_fault)?;
            if live > 0 {
                return Err(Fault::new(codes::BUSY, "这场会议正在处理中，暂时不能修改回声。"));
            }
            let flags: Option<(i64, i64, i64, i64)> = tx
                .query_row(
                    "SELECT possible_echo,duplicate,restored,(echo_excerpt_start IS NOT NULL) FROM segments WHERE doc_id=?1 AND id=?2",
                    params![version_id, segment_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()
                .map_err(db_fault)?;
            let Some((possible_echo, duplicate, restored, has_excerpt)) = flags else {
                return Err(Fault::new(codes::NOT_FOUND, "找不到这段逐字稿。"));
            };
            if restore {
                if possible_echo == 0 && duplicate == 0 && restored == 0 && has_excerpt == 0 {
                    return Err(Fault::new(codes::INVALID_REQUEST, "这一段不是疑似回声，不能恢复到逐字稿。"));
                }
                tx.execute(
                    "UPDATE segments SET restored=1, duplicate=0, possible_echo=1, echo_reviewed=NULL, \
                     echo_excerpt_original_id=NULL, echo_excerpt_start=NULL, echo_excerpt_end=NULL, \
                     echo_excerpt_source_ms=NULL WHERE doc_id=?1 AND id=?2",
                    params![version_id, segment_id],
                )
                .map_err(db_fault)?;
                // Mac 74 restoreEcho: the restored target may be referenced by
                // an earlier row's pairedIndex; clear those reverse pointers so
                // no row keeps pointing at a row that is no longer folded.
                tx.execute(
                    "UPDATE segments SET paired_segment_id=NULL WHERE doc_id=?1 AND paired_segment_id=?2 AND id<>?2",
                    params![version_id, segment_id],
                )
                .map_err(db_fault)?;
            } else {
                if possible_echo == 0 && duplicate == 0 {
                    return Err(Fault::new(codes::INVALID_REQUEST, "这一段不是疑似回声，不能隐藏。"));
                }
                tx.execute(
                    "UPDATE segments SET restored=0, duplicate=1, possible_echo=1, echo_reviewed=1, \
                     echo_excerpt_original_id=NULL, echo_excerpt_start=NULL, echo_excerpt_end=NULL, \
                     echo_excerpt_source_ms=NULL WHERE doc_id=?1 AND id=?2",
                    params![version_id, segment_id],
                )
                .map_err(db_fault)?;
            }
            let doc = bump_doc_revision(tx, version_id)?;
            emit_transcript(tx, &doc)?;
            Ok(doc)
        })
    }

    /// Mac 74 `TranscriptEcho.reviewPairs`: visible mic/meeting row pairs whose
    /// text and narrow-band acoustic alignment look like the same passage.
    /// Read-only; it never hides or rewrites anything.
    pub fn transcript_echo_pairs(
        &self,
        meeting_id: &str,
        version_id: &str,
    ) -> Result<Vec<crate::echo::TrackReview>, Fault> {
        let meeting = self
            .store
            .read(|conn| load_meeting(conn, meeting_id))?
            .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这场会议。"))?;
        let (segments, speakers) = self.store.read(|conn| {
            let doc = require_doc(conn, version_id)?;
            if doc.meeting_id != meeting.id {
                return Err(Fault::new(codes::WRONG_SCOPE, "逐字稿不属于这场会议。"));
            }
            Ok((load_segments(conn, version_id)?, load_speakers(conn, version_id)?))
        })?;
        let mic = self.store.pcm_path(meeting_id, Track::Microphone);
        let mtg = self.store.pcm_path(meeting_id, Track::Meeting);
        crate::echo::review_pairs(&segments, &speakers, &mic, &mtg)
    }

    /// Mac 74 `resolveTracks`: the user's explicit fold/keep decision for one
    /// dual-track review pair. It never edits raw text or PCM; a fold hides one
    /// row and sets `echoReviewed`, a keep restores both rows and clears the
    /// derived excerpt/pair pointers.
    pub fn transcript_echo_resolve(
        &self,
        meeting_id: &str,
        version_id: &str,
        id: usize,
        remote: usize,
        fold: bool,
        keep_mic: bool,
        expected_rev: Option<u64>,
    ) -> Result<Doc, Fault> {
        self.store.tx(|tx| {
            let doc = require_doc(tx, version_id)?;
            if doc.meeting_id != meeting_id {
                return Err(Fault::new(codes::WRONG_SCOPE, "逐字稿不属于这场会议。"));
            }
            if let Some(rev) = expected_rev {
                if doc.revision != rev {
                    return Err(Fault::new(codes::STALE_REVISION, "逐字稿已变化，请刷新后重试。"));
                }
            }
            let live: i64 = tx
                .query_row(
                    "SELECT count(*) FROM jobs WHERE meeting_id=?1 AND kind IN ('post_meeting','dedupe','proof','reidentify') AND stage NOT IN ('complete','failed','cancelled')",
                    params![meeting_id],
                    |r| r.get(0),
                )
                .map_err(db_fault)?;
            if live > 0 {
                return Err(Fault::new(codes::BUSY, "这场会议正在处理中，暂时不能复核双轨发言。"));
            }
            let rows = load_segments(tx, version_id)?;
            let (Some(x), Some(y)) = (rows.get(id), rows.get(remote)) else {
                return Err(Fault::new(codes::NOT_FOUND, "找不到这对双轨发言，请刷新后重试。"));
            };
            let valid_pair = id != remote
                && x.track == Track::Microphone
                && y.track == Track::Meeting
                && !x.hidden_echo
                && !y.hidden_echo
                && !x.protects_review()
                && !y.protects_review()
                && x.display == x.raw
                && y.display == y.raw
                && x.reviews.as_ref().is_none_or(|r| r.is_empty())
                && y.reviews.as_ref().is_none_or(|r| r.is_empty())
                && crate::echo::same_passage(x, y);
            if !valid_pair {
                return Err(Fault::new(codes::INVALID_REQUEST, "这对发言已变化，请刷新双轨复核列表。"));
            }
            let (mic_id, remote_id) = (x.id.clone(), y.id.clone());
            let hide_id = if keep_mic { &remote_id } else { &mic_id };
            // Derived excerpt/pair state is stale after any explicit decision.
            tx.execute(
                "UPDATE segments SET echo_excerpt_original_id=NULL, echo_excerpt_start=NULL, \
                 echo_excerpt_end=NULL, echo_excerpt_source_ms=NULL, paired_segment_id=NULL \
                 WHERE doc_id=?1 AND id IN (?2, ?3)",
                params![version_id, mic_id, remote_id],
            )
            .map_err(db_fault)?;
            tx.execute(
                "UPDATE segments SET paired_segment_id=NULL WHERE doc_id=?1 AND paired_segment_id IN (?2, ?3)",
                params![version_id, mic_id, remote_id],
            )
            .map_err(db_fault)?;
            if fold {
                tx.execute(
                    "UPDATE segments SET possible_echo=1, duplicate=1, restored=0, echo_reviewed=1 \
                     WHERE doc_id=?1 AND id=?2",
                    params![version_id, hide_id],
                )
                .map_err(db_fault)?;
                if keep_mic {
                    tx.execute(
                        "UPDATE segments SET possible_echo=0, duplicate=0, paired_segment_id=?1 \
                         WHERE doc_id=?2 AND id=?3",
                        params![remote_id, version_id, mic_id],
                    )
                    .map_err(db_fault)?;
                }
            } else {
                // Keep both: explicit user decision survives reruns via
                // `restored` (protected in 74) and no row stays auto-hidden.
                tx.execute(
                    "UPDATE segments SET possible_echo=1, duplicate=0, restored=1, echo_reviewed=NULL \
                     WHERE doc_id=?1 AND id IN (?2, ?3)",
                    params![version_id, mic_id, remote_id],
                )
                .map_err(db_fault)?;
            }
            let doc = bump_doc_revision(tx, version_id)?;
            tx.execute(
                "UPDATE archives SET status='pending' WHERE meeting_id=?1",
                params![doc.meeting_id],
            )
            .map_err(db_fault)?;
            emit_transcript(tx, &doc)?;
            Ok(doc)
        })
    }

    pub fn text_range(&self, version_id: &str, offset: usize, limit: usize) -> Result<Page<Segment>, Fault> {
        let limit = limit.clamp(1, 500);
        self.store.read(|conn| {
            require_doc(conn, version_id)?;
            let all = load_segments(conn, version_id)?;
            let total = all.len();
            let items = all.into_iter().skip(offset).take(limit).collect::<Vec<_>>();
            let next = if offset + items.len() < total {
                Some(offset + items.len())
            } else {
                None
            };
            Ok(Page { items, total, next_offset: next })
        })
    }

    pub fn text_preview(
        &self,
        version_id: &str,
        search: &str,
        replacement: &str,
        case_sensitive: bool,
        whole_words: bool,
        segment_id: Option<&str>,
    ) -> Result<Preview, Fault> {
        if search.is_empty() {
            return Err(Fault::new(codes::INVALID_REQUEST, "请输入要查找的文字。"));
        }
        let token = domain::new_id();
        self.store.tx(|tx| {
            let doc = require_doc(tx, version_id)?;
            let segments = load_segments(tx, version_id)?;
            let mut count = 0usize;
            let mut affected = 0usize;
            let mut preview = Vec::new();
            for seg in &segments {
                if let Some(target) = segment_id {
                    if seg.id != target {
                        continue;
                    }
                }
                let (after, n) = replace_matches(
                    &seg.display,
                    search,
                    replacement,
                    case_sensitive,
                    whole_words,
                );
                if n > 0 {
                    count += n;
                    affected += 1;
                    if preview.len() < 30 {
                        preview.push(PreviewItem {
                            id: seg.id.clone(),
                            before: seg.display.clone(),
                            after,
                        });
                    }
                }
            }
            tx.execute(
                "INSERT INTO text_previews(token,version_id,base_revision,search,replacement,case_sensitive,whole_words,segment_id,created_at,requested_by) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,NULL)",
                params![
                    token,
                    version_id,
                    doc.revision as i64,
                    search,
                    replacement,
                    case_sensitive as i64,
                    whole_words as i64,
                    segment_id,
                    domain::now_iso()
                ],
            )
            .map_err(db_fault)?;
            Ok(Preview { token, count, segment_count: affected, preview })
        })
    }

    pub fn text_apply(&self, version_id: &str, token: &str, confirm: bool) -> Result<Doc, Fault> {
        if !confirm {
            return Err(Fault::new(codes::NO_CONSENT, "替换逐字稿前需要确认。"));
        }
        self.store.tx(|tx| {
            let row: Option<(String, i64, String, String, i64, i64, Option<String>)> = tx
                .query_row(
                    "SELECT version_id,base_revision,search,replacement,case_sensitive,whole_words,segment_id FROM text_previews WHERE token=?1",
                    params![token],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
                )
                .optional()
                .map_err(db_fault)?;
            let (preview_version, base_revision, search, replacement, case_sensitive, whole_words, segment_id) =
                row.ok_or_else(|| Fault::new(codes::NOT_FOUND, "替换预览已过期，请重新预览。"))?;
            if preview_version != version_id {
                return Err(Fault::new(codes::WRONG_SCOPE, "替换预览不属于这份逐字稿。"));
            }
            let doc = require_doc(tx, version_id)?;
            if doc.revision as i64 != base_revision {
                return Err(Fault::new(codes::STALE_REVISION, "逐字稿已变化，请重新预览。"));
            }
            let segments = load_segments(tx, version_id)?;
            let mut before = Vec::new();
            let mut after = Vec::new();
            for seg in &segments {
                if let Some(target) = segment_id.as_deref() {
                    if seg.id != target {
                        continue;
                    }
                }
                let (new_text, n) = replace_matches(
                    &seg.display,
                    &search,
                    &replacement,
                    case_sensitive != 0,
                    whole_words != 0,
                );
                if n == 0 {
                    continue;
                }
                tx.execute(
                    "UPDATE segments SET manual_text=?1 WHERE doc_id=?2 AND id=?3",
                    params![new_text, version_id, seg.id],
                )
                .map_err(db_fault)?;
                before.push(serde_json::json!({"id": seg.id, "manual": seg.manual_text, "display": seg.display}));
                after.push(serde_json::json!({"id": seg.id, "manual": new_text}));
            }
            let new_rev = base_revision + 1;
            let edit_id = domain::new_id();
            tx.execute(
                "INSERT INTO edits(id,meeting_id,kind,base_revision,new_revision,before_json,after_json,created_at) VALUES(?1,?2,'replace',?3,?4,?5,?6,?7)",
                params![
                    edit_id,
                    doc.meeting_id,
                    base_revision,
                    new_rev,
                    serde_json::Value::Array(before).to_string(),
                    serde_json::Value::Array(after).to_string(),
                    domain::now_iso()
                ],
            )
            .map_err(db_fault)?;
            tx.execute("DELETE FROM text_previews WHERE token=?1", params![token])
                .map_err(db_fault)?;
            let mut doc = bump_doc_revision(tx, version_id)?;
            doc.edit_id = Some(edit_id);
            tx.execute(
                "UPDATE archives SET status='pending' WHERE meeting_id=?1",
                params![doc.meeting_id],
            )
            .map_err(db_fault)?;
            emit_transcript(tx, &doc)?;
            Ok(doc)
        })
    }

    pub fn text_undo(&self, version_id: &str, edit_id: &str) -> Result<Doc, Fault> {
        self.store.tx(|tx| {
            let doc = require_doc(tx, version_id)?;
            let row: Option<(Option<String>, String, String)> = tx
                .query_row(
                    "SELECT undone_at,before_json,meeting_id FROM edits WHERE id=?1",
                    params![edit_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(db_fault)?;
            let (undone_at, before_json, meeting_id) =
                row.ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到要撤销的替换。"))?;
            if meeting_id != doc.meeting_id {
                return Err(Fault::new(codes::WRONG_SCOPE, "替换记录不属于这场会议。"));
            }
            if undone_at.is_some() {
                return Ok(doc);
            }
            let before: Vec<serde_json::Value> = serde_json::from_str(&before_json)
                .map_err(|_| Fault::new(codes::INTERNAL, "替换记录已损坏。"))?;
            for item in before {
                let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let manual = item.get("manual").and_then(|v| v.as_str()).map(|s| s.to_string());
                let cur: Option<Option<String>> = tx
                    .query_row(
                        "SELECT manual_text FROM segments WHERE doc_id=?1 AND id=?2",
                        params![version_id, id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(db_fault)?;
                let Some(cur_manual) = cur else {
                    return Err(Fault::new(codes::NOT_FOUND, "被替换的段落已不存在，无法撤销。"));
                };
                // If another edit replaced the manual layer after us, do not
                // silently overwrite it.
                let after_row: Option<String> = tx
                    .query_row(
                        "SELECT after_json FROM edits WHERE id=?1",
                        params![edit_id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(db_fault)?;
                let after_match = after_row
                    .and_then(|s| serde_json::from_str::<Vec<serde_json::Value>>(&s).ok())
                    .and_then(|v| {
                        v.into_iter()
                            .find(|x| x.get("id").and_then(|id| id.as_str()) == Some(id))
                            .and_then(|x| x.get("manual").and_then(|m| m.as_str()).map(|s| s.to_string()))
                    })
                    .unwrap_or_default();
                if cur_manual.as_deref() != Some(after_match.as_str()) {
                    return Err(Fault::new(
                        codes::STALE_REVISION,
                        "这段文字在替换后又被修改，无法自动撤销，请手动核对。",
                    ));
                }
                tx.execute(
                    "UPDATE segments SET manual_text=?1 WHERE doc_id=?2 AND id=?3",
                    params![manual, version_id, id],
                )
                .map_err(db_fault)?;
            }
            tx.execute(
                "UPDATE edits SET undone_at=?1 WHERE id=?2",
                params![domain::now_iso(), edit_id],
            )
            .map_err(db_fault)?;
            let doc = bump_doc_revision(tx, version_id)?;
            // W74-10: undo is a transcript change too. A previously synced
            // archive must be marked pending so its next update reflects the
            // restored text (mirrors text_apply and review/proof paths).
            tx.execute(
                "UPDATE archives SET status='pending' WHERE meeting_id=?1",
                params![doc.meeting_id],
            )
            .map_err(db_fault)?;
            emit_transcript(tx, &doc)?;
            Ok(doc)
        })
    }

    pub fn text_proof(&self, version_id: &str) -> Result<Job, Fault> {
        let doc = self.store.read(|conn| require_doc(conn, version_id))?;
        let meeting = self.store.read(|conn| {
            load_meeting(conn, &doc.meeting_id)?
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这场会议。"))
        })?;
        jobs::create_job(
            &self.store,
            &doc.meeting_id,
            "proof",
            doc.model,
            Mode::Transcript,
            serde_json::json!({"versionId": version_id}),
            meeting.revision as i64,
        )
    }

    pub fn text_review(
        &self,
        version_id: &str,
        segment_id: &str,
        review_id: &str,
        choice: &str,
        text: Option<&str>,
    ) -> Result<Doc, Fault> {
        self.store.tx(|tx| {
            let doc = require_doc(tx, version_id)?;
            let row: Option<(String, String, String, String, String, String)> = tx
                .query_row(
                    "SELECT segment_id,kind,original,candidate,payload_json,choice FROM text_reviews WHERE id=?1 AND doc_id=?2",
                    params![review_id, version_id],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                        ))
                    },
                )
                .optional()
                .map_err(db_fault)?;
            let (seg_id, kind, original, candidate, payload_json, current_choice) =
                row.ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到待确认的校对项。"))?;
            if seg_id != segment_id {
                return Err(Fault::new(codes::WRONG_SCOPE, "校对项不属于这段文字。"));
            }
            if !matches!(choice, "accept" | "reject" | "manual") {
                return Err(Fault::new(codes::INVALID_REQUEST, "未知的处理方式。"));
            }
            let mut changed = false;
            // Branch on the review kind; `choice` was validated above so the
            // inner matches are exhaustive.
            match kind.as_str() {
                "term" | "glossary" => {
                    let target = match choice {
                        "reject" => original.trim().to_string(),
                        "accept" => match text.map(str::trim).filter(|v| !v.is_empty()) {
                            Some(value) => value.to_string(),
                            None => single_candidate(&candidate, &payload_json)?,
                        },
                        "manual" => {
                            let value = text.unwrap_or("").trim();
                            if value.is_empty() {
                                return Err(Fault::new(
                                    codes::INVALID_REQUEST,
                                    "请输入要采用的手动文字。",
                                ));
                            }
                            value.to_string()
                        }
                        _ => unreachable!(),
                    };
                    let original_key = glossary::normalized(original.trim());
                    if original_key.is_empty() {
                        return Err(Fault::new(
                            codes::INVALID_REQUEST,
                            "待确认的原词为空，无法确认。",
                        ));
                    }
                    let reject_like = glossary::normalized(&target) == original_key;
                    // 1) Mac 74: a review decision is a local meeting choice.
                    //    "Keep original" must NEVER write a global term; the
                    //    shared library is only edited through the terminology
                    //    library UI / explicit confirm_term operations.
                    if reject_like {
                        glossary::set_choice(
                            tx,
                            &doc.meeting_id,
                            &original_key,
                            original.trim(),
                        )?;
                    } else {
                        let confirm = glossary::confirm_term(tx, original.trim(), &target)?;
                        if confirm.changed {
                            changed = true;
                        }
                    }
                    // 2) Clear every pending prompt for this original in the
                    //    meeting document.
                    let cleared = set_term_review_choices(tx, version_id, &original_key, choice)?;
                    if cleared > 0 {
                        changed = true;
                    }
                    if current_choice != choice {
                        changed = true;
                    }
                    // 3) Re-apply terms + local choices to the whole meeting.
                    //    A local "keep original" suppresses the rule and prompt.
                    let terms = glossary::catalog(tx)?.terms;
                    let choices = glossary::choices(tx, &doc.meeting_id)?;
                    if apply_confirmed_terms_to_document(tx, version_id, &terms, &choices)? > 0 {
                        changed = true;
                    }
                }
                "amount" => {
                    // Amount reviews are out of this round's scope: keep the
                    // previous single-segment behaviour and never touch the
                    // term library or term review rows here.
                    match choice {
                        "accept" => {
                            if set_manual_text(tx, version_id, segment_id, &candidate)? {
                                changed = true;
                            }
                        }
                        "reject" => {}
                        "manual" => {
                            let value = text.unwrap_or("").trim();
                            if value.is_empty() {
                                return Err(Fault::new(
                                    codes::INVALID_REQUEST,
                                    "请输入要采用的手动文字。",
                                ));
                            }
                            if set_manual_text(tx, version_id, segment_id, value)? {
                                changed = true;
                            }
                        }
                        _ => unreachable!(),
                    }
                    if current_choice != choice {
                        changed = true;
                    }
                }
                _ => return Err(Fault::new(codes::INVALID_REQUEST, "未知的校对项类型。")),
            }
            // Mark this review row as handled when its stored choice differs.
            if current_choice != choice {
                tx.execute(
                    "UPDATE text_reviews SET choice=?1 WHERE id=?2 AND doc_id=?3",
                    params![choice, review_id, version_id],
                )
                .map_err(db_fault)?;
            }
            let doc = if changed {
                let doc = bump_doc_revision(tx, version_id)?;
                tx.execute(
                    "UPDATE archives SET status='pending' WHERE meeting_id=?1",
                    params![doc.meeting_id],
                )
                .map_err(db_fault)?;
                emit_transcript(tx, &doc)?;
                doc
            } else {
                doc
            };
            Ok(doc)
        })
    }

    pub fn speaker_save(
        &self,
        version_id: &str,
        speaker_id: Option<&str>,
        name: &str,
        expected_rev: Option<u64>,
    ) -> Result<Doc, Fault> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Fault::new(codes::INVALID_REQUEST, "请填写说话人名称。"));
        }
        if name.chars().count() > 80 {
            return Err(Fault::new(codes::INVALID_REQUEST, "说话人名称过长。"));
        }
        self.store.tx(|tx| {
            let doc = require_doc(tx, version_id)?;
            if let Some(rev) = expected_rev {
                if doc.revision != rev {
                    return Err(Fault::new(codes::STALE_REVISION, "逐字稿已更新，请刷新后重试。"));
                }
            }
            if let Some(id) = speaker_id {
                let exists: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM speakers WHERE doc_id=?1 AND id=?2",
                        params![version_id, id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(db_fault)?;
                if exists.is_none() {
                    return Err(Fault::new(codes::NOT_FOUND, "找不到这位说话人。"));
                }
                tx.execute(
                    "UPDATE speakers SET name=?1, confirmed=1, match_state='manual' WHERE doc_id=?2 AND id=?3",
                    params![name, version_id, id],
                )
                .map_err(db_fault)?;
            } else {
                let id = domain::new_id();
                tx.execute(
                    "INSERT INTO speakers(doc_id,id,name,confirmed,match_state) VALUES(?1,?2,?3,1,'manual')",
                    params![version_id, id, name],
                )
                .map_err(db_fault)?;
            }
            let doc = bump_doc_revision(tx, version_id)?;
            emit_speaker(tx, &doc)?;
            Ok(doc)
        })
    }

    pub fn speaker_assign(
        &self,
        version_id: &str,
        segment_ids: &[String],
        speaker_id: Option<&str>,
    ) -> Result<Doc, Fault> {
        if segment_ids.is_empty() {
            return Err(Fault::new(codes::INVALID_REQUEST, "请选择要修改的段落。"));
        }
        self.store.tx(|tx| {
            let _doc = require_doc(tx, version_id)?;
            if let Some(id) = speaker_id {
                let exists: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM speakers WHERE doc_id=?1 AND id=?2",
                        params![version_id, id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(db_fault)?;
                if exists.is_none() {
                    return Err(Fault::new(codes::NOT_FOUND, "找不到目标说话人。"));
                }
            }
            for seg in segment_ids {
                let n = tx
                    .execute(
                        "UPDATE segments SET speaker_id=?1, speaker_override=1 WHERE doc_id=?2 AND id=?3",
                        params![speaker_id, version_id, seg],
                    )
                    .map_err(db_fault)?;
                if n == 0 {
                    return Err(Fault::new(codes::NOT_FOUND, "找不到要改派的段落。"));
                }
            }
            let doc = bump_doc_revision(tx, version_id)?;
            emit_speaker(tx, &doc)?;
            Ok(doc)
        })
    }

    pub fn speaker_merge(
        &self,
        version_id: &str,
        from: &str,
        to: &str,
        confirm: bool,
    ) -> Result<Doc, Fault> {
        if !confirm {
            return Err(Fault::new(codes::NO_CONSENT, "合并说话人前需要确认。"));
        }
        if from == to {
            return Err(Fault::new(codes::INVALID_REQUEST, "不能把说话人合并到自己。"));
        }
        self.store.tx(|tx| {
            let _doc = require_doc(tx, version_id)?;
            let from_row: Option<String> = tx
                .query_row(
                    "SELECT name FROM speakers WHERE doc_id=?1 AND id=?2",
                    params![version_id, from],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_fault)?;
            let from_name = from_row.ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到要合并的说话人。"))?;
            let to_exists: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM speakers WHERE doc_id=?1 AND id=?2",
                    params![version_id, to],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_fault)?;
            if to_exists.is_none() {
                return Err(Fault::new(codes::NOT_FOUND, "找不到目标说话人。"));
            }
            let moved = tx
                .execute(
                    "UPDATE segments SET speaker_id=?1 WHERE doc_id=?2 AND speaker_id=?3",
                    params![to, version_id, from],
                )
                .map_err(db_fault)?;
            tx.execute(
                "DELETE FROM speakers WHERE doc_id=?1 AND id=?2",
                params![version_id, from],
            )
            .map_err(db_fault)?;
            tx.execute(
                "INSERT INTO edits(id,meeting_id,kind,base_revision,new_revision,before_json,after_json,created_at) VALUES(?1,?2,'speaker.merge',0,0,?3,?4,?5)",
                params![
                    domain::new_id(),
                    _doc.meeting_id,
                    serde_json::json!({"from": from, "fromName": from_name, "to": to, "segments": moved}).to_string(),
                    serde_json::json!({}).to_string(),
                    domain::now_iso()
                ],
            )
            .map_err(db_fault)?;
            let doc = bump_doc_revision(tx, version_id)?;
            emit_speaker(tx, &doc)?;
            Ok(doc)
        })
    }

    pub fn speaker_remove(&self, version_id: &str, speaker_id: &str) -> Result<Doc, Fault> {
        self.store.tx(|tx| {
            let _doc = require_doc(tx, version_id)?;
            let used: i64 = tx
                .query_row(
                    "SELECT count(*) FROM segments WHERE doc_id=?1 AND speaker_id=?2",
                    params![version_id, speaker_id],
                    |r| r.get(0),
                )
                .map_err(db_fault)?;
            if used > 0 {
                return Err(Fault::new(codes::BUSY, "这位说话人还有发言，不能删除。"));
            }
            let n = tx
                .execute(
                    "DELETE FROM speakers WHERE doc_id=?1 AND id=?2",
                    params![version_id, speaker_id],
                )
                .map_err(db_fault)?;
            if n == 0 {
                return Err(Fault::new(codes::NOT_FOUND, "找不到这位说话人。"));
            }
            let doc = bump_doc_revision(tx, version_id)?;
            emit_speaker(tx, &doc)?;
            Ok(doc)
        })
    }

    pub fn speaker_reidentify(&self, meeting_id: &str, version_id: &str) -> Result<Job, Fault> {
        let meeting = self.store.read(|conn| {
            load_meeting(conn, meeting_id)?
                .ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这场会议。"))
        })?;
        let doc = self.store.read(|conn| {
            let d = require_doc(conn, version_id)?;
            if d.meeting_id != meeting_id {
                return Err(Fault::new(codes::WRONG_SCOPE, "逐字稿不属于这场会议。"));
            }
            Ok(d)
        })?;
        jobs::create_job(
            &self.store,
            meeting_id,
            "reidentify",
            doc.model,
            Mode::Transcript,
            serde_json::json!({"versionId": version_id}),
            meeting.revision as i64,
        )
    }

    pub fn meeting_search_text(&self, query: &str, offset: usize, limit: usize) -> Result<Page<Hit>, Fault> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Page { items: Vec::new(), total: 0, next_offset: None });
        }
        let limit = limit.clamp(1, 500);
        let like = format!("%{}%", escape_like(query));
        self.store.read(|conn| {
            let total: i64 = conn
                .query_row(
                    "SELECT count(*) FROM segments s JOIN docs d ON d.id=s.doc_id WHERE d.active=1 AND (s.raw LIKE ?1 ESCAPE '\\' OR s.manual_text LIKE ?1 ESCAPE '\\' OR s.glossary_text LIKE ?1 ESCAPE '\\' OR s.amount_text LIKE ?1 ESCAPE '\\')",
                    params![like],
                    |r| r.get(0),
                )
                .map_err(db_fault)?;
            let mut stmt = conn
                .prepare(
                    "SELECT d.meeting_id,d.id,s.id,coalesce(s.manual_text,s.amount_text,s.glossary_text,s.raw) FROM segments s JOIN docs d ON d.id=s.doc_id WHERE d.active=1 AND (s.raw LIKE ?1 ESCAPE '\\' OR s.manual_text LIKE ?1 ESCAPE '\\' OR s.glossary_text LIKE ?1 ESCAPE '\\' OR s.amount_text LIKE ?1 ESCAPE '\\') ORDER BY d.created_at DESC, s.ordinal LIMIT ?2 OFFSET ?3",
                )
                .map_err(db_fault)?;
            let rows = stmt
                .query_map(params![like, limit as i64, offset as i64], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(db_fault)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_fault)?;
            let items = rows
                .into_iter()
                .map(|(meeting_id, version_id, segment_id, text)| {
                    let snippet = make_snippet(&text, query, 160);
                    Hit { meeting_id, version_id, segment_id, snippet }
                })
                .collect::<Vec<_>>();
            let total = total as usize;
            let next = if offset + items.len() < total { Some(offset + items.len()) } else { None };
            Ok(Page { items, total, next_offset: next })
        })
    }
}

/// Resolve the standard spelling for an `accept` call that did not pass
/// `text`: only a single distinct candidate is usable, otherwise the caller
/// must say which candidate it picked.
fn single_candidate(candidate: &str, payload_json: &str) -> Result<String, Fault> {
    let mut unique: Vec<String> = Vec::new();
    // Worker-generated prompts store a JSON array; imported Mac prompts store
    // `{candidates: [...], unknown: ...}`. Accept either.
    let values: Vec<String> = match serde_json::from_str::<serde_json::Value>(payload_json) {
        Ok(serde_json::Value::Array(items)) => items
            .into_iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect(),
        Ok(serde_json::Value::Object(obj)) => obj
            .get("candidates")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    for value in values {
        let value = value.trim().to_string();
        if value.is_empty()
            || unique
                .iter()
                .any(|v| glossary::normalized(v) == glossary::normalized(&value))
        {
            continue;
        }
        unique.push(value);
    }
    if unique.len() == 1 {
        return Ok(unique.remove(0));
    }
    let fallback = candidate.trim();
    if fallback.is_empty() || fallback.contains(" / ") {
        return Err(Fault::new(
            codes::INVALID_REQUEST,
            "请选择要采用的标准写法。",
        ));
    }
    Ok(fallback.to_string())
}

/// Mark every pending term prompt for `original_key` in this document as
/// resolved with `choice`. Used for accept / manual / reject alike so the
/// same original never stays pending in another segment or track.
fn set_term_review_choices(
    tx: &rusqlite::Transaction,
    doc_id: &str,
    original_key: &str,
    choice: &str,
) -> Result<usize, Fault> {
    let rows: Vec<(String, String)> = {
        let mut stmt = tx
            .prepare(
                "SELECT id,original FROM text_reviews WHERE doc_id=?1 AND kind IN ('term','glossary') AND choice='pending'",
            )
            .map_err(db_fault)?;
        let rows = stmt
            .query_map(params![doc_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_fault)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_fault)?;
        rows
    };
    let mut cleared = 0usize;
    for (id, original) in rows {
        if glossary::normalized(&original) == original_key {
            tx.execute(
                "UPDATE text_reviews SET choice=?1 WHERE id=?2 AND doc_id=?3",
                params![choice, id, doc_id],
            )
            .map_err(db_fault)?;
            cleared += 1;
        }
    }
    Ok(cleared)
}

fn set_manual_text(
    tx: &rusqlite::Transaction,
    version_id: &str,
    segment_id: &str,
    value: &str,
) -> Result<bool, Fault> {
    let current: Option<Option<String>> = tx
        .query_row(
            "SELECT manual_text FROM segments WHERE doc_id=?1 AND id=?2",
            params![version_id, segment_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_fault)?;
    match current {
        None => Err(Fault::new(codes::NOT_FOUND, "找不到这段逐字稿。")),
        Some(cur) if cur.as_deref() == Some(value) => Ok(false),
        Some(_) => {
            tx.execute(
                "UPDATE segments SET manual_text=?1 WHERE doc_id=?2 AND id=?3",
                params![value, version_id, segment_id],
            )
            .map_err(db_fault)?;
            Ok(true)
        }
    }
}

/// Apply the (already updated) term library to every segment of this meeting
/// document, following the Mac `applyConfirmedTerms` layers:
/// manualText first, then the amount layer, otherwise the glossary layer
/// recomputed from the immutable raw text. Hidden echoed rows keep their flags
/// because only display-layer columns are written.
fn apply_confirmed_terms_to_document(
    tx: &rusqlite::Transaction,
    version_id: &str,
    terms: &[Term],
    choices: &std::collections::BTreeMap<String, String>,
) -> Result<usize, Fault> {
    let rows: Vec<(String, String, Option<String>, Option<String>, Option<String>)> = {
        let mut stmt = tx
            .prepare(
                "SELECT id,raw,glossary_text,amount_text,manual_text FROM segments WHERE doc_id=?1 ORDER BY ordinal",
            )
            .map_err(db_fault)?;
        let rows = stmt
            .query_map(params![version_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .map_err(db_fault)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_fault)?;
        rows
    };
    let mut updated = 0usize;
    for (id, raw, glossary_text, amount_text, manual_text) in rows {
        if let Some(manual) = manual_text {
            let result = glossary::apply_to_text_with_choices(&manual, terms, choices);
            if result.text != manual {
                tx.execute(
                    "UPDATE segments SET manual_text=?1 WHERE doc_id=?2 AND id=?3",
                    params![result.text, version_id, id],
                )
                .map_err(db_fault)?;
                updated += 1;
            }
        } else if let Some(amount) = amount_text {
            let result = glossary::apply_to_text_with_choices(&amount, terms, choices);
            if result.text != amount {
                tx.execute(
                    "UPDATE segments SET amount_text=?1 WHERE doc_id=?2 AND id=?3",
                    params![result.text, version_id, id],
                )
                .map_err(db_fault)?;
                updated += 1;
            }
        } else {
            let result = glossary::apply_to_text_with_choices(&raw, terms, choices);
            let next = if result.text != raw {
                Some(result.text)
            } else {
                None
            };
            if next != glossary_text {
                tx.execute(
                    "UPDATE segments SET glossary_text=?1 WHERE doc_id=?2 AND id=?3",
                    params![next, version_id, id],
                )
                .map_err(db_fault)?;
                updated += 1;
            }
        }
    }
    Ok(updated)
}

/// Mac 74 read-time display refresh (`currentCorrections`): opening an old
/// transcript re-applies the current shared term library + this meeting's
/// local choices to the *derived glossary layer* only. Raw text, manual
/// override, amount layer, echo flags, speaker assignment and archives are
/// untouched. No revision bump: this is a display refresh, like the Mac cache
/// rebuild on read.
pub(crate) fn refresh_glossary_display(tx: &rusqlite::Transaction, version_id: &str) -> Result<usize, Fault> {
    let meeting_id: Option<String> = tx
        .query_row(
            "SELECT meeting_id FROM docs WHERE id=?1",
            params![version_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_fault)?;
    let Some(meeting_id) = meeting_id else {
        return Ok(0);
    };
    let terms = glossary::catalog(tx)?.terms;
    let choices = glossary::choices(tx, &meeting_id)?;
    let rows: Vec<(String, String, Option<String>)> = {
        let mut stmt = tx
            .prepare(
                "SELECT id,raw,glossary_text FROM segments \
                 WHERE doc_id=?1 AND manual_text IS NULL AND amount_text IS NULL ORDER BY ordinal",
            )
            .map_err(db_fault)?;
        let rows = stmt
            .query_map(params![version_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(db_fault)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_fault)?;
        rows
    };
    let mut updated = 0usize;
    for (id, raw, glossary_text) in rows {
        let result = glossary::apply_to_text_with_choices(&raw, &terms, &choices);
        let next = if result.text != raw {
            Some(result.text)
        } else {
            None
        };
        if next != glossary_text {
            tx.execute(
                "UPDATE segments SET glossary_text=?1 WHERE doc_id=?2 AND id=?3",
                params![next, version_id, id],
            )
            .map_err(db_fault)?;
            updated += 1;
        }
    }
    Ok(updated)
}

fn emit_speaker(tx: &rusqlite::Transaction, doc: &Doc) -> Result<(), Fault> {
    emit_tx(
        tx,
        "speaker.changed",
        Some(&doc.meeting_id),
        None,
        None,
        Some(doc.revision),
        serde_json::json!({"versionId": doc.id}),
    )?;
    Ok(())
}

fn make_snippet(text: &str, query: &str, max_chars: usize) -> String {
    let graphemes: Vec<&str> = text.graphemes(true).collect();
    let lowered: Vec<String> = graphemes.iter().map(|g| g.to_lowercase()).collect();
    let q = query.to_lowercase();
    let joined = lowered.join("");
    if let Some(byte_pos) = joined.find(&q) {
        let char_pos = joined[..byte_pos].chars().count();
        let start = char_pos.saturating_sub(30);
        let end = (char_pos + q.chars().count() + max_chars).min(graphemes.len());
        let mut s = String::new();
        if start > 0 {
            s.push('…');
        }
        for g in &graphemes[start..end] {
            s.push_str(g);
        }
        if end < graphemes.len() {
            s.push('…');
        }
        s
    } else {
        let s: String = graphemes.iter().take(max_chars).copied().collect();
        s
    }
}
