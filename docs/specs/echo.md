# 声迹双轨回声去重、逐字稿分段与文本校正规范

范围：Windows 版 Rust 实现双轨回声去重、逐字稿分段、术语/金额校正、查找替换的算法依据。
版本依据：`13-reference/files.csv` 的 `read_version`。`TranscriptEcho`、`OfflineTranscription`、`PostMeetingQueue`、`SpeakerDiarization`、`Voiceprints`、`UIMeeting`、`RecorderApp`、`TimelineChecks`、`RecorderChecks` 取 **66**（`changed-66/`）；`TranscriptParagraph`、`TranscriptReplacement`、`UITranscriptReplacement`、`MeetingGlossary`、`GlossaryLibrary`、`GlossaryAliasLearning`、`MonetaryNormalization`、`MeetingMCPActions` 取 **59**（`Source/`，66 未改，继续有效）。
约定：`M` = 麦克风轨段（`track == .microphone`），`R` = 会议轨段（`track == .meeting`，系统/远端声音）；标识符保留 Swift 名，Rust 列名见 §6；时间单位为秒，除注明者外。

## 1. 数据模型与不变量
### 1.1 段落字段（66 `OfflineTranscription.swift` `TranscriptSegment`）
| 字段 | 语义 |
|---|---|
| `track/start/end/text/speakerID` | 原始转写；`text` 永不因回声、术语、金额、替换而改写 |
| `possibleEcho` | 疑似双轨重复；文本预筛或候选阶段置 true；**不决定隐藏**，候选失败后可能保留 |
| `glossaryCorrection` / `amountCorrection` | `{correctedText, replacements, reviews:[TermReview{original,candidates}]}`；术语/金额校正结果 |
| `echoDuplicate` | 自动判重并隐藏；每次去重重算先全量清为 false |
| `echoRestored` | 用户手工恢复；只由 `restoreEcho` 置 true |
| `priorEditsNeedReview` | 切 Qwen 时旧稿人工修改/归属无法唯一迁移，标记待核对 |
| `speakerOverride` | 人工指定说话人；或复核确认说话人 |
| `manualText` | 人工文本（查找替换、单段改词、旧稿迁移），优先级最高 |
派生（59/66 一致）：
```text
displayText = manualText ?? amountCorrection?.correctedText ?? glossaryCorrection?.correctedText ?? text
isHiddenEcho = echoDuplicate == true && echoRestored != true && priorEditsNeedReview != true
               && manualText == nil && speakerOverride != true
termReviews: base = glossaryCorrection?.reviews ?? []
  if manualText == nil: base
  else: 对每条 review，令 s=manualText；对每个 c in candidates 满足 c!=original && c.contains(original)，
        在 s 中把 c 字面替换为空格；仅当 s 仍含 original 时保留该 review
amountReviews = (amountCorrection?.reviews ?? []).filter { manualText?.contains(original) ?? true }
textForOutput = displayText
  + (" 【术语待确认：" + termReviews.original.join("、") + "】" 若非空)
  + (" 【金额待确认：" + amountReviews.original.join("、") + "】" 若非空)
  + (" 【旧稿人工修改待核对】" 若 priorEditsNeedReview==true && manualText==nil)
```
`isConfirmedName`（`Speaker`）：姓名不匹配 `^说话人\s*\d+$` 且 ≠`待确认`，取 `confirmedByUser ?? (voiceMatch == nil && voiceMatchDeclined != true)`；声纹自动命名（`voiceMatch != nil`）默认不算已确认。
### 1.2 不变量
1. 去重不裁剪 PCM、不改 `track`、不删行、不重排 `ordinal`、不改 `speakerID`（`TranscriptEcho` 文件头与 66 实现）；处理在后台任务执行，候选循环内调用 `TranscriptionRun.check()`。
2. `text` 是唯一原始层；`glossary_text/amount_text/manual_text` 是覆盖层；`displayText` 固定 `manual > amount > glossary > raw`。
3. 原始下标 `index` 是所有 `T{index+1}`、注释附着、替换定位的稳定编号；隐藏行也占号。
4. 去重/术语/金额只读 raw 或上一覆盖层；查找替换只写 `manualText`。`removeDuplicates` 的 `rows` 是入口快照，写入只改 `document.segments`。

## 2. 双轨回声去重（66，`changed-66/TranscriptEcho.swift`）
### 2.1 调用时机与流水线
`removeDuplicates(in:meeting:)` 共 3 处（66 `OfflineTranscription.swift`）：
| 入口 | 顺序 |
|---|---|
| `transcribe`（FireRed/SenseVoice） | 分人 turns → `offlineSegments` → `SpeakerDiarization.assign`（内部 `flagRepeatedSpeech`、`preserveSpeakerEdits`）→ `removeDuplicates` → `VoiceprintRecognition.label` → `MeetingGlossary.apply` → `beginCommit` → 写 `-previous.json`（清 `manualText`）→ 保存新稿 |
| `reidentifySpeakers` | `saved` → 分人 turns → `assign(..., retaining: original)` → `removeDuplicates` → `label` → `saveSpeakerAnnotations` |
| `prepareQwenSpeakers` | 云端段 + 空轨离线兜底 → 分人 turns → `assign` → `removeDuplicates` → `label` → 写 `本机分人.json`；`finishQwen` 再做术语+金额并保存 |
`PostMeetingQueue.process`（66）：`transcribing`（离线转写/云端准备）→ `localSpeakers`（Qwen `prepareQwenSpeakers`，含回声）→ `normalizing`（Qwen `finishQwen`，术语+金额；离线术语在 `transcribing` 内）→ `naming` → `analyzing`。`queued/transcribing/localSpeakers/normalizing` 可取消；`TranscriptionRun.cancel(persist:)` 先落盘取消状态再终止 worker；`beginCommit` 后拒绝取消（「逐字稿已进入保存阶段，请稍候。」）；取消/失败不得提交。`saveSpeakerAnnotations`/`saveGlossaryCorrections` 写入前校验 raw 段 `track/start/end/text` 未变。
**顺序**：离线转写在 `matchNames` 之前做回声（此时 `ownName/remoteNames` 通常为空）；`reidentifySpeakers` 先经 `preserveSpeakerEdits(confirmedOnly:true)` 保留已确认姓名再跑回声。Windows 必须保持该顺序。
### 2.2 `removeDuplicates` 完整伪代码
`covers` 返回 `Some(true)` 精确、`Some(false)` 近似、`None` 拒绝；`singleton(own_name)` 表示只含该名字的集合。
```rust
fn remove_duplicates(doc: &mut Doc, meeting: MeetingId, cancel: &Cancel) -> Result<(), Fault> {
    let rows = doc.segments.clone();
    let mut remote: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].track == Meeting).collect();
    remote.sort_by(|&a, &b| rows[a].start.partial_cmp(&rows[b].start).unwrap());
    if remote.is_empty() || !rows.iter().any(|r| r.track == Microphone) { return Ok(()); } // 单轨直接返回，不清旧标志
    for i in 0..doc.segments.len() { if doc.segments[i].echo_duplicate == Some(true) { doc.segments[i].echo_duplicate = Some(false); } }
    let Some(audio) = EchoAudio::open(&store, &meeting) else { return Ok(()); };          // 任一 raw 打不开/FFT 失败
    let named: HashSet<_> = doc.speakers.iter().filter(|s| s.is_confirmed_name()).map(|s| s.id.clone()).collect();
    let protected = |i: usize| { let s = &rows[i]; s.manual_text.is_some() || s.speaker_override == Some(true)
        || s.prior_edits_need_review == Some(true) || s.echo_restored == Some(true) };
    let (mut candidates, mut cursor) = (vec![], 0usize);
    let mut mic: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].track == Microphone).collect();
    mic.sort_by(|&a, &b| rows[a].start.partial_cmp(&rows[b].start).unwrap());
    for i in mic {
        cancel.check()?;
        let s = &rows[i];
        if !(s.start.is_finite() && s.end.is_finite() && s.start >= 0.0 && s.start < 172800.0
             && (s.end - s.start) >= 0.7 && (s.end - s.start) <= 45.0 && !protected(i)) { continue; }
        while cursor < remote.len() && rows[remote[cursor]].end < s.start - 1.85 { cursor += 1; }
        let nearby: Vec<usize> = remote[cursor..].iter().copied().take_while(|&r| rows[r].start < s.end + 1.85).collect();
        if nearby.is_empty() { continue; }
        let Some(ev) = audio.align(s) else { continue; };
        let (start, end) = (s.start + ev.delay, s.end + ev.delay);
        let hits: Vec<usize> = nearby.into_iter().filter(|&r| rows[r].end.min(end) - rows[r].start.max(start) > 0.12).collect();
        let (Some(&first), Some(&last)) = (hits.first(), hits.last()) else { continue; };
        if rows[first].start > start + 0.48 || rows[last].end < end - 0.48 { continue; }
        if hits.iter().any(|&r| rows[r].manual_text.is_some() || rows[r].prior_edits_need_review == Some(true)
                || rows[r].speaker_override == Some(true)) { continue; }
        if hits.windows(2).any(|w| rows[w[1]].start - rows[w[0]].end > 0.65) { continue; }
        let text = words(&s.text);
        let other = words(&hits.iter().map(|&r| rows[r].text.as_str()).collect::<String>());
        let own_name = s.speaker_id.as_ref().filter(|id| named.contains(*id));
        let remote_names: HashSet<_> = hits.iter().filter_map(|&r| rows[r].speaker_id.clone()).filter(|id| named.contains(id)).collect();
        if own_name.is_some() && !remote_names.is_empty() && remote_names != singleton(own_name) { continue; }
        if remote_names.len() > 1 { continue; }
        let Some(exact) = covers(&text, &other) else { continue; };
        doc.segments[i].possible_echo = Some(true);           // 先标记；后续 audio/voice 失败也可能保留
        let short = s.end - s.start < 1.2 || gcount(&text) < 5;
        if short && !exact { continue; }
        let clear = ev.consistent && ev.peak >= (if short { 0.30 } else if exact { 0.20 } else { 0.27 })
            && ev.energy >= (if short { 0.56 } else if exact { 0.42 } else { 0.58 });
        if !clear && !(exact && gcount(&text) >= 5 && ev.energy > 0.32 && audio.corroborates(s, ev.delay)) { continue; }
        let single = hits.len() == 1 && text == other && (rows[first].start - start).abs() <= 0.30 && (rows[last].end - end).abs() <= 0.30;
        let same_line = hits.len() == 1 && text == other && (rows[first].start - start).abs() <= 0.50 && (rows[last].end - end).abs() <= 0.50;
        let keep_mic = !protected(first) && remote_names.is_empty()
            && ((single && ev.cleaner_mic) || (same_line && own_name.is_some()));
        if own_name.is_some() && !keep_mic && remote_names != singleton(own_name) { continue; }
        let ambiguous = clear && ((!exact && ev.peak < 0.38) || ev.peak < 0.26 || ev.energy < 0.55);
        let mut clips = vec![];
        if ambiguous && (s.end - s.start) >= 2.1 && start >= 0.0 {
            let duration = (s.end - s.start - 0.08).min(5.0);
            let offset = ((s.end - s.start) - duration) / 2.0;
            for track in [Microphone, Meeting] {
                let frame = (((if track == Microphone { s.start } else { start }) + offset) * 48000.0) as i64;
                clips.push(Clip { track, start_frame: frame, end_frame: frame + (duration * 48000.0) as i64 });
            }
        }
        candidates.push(Candidate { mic: i, remote: hits, hide: if keep_mic { first } else { i },
                                    clips, needs_voice: !exact && ev.peak < 0.31 });
    }
    // 第二遍：仅 ambiguous 候选批量提取临时声纹；不注册、不落盘
    let unique: HashSet<Clip> = candidates.iter().flat_map(|c| c.clips.iter().copied()).collect();
    let samples = voiceprint_extract(unique, &meeting).unwrap_or_default();   // try? ?? []
    let vectors: HashMap<Clip, Vec<f32>> = samples.into_iter().map(|s| (s.clip(), s.vector)).collect();
    let mut keep: HashSet<usize> = HashSet::new();
    for item in candidates {
        let pair: Vec<&Vec<f32>> = item.clips.iter().filter_map(|c| vectors.get(c)).collect();
        let voice_floor = if item.needs_voice { 0.50 } else { 0.33 };
        if pair.len() == 2 { if cosine(pair[0], pair[1]) < voice_floor { continue; } }
        else if item.needs_voice { continue; }
        if keep.contains(&item.hide) || item.remote.iter().any(|&r| doc.segments[r].is_hidden_echo()) { continue; }
        if item.hide == item.mic { keep.extend(item.remote.iter().copied()); }   // 隐藏 M：R 全部记为已用保留源
        else { keep.insert(item.mic); doc.segments[item.mic].possible_echo = Some(false); } // 隐藏 R：M 保留并清除疑似
        doc.segments[item.hide].possible_echo = Some(true);
        doc.segments[item.hide].echo_duplicate = Some(true);
    }
    Ok(())
}
```
写回要点：默认 `hide==mic` → `M.possibleEcho` 保留 true、`echoDuplicate=true`，`R` 不动；`keepMic` → `M.possibleEcho=false`，`R[first].possibleEcho=true`、`echoDuplicate=true`，其余 `R` 命中加入 `keep`。候选在 `possibleEcho=true` 之后被任何门槛拒绝，仍保留「疑似」不隐藏。`keep`/`isHiddenEcho` 检查阻止同一行被两个候选同时当作隐藏目标或保留源。空音频、`align` 失败、`covers` 返回 `None` 只跳过当前 M。
### 2.3 文本覆盖 `covers`（`TranscriptEcho.covers/words/critical`）
`words(t) = t.lowercased().filter { isLetter || isNumber }`（`Character` 粒度，去掉标点/空格/符号）。`text == other` 直接 true；否则要求近似连续子串。
```rust
fn covers(text: &str, other: &str) -> Option<bool> {          // None=拒绝；false=近似；true=精确
    if !(3..=400).contains(&text_len) || !(3..=600).contains(&other_len) { return None; }
    if text == other { return Some(true); }
    let (a, b): (Vec<Grapheme>, Vec<Grapheme>) = (text.graphemes().collect(), other.graphemes().collect());
    if a.len() < 5 { return None; }
    let (mut cost, mut origins) = (vec![0i32; b.len() + 1], (0..=b.len()).collect::<Vec<_>>());
    for (i, c) in a.iter().enumerate() {                      // 半全局：b 的前后多余内容零代价跳过
        let (mut prev, mut origin) = (cost[0], origins[0]); cost[0] = i as i32 + 1;
        for j in 1..=b.len() {
            let (old, start) = (cost[j], origins[j]);
            let mut value = prev + if *c == b[j - 1] { 0 } else { 1 }; let mut from = origin;
            if old + 1 < value { value = old + 1; from = start; }
            if cost[j - 1] + 1 < value { value = cost[j - 1] + 1; from = origins[j - 1]; }
            cost[j] = value; origins[j] = from; prev = old; origin = start;
        }
    }
    let (end, &min_cost) = cost.iter().enumerate().min_by_key(|(_, &v)| v).unwrap(); // 并列取最小下标
    if min_cost > 9.min((a.len() / 8) as i32) { return None; }
    let first = origins[end];
    if first > 0 && "不没无未别非勿".contains(b[first - 1]) { return None; }
    if first > 0 && is_number(b[first - 1]) && is_number(a[0]) { return None; }
    if end < b.len() && is_number(b[end]) && is_number(a[a.len() - 1]) { return None; }
    if min_cost == 0 { return Some(true); }                   // 连续子串；不再检查 critical
    let part = &b[first..end];
    if critical(part) != critical(&a) { return None; }        // 有序序列相等，非集合
    let (mut last, mut run) = (-5i32, 0);
    for idx in insertion_offsets(&a, part) {                  // 等价 a.difference(from: part) 的 .insert（变换 part→a）
        run = if last + 1 == idx { run + 1 } else { 1 }; if run > 2 { return None; } last = idx;
    }
    Some(false)
}
fn critical(s: &[Grapheme]) -> Vec<Grapheme> {                 // isNumber 按 Unicode Numeric_Type（见 §6）
    s.iter().filter(|c| is_number(c) || c.is_ascii()
        || "不无非没别未否莫勿禁停只需能要应得取消改年月日周时点元万亿百分前后上下增减".contains(c)).collect()
}
```
- 误差上限 `min(9, floor(len(a)/8))`：`a` 长 5–7 必须 `cost=0`（精确子串）；8–15 允许 1；16–23 允许 2；…；≥72 允许 9。
- `first>0` 时前一字符为 `不没无未别非勿` → 拒绝（远端否定）；`a` 首/尾与 `b` 对齐边界外紧邻数字且自身为数字 → 拒绝（防截断数字）。
- `cost=0` 视为精确，允许前后额外上下文（例：`a="这批样机许宁负责"`、`b="这批样机许宁负责周五寄出"` → `Some(true)`）。`cost>0` 时必须 `critical` 有序相等且连续新增 ≤2；非关键单字替换可返回 `Some(false)`，交音频/声纹判定。
- 中文数字 `三/四/万/千/百/十/零/〇/一/二/五/六/七/八/九/亿` 等为 numeric；`两` 不算 numeric。重复关键词、姓名、同一说话人均不足以构成重复。
### 2.4 声学对齐 `EchoAudio.align`（`TranscriptEcho.swift` 私有类）
PCM：`microphone.pcm`、`meeting.pcm`，48 kHz 单声道 s16le，20 ms/帧（960 样本，1920 字节）。`EchoAudio` 维护 `base` 帧偏移与两轨滑动页 `a/b`。帧特征（`read`）：
```text
每 20ms（960 样本）：320 点 v=(x[960i+3j]+x[960i+3j+1]+x[960i+3j+2])/3（3 倍抽取到 16k）
power=Σv²；peak=max|v|；clipped=peak>=31900；window[n]=0.5-0.5*cos(2πn/319)
real[n]=v*window[n] (n<320)，其余补 0；512 点 FFT（vDSP 非归一化正向）
16 带：band b 取 bin 3+12b..3+12b+11 的 |X|² 之和，bands[b]=ln(1+sqrt(sum)/1600)
older=两帧前；delta=bands-older；flux=(i<2)?0:delta/(sqrt(Σdelta²)+0.18)
volume=ln(1+sqrt(power/320)/40)；older=previous；previous=bands
```
```rust
const RADIUS: i32 = 80;                         // ±1.6s（80 帧）
fn align(&mut self, s: &Segment) -> Option<Match> {
    let (first, last) = ((s.start * 50.0) as i32, (s.end * 50.0) as i32);
    if self.base < 0 || ((first - RADIUS < self.base) && self.base != 0) || (last + RADIUS > self.base + self.a.len() as i32) {
        self.base = 0.max(first - RADIUS - 3);
        let count = 1500.max(last - self.base + RADIUS + 3);
        self.a = read(mic, self.base, count); self.b = read(remote, self.base, count); // seek base*1920，至多 count*1920 字节
    }
    let (l, r) = (first - self.base, last - self.base);
    if l < 0 || r as usize > self.a.len() || r - l < 34 { return None; }            // 至少 0.68s
    let (lo, hi) = ((-RADIUS).max(-l), RADIUS.min(self.b.len() as i32 - r));
    if lo > hi { return None; }
    let (mut best, mut delay) = (0.0f32, 0i32);
    for shift in lo..=hi {                          // a[j] 对 b[j+shift]
        let score = sum_{j=l..r} dot(a[j].flux, b[j+shift].flux) / (r - l) as f32;
        if score > best { best = score; delay = shift; }
    }
    if best < 0.14 { return None; }
    let (loud, reference) = (max a[j].volume, max b[j+delay].volume);
    let (mut x, mut y, mut xx, mut yy, mut xy) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let (mut floorA, mut floorB, mut clipA, mut clipB) = (loud, reference, 0i32, 0i32);
    let (mut excess, mut active, mut block, mut consistent) = (0i32, 0i32, 0.0f32, true);
    for j in l..r {
        let (p, q) = (a[j], b[j + delay]);
        x += p.volume; y += q.volume; xx += p.volume*p.volume; yy += q.volume*q.volume; xy += p.volume*q.volume;
        floorA = floorA.min(p.volume); floorB = floorB.min(q.volume);
        if p.clipped { clipA += 1; } if q.clipped { clipB += 1; }
        if p.volume > 1.6f32.max(loud - 1.65) && q.volume < reference - 3.5 { excess += 1 } else { excess = 0 }
        block += dot(p.flux, q.flux);
        if p.volume > 1.6f32.max(loud - 1.65) { active += 1; }
        if excess >= 12 { consistent = false; }
        if (j - l + 1) % 30 == 0 || j + 1 == r {
            if active >= 11 && block < 1.5 {
                let begin = j - ((j - l) % 30);
                let matched = ((delay-2).max(lo)..=(delay+2).min(hi))
                    .any(|sh| sum_{k=begin..=j} dot(a[k].flux, b[k+sh].flux) >= 1.5);
                if !matched { consistent = false; }
            }
            block = 0.0; active = 0;
        }
    }
    let n = (r - l) as f32;
    let den = (0f32.max(xx - x*x/n) * 0f32.max(yy - y*y/n)).sqrt();
    if den <= 0.001 { return None; }
    let energy = (xy - x*y/n) / den;
    let cleaner_mic = clipA == 0 && best > 0.35
        && (clipB >= 3 || ((loud - floorA) > (reference - floorB + 1.6) && loud > 3.0));
    Some(Match { delay: delay as f64 / 50.0, peak: best, energy, consistent, cleaner_mic })
}
```
- `delay` 为 R 相对 M 的时延（`R` 晚于 `M` 为正）。12s 固件 M 比 R 晚 240 ms，对 M 段对齐得 `delay=-0.24`，`start=M.start-0.24` 回到 R 时钟。
- `peak` = flux 平均点积；`energy` = 两轨 `volume` 包络 Pearson 相关；`consistent` 的否决：连续 12 帧 excess（`excess` 遇非 excess 帧清零）、30 帧窗口内 `active>=11 && block<1.5` 且 `delay±2` 无局部和 ≥1.5（含不足 30 帧的尾窗）。
- `cleaner_mic`：M 未削波、`best>0.35`，且 R 削波 ≥3 帧，或 `loud-floorA > reference-floorB+1.6 && loud>3.0`。
- 文件短于所需帧时 `read` 返回短数组，`r>a.len()` 或 `hi<lo` 使 `align` 返回 `None`，不会越界。
### 2.5 波形级佐证 `EchoAudio.corroborates`（仅精确长句分支）
```rust
fn corroborates(s: &Segment, delay: f64) -> bool {
    let count = ((s.end - s.start) * 8000.0) as usize;            // 8 kHz
    let offset = (s.start * 8000.0) as usize;
    let other = offset as i64 + (delay * 8000.0).round() as i64 - 400;   // ±50ms 搜索窗
    if other < 0 || count < 4096 { return false; }
    let (x, y) = (differences(mic, offset, count), differences(remote, other as usize, count + 800));
    if x.len() != count || y.len() != count + 800 { return false; }
    let (blocks, mut strong, mut matched, mut gap) = (count / 1024, 0, 0, 0);
    for block in 0..blocks {
        let k = block * 1024;
        let (mut left, mut right) = (36864.0 + Σ_{j=0..1023} x[k+j]², 36864.0 + Σ_{j=0..1023} y[k+j]²);
        let mut peak = 0.0;
        for lag in 0..=800 {
            if lag > 0 { right += y[k+lag+1023]² - y[k+lag-1]²; }
            let corr = Σ_{j=0..1023} x[k+j] * y[k+lag+j];
            peak = peak.max(corr * corr / (left * right));
        }
        if peak > 0.55 * 0.55 { strong += 1; }
        if peak > 0.32 * 0.32 { matched += 1; gap = 0; } else { gap += 1; }
        if gap >= 9 { return false; }
    }
    strong >= 2 && matched * 5 >= blocks * 2
}
// differences：seek frame*12 字节，读 (length+1)*12 字节；按 6 个 i16 求和后一阶差分：
//   s[i] = Σ_{j=0..5} i16[(frame+i)*6+j]；out[i-1] = (s[i]-s[i-1])/6，i=1..=length
```
每 8 kHz 帧占 6 个 48k 样本（12 字节），差分即 6 样本盒式高通。强门限 `0.55²`、命中 `0.32²`；连续 9 块不命中失败；至少 2 块强相关且命中块 ≥40%。读取不完整返回 false；不改 PCM。
### 2.6 声纹复核（第二遍，`Voiceprints.swift`）
- 仅 `ambiguous && dur>=2.1 && start>=0`：`duration = min(5, dur-0.08)`，`offset=(dur-duration)/2`；M 取 `s.start+offset`，R 取 `start+offset`，长度 `duration*48000` 帧，按 `[M,R]` 放入 `clips`。
- 批量 `VoiceprintRecognition.extract(clips, meeting)`（worker `--speaker-embeddings`），按 `(track,startFrame,endFrame)` 映射向量；失败按空集（`try? ?? []`）。**临时向量不注册、不写声纹库**。
- 判定：取到 2 个向量时 `cosine >= (needsVoice ? 0.50 : 0.33)`；取不到且 `needsVoice` → 跳过；取不到且 `needsVoice=false` → 放行。
- `needsVoice = !exact && peak < 0.31`；`similarity` 对空/维数不一致/非有限/零向量返回 `-1`。声纹采样与证据校验排除 `possibleEcho==true || echoDuplicate==true` 的段。
### 2.7 全部阈值与常数
| 类别 | 常数（66 值） |
|---|---|
| 候选 | `start∈[0,172800)`；`duration∈[0.7,45]`；窗口 `±1.85`；重叠 `>0.12`；首/尾容差 `0.48`；命中行间隙 `≤0.65` |
| 短句 | `words(text).count<5` 或 `duration<1.2`；短句必须 exact；短句 clear：`peak≥0.30 && energy≥0.56` |
| 长句 clear | exact：`peak≥0.20 && energy≥0.42`；非 exact：`peak≥0.27 && energy≥0.58`；均需 `consistent` |
| 佐证分支 | `exact && text.count≥5 && energy>0.32 && corroborates` |
| keepMic | `single` 边界 `≤0.30`；`sameLine` 边界 `≤0.50`；`cleanerMic`：`clipA==0 && peak>0.35 && (clipB≥3 || (loud-floorA > reference-floorB+1.6 && loud>3.0))` |
| 含混/声纹 | `ambiguous = clear && ((!exact && peak<0.38) || peak<0.26 || energy<0.55)`；`dur≥2.1 && start≥0`；`duration=min(5,dur-0.08)`；`needsVoice=!exact && peak<0.31`；阈值 `0.50/0.33` |
| 帧/对齐 | 48k 单声道；960 样本/帧；320 点（3 样本平均）；Hann `2πn/319`；512 点 FFT；16 带×12 bin，起始 bin 3；`log1p(sqrt/1600)`；`sqrt(Σdelta²)+0.18`；`volume=log1p(sqrt(power/320)/40)`；削波 `≥31900`；`RADIUS=80`；最小对齐帧 `34`；flux 门限 `0.14` |
| 一致性 | excess：`p.vol > max(1.6,loud-1.65) && q.vol < reference-3.5`；连续 `12` 帧；窗口 `30` 帧；`active≥11`；块 flux `<1.5` 需 `delay±2` 内局部和 `≥1.5` |
| 佐证 | 8 kHz；`count≥4096`；块 `1024`；lag `0..800`；能量平滑 `+36864`；强 `0.55²`；命中 `0.32²`；连续 9 块失败；`strong≥2 && matched*5≥blocks*2` |
| 文本覆盖 | `text` 长 `3..400`、`other` 长 `3..600`；`a.count≥5`；误差 `min(9,a.count/8)`；连续新增 `>2` 拒绝；否定前缀 `不没无未别非勿` |
### 2.8 默认保留、保护与谁被隐藏
- **默认隐藏 M、保留 R**。仅两种 `keepMic` 隐藏 `R[first]`：① `single && cleanerMic`（同句、单命中、边界差 ≤0.30、M 更干净）；② `sameLine && ownName!=nil`（同句、单命中、边界差 ≤0.50、M 说话人已确认）。两者都要求 `R` 首行未受保护且 `remoteNames` 为空。
- 已确认说话人：M 有已确认姓名且 R 命中已确认姓名不是同一人 → 不合并；R 命中含 ≥2 个已确认姓名 → 不合并；M 有已确认姓名、R 无已确认姓名且 `keepMic=false` → 不隐藏（`if let ownName, !keepMic && remoteNames != [ownName] { continue }`）。
- 保护：M 的 `manualText/speakerOverride/priorEditsNeedReview/echoRestored` 任一 → 跳过；R 命中的 `manualText/priorEditsNeedReview/speakerOverride` 任一 → 整候选拒绝；R 首行受保护则不可 `keepMic`；已隐藏 R 不可作命中源；`hide` 已在本轮 `keep` 或 `remote` 含已隐藏段 → 跳过。
- 只有 `keepMic` 会把 M 的 `possibleEcho` 重置 false；其他失败分支保留疑似标记。
### 2.9 文本预筛 `flagRepeatedSpeech`（66 `OfflineTranscription.swift`，`assign` 调用）
- 只写 `possibleEcho=true`，不写 `echoDuplicate`，**不改 `speakerID`**（59 曾按文本复制 speaker，66 删除；注释：文本相似不能识别跨轨的人）。
- 对每个 M：R 游标跳过 `R.end < M.start-0.35`；`concurrent` 为 `R.start <= M.end+0.20` 且 `min(R.end+0.20,M.end)-max(R.start-0.20,M.start) > 0`；`left=bigrams(M.text)`（小写字母/数字相邻二元组集合）；`left.count<6` 或不存在 `min(R.end,M.end)-max(R.start,M.start)>0.7` 的并发段 → 跳过；`right=bigrams(concurrent.texts.joined())`；`right.count>=6 && |left∩right|*3 >= left.count+right.count` → `possibleEcho=true`。
- 不清旧标记，不排序 R（按文档顺序）；`assign` 先调用它，再重置 speakers 并 `preserveSpeakerEdits(confirmedOnly:true)`。
### 2.10 写回、恢复与显示/输出层
**持久化**：`transcribe`/`finishQwen` 的去重结果随 `save(document)` 写入 `transcript-<model>.json`；`reidentifySpeakers` 经 `SpeakerAnnotations` 覆盖文件保存。`SpeakerAnnotations` 保存 `speakerID/override/possibleEcho/echoDuplicate/echoRestored`，仅当 `revision == SHA-256(raw transcript 字节)` 且段数一致时加载；`possibleEcho/echoRestored` 无条件覆盖，`echoDuplicate` 仅非 nil 覆盖。`saveSpeakerAnnotations`/`saveGlossaryCorrections` 写前执行 `sourceRevision`（段数与 `track/start/end/text` 全等），否则报「逐字稿已经更新，请重新执行此操作。」。
**恢复**：`RecorderApp.restoreEcho(at:original:)` 要求可编辑、索引存在、`isHiddenEcho`、且 `track/start/text` 与 UI 快照一致；置 `echoRestored=true`，`saveSpeakerAnnotations(..., updateOwners:false)`，提示「已恢复到逐字稿。」；下次去重因 `protected` 不再隐藏，`echoDuplicate` 清为 false。`updateOwners:false` 使 `saveSpeakerAnnotations` 提前返回，不执行负责人同步与归档刷新（Mac 行为：恢复后归档要等下一次刷新）。
**迁移**：`preserveSpeakerEdits`（66）按 `SegmentKey(track,start,end,text)` 复用旧行，恒复制 `echoRestored`；`confirmedOnly` 时只保留旧 `speakerOverride` 或已确认姓名；`echoDuplicate` 不复制。`carryPriorEdits`（66，Qwen）从旧 SenseVoice/FireRed 稿迁移 `manualText` 与确认/覆盖说话人：同轨重叠需 `>min(0.25, 新段时长/2)`；全行手工文本仅在 raw `text` 相同、起止差 `≤0.45` 且唯一时复制；归属同样要求唯一；冲突或旧文本不一致置 `priorEditsNeedReview=true`。`carryPriorEdits`（Qwen 首次迁移）不复制 `echoRestored`；`finishQwen(refresh)` 沿用已保存 qwen 稿上的标记。
**显示（66 `UIMeeting.swift`）**：`.all/.highlights/.speaker(id)` 排除 `isHiddenEcho`；`.echoes` 仅隐藏行；`.track` **不排除**隐藏行（可回听两轨）；`.unconfirmed` 排除隐藏行。`needsReview` = 非隐藏且（术语/金额 review 非空 或 `priorEditsNeedReview && manualText==nil` 或 说话人未确认/建议）。`possibleEcho`：隐藏 → 按钮「恢复到逐字稿」；未隐藏且 `echoRestored!=true` → 标签「可能是双轨重复收音」；已恢复 → 无标签；文本层对 `possibleEcho` 句段用次要颜色。筛选项「已隐藏的回声」仅在存在隐藏行时出现；`.echoes` 下无隐藏行自动回 `.all`。`.echoes` 每条独立成段；其他筛选按 §3 合并；被过滤掉的隐藏 M（如 `.all`）不打断发言轮次，`.track` 下隐藏行按普通行参与轮次/合并。原始音轨始终可分别播放。
**下游过滤**：
| 消费方 | 过滤 | 文本 |
|---|---|---|
| UI 逐字稿/复制（非原始） | `!isHiddenEcho` | `displayText`/`textForOutput` |
| 复制原始逐字稿 | 不过滤 | `text` |
| Obsidian/归档 | `!isHiddenEcho` | `textForOutput`；任一可见段有 glossary/amount 校正则标题「校对后逐字稿」，否则「原声逐字稿」 |
| AI 纪要、证据审计、跨会总结 | `!isHiddenEcho` | `displayText`/`textForOutput` |
| 自动标题、别称学习 | `possibleEcho != true` | `textForOutput`/`text` |
| 声纹采样与证据 | 排除 `possibleEcho==true || echoDuplicate==true` | — |
| MCP `get_meeting_transcript` | 默认 `!isHiddenEcho`；`raw=true` 全量 | 默认 `textForOutput`；`raw=true` 用 `text`；每行含 `possible_echo`；`T{n}` 用原始序号 |
| 时间轴/引用锚点 | `!isHiddenEcho` | 原始序号 `T{n}` |
### 2.11 与 59 的差异（不要移植 59 算法）
59 用二元组集合重叠（`left≥5、shared≥4、shared/left≥0.60`）+ 20ms RMS 包络相关（±0.4s，`pad=20`，`score≥0.78` 或 `exactWords≥10 && score≥0.67`），仅隐藏 M，无 `echoRestored/priorEditsNeedReview`、声纹复核、`keepMic`，`possibleEcho` 只与 `echoDuplicate` 同时置 true；且仅 `reidentifySpeakers`/`prepareQwenSpeakers` 调用。66 改为上述 `covers` + FFT flux/包络 + 声纹 + 双向判定，并在 `transcribe` 调用；`isHiddenEcho` 增加 `echoRestored/priorEditsNeedReview`；筛选/轮次改用 `isHiddenEcho`。**以 66 为准**。

## 3. 逐字稿分段与段落合并
文件：`Source/TranscriptParagraph.swift`（59，66 未改）；调用方 `changed-66/UIMeeting.swift` `items`/`TranscriptTurnHeaders`。
### 3.1 发言轮次头 `TranscriptTurnHeaders.startsTurn`
```text
startsTurn(segment, visible):
  if !visible && segment.isHiddenEcho: return false      // 隐藏回声不打断当前轮次、不重置状态
  if segment.speakerID != displayedSpeaker: displayedSpeaker = nil
  guard visible else return false
  show = (displayedSpeaker == nil); displayedSpeaker = segment.speakerID; return show
```
- 隐藏回声被过滤时提前返回，前后同一说话人仍同一轮；被过滤的普通发言若说话人与当前不同则重置 `displayedSpeaker`，下一条可见发言重新起轮（同说话人的被过滤行不重置）；连续 `speakerID==nil` 行每行都起轮（置 nil 后比较恒等）。
- `timestamp(start)=HH:MM:SS`；`displayTime(start)=MM:SS`（超 59 分钟不折小时，如 75:00）；`T{n}` 的 `n` 为原始下标+1。
### 3.2 `TranscriptParagraph` 合并规则
```text
join(index, segment, startsTurn) -> Bool:
  !startsTurn && segment.speakerID != nil && last.speakerID == segment.speakerID
  && segment.start - last.end < 12                         // 严格小于；允许负值（重叠）
  && text.count + segment.displayText.count <= 300       // Character 计数；拼接空格可能到 301
  && !last.displayText.hasSuffix("\n") && !segment.displayText.hasPrefix("\n")
  否则 false；满足则 append 并返回 true
append: value = segment.displayText
  若 text 非空且 value 非空，left=text.last、right=value.first：
    left.isASCII && right.isASCII && (left 为字母/数字或 ".,!?;:") && right 为字母/数字 → text += " "
  range = NSRange(location: text.utf16.count, length: value.utf16.count)
  sentences.append(Sentence{id:index, segment, range}); text += value
```
- 比较对象是**前一句** `end`，不是整段末尾；用 `displayText`（含 manual/amount/glossary）。
- 每原始段保留独立 `Sentence{id,segment,range}`；`id` 为原始下标；`range` 用 UTF-16。
- 初始段不检查 join；`startsTurn` 由 `items` 传入并保存供行头使用。`sentence(at:)` 取第一个满足 `NSLocationInRange(offset, range)` 的句子；边界归后一句；偏移等于整段长度或落空文本区间返回 nil。
- 同一段内可出现重复文字，不得按文本去重；跨轨 M/R 只要同说话人且满足条件可合并（测试即如此）。
- 中英拼接：仅两侧 ASCII，左为字母/数字或 `.,!?;:`，右为字母/数字时加一个空格；中文↔英文、中文↔中文、ASCII 符号开头均不加；ASCII 数字接数字会加。换行：段首/尾 `\n` 阻止合并；段内 `\n` 保留；空 `displayText` 可 join（长度 0，点击不命中）。
### 3.3 列表组装（`UIMeeting.items`）与边界用例
- 仅 `.all/.highlights` 在句段间插时间轴条目：`entry.seconds <= segment.start` 时先 flush 段落、输出条目；同起点条目在前。归档 Markdown 用严格 `<`（`entry.seconds < segment.start`），同起点时发言在前（`ObsidianSync.insertEvents`）。
- 当前段不可见 → 跳过；可见且 `startsTurn` → join 必失败开新段；`.echoes` 永不 join，每条隐藏回声独立成段。行首 `startsTurn` 取首句；段落条目 `id="s\(first.id)"`，`paragraphTargets` 把段落内所有句子映射到首句编号。
- `TimelineChecks`：8 段 `[M0-3 a, R65-70 a, M65-70 b echoDuplicate, R72-75 a, R75-76 b, R78-81 a, R83-84 nil, R85-87 nil]` 在 `visible=!isHiddenEcho` 时头数组 `[T,F,F,F,T,T,T,T]`，按 `speakerID=="a"` 过滤时 `[T,F,F,F,F,T,F,F]`。
- 段落：`R65-70 a "接着说"` + `R72-75 a "补充"` + `M76-78 a manualText "新稿🙂"` + `R79-80 a "补充"` → `"接着说补充新稿🙂补充"`；`sentence(at:3).id==3`、`at:8` 命中 M 句、`at:9` 命中 79s 句、`at:11` nil；`startsTurn=true` 的 join 返回 false。
- `edge-cases.json`：`"Lee 👩‍💻：A款"`、`"USB接口"` 要求 UTF-16 点按不串句（emoji 多标量不能按字节/字符数混算）。

## 4. 术语、金额与人工优先
文件：`Source/MeetingGlossary.swift`、`GlossaryLibrary.swift`、`GlossaryAliasLearning.swift`、`MonetaryNormalization.swift`（59）；触发/持久化在 66 `OfflineTranscription.swift`、`RecorderApp.swift`、`UIMeeting.swift`。
### 4.1 术语条目与策略（`GlossaryEntry`）
- 字段 `standard/variants/note/policy{review,automatic,conservative}/category/aliases(待确认别称)/confirmedAliases(已确认别称)/confirmedStandard`。校验：standard 1–100 字无换行；note≤2000；variants≤100；aliases+confirmed≤100；每项≤100 字无换行；等于 standard 的别名丢弃；`normalized`（trim+caseInsensitive+widthInsensitive）去重；confirmed 优先于 aliases；分类名 1–12 字无换行。
- 匹配规则展开：`standard→automatic`；`variants→entry.policy`；`aliases→review`；`confirmedAliases→automatic`。规则键 `foldASCIIWidth(variant).lowercased()`；`foldASCIIWidth` 只做 `U+FF01..U+FF5E→-0xFEE0`、`U+3000→空格`（保持 UTF-16 偏移）；`canonicals`/`confirmedStandards` 同样 fold+lower。
- 正则：键按 UTF-16 长度降序、同长字典序；ASCII 首/尾加 `(?<![a-z0-9_])`/`(?![a-z0-9_])`；`|` 连接、caseInsensitive。无键则不建 pattern。
- Markdown 导入（`markdownEntries`）：表头 `统一写法/术语/标准写法`；首列可用 ` / ` 多标准；去掉 `【…】` 与 `（ASR 变体补充）`；`误写/变体` 列与 `ASR…：` 说明尾部按 `、，,` 拆别名（2–100 字且含字母，遇 `（(【` 截断）；首列含 `待确认/听不清`、多标准或带 `【（(` → review，否则 conservative；`分类` 列或章节标题（人名/常见语/行业专业术语）归类；`已确认别称` 列仅单标准且非待确认时写入；Markdown 导入不产生 automatic。
### 4.2 `MeetingGlossary.correction(for:)`
```rust
fn correction(text: &str) -> Option<GlossaryCorrection> {
    let folded = fold_ascii_width(text); let matches = self.pattern?.find_non_overlapping(&folded);
    let (mut corrected, mut replacements, mut reviews) = (text.to_string(), 0, vec![]);
    for m in matches.rev() {                                  // 从右到左，前面偏移不变
        let orig = slice(text, m); let key = fold_ascii_width(&orig).to_lowercase();
        if confirmed_standards.contains(&key) { continue; }
        let Some(rules) = rules.get(&key) else { continue; };
        let candidates: BTreeSet<String> = rules.iter().map(|r| r.canonical.clone()).collect();
        if candidates.len() == 1 && candidates.contains(&orig) { continue; }   // 已等于唯一标准
        let target = *candidates.iter().next().unwrap();
        let auto = candidates.len() == 1 && rules.iter().any(|r| r.policy == Automatic
            || (r.policy == Conservative && safe_replacement(&key, &orig, &target)));
        if auto { if orig != target { replace_range(&mut corrected, m, &target); replacements += 1; } }
        else if candidates.iter().any(|c| c != &orig) || rules.iter().any(|r| r.policy == Review) {
            let finding = TermReview { original: orig, candidates: candidates.into_iter().collect() };
            if !reviews.contains(&finding) { reviews.push(finding); }
        }
    }
    if replacements == 0 && reviews.is_empty() { return None; }
    Some(GlossaryCorrection { corrected_text: corrected, replacements, reviews: reviews.into_iter().rev().collect() })
}
```
- 自动替换仅当唯一 canonical 且存在 automatic，或存在 conservative 且安全；其余进 review（含 conservative 不安全、同键多 canonical）。
- `safe_replacement`：`spelling(original)==spelling(target)` 时 true（仅保留字母/数字，大小写/宽度/标点差异安全）；否则仅放行 `知识度平台→知识库平台`、`co拍lot→Copilot`、`co拍lo→Copilot`、`转轮工→转人工`，且 `!canonicals.contains(key)`。
- `confirmedStandards` 命中完全跳过（不替换、不 review）。
- `apply(document)`：每段 `glossaryCorrection = correction(segment.text)`，**覆盖旧值（含 nil）**，不读 `manualText`。
### 4.3 待确认与人工优先
- 术语待确认：同键多标准、review 规则、conservative 但不安全；`original` 已等于唯一标准时不产生记录。UI 对每条 review 提供候选菜单（`confirmTerm`）、「输入正确写法…」、「确认原文」；`manualText != nil || replacements>0` 时显示「已手动修改/已按术语库校对」。
- 金额待确认：点「金额待确认：x」打开单段替换（`search=original`、`replacement=""`、`segmentIndex`）；确认后写 `manualText`；单段模式替换文本非空。
- 人工优先：`displayText` 先取 `manualText`；`isHiddenEcho` 要求 `manualText==nil`；`termReviews/amountReviews` 按 `manualText` 过滤（§1.1）；`manualText!=nil` 时不追加旧稿待核对；去重把 `manualText!=nil` 的 M 与 R 命中视为受保护。
### 4.4 金额与百分比 `MonetaryNormalization`
**触发**：仅 Qwen 流程（`finishQwen` 首次与 `refresh`；`RecorderApp.refreshGlossary` 且 `model==qwen`）。输入 `glossaryCorrection?.correctedText ?? text`（不含 `manualText`）。
金额正则（作用于 `input`）：`(?<![\p{Nd}零〇一二两三四五六七八九十百千万亿点.,＋+-])([0-9０-９零〇一二两三四五六七八九十百千万亿点.．,，]+)(元|块钱)(?![角分整及万亿元])`。
- 对每个匹配（从右到左）：`original`=整段、`value`=数字组；`original` 前紧邻 `美/港/欧/日` → 跳过；`number(value)` 成功 → `replacement=normalized+"元"`，与 original 不同才替换并 `count++`；失败 → `TermReview{original, candidates:[]}`（按 original 去重）。
- 随后在**输出**上匹配 `百分之([零〇一二两三四五六七八九十百千万亿点]+|[0-9０-９]+(?:[.．][0-9０-９]+)?)`，从右到左；成功 → `normalized+"%"`、`count++`；失败 → review。`count==0 && reviews.isEmpty` → nil。
- `apply(document)`：每段 `amountCorrection = correction(for: glossaryCorrection?.correctedText ?? text)`，覆盖旧值。
**`number(raw)`**：① 全角转半角；② 匹配 `^(?:0|[1-9]\d*|[1-9]\d{0,2}(?:,\d{3})+)(?:\.\d{1,2})?$` → 去逗号返回（`01`、`1.234`、`1,23` 不通过）；③ 末字符 `万/亿`：前缀须匹配 `^(?:0|[1-9]\d*)(?:\.\d{1,4})?$`，`Decimal` 乘 `10_000/100_000_000`（`1.5万→15000`）；④ 按 `点` 至多两段：整数 `han()`，无小数直接返回；小数为 1–2 位且全在 `零〇一二两三四五六七八九`（`三点五→3.5`）；⑤ `han`：单字符数字直接返回；依次 `亿`、`万`，符号前 `section()` 须 >0；符号后首字符非 `零/〇` 时，仅 `万` 且其后第二个字符为 `千`（即 `万`+数字+`千`，如 `三万五千`）才允许（`三万五`、`一万二百` 不可）；跳 `零/〇`；剩余交 `section()`；⑥ `section`：`pending` 不可连续非零；`0` 须在已有值之后且最多一次；单位 `十/百/千` 须小于前级、`pending` 非空（或首字符为 `十`），且满足 `previous==10000` 或 `zero ? unit < previous/10 : unit == previous/10`；末尾 pending 仅 `previous<=10 || previous==10000 || zero` 允许，无 pending 且 zero 为真也返回 nil；`两` 在 digits 表按 2。
- 示例：`一万三千零五十元，不是五百零六元，估计三万五元，编号00345。` → `13050元，不是506元，估计三万五元，编号00345。`，reviews `["三万五元"]`；`两万〇五百元。`→`20500元。`；`折扣为20%，编号00345。`→nil；`500万元`→`5000000元`；`一百元整`/`一百元及以上` 不匹配；`三千块钱`→`3000元`；`1,234.5元`→`1234.5元`；`百分之三十`→`30%`；`百分之三点五`→`3.5%`。
### 4.5 `glossary_text` / `amount_text` 写入时机（对应 Rust 列）
| 触发 | glossary_text | amount_text |
|---|---|---|
| 离线 `transcribe` | `MeetingGlossary.apply`（raw `text`） | 不写（nil） |
| Qwen `finishQwen` 首次 / `refresh` | 重新 apply，覆盖 | 输入为 glossary_text（无则 raw） |
| UI「按术语库重新校对」 | apply | 仅 `model==qwen` 时 apply；随后 `saveGlossaryCorrections` |
| MCP `proofread_meeting_transcript`（59） | apply | 不调用金额 |
| `confirmTerm`/`applyConfirmedTerms` | 可能改 | 可能改（§4.6） |
| `applyReplacement` | 不改 | 不改（只写 manualText） |
| `saved()` 加载 | 仅 `glossary-<model>.json` revision 匹配且段数一致时套用 | 存在且段数一致才套用 |
- 字段为 nil ⟺ 无替换且无 review。仅有 review 时 `correctedText==输入文本`，仍写入并保存 reviews。每次 `apply` 全量覆盖。
### 4.6 `confirmTerm` 与 `applyConfirmedTerms`
`confirmTerm(original, standard)`（66）：① `saved()` 取稿、`textEditsURL` 定位；`GlossaryLibrary.confirmSpelling(original, as: standard)` 更新术语库并返回 canonical（`original==standard` → `confirmedStandard=true`；否则 `normalized(original)!=entry.key` → 追加 `confirmedAliases`；保留 note/policy/aliases）；② `confirmedTerms[normalized(original)] = canonical` 合并写入文本编辑文件；③ 预览 `applyConfirmedTerms`，统计 `displayText` 或 `termReviews` 变化的段数；④ 写文件失败抛「术语已入库，本场逐字稿保存失败。重新确认即可继续。」（术语库已提交，不回滚）。
```rust
for row in segments:
    let before = row.display_text();
    let correction = checker.correction(&before);   // entries：standard→automatic，confirmedAliases=keys，confirmedStandard = (存在 key == normalized(standard))
    let resolved = correction.map(|c| c.corrected_text).unwrap_or(before.clone());
    let existing = row.glossary_correction.clone();
    let reviews = existing.reviews.filter(|r| !terms.contains_key(&normalized(&r.original)));
    if resolved != before {
        if row.manual_text.is_some() { row.manual_text = Some(resolved.clone()); }
        else if let Some(amount) = row.amount_correction.clone() {
            row.amount_correction = Some(GlossaryCorrection { corrected_text: resolved.clone(), replacements: amount.replacements, reviews: amount.reviews });
        }
    }
    if existing.is_some() || resolved != before {
        let corrected = if row.manual_text.is_none() && row.amount_correction.is_none() { resolved }
            else { existing.as_ref().map(|e| e.corrected_text.clone()).unwrap_or(row.text.clone()) };
        row.glossary_correction = Some(GlossaryCorrection { corrected_text: corrected,
            replacements: existing.map(|e| e.replacements).unwrap_or(0) + correction.map(|c| c.replacements).unwrap_or(0),
            reviews });
    }
```
- 语义：确认后清除匹配旧 review，把确认项当 automatic 应用到当前 `displayText`；有 `manualText` 改 `manualText`，有 `amountCorrection` 改其 `correctedText`，否则改 `glossaryCorrection.correctedText`；raw 不变。
- `confirmTerm(original, original)`：确认原写法，`confirmedStandards` 跳过；本场同写法不再提示，后续会议不提示。
- 术语确认不取消回声隐藏（`isHiddenEcho` 不看 glossary）。
### 4.7 别称学习（`GlossaryAliasLearning` + `GlossaryLibrary.learnAliases`）
- 跳过 `possibleEcho==true` 的段；`reference="[displayTime(start) T{index+1}]"`（`MM:SS`）。按 `，。！；：？！\n` 切句。
- 正向：`^(.{2,60}?)(?:的简称是|的别称是|也叫作|也叫|又叫作|又叫|又称为|又称|简称为|简称|别称为|别称|英文名是|英文名叫|昵称是|昵称叫)(.{2,44}?)$`；反向：`^(.{2,44}?)是(.{2,60}?)的(?:简称|别称|英文名|昵称)$`。每句取 `normal ?? reverse` 首个匹配；去引号；standard≥2、alias 2..40 且含字母；整段含 `？/?` 或 `可能/好像/是不是/不确定/不叫/不能叫/以前叫/建议叫/拟叫/如果/暂定/还是` → `uncertain=true`。
- 入库：仅人名/行业专业术语（nil 按后者）；standard 须唯一对应一条术语；alias 被其它条目占用、或同 alias 对应不同 standard、或 uncertain → pending（`alias 是否为「standard」的别称 reference`）不写；否则追加 `entry.aliases`（review），去重且总数<100。重复运行幂等。
### 4.8 `saved()` 顺序与字段复核
`saved()`：解码 raw → `speakers-<model>.json` revision 匹配且段数一致则覆盖 speakers 与每段 `speakerID/override/possibleEcho/echoRestored`（`echoDuplicate` 仅非 nil）→ `glossary-<model>.json` revision 匹配且段数一致则覆盖 `glossaryCorrection/amountCorrection` → 按当前段 `(track,start,end,text)` 哈希 URL 加载 `text-edits`，写 `manualText` 并 `applyConfirmedTerms(confirmedTerms)`。`saveSpeakerAnnotations`/`saveGlossaryCorrections` 写前校验 raw 未变。`restorePrevious` 写回 `-previous.json` 并刷新归档；该文件在 `transcribe` 提交前写入，每段 `manualText` 被清空（speaker/echo/glossary 字段仍保留）。

## 5. 查找替换（`Source/TranscriptReplacement.swift`、`UITranscriptReplacement.swift`、66 `OfflineTranscription.swift`）
### 5.1 匹配语义
构造 `TranscriptReplacement(document:search:replacement:caseSensitive:wholeWords:segmentIndex:)`。
- 早退：`search` 为空 → 空；`caseSensitive && search==replacement` → 空。
- 模式：`escapedPattern(search)`；`wholeWords` 仅当 `search` 首/尾为 ASCII `[A-Za-z0-9_]` 时，首加 `(?<![A-Za-z0-9_])`、尾加 `(?![A-Za-z0-9_])`；中文/非 ASCII 不加边界；`caseSensitive=false` 用 `.caseInsensitive`。
- 替换模板 `escapedTemplate(replacement)`：**字面替换**，不支持 `$1`；空串=删除。
- 范围：全部段（**含隐藏回声段**）或 `segmentIndex` 单段。每段 `before=displayText`（非 raw）；`after=pattern.stringByReplacingMatches(...)`；`before==after` 跳过；`Match{index, seconds:start, before, after, count}`。
- `count` 只统计「匹配原文 ≠ replacement」次数（如不敏感把 `ABC`→`abc` 计 1，`abc`→`abc` 不计）；`plan.count=Σcount`，`plan.matches.count` 为受影响段数。
- `plan.revision` = SHA-256(JSONEncoder(sortedKeys) 编码的 `matches`，字段 `after/before/count/index/seconds`)；`stillMatches(document)` 用当前稿重算并比较整个 `matches` 数组。
### 5.2 预览、确认、撤销
- 预览（`TranscriptReplacementSheet`）实时重算：显示「将在 N 段中替换 M 处」、前 30 条 `before/after`（空 `after` 显示「（此段文字将清空）」）、超出显示「另有 N 段…」。全稿按钮「全部替换」；单段「确认替换本段」，替换文本 trim 后为空时禁用；全稿允许空；`search`/`matches` 空时禁用。闪条「已替换 M 处」。
- 应用（66 `applyReplacement`）：要求 `!plan.matches.isEmpty`、`saved()` 成功、`plan.stillMatches(document)`，否则「逐字稿已经变化，请重新预览后替换。」。`textEditsURL` 由**当前 raw 段** `(track,start,end,text)` 序列 SHA-256 决定；读 `current/previous/confirmedTerms`；`edits.previous=edits.current`；`edits.current[match.index]=match.after`；原子写；刷新归档。生效文本经 `saved()` 成为 `manualText`。
- 撤销（`undoReplacement`）：要求当前稿存在、`edits.previous!=nil`；写回 `TextEdits(current: previous, confirmedTerms: 原值)`（`previous` 清空 → **仅一层**）；刷新归档；否则「没有可撤销的批量替换。」。`canUndoReplacement` 用当前稿 `textEditsURL` 判断；菜单项仅在 `canReplaceTranscriptText && hasTranscriptReplacementUndo` 时显示。
- 与回声：替换写入隐藏回声段 `manualText` → 该行立即 `isHiddenEcho=false` 并受保护；不改 `text/echoDuplicate/glossary/amount`。
### 5.3 并发修订与冲突保护
- 模型：`canRefreshGlossary` 要求未转写、无进行中会后任务、未 AI 命名、无分析；`canReplaceTranscriptText = phase==.idle && !isImporting && canRefreshGlossary`；`replaceTranscriptText`/`confirmTranscriptTerm` 校验 `selected.id==meetingID && transcriptionModel==model`，否则「当前会议或转写模型已变化，请重新打开查找与替换。」/「…请重新确认术语。」。
- 应用时先 `saved()` 再 `stillMatches` 重算；`text-edits` 按 raw 段哈希寻址，raw 变化后旧编辑不套用。说话人/术语覆盖写用 `sourceRevision` 校验；`restoreEcho` 用 `track/start/text` 锚点防过期。
- 术语确认：先术语库后本场编辑；本场失败提示「术语已入库，本场逐字稿保存失败。重新确认即可继续。」（重试幂等）。
- 归档：替换/撤销/术后保存后刷新；`ObsidianSync` 校验托管区 SHA-256/会议 ID，冲突保留原文件并记 issue。
- MCP（59）：`get_transcript_replacement_preview` 返回 `{revision,count,segments,preview[0..30]}`；`replace_meeting_transcript_text` 要求 `confirm==true` 且 `plan.revision==revision`，否则「逐字稿或替换条件已变化，请重新预览。」；`undo_meeting_transcript_replacement` 要求 `confirm==true`；写命令先检查桌面忙态（录制/导入/改名/会后任务/分析）→「这场会议正在录制或整理，请稍后重试。」；默认 `case_sensitive=true`、`whole_words=true`；`replacement` 可空；`segment_index` 越界报「逐字稿段落索引无效。」。
- Windows 已有 `text_previews(token, version_id, base_revision, search, replacement, case_sensitive, whole_words, segment_id, …)` 与 `edits` 表，可等价实现；MCP `revision` 可继续作为不透明 token（预览返回、替换必填），但替换时仍应重算命中并与当前稿比对，不能只信 token。

## 6. Windows Rust 实现注意事项
1. **字段映射**（`crates/store/migrations/001-initial.sql`）：`raw/glossary_text/amount_text/manual_text/speaker_override/needs_review/possible_echo/duplicate/restored/details_json`；视图 `display_segments` 已实现 `coalesce(manual_text,amount_text,glossary_text,raw)` 与 `hidden=duplicate=1 AND restored=0 AND needs_review=0 AND manual_text IS NULL AND speaker_override=0`，与 66 一致。`needs_review`= `priorEditsNeedReview`，**不是**术语/金额待确认计数（后者由 `text_reviews`/`details_json` 派生）。`possible_echo/duplicate` 为 NOT NULL：Swift nil 视作 false；标注覆盖语义（`echoDuplicate` 仅非 nil 覆盖）在 SQL 层明确。
2. **isNumber 语义**：Swift `Character.isNumber` 按 Unicode Numeric_Type，中文数字（三/四/万/千/百/十/零/〇/亿…）为 true、`两` 为 false；Rust `char::is_numeric()` 只看 Nd/Nl/No（中文数字为 false）。`covers` 的 `critical` 与边界检查依赖此差异，必须实现 Numeric_Type（`unicode-properties`/ICU）或显式加入中文数字集合，否则「下周四 vs 下周三」「15 vs 50」「三千 vs 三万」会误合并；`MonetaryNormalization` 的 digits 映射独立（含 `两`）。
3. **字符/偏移**：Swift `Character` 为扩展字素簇；`text.count`、`Array(text)`、`covers` 长度、段落 300 字、`first/last` 按字素；Rust `char` 为标量。中文/ASCII 基本无差异；含组合字符/emoji 时用 `unicode-segmentation` 保持阈值一致。段落 `range` 与前端点按用 UTF-16（`edge-cases.json` 的 emoji 用例）；`displayTime=MM:SS`、`timestamp=HH:MM:SS`、`T{原始下标+1}` 必须一致。
4. **正则能力**：Rust `regex` 无 look-around。替换词边界与金额前后瞻需手写字符检查（均为单字符/ASCII 集合），或选支持 look-around 的引擎；注意 Unicode 大小写与全角折叠差异。`MeetingGlossary` 最长优先交替、非重叠匹配、从右到左替换与 `foldASCIIWidth` 的 UTF-16 等长假设，建议按字符/UTF-16 索引自行实现匹配/替换，避免字节偏移错位。替换必须字面量，`count` 只计实际变化。
5. **FFT/浮点一致性**：vDSP 非归一化 512 点正向 FFT，`bands=ln(1+sqrt(sum)/1600)` 依赖幅度尺度；若用归一化 FFT（1/N）或不同窗/频带，阈值全部失效。按 §2.4 用 f32 flux/volume、f64 累计统计；`real[320..512]=0`、`window` 分母 319。FFT 舍入可使边界候选翻转：用同一 PCM 对 `delay/peak/energy/consistent/cleaner_mic` 做容差比对，再允许自动隐藏。
6. **PCM/IO**：假设 48 kHz 单声道 s16le；`align` 以 1920 字节/帧分页读，`corroborates` 以 12 字节/8k 帧读；`tracks` 表若采样率/声道不同需先转换或拒绝去重（fail-closed 保留双轨）。短读、零长、缺轨：`align/corroborates` 失败不越界；offset 用 64 位；不整段载入。
7. **取消/事务**：去重只在会后任务内运行，每个 M 段检查取消；取消/失败不得提交部分 `possibleEcho/echoDuplicate`；「读 raw→分人→去重→写回→术语/金额」置于同一提交边界（`beginCommit` 语义）；`hidden` 视图动态计算不落库；`restored` 仅恢复命令写；任务派发到阻塞线程池，不占 UI/`AppState` 锁。
8. **顺序/说话人**：离线 `transcribe` 先回声后 `matchNames`；`reidentify` 先保留已确认姓名再回声。Windows 若改为先命名再回声，`ownName/remoteNames` 分支结果改变；须保持 Mac 顺序并覆盖「两侧已确认不同人」「已确认本地说话人」「远端拆句」。
9. **阈值模型依赖**：`0.14/0.20/0.27/0.30/0.42/0.56/0.58/0.38/0.55/0.31` 为音频域默认；`0.50/0.33` 为声纹 cosine 默认，随嵌入模型变化；`0.55/0.32` 为佐证默认。保留为常量/配置并校准；不得仅凭声纹或同文同时刻自动隐藏。Mac `MeetingTranscriptionWorker --speaker-embeddings` 不可复用，需 Windows 嵌入模型并验证维数/归一化/相似度。
10. **`possibleEcho` 非全量重算**：66 只清 `echoDuplicate`，不清 `possibleEcho`；文本预筛与候选标记会保留到后续运行/重载（`keepMic` 例外重置 M）。若 Windows 改为全量重算会改变 UI 残留行为，应显式决策并改测试；`flagRepeatedSpeech` 不改 `speakerID`（59 旧行为不可移植）。
11. **`text.rs` 现有偏差**：`join_text` 将 `"' ) ] }` 也计入边界标点，Swift 仅 `.,!?;:`；`find_matches` 为 ASCII 小写、无 `wholeWords` 语义，不能用于替换。段落合并与替换需按 §3/§5 修正或替换，否则测试不一致。
12. **输出契约**：过滤表见 §2.10；`textForOutput` 后缀顺序（术语→金额→旧稿）影响归档字符串；`get_meeting_transcript` 的 `raw`、`possible_echo`、`T{n}` 保持 59 契约；`proofread_meeting_transcript` 在 Mac 不跑金额，Windows 若补齐需记录契约变更。PCM/行号始终保留，隐藏只影响展示/导出。
13. **归档刷新**：替换/撤销、术语确认/重校、旧版恢复后触发；Mac `restoreEcho` 走 `saveSpeakerAnnotations(..., updateOwners:false)`，不触发归档刷新（需下一次操作或显式刷新）。若 Windows 按归档规格把去重/回声恢复也视为新稿版本提交并刷新归档，需显式采用并补对应测试。归档写入保留用户手写区并做托管区校验，冲突不覆盖。
14. **语音域与声纹**：回声内 cosine 阈值 `0.50/0.33`（作用在 `VoiceprintRecognition.similarity` 上）、`Voiceprints.clips` 的 `dur≥2.55`、`possibleEcho/echoDuplicate` 排除、`similarity` 定义需与 66 对齐；声纹向量维数/模型版本变化时旧样本不兼容，需备份并重录（不能转换）。

## 7. 测试用例清单
### 7.1 双轨固件（`15-fixtures/echo-mic.wav`、`echo-remote.wav`）
格式 48 kHz/单声道/s16le/28 s（`verify.py`）；去掉 44 字节 WAV 头作为 raw。语义（`README.md`）：0 s 同时起播；8 s 开始独立插话；12 s 起相同语音在麦克风延迟约 240 ms 且有衰减。`expected.json`：8 s「保留两人的独立发言」，12 s「延迟 240ms 的副本只展示一次，保留两条原音轨」。参考声学量（按源实现仿真，非金标）：12 s 段 M 比 R 晚 240 ms、幅度 ≈0.72（约 −2.9 dB）、相关≈1.0；对 M 对齐得 `delay≈-0.24`、`peak≈0.81`、`energy≈1.00`、`consistent=true`、`cleanerMic=false`。8 s 插话与远端灯光互相关≈0.05；`align` 可能给出伪延迟（`peak≈0.17`、`energy≈-0.02`、`consistent=false`），但 `covers` 先返回 `None`。
| ID | 构造 | 期望 |
|---|---|---|
| E1 | `R 12.0–14.9 "这批样机，许宁负责，周五寄出。"`，`M 12.24–15.14` 同文，真实固件 | `covers=Some(true)`；`delay∈[-0.30,-0.18]`；隐藏 M、保留 R；可见段=1；`M.possibleEcho=true`；两轨 PCM 字节不变；重载后仍隐藏 |
| E2 | `M 8.0–10.1 "等等，收件地址由我来核对。"`，`R 8.0–11.34 "夜间模式下，指示灯亮度降低一半。"` | `covers=None`；不隐藏；`possibleEcho` 均非 true（`flagRepeatedSpeech` 不误报）；两段均可见 |
| E3 | E2 的 M 改为与 R 同文 | 8 s 音频独立 → `align` 失败或 `clear=false` → 不隐藏（防仅凭文本） |
| E4 | E1 的 R 拆成 `12.0–12.8`+`12.8–14.9` 两行，文本相接 | `hits=2`、无 >0.65 间隙；exact 或 partial；声纹通过则隐藏 M，不同声音则保留两条 |
| E5 | R 拆两行但中间静音 >0.65 s | 拒绝候选，不隐藏 |
| E6 | 12 s 对调：R 为延时副本、M 更干净（增益/削波构造） | `single && cleanerMic` 或 `sameLine && ownName!=nil` 时隐藏 R、M 可见且 `possibleEcho=false` |
| E7 | E1 隐藏后 `restoreEcho` | `restored=true`、`isHiddenEcho=false`；重载/再跑后仍可见；`possibleEcho=true` 但 UI 不显示标签 |
真实引擎验收（`README.md`）：8 s 必须同时发现麦克风「等等，收件地址由我来核对」与远端灯光讨论两件不同内容；12 s 只显示一次相同语句且两条原音轨可各自播放；若 ASR 未识别 8 s 插话，先记为上游识别失败，再用人工分段测去重，**不得报去重通过**。
### 7.2 合成波形与保护（66 `TimelineChecks` 第 48–148 行、`RecorderChecks`）
| ID | 输入 | 期望 |
|---|---|---|
| T1 | M 0–4「下周三下午我们开会确认这份设计方案。」(a)，R 0.16–4.16 同文(b)，R=8×960 零+M/2，另有 3 段采样 | 文本预筛只置 `possibleEcho`；去重仅隐藏 M，R 可见；可见段=4 |
| T2 | 同上但 M 文本改为「是的，另外一个问题稍后再谈。」 | 不隐藏 |
| T3 | R=32×960 零+M/2（640 ms），M 0–4 / R 0.64–4.64，说话人 local/remote | 隐藏 M、保留 R（超出旧 400ms 窗）；`flagRepeatedSpeech` 不改 speaker |
| T4 | 每个 `TranscriptionModel`：保存→置 `echoRestored=true`→`saveSpeakerAnnotations`→`saved()`→再跑去重 | 恢复保存成功；重载可见；再跑后无隐藏行 |
| T5 | M 文本依次 `"不"+text`、`text+"我不同意。"`、`"下周四…"`（R 为下周三） | 均不隐藏（否定/新增/日期冲突） |
| T6 | `manualText`；`speakerOverride`；两侧（甲/乙）已确认不同名；`echoRestored=true` | 均不隐藏 |
| T7 | 同时刻同文但独立音频：R=reverse(M) | 不隐藏（同文/同刻/不同声音） |
| T8 | 单轨（仅 meeting 或仅 microphone） | 直接返回；旧 `echoDuplicate` 按 §2.2 不在 guard 前清理的行为需记录 |
| T9 | `RecorderChecks` 归档：隐藏段「不展示的回声」；旧格式归档更新保留附录 | 归档不含隐藏回声；`## 原声逐字稿` 头正确 |
### 7.3 `covers`/`flagRepeatedSpeech` 单元向量
| 输入 text / other | 期望 |
|---|---|
| 相等 | `Some(true)` |
| `下周四…` / `下周三…` | `None`（三/四 numeric，critical 不等） |
| `不`+下周**三**… / 下周**三**… | `None`（`不` critical；若 first>0 另有否定前缀守卫） |
| 下周**三**…+`我不同意` / 下周**三**… | `None`（cost 4 > min(9,2)） |
| `这批样机许宁负责` / `这批样机许宁负责周五寄出` | `Some(true)`（cost 0 子串；记录该行为） |
| `我们讨论一下方案` / `我们讨论一下办法` | `Some(false)`（非 critical 单字替换，交音频/声纹） |
| `发给客户15台` / `发给客户50台` | `None` |
| `发给客户15` / `发给客户150` | `None`（尾随数字边界；不足 5 字符时先因长度拒绝） |
| `我做` / `我不做` | `None`（words 长度<3；更长句由 critical/否定守卫拒绝） |
| `金额是三千，不是三万` / `金额是三万` | `None` |
| 任一侧超 400/600 字素 | `None` |
| `flagRepeatedSpeech`：重叠 >0.7s 且 `3*shared≥left+right` | 只置 `possibleEcho=true`，不改 speaker/不隐藏；不满足不置 |
### 7.4 分段/段落
| ID | 输入 | 期望 |
|---|---|---|
| P1 | 8 段与两套可见性（§3.3） | 头数组 `[T,F,F,F,T,T,T,T]` / `[T,F,F,F,F,T,F,F]`；时间戳 `00:00:00`、`00:01:01`、`01:14:59` |
| P2 | §3.3 段落 | `"接着说补充新稿🙂补充"`；`at:3/8/9/11` 如 §3.3；`startsTurn=true` join 失败 |
| P3 | 间隔 11.99/12.0；总长 300/301；首尾 `\n` | 11.99 可合、12.0 不可；`text+incoming` 300 可合、301 不可；换行阻止；join 空格可能到 301 |
| P4 | `hello`+`world`、`你好`+`Hello`、`word.`+`A`、`A`+`.` | `hello world`、`你好Hello`、`word. A`、`A.` |
| P5 | 连续 nil speaker；中间隐藏回声；过滤掉普通发言 | nil 行均起轮；隐藏回声不打断；被滤普通发言使下一可见行起轮 |
| P6 | `.echoes` / `.track` | `.echoes` 每行独立成段；`.track` 含隐藏行且可 join |
| P7 | `"Lee 👩‍💻：A款"` / `"USB接口"` | UTF-16 偏移不串句 |
### 7.5 术语/金额/别称
| ID | 输入 | 期望 |
|---|---|---|
| G1 | `P2P（点对点）`(variants `P to P`, aliases `对等端`, review)；含 `P to P`/`P TO P`/`P2P（点对点）`/`P to PX` | `P to P` review；`P2P` 不误扩写；`P to PX` 不匹配 |
| G2 | `confirmTerm("P to P", canonical)`（先人工替换） | 保留人工替换；跨轨/同段多处替换；`changed=2`；条目合并 note/policy/aliases 不变、`confirmedAliases=["P to P"]`；review 清空；撤销替换后确认保留 |
| G3 | `confirmTerm("P2P","P2P")`；`confirmTerm("AYO","安排总览")` | 原写法确认后本场不提示、原文保留、后续会议不提示；新条目新增；不重复扩写 |
| G4 | Markdown 导入 `Open Day`→`OpenDay`、`pm`→候选 `PMP`、`Studygroup`→`Study Group` | 安全替换、review 标记、归档/纪要/标题用校对稿，原始稿与术语正本不变 |
| M1 | `一万三千零五十元，不是五百零六元，估计三万五元，编号00345。` | `13050元，不是506元，估计三万五元，编号00345。`，reviews `["三万五元"]` |
| M2 | `折扣为20%，编号00345。` | nil |
| M3 | `两万〇五百元。` | `20500元。` |
| M4 | `三千块钱`、`1.5万元`、`1,234.5元`、`100元整`、`一百元及以上`、`500万元`、`01元`、`百分之三十`、`百分之三点五` | `3000元`、`15000元`、`1234.5元`、不变、不变、`5000000元`、review、`30%`、`3.5%` |
| A1 | `周明也叫周老师`、`新客分流简称新流`、`周明也叫小周？`、`新客分流又称分流甲`、`周明又叫周师傅`（possibleEcho） | 学 `周老师`/`新流`；`小周`/`分流甲` pending；回声段跳过；重复运行 pending=2、条目不变 |
| A2 | 条目 `旧客分流` variants `["分流甲"]` | `分流甲` 冲突 → pending |
### 7.6 查找替换与并发
| ID | 操作 | 期望 |
|---|---|---|
| R1 | 归档：`设备台账→设备清单`、caseSensitive=true、wholeWords=false；应用→撤销 | 归档含「设备清单」；撤销恢复；raw 不变 |
| R2 | 词边界 `abc→xyz`（wholeWords），文本 `abc abcd xabc abc_`；中文 `台账→清单` | 仅独立 `abc`；`abc_` 不命中；中文子串命中 |
| R3 | `caseSensitive=false`，`abc→ABC`，文本 `abc ABC` | `after="ABC ABC"`、`count=1`；`caseSensitive=true && search==replacement` → 空 |
| R4 | 空替换 `abc→""` | 删除；`count=1`；全稿允许、单段禁用；UI 显示「（此段文字将清空）」 |
| R5 | `segmentIndex` | 仅该段；越界 MCP 报错；范围外不变 |
| R6 | 预览后修改当前稿再应用 | `stillMatches=false` → 重新预览；MCP `revision` 不符 → 重新预览 |
| R7 | 连续两次应用后撤销 | 撤销回到第二次之前；第二次撤销失败（仅一层） |
| R8 | 替换隐藏回声段 | 写入 `manualText` 后不再隐藏；后续去重受保护；raw/`echoDuplicate` 保留 |
| R9 | 替换后 raw 变化（重转写） | 旧 `text-edits` URL 不匹配，不套用、不错位 |
| R10 | 替换后 `confirmTerm` | 保留人工替换文本；只改对应覆盖层 |
| R11 | `count` 与 `matches.count` | 同段多处 `count` 累加；`matches.count` 为段数；`revision` 稳定/变化正确 |
### 7.7 端到端/回归
- 真实 ASR 走双轨固件：8 s 两件事、12 s 一次；隐藏后两轨可播；归档/MCP 默认无隐藏行、`raw=true` 可见、`possible_echo` 保留。
- `Mac-Example` 8 段金标与 `transcript-senseVoice.json` 一致；T5 12 s；归档 3 事件顺序（前一句→笔记→后一句→重点）与附件哈希；`## 原声逐字稿`。
- 取消/重启：`transcribing/localSpeakers/normalizing` 取消后重启不自动重跑；提交阶段拒绝取消；去重中途取消不写回。
- 负向保护：同时间/同关键词/同声纹均不足以自动隐藏；文本预筛只标 `possibleEcho`；人工层优先。
- 性能：45 s 段上限、1500 帧页、`min(9,floor(len/8))`、`blocks=count/1024`；1–2 小时长会不整文件加载；日志记录候选/隐藏数（`QwenWorkflowChecks` 打印 `detected/hidden`，不设硬断言）。

## 8. 定位索引
去重：`changed-66/TranscriptEcho.swift`（`removeDuplicates/covers/words/critical/EchoAudio.read/align/corroborates`）；调用与字段：`changed-66/OfflineTranscription.swift`（`TranscriptSegment/TranscriptDocument/flagRepeatedSpeech/preserveSpeakerEdits/saved/applyReplacement/undoReplacement/confirmTerm/applyConfirmedTerms/transcribe/finishQwen/carryPriorEdits`）；任务：`changed-66/PostMeetingQueue.swift`（`TranscriptionRun/process`）；分人/声纹：`SpeakerDiarization.swift:assign`、`Voiceprints.swift:clips/extract/similarity/label`；UI：`UIMeeting.swift`（`TranscriptTurnHeaders/items/matches/needsReview/reviews`）、`RecorderApp.swift`（`restoreEcho/replaceTranscriptText/confirmTranscriptTerm/undoTranscriptReplacement/refreshGlossary/loadTranscript`）；段落：`Source/TranscriptParagraph.swift`；替换：`Source/TranscriptReplacement.swift`、`UITranscriptReplacement.swift`；术语：`Source/MeetingGlossary.swift`、`GlossaryLibrary.swift`、`GlossaryAliasLearning.swift`；金额：`Source/MonetaryNormalization.swift`；MCP：`Source/MeetingMCPActions.swift`；测试：`changed-66/TimelineChecks.swift`（48–148、164–201、454–590、785–817）、`changed-66/RecorderChecks.swift`（176–200、345–383）、`Source/MeetingGlossaryChecks.swift`、`QwenWorkflowChecks.swift`（21–28）；固件：`Shengji-Windows/15-fixtures/README.md`、`expected.json`、`edge-cases.json`、`echo-mic.wav`、`echo-remote.wav`、`11-qa/verify.py`。
