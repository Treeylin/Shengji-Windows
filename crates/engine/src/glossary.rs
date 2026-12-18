use rusqlite::{params, Connection, OptionalExtension};
use shengji_domain as domain;
use shengji_domain::types::*;
use shengji_domain::{codes, Fault};
use shengji_store::emit_tx;
use std::collections::{BTreeMap, BTreeSet};

pub fn fold_char(c: char) -> char {
    match c {
        '\u{3000}' => ' ',
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        'A'..='Z' => c.to_ascii_lowercase(),
        _ => c,
    }
}

pub fn normalized(value: &str) -> String {
    value.trim().chars().map(fold_char).collect()
}

pub fn validate_category_name(name: &str) -> Result<String, Fault> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 12 || name.contains('\n') || name.contains('\r') {
        return Err(Fault::new(
            codes::INVALID_REQUEST,
            "分类名称请输入 1–12 个字，使用一行。",
        ));
    }
    Ok(name.to_string())
}

pub fn clean_term(mut term: Term) -> Result<Term, Fault> {
    term.standard = term.standard.trim().to_string();
    term.note = term.note.trim().to_string();
    term.category = term.category.trim().to_string();
    let key = normalized(&term.standard);
    if term.standard.is_empty()
        || term.standard.chars().count() > 100
        || term.standard.contains('\n')
        || term.standard.contains('\r')
        || term.note.chars().count() > 2000
    {
        return Err(Fault::new(
            codes::INVALID_REQUEST,
            "请填写 1–100 字的标准术语；误写每项最多 100 字，说明最多 2000 字。",
        ));
    }
    let clean = |values: Vec<String>, allow_empty: bool| -> Result<Vec<String>, Fault> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for v in values {
            let v = v.trim().to_string();
            if v.is_empty() {
                if allow_empty {
                    continue;
                }
                continue;
            }
            if v.chars().count() > 100 || v.contains('\n') || v.contains('\r') {
                return Err(Fault::new(
                    codes::INVALID_REQUEST,
                    "请填写 1–100 字的标准术语；误写每项最多 100 字，说明最多 2000 字。",
                ));
            }
            if seen.insert(normalized(&v)) {
                out.push(v);
            }
        }
        Ok(out)
    };
    let variants = clean(term.variants, true)?;
    let mut confirmed = clean(term.confirmed_aliases, true)?;
    confirmed.retain(|v| normalized(v) != key);
    let confirmed_keys: BTreeSet<String> = confirmed.iter().map(|v| normalized(v)).collect();
    let mut aliases = clean(term.aliases, true)?;
    aliases.retain(|v| normalized(v) != key && !confirmed_keys.contains(&normalized(v)));
    if variants.len() > 100 || variants.len() + aliases.len() + confirmed.len() > 100 {
        return Err(Fault::new(
            codes::INVALID_REQUEST,
            "误写与别称合计不能超过 100 项。",
        ));
    }
    if !matches!(term.policy.as_str(), "automatic" | "review" | "conservative") {
        return Err(Fault::new(codes::INVALID_REQUEST, "未知的术语校对策略。"));
    }
    term.variants = variants;
    term.aliases = aliases;
    term.confirmed_aliases = confirmed;
    Ok(term)
}

#[derive(Clone, Debug)]
pub struct ConfirmOutcome {
    pub canonical: String,
    pub changed: bool,
}

fn confirm_text(value: &str, label: &str) -> Result<String, Fault> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > 100
        || value.contains('\n')
        || value.contains('\r')
    {
        return Err(Fault::new(
            codes::INVALID_REQUEST,
            format!("{label}应为 1–100 个字，使用一行。"),
        ));
    }
    Ok(value.to_string())
}

fn default_confirm_category(tx: &rusqlite::Transaction) -> Result<String, Fault> {
    let by_name: Option<String> = tx
        .query_row(
            "SELECT id FROM categories WHERE name='行业专业术语'",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(crate::util::db_fault)?;
    if let Some(id) = by_name {
        return Ok(id);
    }
    tx.query_row(
        "SELECT id FROM categories ORDER BY builtin DESC, rowid LIMIT 1",
        [],
        |r| r.get(0),
    )
    .optional()
    .map_err(crate::util::db_fault)?
    .ok_or_else(|| Fault::new(codes::INVALID_REQUEST, "请先新增术语分类，再保存术语。"))
}

/// `confirmTerm(original, standard)` (speech.md §5.3 / echo.md §4.6): persist
/// the confirmed spelling relation into the term library.
///
/// * An existing entry whose standard is `standard` gets `original` appended to
///   `confirmedAliases` (and removed from pending `aliases`).
/// * `original == standard` only needs a standard entry: an existing one is
///   already protected, otherwise a new entry for that standard is created.
///   The Windows schema has no separate `confirmedStandard` column; a standard
///   entry is protected by [`apply_to_text`] either way, so behaviour matches.
/// * Otherwise a new entry is created with `standard` and `original` first in
///   `confirmedAliases`.
/// * Conflicting mappings of `original` on other entries are dropped so the
///   confirmed spelling resolves to exactly one standard.
///
/// Idempotent: a second call with the same pair changes nothing and returns
/// `changed = false`. Emits `glossary.changed` only when the library changed.
pub fn confirm_term(
    tx: &rusqlite::Transaction,
    original: &str,
    standard: &str,
) -> Result<ConfirmOutcome, Fault> {
    let original = confirm_text(original, "待确认原词")?;
    let standard = confirm_text(standard, "标准写法")?;
    let original_key = normalized(&original);
    let standard_key = normalized(&standard);
    let mut terms = load_terms(tx)?;
    let existing = terms
        .iter()
        .position(|t| normalized(&t.standard) == standard_key);
    let mut dirty: BTreeSet<usize> = BTreeSet::new();
    let mut changed = false;
    let canonical: String;

    let target_idx = match existing {
        Some(idx) => {
            canonical = terms[idx].standard.clone();
            if original_key != standard_key {
                let term = &mut terms[idx];
                if !term
                    .confirmed_aliases
                    .iter()
                    .any(|v| normalized(v) == original_key)
                {
                    term.confirmed_aliases.push(original.clone());
                    dirty.insert(idx);
                    changed = true;
                }
                let before = term.aliases.len();
                term.aliases.retain(|v| normalized(v) != original_key);
                if term.aliases.len() != before {
                    dirty.insert(idx);
                    changed = true;
                }
            }
            idx
        }
        None => {
            canonical = standard.clone();
            let confirmed = if original_key == standard_key {
                Vec::new()
            } else {
                vec![original.clone()]
            };
            let category_id = default_confirm_category(tx)?;
            let id = domain::new_id();
            tx.execute(
                "INSERT INTO terms(id,category_id,standard,policy,variants_json,aliases_json,confirmed_json,note) VALUES(?1,?2,?3,'review','[]','[]',?4,'')",
                params![
                    id,
                    category_id,
                    canonical,
                    serde_json::to_string(&confirmed).unwrap_or_else(|_| "[]".to_string())
                ],
            )
            .map_err(crate::util::db_fault)?;
            terms.push(Term {
                id: Some(id),
                category: "行业专业术语".to_string(),
                standard: canonical.clone(),
                variants: Vec::new(),
                aliases: Vec::new(),
                confirmed_aliases: confirmed,
                policy: "review".to_string(),
                note: String::new(),
            });
            changed = true;
            terms.len() - 1
        }
    };

    if original_key != standard_key {
        for (idx, term) in terms.iter_mut().enumerate() {
            if idx == target_idx {
                continue;
            }
            let before = (
                term.variants.len(),
                term.aliases.len(),
                term.confirmed_aliases.len(),
            );
            term.variants.retain(|v| normalized(v) != original_key);
            term.aliases.retain(|v| normalized(v) != original_key);
            term.confirmed_aliases
                .retain(|v| normalized(v) != original_key);
            let after = (
                term.variants.len(),
                term.aliases.len(),
                term.confirmed_aliases.len(),
            );
            if before != after {
                dirty.insert(idx);
                changed = true;
            }
        }
    }

    for idx in &dirty {
        let term = &terms[*idx];
        let Some(id) = &term.id else { continue };
        tx.execute(
            "UPDATE terms SET variants_json=?1, aliases_json=?2, confirmed_json=?3 WHERE id=?4",
            params![
                serde_json::to_string(&term.variants).unwrap_or_default(),
                serde_json::to_string(&term.aliases).unwrap_or_default(),
                serde_json::to_string(&term.confirmed_aliases).unwrap_or_default(),
                id
            ],
        )
        .map_err(crate::util::db_fault)?;
    }

    if changed {
        emit_changed(tx, "glossary.changed")?;
    }
    Ok(ConfirmOutcome { canonical, changed })
}

fn safe_replacement(key: &str, original: &str, target: &str) -> bool {
    let strip = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect()
    };
    if strip(original) == strip(target) {
        return true;
    }
    matches!(
        (normalized(original).as_str(), target),
        ("知识度平台", "知识库平台")
            | ("co拍lot", "Copilot")
            | ("co拍lo", "Copilot")
            | ("转轮工", "转人工")
    )
    .then_some(true)
    .unwrap_or_else(|| {
        let _ = key;
        false
    })
}

#[derive(Clone, Debug, Default)]
pub struct GlossaryResult {
    pub text: String,
    pub replacements: usize,
    pub reviews: Vec<(String, Vec<String>)>,
}

#[derive(Clone, Debug)]
struct Rule {
    key: String,
    targets: BTreeSet<String>,
    automatic: bool,
    conservative: bool,
    review: bool,
}

pub fn apply_to_text(text: &str, terms: &[Term]) -> GlossaryResult {
    apply_to_text_with_choices(text, terms, &BTreeMap::new())
}

/// Load the local per-meeting choices created by `text.review` (Mac 74
/// `MeetingGlossary(entries:choices:)`). The key is `normalized(original)`.
pub fn choices(
    conn: &Connection,
    meeting_id: &str,
) -> Result<BTreeMap<String, String>, Fault> {
    let mut stmt = conn
        .prepare("SELECT key,target FROM term_choices WHERE meeting_id=?1")
        .map_err(crate::util::db_fault)?;
    let rows = stmt
        .query_map(params![meeting_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(crate::util::db_fault)?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (k, v) = row.map_err(crate::util::db_fault)?;
        out.insert(k, v);
    }
    Ok(out)
}

/// Record a local meeting choice. `target == original` means "keep the
/// original spelling in this meeting only" (never a shared-library edit).
pub fn set_choice(
    conn: &Connection,
    meeting_id: &str,
    key: &str,
    target: &str,
) -> Result<(), Fault> {
    conn.execute(
        "INSERT INTO term_choices(meeting_id,key,target,created_at) VALUES(?1,?2,?3,?4) \
         ON CONFLICT(meeting_id,key) DO UPDATE SET target=excluded.target, created_at=excluded.created_at",
        params![meeting_id, key, target, domain::now_iso()],
    )
    .map_err(crate::util::db_fault)?;
    Ok(())
}

/// Mac 74 `MeetingGlossary.correction`: shared terms plus this meeting's
/// choices. A local "keep original" choice suppresses the matching rule and
/// its review prompt without changing any other meeting.
pub fn apply_to_text_with_choices(
    text: &str,
    terms: &[Term],
    choices: &BTreeMap<String, String>,
) -> GlossaryResult {
    let standards: BTreeSet<String> = terms.iter().map(|t| normalized(&t.standard)).collect();
    // A confirmed alias is an explicit user decision: it may override an older
    // entry that uses the same spelling as its standard (e.g. an earlier
    // "keep original" followed later by "use X").
    let mut confirmed_keys: BTreeSet<String> = BTreeSet::new();
    for term in terms {
        let own = normalized(&term.standard);
        for alias in &term.confirmed_aliases {
            let key = normalized(alias);
            if !key.is_empty() && key != own {
                confirmed_keys.insert(key);
            }
        }
    }
    let mut rules: BTreeMap<String, Rule> = BTreeMap::new();
    let mut add = |source: &str, target: &str, automatic: bool, conservative: bool, review: bool| {
        let key = normalized(source);
        if key.is_empty() || key == normalized(target) {
            return;
        }
        if standards.contains(&key) && !confirmed_keys.contains(&key) {
            return;
        }
        let rule = rules.entry(key.clone()).or_insert_with(|| Rule {
            key,
            targets: BTreeSet::new(),
            automatic: false,
            conservative: false,
            review: false,
        });
        rule.targets.insert(target.to_string());
        rule.automatic |= automatic;
        rule.conservative |= conservative;
        rule.review |= review;
    };
    for term in terms {
        let policy = term.policy.as_str();
        // Mac 74: an A2B-style standard such as `D2V（说明）` recognizes the
        // spoken forms `D to V` / `D 2 V` and the bare stem, while the spoken
        // form still resolves to the stem without its parenthetical note.
        let stem = term
            .standard
            .split(['（', '('])
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let code = {
            let mut it = stem.chars();
            matches!(
                (it.next(), it.next(), it.next(), it.next()),
                (Some(a), Some('2'), Some(b), None) if a.is_ascii_uppercase() && b.is_ascii_uppercase()
            ) && policy != "review"
                && !term.category.contains("人员")
        };
        let target = if code { stem.as_str() } else { term.standard.as_str() };
        if code {
            let mut it = stem.chars();
            let left = it.next().unwrap_or(' ');
            let right = it.next_back().unwrap_or(' ');
            for form in [
                format!("{left} to {right}"),
                format!("{left} 2 {right}"),
                stem.clone(),
            ] {
                add(&form, &stem, true, false, false);
            }
        }
        for v in &term.variants {
            let spoken_code = code
                && {
                    let k = normalized(v);
                    let mut it = stem.chars();
                    let left = it.next().unwrap_or(' ');
                    let right = it.next_back().unwrap_or(' ');
                    k == normalized(&format!("{left} to {right}"))
                        || k == normalized(&format!("{left} 2 {right}"))
                };
            add(
                v,
                if spoken_code { &stem } else { &term.standard },
                policy == "automatic",
                policy == "conservative",
                policy == "review",
            );
        }
        for v in &term.aliases {
            add(v, target, false, false, true);
        }
        for v in &term.confirmed_aliases {
            add(v, &term.standard, true, false, false);
        }
    }
    if rules.is_empty() || text.is_empty() {
        return GlossaryResult { text: text.to_string(), replacements: 0, reviews: Vec::new() };
    }
    let mut keys: Vec<&Rule> = rules.values().collect();
    keys.sort_by(|a, b| {
        b.key
            .chars()
            .count()
            .cmp(&a.key.chars().count())
            .then(a.key.cmp(&b.key))
    });
    let chars: Vec<char> = text.chars().collect();
    let folded: Vec<char> = chars.iter().map(|c| fold_char(*c)).collect();
    let key_chars: Vec<Vec<char>> = keys.iter().map(|r| r.key.chars().collect()).collect();
    let boundary_ok = |key: &[char], i: usize| -> bool {
        let n = key.len();
        let start_boundary = !key.first().map(|c| c.is_ascii_alphanumeric()).unwrap_or(false)
            || i == 0
            || !chars[i - 1].is_ascii_alphanumeric();
        let end_boundary = !key.last().map(|c| c.is_ascii_alphanumeric()).unwrap_or(false)
            || i + n >= chars.len()
            || !chars[i + n].is_ascii_alphanumeric();
        start_boundary && end_boundary
    };
    // Standard words take part in longest-match selection, so a variant that
    // sits inside an occurrence of a standard word (e.g. "暖白" inside
    // "暖白色") never matches, replaces or gets flagged for review. An explicit
    // confirmed alias is excluded from this protection (`confirmed_keys`).
    let mut standard_keys: Vec<Vec<char>> = standards
        .iter()
        .filter(|k| !confirmed_keys.contains(*k))
        .map(|k| k.chars().collect())
        .collect();
    standard_keys.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    let mut out = String::new();
    let mut replacements = 0usize;
    let mut reviews: Vec<(String, Vec<String>)> = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let mut standard_len = 0usize;
        for key in &standard_keys {
            let n = key.len();
            if n <= standard_len || i + n > folded.len() {
                continue;
            }
            if folded[i..i + n] == key[..] && boundary_ok(key, i) {
                standard_len = n;
                break;
            }
        }
        let mut matched: Option<(usize, usize)> = None; // (rule index, len)
        for (idx, key) in key_chars.iter().enumerate() {
            let n = key.len();
            // The rule must be longer than any standard word starting here;
            // otherwise the standard word wins and is left untouched.
            if n <= standard_len {
                continue;
            }
            if i + n > folded.len() {
                continue;
            }
            if folded[i..i + n] != key[..] {
                continue;
            }
            if !boundary_ok(key, i) {
                continue;
            }
            matched = Some((idx, n));
            break;
        }
        if let Some((idx, n)) = matched {
            let rule = keys[idx];
            let original: String = chars[i..i + n].iter().collect();
            if let Some(chosen) = choices.get(&rule.key) {
                // The local choice is authoritative for this meeting. This
                // slice only writes "keep original" choices; forward a
                // different chosen spelling with the same guard as an
                // automatic target below.
                if normalized(chosen) == rule.key {
                    for c in &chars[i..i + n] {
                        out.push(*c);
                    }
                    i += n;
                    continue;
                }
            }
            let candidates: Vec<String> = rule.targets.iter().cloned().collect();
            if candidates.len() == 1 && candidates[0] == original {
                for c in &chars[i..i + n] {
                    out.push(*c);
                }
                i += n;
                continue;
            }
            let auto = candidates.len() == 1
                && (rule.automatic
                    || (rule.conservative && safe_replacement(&rule.key, &original, &candidates[0])));
            if auto {
                out.push_str(&candidates[0]);
                replacements += 1;
            } else {
                out.push_str(&original);
                if !reviews.iter().any(|(o, _)| o == &original) {
                    reviews.push((original, candidates));
                }
            }
            i += n;
        } else if standard_len > 0 {
            for c in &chars[i..i + standard_len] {
                out.push(*c);
            }
            i += standard_len;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    GlossaryResult { text: out, replacements, reviews }
}

pub fn parse_import(bytes: &[u8]) -> Result<(Vec<Term>, Vec<String>), Fault> {
    if bytes.len() > 2_000_000 {
        return Err(Fault::new(codes::INVALID_REQUEST, "术语文件超过 2 MB。"));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| Fault::new(codes::INVALID_REQUEST, "请选择 UTF-8 术语文件。"))?;
    let trimmed = text.trim_start();
    if trimmed.starts_with('[') {
        let items: Vec<serde_json::Value> = serde_json::from_str(trimmed)
            .map_err(|_| Fault::new(codes::INVALID_REQUEST, "术语 JSON 文件无法解析。"))?;
        let mut entries = Vec::new();
        for item in items {
            let standard = item.get("standard").and_then(|v| v.as_str()).unwrap_or("");
            let term = Term {
                id: None,
                category: item
                    .get("category")
                    .and_then(|v| v.as_str())
                    .unwrap_or("行业专业术语")
                    .to_string(),
                standard: standard.to_string(),
                variants: string_array(item.get("variants")),
                aliases: string_array(item.get("aliases")),
                confirmed_aliases: string_array(item.get("confirmedAliases")),
                policy: item
                    .get("policy")
                    .and_then(|v| v.as_str())
                    .unwrap_or("review")
                    .to_string(),
                note: item.get("note").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            };
            entries.push(clean_term(term)?);
        }
        return Ok((entries, Vec::new()));
    }
    // Markdown/plain text table import.
    let mut entries = Vec::new();
    let mut invalid = Vec::new();
    let mut heading_category: Option<String> = None;
    let mut headers: Vec<String> = Vec::new();
    let mut has_header = false;
    for (line_no, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if let Some(h) = line.strip_prefix('#') {
            let title = h.trim_start_matches('#').trim();
            if title.contains("人名") || title == "姓名" {
                heading_category = Some("人名".into());
            } else if title.contains("常见语") || title.contains("常用语") || title == "协作与管理" {
                heading_category = Some("常见语".into());
            } else if title.contains("行业术语")
                || title.contains("行业专业术语")
                || title.contains("行业专有名词")
                || title == "系统与产品"
            {
                heading_category = Some("行业专业术语".into());
            } else {
                heading_category = None;
            }
            has_header = false;
            headers.clear();
            continue;
        }
        if !line.starts_with('|') {
            has_header = false;
            headers.clear();
            continue;
        }
        let cells: Vec<String> = line
            .trim_matches('|')
            .split('|')
            .map(|c| c.trim().to_string())
            .collect();
        if cells.len() < 2 {
            continue;
        }
        if cells[0] == "统一写法" || cells[0] == "术语" || cells[0] == "标准写法" {
            headers = cells;
            has_header = true;
            continue;
        }
        if !has_header {
            continue;
        }
        if cells.iter().all(|c| c.chars().all(|ch| ch == '-' || ch == ':' || ch == ' ')) {
            continue;
        }
        let standard_cell = cells[0]
            .replace("(ASR 变体补充)", "")
            .replace("（ASR 变体补充）", "");
        let cleaned_standard: String = {
            let mut out = String::new();
            let mut depth = 0;
            for ch in standard_cell.chars() {
                match ch {
                    '【' => depth += 1,
                    '】' => depth = (depth - 1).max(0),
                    _ if depth == 0 => out.push(ch),
                    _ => {}
                }
            }
            out
        };
        let standards: Vec<String> = cleaned_standard
            .split(" / ")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if standards.is_empty() {
            continue;
        }
        let mut variants = Vec::new();
        for (i, cell) in cells.iter().enumerate().skip(1) {
            let header = headers.get(i).map(|s| s.as_str()).unwrap_or("");
            if header.contains("误写") || header.contains("变体") {
                variants.extend(split_aliases(cell.split('｜').next().unwrap_or("")));
            }
            if let Some(re) = regex::Regex::new(r"ASR.{0,15}?[：:]").ok() {
                if let Some(m) = re.find(cell) {
                    let after = &cell[m.end()..];
                    let content = after.split(|c| c == '；' || c == ';' || c == '。' || c == '｜').next().unwrap_or("");
                    variants.extend(split_aliases(content));
                }
            }
        }
        let confirmed: Vec<String> = headers
            .iter()
            .position(|h| h.contains("已确认别称") || h.contains("确认别称") || h.contains("归一别称"))
            .and_then(|i| cells.get(i))
            .filter(|_| standards.len() == 1 && !cells[0].contains("待确认") && !cells[0].contains("听不清"))
            .map(|cell| {
                split_aliases(cell)
                    .into_iter()
                    .filter(|s| s != "—" && s != "-" && s != "无")
                    .collect()
            })
            .unwrap_or_default();
        let category = headers
            .iter()
            .position(|h| h == "分类")
            .and_then(|i| cells.get(i))
            .filter(|c| !c.is_empty() && *c != "—")
            .cloned()
            .or_else(|| heading_category.clone())
            .unwrap_or_else(|| "行业专业术语".into());
        let note = headers
            .iter()
            .position(|h| h.contains("说明") || h.contains("定义") || h.contains("含义"))
            .and_then(|i| cells.get(i))
            .cloned()
            .unwrap_or_default();
        for standard in standards {
            let term = Term {
                id: None,
                category: category.clone(),
                standard,
                variants: variants.clone(),
                aliases: Vec::new(),
                confirmed_aliases: confirmed.clone(),
                policy: if cells[0].contains("待确认") || cells[0].contains("听不清") {
                    "review".into()
                } else {
                    "conservative".into()
                },
                note: note.chars().take(2000).collect(),
            };
            match clean_term(term) {
                Ok(t) => entries.push(t),
                Err(_) => invalid.push(format!("第 {} 行无效，已跳过。", line_no + 1)),
            }
        }
    }
    Ok((entries, invalid))
}

fn string_array(v: Option<&serde_json::Value>) -> Vec<String> {
    v.and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default()
}

fn split_aliases(cell: &str) -> Vec<String> {
    cell.split(|c| c == '、' || c == '，' || c == ',')
        .map(|s| s.trim().trim_matches(|c| c == '`' || c == '「' || c == '」' || c == '“' || c == '”').to_string())
        .filter(|s| s.chars().count() >= 2 && s.chars().count() <= 100 && s.chars().any(|c| c.is_alphabetic()))
        .filter(|s| !s.contains('/') && !s.contains('｜') && !s.contains('\t'))
        .collect()
}

pub fn bump_revision(tx: &rusqlite::Transaction, key: &str) -> Result<u64, Fault> {
    let current: i64 = tx
        .query_row("SELECT value FROM app_meta WHERE key=?1", params![key], |r| r.get::<_, String>(0))
        .optional()
        .map_err(crate::util::db_fault)?
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    let next = current + 1;
    tx.execute(
        "INSERT INTO app_meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![key, next.to_string()],
    )
    .map_err(crate::util::db_fault)?;
    Ok(next as u64)
}

pub fn create_category(conn: &rusqlite::Connection, name: &str) -> Result<(), Fault> {
    let name = validate_category_name(name)?;
    let mut stmt = conn
        .prepare("SELECT name FROM categories")
        .map_err(crate::util::db_fault)?;
    let existing: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .map_err(crate::util::db_fault)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(crate::util::db_fault)?;
    let key = normalized(&name);
    if existing.iter().any(|n| normalized(n) == key) {
        return Err(Fault::new(codes::INVALID_REQUEST, "已有同名分类。"));
    }
    if existing.len() >= 6 {
        return Err(Fault::new(codes::INVALID_REQUEST, "最多可显示 6 个分类。"));
    }
    conn.execute(
        "INSERT INTO categories(id,name,builtin) VALUES(?1,?2,0)",
        params![domain::new_id(), name],
    )
    .map_err(crate::util::db_fault)?;
    Ok(())
}

pub fn remove_category(conn: &rusqlite::Connection, name: &str) -> Result<(), Fault> {
    let name = name.trim();
    let row: Option<(i64, String)> = conn
        .query_row(
            "SELECT builtin,id FROM categories WHERE name=?1",
            params![name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(crate::util::db_fault)?;
    let (builtin, id) = row.ok_or_else(|| Fault::new(codes::NOT_FOUND, "找不到这个分类。"))?;
    if builtin != 0 {
        return Err(Fault::new(codes::INVALID_REQUEST, "默认分类可以继续使用。"));
    }
    let used: i64 = conn
        .query_row(
            "SELECT count(*) FROM terms WHERE category_id=?1",
            params![id],
            |r| r.get(0),
        )
        .map_err(crate::util::db_fault)?;
    if used > 0 {
        return Err(Fault::new(
            codes::BUSY,
            "请先把此分类下的术语移到其他分类。",
        ));
    }
    conn.execute("DELETE FROM categories WHERE id=?1", params![id])
        .map_err(crate::util::db_fault)?;
    Ok(())
}

fn load_terms(conn: &Connection) -> Result<Vec<Term>, Fault> {
    let mut stmt = conn
        .prepare("SELECT t.id,t.standard,t.variants_json,t.aliases_json,t.confirmed_json,t.note,t.policy,c.name FROM terms t LEFT JOIN categories c ON c.id=t.category_id ORDER BY t.rowid")
        .map_err(crate::util::db_fault)?;
    let rows = stmt
        .query_map([], |r| {
            let variants: String = r.get(2)?;
            let aliases: String = r.get(3)?;
            let confirmed: String = r.get(4)?;
            Ok(Term {
                id: Some(r.get(0)?),
                standard: r.get(1)?,
                category: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                variants: serde_json::from_str(&variants).unwrap_or_default(),
                aliases: serde_json::from_str(&aliases).unwrap_or_default(),
                confirmed_aliases: serde_json::from_str(&confirmed).unwrap_or_default(),
                policy: r.get(6)?,
                note: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
            })
        })
        .map_err(crate::util::db_fault)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(crate::util::db_fault)?;
    Ok(rows)
}

pub fn catalog(conn: &Connection) -> Result<Catalog, Fault> {
    let mut cat_stmt = conn
        .prepare("SELECT id,name FROM categories ORDER BY builtin DESC, rowid")
        .map_err(crate::util::db_fault)?;
    let cat_rows: Vec<(String, String)> = cat_stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(crate::util::db_fault)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(crate::util::db_fault)?;
    let categories: Vec<String> = cat_rows.iter().map(|(_, n)| n.clone()).collect();
    let rows = load_terms(conn)?;
    let mut pending = Vec::new();
    let mut bstmt = conn
        .prepare("SELECT id,payload_json FROM term_batches WHERE state='pending' ORDER BY created_at, id")
        .map_err(crate::util::db_fault)?;
    let brows = bstmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(crate::util::db_fault)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(crate::util::db_fault)?;
    for (id, payload) in brows {
        let v: serde_json::Value = serde_json::from_str(&payload).unwrap_or(serde_json::json!({}));
        let entries: Vec<Term> = v
            .get("entries")
            .cloned()
            .and_then(|e| serde_json::from_value(e).ok())
            .unwrap_or_default();
        let conflicts: Vec<String> = v
            .get("conflicts")
            .cloned()
            .and_then(|e| serde_json::from_value(e).ok())
            .unwrap_or_default();
        pending.push(Batch {
            id,
            count: entries.len(),
            conflicts,
            entries,
        });
    }
    let revision: u64 = conn
        .query_row("SELECT value FROM app_meta WHERE key='glossary_rev'", [], |r| r.get::<_, String>(0))
        .optional()
        .map_err(crate::util::db_fault)?
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    Ok(Catalog {
        categories,
        terms: rows,
        pending,
        revision,
    })
}

pub fn save_term(conn: &rusqlite::Connection, item: &Term) -> Result<Term, Fault> {
    let item = clean_term(item.clone())?;
    let categories: BTreeMap<String, String> = {
        let mut stmt = conn
            .prepare("SELECT name,id FROM categories")
            .map_err(crate::util::db_fault)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(crate::util::db_fault)?
            .collect::<Result<BTreeMap<_, _>, _>>()
            .map_err(crate::util::db_fault)?;
        rows
    };
    let category_name = if item.category.trim().is_empty() {
        "行业专业术语".to_string()
    } else {
        item.category.trim().to_string()
    };
    let Some(category_id) = categories.get(&category_name) else {
        return Err(Fault::new(
            codes::INVALID_REQUEST,
            format!("请先新增「{}」分类，再导入其中的术语。", category_name),
        ));
    };
    // Duplicate standard keys are not allowed.
    let mut stmt = conn
        .prepare("SELECT id,standard FROM terms")
        .map_err(crate::util::db_fault)?;
    let existing: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(crate::util::db_fault)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(crate::util::db_fault)?;
    let key = normalized(&item.standard);
    if existing
        .iter()
        .any(|(id, std)| normalized(std) == key && item.id.as_deref() != Some(id.as_str()))
    {
        return Err(Fault::new(
            codes::INVALID_REQUEST,
            "术语库里已有同名术语，请编辑已有条目。",
        ));
    }
    let id = item.id.clone().unwrap_or_else(domain::new_id);
    if let Some(existing_id) = &item.id {
        if !existing.iter().any(|(id, _)| id == existing_id) {
            return Err(Fault::new(codes::NOT_FOUND, "找不到要编辑的术语。"));
        }
    }
    conn.execute(
        "INSERT INTO terms(id,category_id,standard,policy,variants_json,aliases_json,confirmed_json,note) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(id) DO UPDATE SET category_id=excluded.category_id, standard=excluded.standard, policy=excluded.policy, variants_json=excluded.variants_json, aliases_json=excluded.aliases_json, confirmed_json=excluded.confirmed_json, note=excluded.note",
        params![
            id,
            category_id,
            item.standard,
            item.policy,
            serde_json::to_string(&item.variants).unwrap_or_default(),
            serde_json::to_string(&item.aliases).unwrap_or_default(),
            serde_json::to_string(&item.confirmed_aliases).unwrap_or_default(),
            item.note
        ],
    )
    .map_err(crate::util::db_fault)?;
    Ok(Term {
        id: Some(id),
        category: category_name,
        ..item
    })
}

pub fn remove_term(conn: &rusqlite::Connection, id: &str) -> Result<(), Fault> {
    let n = conn
        .execute("DELETE FROM terms WHERE id=?1", params![id])
        .map_err(crate::util::db_fault)?;
    if n == 0 {
        return Err(Fault::new(codes::NOT_FOUND, "找不到要删除的术语。"));
    }
    Ok(())
}

pub fn merge_terms(conn: &rusqlite::Connection, incoming: &[Term]) -> Result<(usize, usize), Fault> {
    let mut processed = 0usize;
    let mut added = 0usize;
    for term in incoming {
        processed += 1;
        let term = clean_term(term.clone())?;
        let category = if term.category.trim().is_empty() {
            "行业专业术语".to_string()
        } else {
            term.category.trim().to_string()
        };
        // Find existing by standard key.
        let mut stmt = conn
            .prepare("SELECT id,variants_json,aliases_json,confirmed_json,policy,category_id FROM terms")
            .map_err(crate::util::db_fault)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })
            .map_err(crate::util::db_fault)?;
        let mut matches = Vec::new();
        for row in rows {
            let (id, variants, aliases, confirmed, policy, category_id) = row.map_err(crate::util::db_fault)?;
            let std_db: String = conn
                .query_row("SELECT standard FROM terms WHERE id=?1", params![id], |r| r.get(0))
                .map_err(crate::util::db_fault)?;
            if normalized(&std_db) == normalized(&term.standard) {
                matches.push((id, variants, aliases, confirmed, policy, category_id));
            }
        }
        if let Some((id, variants, aliases, confirmed, policy, category_id)) = matches.into_iter().next() {
            let mut v: Vec<String> = serde_json::from_str(&variants).unwrap_or_default();
            for x in term.variants {
                if !v.iter().any(|y| normalized(y) == normalized(&x)) {
                    v.push(x);
                }
            }
            let mut a: Vec<String> = serde_json::from_str(&aliases).unwrap_or_default();
            for x in term.aliases {
                if !a.iter().any(|y| normalized(y) == normalized(&x)) {
                    a.push(x);
                }
            }
            let mut c: Vec<String> = serde_json::from_str(&confirmed).unwrap_or_default();
            for x in term.confirmed_aliases {
                if !c.iter().any(|y| normalized(y) == normalized(&x)) {
                    c.push(x);
                }
            }
            let policy = if policy != term.policy { "review".to_string() } else { policy };
            let cat_id = match category_id {
                Some(c) => c,
                None => conn
                    .query_row("SELECT id FROM categories WHERE name=?1", params![category], |r| r.get::<_, String>(0))
                    .map_err(|_| Fault::new(codes::INVALID_REQUEST, format!("请先新增「{}」分类，再导入其中的术语。", category)))?,
            };
            conn.execute(
                "UPDATE terms SET variants_json=?1, aliases_json=?2, confirmed_json=?3, policy=?4, category_id=?5 WHERE id=?6",
                params![
                    serde_json::to_string(&v).unwrap(),
                    serde_json::to_string(&a).unwrap(),
                    serde_json::to_string(&c).unwrap(),
                    policy,
                    cat_id,
                    id
                ],
            )
            .map_err(crate::util::db_fault)?;
        } else {
            let cat_id: String = conn
                .query_row("SELECT id FROM categories WHERE name=?1", params![category], |r| r.get(0))
                .map_err(|_| Fault::new(codes::INVALID_REQUEST, format!("请先新增「{}」分类，再导入其中的术语。", category)))?;
            let id = domain::new_id();
            conn.execute(
                "INSERT INTO terms(id,category_id,standard,policy,variants_json,aliases_json,confirmed_json,note) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![
                    id,
                    cat_id,
                    term.standard,
                    term.policy,
                    serde_json::to_string(&term.variants).unwrap(),
                    serde_json::to_string(&term.aliases).unwrap(),
                    serde_json::to_string(&term.confirmed_aliases).unwrap(),
                    term.note
                ],
            )
            .map_err(crate::util::db_fault)?;
            added += 1;
        }
    }
    Ok((processed, added))
}

pub fn emit_changed(tx: &rusqlite::Transaction, kind: &str) -> Result<(), Fault> {
    let rev = bump_revision(tx, "glossary_rev")?;
    emit_tx(
        tx,
        kind,
        None,
        None,
        None,
        Some(rev),
        serde_json::json!({"revision": rev}),
    )?;
    Ok(())
}
