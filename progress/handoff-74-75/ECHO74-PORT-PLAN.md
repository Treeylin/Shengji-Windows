# Mac 74 回声局部折叠与单句复核 Windows 移植计划

> 只读分析；正式基线 **Mac 74**。`75-delta` 只作候选实验，默认不并入。行号均按本次读到的文件核对；未核对项集中标在 §8。
> 本次未跑测试、未改代码；本文是唯一写入物。

## 0. 结论摘要

- 现有 Windows `crates/engine/src/echo.rs` 是 **66** 的移植（文件头 1-34；差异 37-100），没有 `echoExcerpt / pairedIndex / sharedEdge / echoReviewed / sharedEnvelope / reviewDelay / samePassage / repeatedSpeech / compressSharedWords / reviewPairs`。`crates/domain/src/types.rs:392-412` 的 `Segment` 只有 `hidden_echo / possible_echo / restored / needs_review` 等；SQLite 无对应列；`SpeechReview` 整个缺失（无 `protectsReview`，无 `automaticTurn`，无 `rejectedVoices`）。
- 74 对 66 的核心增量（`TranscriptEcho.swift`）：入口无条件清 `echoExcerpt/pairedIndex`；仅 `echoReviewed != true` 的行清 `echoDuplicate`（18-28）；保护闭包改为 `protectsReview || sharedEdge == false`（31-34），**已恢复/已复核的远端命中行也会整候选拒绝**；`sharedEdge == true` 收紧（57-60）；新增插话保护门 `evidence.exclusiveMic && evidence.energy >= 0.60`（65-69）；末尾 `repeatedSpeech` 生成 `pairedIndex`（118-136）并 `compressSharedWords` 生成 `echoExcerpt`（137、910-982）。
- **先做数据层与只读显示，再做算法**。最小首切片建议 S1：`EchoExcerpt` + 新字段 schema（008）+ `compactEcho/readingText/validateEchoExcerpts` + 恢复时清理 + 只读展示。插话保护（`exclusiveMic`）是 S3a，单独可测、无 schema 依赖，但会改现有隐藏决策，必须先重跑基线。
- `echoExcerpt` 的生成在 74 里是 **Qwen 词时间戳**路径（`QwenTranscription.ResultFile.Sentence.words`，`TranscriptEcho.swift:150-190, 922-932`）；本地 SenseVoice/FireRed 没有词时间边界，不能编造切点（`TranscriptEcho.swift:975` 注释）。Windows 的本地 ASR 只产出句级（`crates/engine/src/asr.rs:11-16, 242-265`），Qwen 原始 JSON 保存在 `Qwen原始转写/{track}.json`（`cloud.rs:572, 624, 981-995`），可从该 JSON 复用 `words`。
- **75-only 实验项**：`safeReturn`、`EventProof/proof`、`matchingThirds`、`selfSupported`、`checkOverlap`、`corroborated`/`returnPath`/`scanPhrases`、`high`、`shorter` 及多项阈值改写（`75-minus-74-TranscriptEcho.swift.diff:3-14,30-74,89-159,162-247,248-312,313-353,354-450`；`SpeechReview.swift` 只加 `checkOverlap`）。全部不进入 74 正式路径。

## 1. 版本锚点（SHA-256 前 16 位）

| 文件 | SHA-256 前缀 |
|---|---|
| `D:\R\...\mac-reference\74\Source\TranscriptEcho.swift` | `74be7a23e46260f3`（与 `file-diff.csv` 66→74 after 一致） |
| `...\74\Source\OfflineTranscription.swift` | `d537c72cac64d8cf` |
| `...\74\Source\SpeechReview.swift` | `86115b062cff44ed` |
| `...\74\Source\UISpeakerReview.swift` | `64b75441629afb7e` |
| `...\74\Source\QwenTranscription.swift` | `5e5214777ecfd92d` |
| `...\75-delta\Source\TranscriptEcho.swift` | `dfffcef66703f428` |
| `D:\shengji-win\crates\engine\src\echo.rs` | `c915a1b1895d4468` |
| `D:\shengji-win\crates\engine\tests\echo_fixture.rs` | `070f179dd903beab` |
| `D:\shengji-win\crates\domain\src\types.rs` | `559eb974948eb8cd` |
| `D:\shengji-win\crates\store\src\lib.rs` | `c0438bf7736b085c` |
| `D:\shengji-win\apps\desktop\src\api\contracts.ts` | `a1d579a22600383f` |

`progress/handoff-74-75/verify-handoff.log` 只证明交接包/契约/SQL/固件通过、明确 "No Windows app was tested"；`baseline-workspace-tests.log` 是 0 字节，不能当作测试基线。`echo_fixture.rs` 当前共 **16** 个 `#[test]`（305, 394, 441, 478, 520, 610, 685, 767, 854, 896, 962, 1063, 1161, 1243, 1326, 1346 行起）；`ops_coverage.rs:2016` 另有 `echo_restore_keeps_segment_id_through_rerun_and_citations`。

易混点：`MeetingSpeechReview.swift` 是纪要证据复核（只读 `displayText`、隐藏回声保号，`MeetingSpeechReview.swift:3-4, 36, 44`），**不是**单句复核；单句复核是 74 新增的 `SpeechReview.swift` + `UISpeakerReview.swift`。不要一起移植。

## 2. 74 数据字段与显示语义

### 2.1 字段对照

| Mac 74 字段（定义处） | 语义 | Windows 现状 | 目标 |
|---|---|---|---|
| `echoExcerpt: EchoExcerpt?`（`OfflineTranscription.swift:20-25,28`） | `{original,start,end,sourceTime}`；`original`=来源行（麦克风）下标，`start/end`=**本行（会议行）`text`** 的字符区间，`sourceTime`=来源行 `start` | 无 | 新字段 + DB 列 |
| `compactEcho`（29-34） | 派生：仅当可见、未保护、未改字、无待确认术语/金额、区间合法且未覆盖全文 | 无 | Rust 派生函数 |
| `readingText`（36-39） | 有 `compactEcho` 时 `text[..start] + "…" + text[end..]`（只一个 `…` U+2026），否则 `displayText`；`textForOutput`（84-90）用它 | 无 | 派生 + 输出路径 |
| `echoReviewed: Bool?`（51） | 人工复核结论：`true`=折叠，`false`=保留两条，`nil`=未复核 | 无 | 新字段 + DB `INTEGER NULL` |
| `pairedIndex: Int?`（52） | 较早行指向“后一行（被隐藏）”；用于「双轨同文」双向回听 | 无 | 稳定 id 持久化 + API 派生 index |
| `automaticTurn`（57） | 自动改派记录 `{previous,proposed}` | 无 | Phase 6；先预留 schema |
| `sharedEdge: Bool?`（58-60） | Qwen 逐词切分后的重复边缘：`true` 才能作为候选；`false` 的剩余段被保护、不再模糊匹配 | 无 | 新字段 + DB `INTEGER NULL` |
| `rejectedVoices: [UUID]?`（62） | 本段被拒绝的声纹 id；非空即 `protectsReview` | 无（只有说话人级 `match='rejected'`） | Phase 6；先预留 JSON 列 |
| `protectsReview`（`SpeechReview.swift:17-22`） | `speakerOverride \|\| manualText != nil \|\| priorEditsNeedReview \|\| echoRestored \|\| echoReviewed \|\| rejectedVoices 非空` | 无（`echo.rs:701-706` 只含前 4 项） | Rust 派生函数，全链路复用 |

### 2.2 `EchoExcerpt` 的索引单位（必须显式定死）

74 的 `start/end/original` 是 **Swift `Character`（扩展字素簇）下标**，不是 UTF-16、也不是字节：
`String(s.text.prefix(valid.end).dropFirst(valid.start))`（`TranscriptEcho.swift:791, 888`）、`text.count`/`prefix`/`dropFirst`（`OfflineTranscription.swift:32,38`）。`TranscriptParagraph` 的 `Sentence.range` 才是 UTF-16（`TranscriptParagraph.swift:39`）。词 token 的 `lo/hi` 也是 `joined` 的 Character 偏移（`TranscriptEcho.swift:851-864`）。

建议 Windows 规范：**持久化/API 用“本行 `raw` 的 UTF-16 code unit 偏移”**，因为 React 字符串与 DOM 选择就是 UTF-16；Rust 只在边界处换算。若选 UTF-16：
- 生成：`tokens()` 的 `lo/hi` 改用 `w.text.encode_utf16().count()`；`letters`/`words` 仍用现有 `echo::words`（`echo.rs:778-786`，字素粒度）计数，**阈值计数与偏移不要混用**。
- 校验/切片：写统一 helper `utf16_slice(text,start,end)`（遍历 `char_indices()`，落在代理对中间、越界即失败关闭）；`readingText` 用同一 helper。
- `original`/`pairedIndex` 是**行下标**，不是文本偏移；与 UTF-16 无关。
- `sourceTime`（秒，Double）↔ Windows 整数 ms：落库 `echo_excerpt_source_ms`，比较 `source.start_ms == source_ms`；不要用秒浮点相等。
- 逐项验证示例：`"A𠮷B"` 有 3 个字素/4 个 UTF-16/5 字节；`"👩‍💻"` 1 字素/5 UTF-16/11 字节；`e\u0301` 1 字素/2 UTF-16。不要直接把 Mac 的 `start/end` 当 JS 下标，也不要用 Rust 字节偏移。
- Mac 库导入（`import.rs:2249-2301, 2305-2310` 现只读 `possibleEcho/echoDuplicate`）若要支持 74，需把 Character 偏移换算为所选单位、把 `original` 行下标换算成稳定 id；本次未改 import。
- 词索引只作中间量，不落库；落库形状保持 74 的字符区间。

### 2.3 `compactEcho` / `readingText` 显示规则

`compactEcho` 全部条件（`OfflineTranscription.swift:29-34`）：
1. `!isHiddenEcho`；2. `!protectsReview`；3. `displayText == text`；4. `termReviews.isEmpty` 且 `amountReviews.isEmpty`；5. `start >= 0`、`start < end`、`end <= text.len`、`end-start < text.len`（不能整句删光）。
- Windows 对应：`display == raw`（覆盖层未改动）、`reviews.is_empty()`（`Segment.reviews` 即待确认项，`util.rs:215-250`）、`!hidden_echo`、`!protects_review`；任一不满足即不折叠、不算 `readingText`。
- 显示效果：`"我们讨论一下今天的设计方案"` 取 `start=0,end=6`、本行 `text` 为 `"…"`+后半句时，`readingText == "…今天的设计方案还要确认颜色"`（Mac 验收向量 `TimelineChecks.swift:283-291`）。
- `readingText` 影响：逐字稿段落文本（`TranscriptParagraph.swift:33`）、`textForOutput`（`OfflineTranscription.swift:84-90`）→ 复制非原始稿、归档（`ObsidianSync.swift:200`）、MCP 非 raw 输出（`MeetingMCPActions.swift:652, 694`）、标题（`MeetingTitle.swift:115`）。**`displayText` 不变**：查找替换、术语/金额、证据、`MeetingAnalysis` 仍用 displayText（`MeetingAnalysis.swift:143`）。`raw`/原句永远不改。
- Windows 落点：`lib/transcript.ts` 的 `needsJoinSpace/joinText/canJoin` 与 `Sentence.tsx:137` 改读 `readingText`；`archive.rs:681-740 segment_text_for_output` 改以 readingText 为前缀；`mcp_tools.rs:1150` 的 non-raw 走 textForOutput；`archive.rs:2021`、`mcp_tools.rs:799`、`util.rs:176` 三套 loader 都要注入同一结果。注意 Mac `join` 的 300 字上限仍按 `displayText.count`、换行判断仍看 `displayText`，仅正文与空格看 `readingText`（`TranscriptParagraph.swift:26-27,33`）。

### 2.4 `validateEchoExcerpts`（`TranscriptEcho.swift:780-799`）

任一条件失败即把 `echoExcerpt` 置 nil：
- `echoExcerpt` 非空且 `compactEcho` 非空（隐含 §2.3 全部护栏）；
- 本行说话人不在 `fixed`（`isConfirmedName || voiceMatch.confidence == .automatic`）；Windows 映射 `speaker.confirmed || speaker.match == Some("automatic")`（同 `ops_voice.rs:1146` 的用法）；
- 本行 `automaticTurn == nil`；
- 来源行 `original` 存在、`source.track != 本行.track`、`!source.isHiddenEcho`、`source.echoExcerpt == nil`、`!source.protectsReview`、`source.displayText == source.text`、`source.start == sourceTime`、`source.text` 包含 `literal = 本行 text[start..end]`。

调用点：`OfflineTranscription.saved()`（333，读路径）、`RecorderApp.editTranscript`（671，每次人工编辑）、`compressSharedWords` 末尾（981）。Windows 建议：
- 纯函数 `validate_echo_excerpts(segments: &mut [Segment], speakers: &[Speaker])`，放 domain 或 engine；
- 三个 loader 构造完调用（读时过滤失效项，不让坏数据进 UI/导出）；另在 `ops_text.rs:17 bump_doc_revision` 内调用并清库（所有文本/说话人/术语变更都经它；`text_apply:364`、`text_undo:442`、`text_review:535`、`speaker_*`），以及 `worker.rs` 去重/重识别提交前。
- 不能只在 UI 层判断；否则隐藏/导出/MCP 会不一致。

### 2.5 三套“折叠/回听”状态不要混淆

| 形态 | 写入方 | 表现 |
|---|---|---|
| 整句隐藏 | 自动候选 或 `resolveTracks(fold:true)`：`echoDuplicate=true, possibleEcho=true`（+`echoReviewed`） | `isHiddenEcho=true`，只显示另一条；「已隐藏的回声」可恢复 |
| 局部折叠 | `compressSharedWords` 成功后给**会议行**写 `echoExcerpt` | 该行仍可见、`possibleEcho` 不必为 true；只缩短显示为 `readingText`；标签「与 HH:MM:SS 部分重合 / 回听本句 / 展开原句」（`UIMeeting.swift:1804-1811`） |
| 双轨同文（pairedIndex） | `repeatedSpeech` 或 `compressSharedWords` 无词时间兜底：较早行 `pairedIndex=later`，later `echoDuplicate=true` | 较早行显示「双轨同文 / 回听另一轨 · HH:MM:SS / 展开两条」（`UIMeeting.swift:1812-1818`）；目标须仍 `isHiddenEcho`（1069-1072） |

`EchoExcerpt.original` 指向麦克风行，`start/end` 属于会议行自身 `text`；`pairedIndex` 是行指针，方向是“较早可见行 → 较晚隐藏行”。两者不可混为一谈。

## 3. 74 与 66 的算法差异 / 分阶段

### 3.1 74 新增能力（与 66 对照）

| 能力 | 74 位置 | 要点 |
|---|---|---|
| 开跑重置 | `TranscriptEcho.swift:18-28` | 先清 `echoExcerpt/pairedIndex`（在单轨 guard 之前）；`echoDuplicate` 只在 `echoReviewed != true` 时清 |
| 保护闭包 | 31-34 | `protectsReview || sharedEdge == false`；候选、hits、keepMic 共用；`echoRestored/echoReviewed/rejectedVoices` 都会保护 |
| `sharedEdge` | 57-60 | `sharedEdge==true` 时要求单命中、文本完全相等、两端 ≤0.45s；`sharedEdge==false` 直接保护 |
| 插话保护 | 65-69；`EchoAudio.sharedEnvelope` 629-655、`mixedPlayback` 533-579、`residualSpeech` 463-531 | `exclusiveMic`（自适应残差）且 `energy >= 0.60` 才允许折叠；`clear` 之外新增自证分支不变。注释：「Matching words or a strong return path cannot rule out local speech…Never fold if the residual is ambiguous.」 |
| 双向支持 | 583-627 | 整段 0.78 + 每 240ms 窗 0.75；`mixedPlayback` 强直接路径 |
| 长时延重复 | `repeatedSpeech` 143-216；`LocalPair/consensus` 802-824 | 需 Qwen 词时间：两段词序列逐词时差 90 分位 ≤0.08、max ≤0.18；`align` peak≥0.32、energy≥0.78、|delay|∈[0.24,1.5]、边界 ≤0.2；无竞争；`strict` 还需 energy≥0.85、peak≥0.35、bidirectionalSupport、noIndependentPeaks；再要求 ≥2 个邻近独立事件同向同 lag。自动折叠：`earlier.pairedIndex=later`，`current.echoReviewed` 空、未命名、无术语/金额待确认、无 automaticTurn、earlier 无 pairedIndex（127-136） |
| 局部折叠 | `compatible` 828-843、`tokens` 851-864、`excerpt` 869-908、`compressSharedWords` 910-982 | 只对 exact、唯一、连续、且只靠一端（前缀或后缀）的重复片段缩短；至少留 1/3 词作上下文；`letters>=4`；literal 在两侧各恰出现一次；`localSupport` 声学掩码全 true 才切；无词边界时不推断切点，只走整句 `pairedIndex` 兜底 |
| 双轨复核 | `samePassage` 220-230、`reviewPairs` 232-256、`reviewDelay` 659-708、`reviewableTracks` `SpeechReview.swift:52-63`、`resolveTracks` 65-80 | 复核队列只读；`reviewDelay` 用 16 频带归一化相关 ≥0.56 + `sharedEnvelope(automatic:false)` + 三段各 ≥0.32；确认时重验 `reviewableTracks + samePassage`；折叠/保留两条写 `echoReviewed/echoDuplicate/echoRestored`；`keepMic && fold` 时 `mic.pairedIndex=remote` |
| 仅本地有的辅助 | `isolatedPeaks` 987-1040、`noIndependentPeaks` 1042-1046、`localSupport` 1048-1080 | 供 `repeatedSpeech` 与 excerpt 掩码 |

66 的 `covers/words/critical`（`TranscriptEcho.swift` 260-309）及基础 align/corroborates 阈值在 74 未改；74 也**没有**改 `flagRepeatedSpeech`（`OfflineTranscription.swift:126-147` 与 66 同）。注意 Windows 目前**没有** `flagRepeatedSpeech` 文本预筛（`echo.rs:31-35` 注释称在外部，实际检索未实现）；74 沿用 66，补不补单列，不影响主链（`removeDuplicates` 自己会置 `possibleEcho`）。

### 3.2 建议阶段（每阶段可独立合入/测试）

| 阶段 | 内容 | 主要文件 | 可独立测试 |
|---|---|---|---|
| **S0** | 把 `docs/specs/echo.md` 基线从 66 升 74：§1.1 字段表、§2.12 增量、§6 字段/偏移注意、§7 测试；本文作为范围依据 | `docs/specs/echo.md`（当前 4、8-34、41-315、468-483、484-569 行） | 文档评审 |
| **S1（推荐首切片）** | `EchoExcerpt` + `echoReviewed/pairedIndex/sharedEdge`（并预留 `automatic_turn/rejected_voices`）数据契约；迁移 008；三套 loader；`protects_review / compact_echo / reading_text / validate_echo_excerpts`；恢复清理；只读 display | domain `types.rs:392-412`；store `lib.rs` + 新 `migrations/008-echo-review.sql`；engine `util.rs:176`、`archive.rs:661-740,2021`、`mcp_tools.rs:799,1150`、`ops_text.rs:221-283,17`、`worker.rs:715-820,954-1007,1120-1184`；`echo.rs:602-608`；TS `contracts.ts:46-61`、`Sentence.tsx:137`、`Transcript.tsx:304-424`、`lib/transcript.ts:312-329`、`fixture.ts:2572`、`test/fixtures.ts:68` | 领域单测；`echo_fixture` 段落测试；`ops_coverage` restore 测试；前端 `transcript.test.ts`；不依赖音频算法 |
| **S2** | 复核状态机：`protectsReview`、`resolveTracks`（fold/keep，keepMic 设 `pairedIndex`）、`echoReviewed` 持久化与重跑保留；`transcript.echo` 恢复清 excerpt/backlink/reviewed；新端口 `transcript.echoPairs`（只读列表）+ `transcript.echoResolve`（fold/keep，服务端重验 `reviewableTracks+samePassage`）；Inspector「双轨复核…」入口与弹窗 | `SpeechReview.swift:17-80`；`ops_text.rs` 新 ops；`dispatch.rs:505-511`；`contracts.ts:303`；`Inspector.tsx:351-392`；`MeetingPage.tsx:842-856,1489-1510`；新组件；`fixture.ts` | 纯函数向量（Mac `TimelineChecks.swift:188-201,298-306`）；ops 集成；不依赖 DSP |
| **S3a** | 插话保护：`EchoAudio` 新增 `sharedEnvelope/mixedPlayback/residualSpeech/bidirectionalSupport` + `Match.exclusiveMic`；`dedupe` 用 `exclusiveMic && energy>=0.60`；保护闭包改用 `protectsReview`；`echoReviewed` 清/保留 | `echo.rs`（`AlignMatch` 132-148、dedupe 266-513、EchoAudio 1249-1531） | 真实固件 E1/E6 + 新增双讲/残差反例；**现有 16 测试需重跑部分期望**（见 §4） |
| **S3b** | `reviewDelay`（复核队列的时延测量）与 `samePassage` | `echo.rs`（`reviewDelay` 659-708；`samePassage` 220-230） | `samePassage` 纯文本；`reviewDelay` 固件对 |
| **S4** | Qwen `TimedWord` 读取（`Qwen原始转写/{track}.json` 的 `sentences[].words`）；`splitAtVerifiedBoundaries`/`sharedEdge`（仅新稿、无旧本地稿时，Mac `OfflineTranscription.swift:667-671`）；`repeatedSpeech`（先 `forReview:true`） | 新 `echo_words.rs` 或 `echo.rs`；`worker.rs:300-350`（Qwen 新稿装配前）；`cloud.rs` 已有原始 JSON | 合成词 token 的 split/`sharedEdge`；Qwen mock；`reviewPairs` 固件 |
| **S5** | `compressSharedWords` + `excerpt`：生成 `echoExcerpt`；无词时间时只走 `pairedIndex` 兜底；自动 `pairedIndex` 也来自此（需 S4 词时间） | `echo.rs` 869-982；dedupe 末尾 137 | 合成 PCM（Mac `TimelineChecks.swift:64-72, 268-279` 的延时副本）+ 手写 `TimedWord`；真实固件；UI 端到端 |
| **S6（独立）** | `SpeechReview` 的说话人单句纠错：`TurnCorrection`、`freeTurn/resolveTurn`、`automaticTurn`、`undoTurn`、`turnWindows/turnVectors/corrections/applyStrong/shortRuns/refine/secondPass`、`rejectedVoices`、SpeakerReviewEngine（`reviewGroups/applyBatch/canCombine/combineReviewed`）与「逐段纠错/待确认短句」UI | `SpeechReview.swift:83-309`、`SpeakerReviewEngine.swift`、`UISpeakerReview.swift`；Windows `ops_voice.rs` 需要新增 turn 向量与阈值；非回声阻塞项 | 需本机嵌入模型；单独评测，不和 S1-S5 混 PR |

依赖关系：S1 → S2/S3；S3a+S3b → S4 → S5；S6 只共享字段（`automaticTurn/rejectedVoices`）不与回声互阻塞。**S5 未完成前不要宣称“局部折叠已对齐”**：S1 只让已有 74 数据正确显示/校验，不产生新 excerpt。

## 4. `echo_fixture.rs` 16 个测试怎么扩展

先做公共改造：`RowSnapshot`（246-280）与 `segment()`（178-202）加入 `echo_excerpt / echo_reviewed / paired_index / shared_edge`（以及预留字段）并把新字段纳入“不得被去重改写”的断言；`Segment` 的 5 处构造器必须补字段：`crates/engine/src/util.rs:207`、`worker.rs:675`、`intelligence.rs:1653`、`echo_fixture.rs:147,200`。

| # | 现有测试（行） | 74 下调整 / 扩展 |
|---|---|---|
| 1 | `fixture_12s_echo_hides_only_the_mic_copy_and_keeps_pcm` 305 | 保留隐藏断言；snapshot 纳入新字段；重跑仍隐藏。新增：`echoReviewed=true` 的隐藏行在重跑后仍 hidden/possible（18-28）；`echoReviewed=false` 或无值不保留 |
| 2 | `fixture_8s_independent_speech_is_kept` 394 | 保留；断言无 excerpt/paired；为 `exclusiveMic` 新门补测量 |
| 3 | `fixture_8s_same_text_over_different_audio_is_possible_but_not_hidden` 441 | 保留 `possible=1`（possible 在 62 行先置，69 行门后才拒）；记录 `exclusiveMic/energy`，确保新门确实拒绝 |
| 4 | `negative_and_number_conflicts_do_not_hide` 478 | 保留；加 `sharedEdge` 变体：`true` 但边界 >0.45/文本不同 → 不隐藏；`false` → 整候选拒绝 |
| 5 | `manual_layers_protect_rows_from_hiding` 520 | 扩展 mic + remote 保护集合：`echoReviewed=true`、`rejectedVoices` 非空；**修改现有 588-603**：74 中远端 hit 的 `echoRestored=true` 属于 `protected`，会整候选拒绝 → 期望改为 `hidden=0,candidates=0,possible=0` |
| 6 | `confirmed_speaker_ownership_rules` 610 | 保留；新增自动命名（`match=automatic`）对 repeatedSpeech/validate 的 `fixed`/named 语义（S4/S5） |
| 7 | `split_remote_rows_and_gap_rules` 685 | 保留；新增「R 命中含 restored/echoReviewed/rejected」拒候选（74 相对 66 的行为变化）；`sharedEdge` 边缘用例放新测试 |
| 8 | `swapped_delay_with_clipped_meeting_copy_keeps_the_cleaner_mic` 767 | 保留；`exclusiveMic` 仍需为真；补 `sharedEdge=true` 严约束与保护互斥 |
| 9 | `single_track_returns_early_and_keeps_old_flags` 854 | **行为变化**：74 在单轨 guard 前清 `echoExcerpt/pairedIndex`，但不清 `echoDuplicate`（18-24）；给行预置 excerpt/paired 后断言被清、hidden 保留 |
| 10 | `two_track_missing_or_short_audio_fails_closed` 896 | **行为变化**：excerpt/paired 在打开音频前被清；`echoDuplicate` 只清 `echoReviewed != true` 的行；补 `echoReviewed=true` 且缺音频仍 hidden 的 case（26-29） |
| 11 | `alignment_numbers_match_fixture_baseline` 962 | 增加 `exclusive_mic`（74 `Match.exclusiveMic`）实测并记录；新增 `reviewDelay` 基线（12s 对期望 ≈ -0.24，容差，需实测记录）；记录 8s 独立音频 `exclusive_mic=false` |
| 12 | `covers_boundary_vectors` 1063 | 74 未改 `covers`；原样保留，作为回归护栏 |
| 13 | `paragraph_groups_follow_merge_thresholds` 1161 | 改为使用 `readingText` 拼正文/空格；300 字预算与换行仍按 `displayText`；加带 excerpt 行用例 |
| 14 | `paragraph_groups_use_display_text_and_visibility_rules` 1243 | 保留；加 `compactEcho` 为 nil 的每种护栏（hidden/protectsReview/display!=raw/有 review/覆盖全文）回退显示原 display |
| 15 | `paragraph_groups_count_graphemes_not_scalars` 1326 | 加 UTF-16 偏移边界用例：`A𠮷B`、`👩‍💻`、`e\u0301`；越界/代理对中间必须失败关闭 |
| 16 | `paragraph_groups_skip_the_hidden_echo_after_dedupe` 1346 | 保留；加 `pairedIndex` 可见行参与段落、目标隐藏行跳过、目标非隐藏时不显示「双轨同文」 |

新增测试（建议新文件 `crates/engine/tests/echo74.rs`，避免 `echo_fixture.rs` 继续膨胀）：
- **validate/compact**（S1）：移植 `TimelineChecks.swift:282-307` 的 `"…今天的设计方案还要确认颜色"` 与手工修改清除；增加 `EchoExcerpt` 超界、`start>=end`、`end-start==text.len`、来源已隐藏/受保护/已有 excerpt、`sourceTime` 不符、`fixed` 名、`automaticTurn` 非空、literal 不存在等矩阵。
- **状态机**（S2）：`resolveTracks` fold/keep/keepMic（Mac `TimelineChecks.swift:188-201,298-306`）；`echoReviewed` 重跑保留/恢复清空；ledger：`hidden→restore`、`compact→restore`、恢复清 `pairedIndex` 反向指针（`RecorderApp.swift:684-699`）；ops `echo_restore_keeps_segment_id_through_rerun_and_citations` 补新字段断言。
- **插话保护**（S3a）：真实固件 12s 通过、8s 独立失败；新增「播放中叠加另一人声」合成 PCM（mic = remote 延时副本 + 独立语音；期望可能置 possibleEcho 但**不隐藏**）；「仅文本相同但残差有独立能量」反例。
- **reviewPairs/samePassage**（S3b/S4）：Mac `TimelineChecks.swift:126-131 / 282-306` 的同文不同声必须空、echo pair 候选、`keepMic` 方向；`samePassage` 边界（时长、词数、差异个数）。
- **split/sharedEdge**（S4）：移植 `TimelineChecks.swift:250-279` 的词时间切分与「只折重复边缘、其余保留」；`sharedEdge` 进入 dedupe 的组合。
- **excerpt/repeatedSpeech**（S5）：`compatible/consensus/excerpt` 纯函数向量；合成 `TimedWord` + 合成 PCM（Mac 160ms/640ms 副本）；验证前缀/后缀、至少留 1/3 上下文、literal 唯一、无词时间绝不切。

## 5. 最小首切片与验收命令

### 5.1 推荐首切片（S1，无算法变化）

1. `crates/domain/src/types.rs`：加 `EchoExcerpt`（`original/start/end/source_time_ms`，建议 API 另派生 `sourceTime` 或统一 ms）及 `Segment` 新字段；实现 `protects_review()`、`compact_echo()`、`reading_text()`（UTF-16 helper）。`Segment` 新字段用 `#[serde(default, skip_serializing_if = "Option::is_none")]`。
2. `migrations/008-echo-review.sql`：给 `segments` 加 `echo_reviewed INTEGER`、`paired_segment_id TEXT`、`shared_edge INTEGER`、`echo_excerpt_original_id TEXT`、`echo_excerpt_start INTEGER`、`echo_excerpt_end INTEGER`、`echo_excerpt_source_ms INTEGER`、`automatic_turn_json TEXT`、`rejected_voices_json TEXT`；`PRAGMA user_version=8`。`store/src/lib.rs:10-17,331-437` 注册迁移；**同步改** `crates/store/src/lib.rs:525`（`assert_eq!(v, 7)`）、`crates/engine/tests/jobs_long_qa.rs:4804,7039,7196` 的 `user_version` 断言。
3. 持久化用**稳定 id**（`paired_segment_id`、`echo_excerpt_original_id`），loader 按 `ORDER BY ordinal` 映射成 74 形状的 `pairedIndex / echoExcerpt.original`；写入时反查 id。这样重排/分页/重识别不指错行（`pairedIndex` 是位置，不稳定，见 §7）。`pairedIndex` 指向自身/缺失/非隐藏目标时应视为无效。
4. loader：`util.rs:176-250`、`archive.rs:661-740,2021-2110`、`mcp_tools.rs:640-660,799-910` 同步读取并派生；`segment_text_for_output` 用 `reading_text`。
5. 写路径：`worker.rs:715-820` 新稿 INSERT 加列；`run_dedupe_job` `954-1007` 与 `run_reidentify_job` `1139-1184` UPDATE 加列；`ops_text.rs::bump_doc_revision` 调 `validate_echo_excerpts`；`transcript_echo` 分支补 `restore` 清理（excerpt 与反向 paired 指针、`echo_reviewed=NULL`）、允许 `echoExcerpt` 存在的行恢复。
6. TS：`contracts.ts:46-61` 加 `echoExcerpt/echoReviewed/pairedIndex/sharedEdge/readingText`；`Sentence.tsx`、`Transcript.tsx` ReviewStrip 读 `readingText`；`lib/transcript.ts` 段落用 `readingText`；`api/fixture.ts:2572` 与 `test/fixtures.ts` 补字段；`store/app.ts` 的 `fetchAllSegments/applyDocResult` 无需改逻辑（已全量重取，289-301、1200-1210）。
7. 文档 `docs/specs/echo.md` 升 74；S1 只做只读显示/校验，**不改变** 66 的自动隐藏决定。

> 若团队想先上“安全价值”：S3a（`exclusiveMic`）可作独立 PR 先合，但需要接受现有 E1/E6/8s 案例的实测重标定与 §4 中行为变化；不代表 74 数据层完成。两条线可在 S1 之后并行。

### 5.2 验收命令（在 `D:\shengji-win` 执行；本次只读未运行）

```powershell
# 后端：定向与全量
.\scripts\cargo.cmd test -p shengji-domain
.\scripts\cargo.cmd test -p shengji-store
.\scripts\cargo.cmd test -p shengji-engine --test echo_fixture
.\scripts\cargo.cmd test -p shengji-engine --test echo74          # 新文件
.\scripts\cargo.cmd test -p shengji-engine --test ops_coverage echo_restore
.\scripts\cargo.cmd test -p shengji-engine
.\scripts\cargo.cmd test --workspace                              # 含 jobs_long_qa 的 user_version 断言

# 前端
.\scripts\pnpm.cmd check
.\scripts\pnpm.cmd test
# 或单元: cd apps\desktop; node node_modules\vitest\vitest.mjs run src/lib/transcript.test.ts
```

S1 的验收证据：domain 单测覆盖 UTF-16 helper/validate 全矩阵；`echo_fixture` 原有 16 个全绿（#9/#10 按 §4 更新预期）；`ops_coverage` 新增恢复清 excerpt/回指；TS typecheck + `transcript.test.ts`/`Sentence.test.tsx`；迁移 `user_version=8` 后旧库打开不丢数据。

## 6. 75-delta 实验清单（不默认并入）

`75-minus-74-TranscriptEcho.swift.diff` 的 450 行中，**以下全部 75-only**（74 基线不得包含）：
- 插话/回传保护：`safeReturn`（diff 3-14、399-427）、`isolatedPeaks` 的 `returnPath/scanPhrases/sustained`（358-396）、`noIndependentPeaks(returnPath:)`（429-439）、`localSupport(scanPhrases:)`（441-447）；`mixedPlayback` 阈值 `shift>=12 ? 0.35 : 0.38`（162-170）。
- 证据模型：`EventProof`、`proof()`（30-74）；`matchingThirds`（175-226）；`bidirectionalSupport(corroborated:)` 的 0.64 下限（228-247）；`repeatedSpeech` 的 `selfSupported` 与 `high`（128-150）；consensus 改为 `selfSupported || nearby.count>=2`（144-150）。
- 复核队列：`repeatedSpeech(forReview:)` 的 partial `samePassage` 分支与 `checkOverlap`（89-107）；`TrackReview.checkOverlap`（`75-minus-74-SpeechReview.swift.diff`）；`UISpeakerReview.swift`「主句相似…请分别回听」提示。
- 局部折叠：`excerpt` 的 `shorter` 备选与 2/3 规则改写（276-312）；`compressSharedWords` 的 proof confidence ≥0.87、alignedEdges、thirds≥2、timing≥0.85、consensus 加分、fallback 加 `noIndependentPeaks`（313-353）。
- `LocalPair.proof` / 访问级别变化（248-262）属实现重组，也随实验走。
- 74 对照：`TrackReview` 无 `checkOverlap`；`safeReturn` 等不存在；阈值保持 §3.1 表。

**独立实验要求**：
1. 默认关闭的显式策略开关（如 `EchoPolicy::V75Experimental` / 构建 feature；UI 隐藏 `checkOverlap` 提示），日志/报告记录算法版本；不得与 74 常量混用或写入默认 DB 语义；不新增 75 专属持久字段。
2. 证据按 `03-Windows移植与验收.md:20,43-45`：63 对逐段人工复核 + 清单外 45 对 + 未用于调参的新会议；按会议划分开发/盲测；两名听者独立标注，分歧复议；报告**纯重复检出、误折叠独立段与秒数、保留的重复段与秒数、手动复核量、处理时间**；双讲与同文不同人必须为独立反例；交接包 63 对列不作真值。
3. 只有相对 74 的上述指标显著改善且误折叠不升，才讨论并入；在此之前 README/计划中保持“候选实验”。

## 7. 风险与对策

1. **UTF-16/字素/字节三套单位**：74 的 `EchoExcerpt` 是 Swift Character；JS 是 UTF-16；Rust 是字节。必须选一套落库（建议 UTF-16）并只用 helper 换算；`letters/words` 计数仍走 `echo::words` 字素；`readingText` 也必须同一 helper。补 `𠮷/👩‍💻/e\u0301` 用例。Mac 导入需换算；不能把 Mac 数值直接当 JS 下标。
2. **稳定 id**：`pairedIndex`/`echoExcerpt.original` 在 74 是行下标；Windows 必须持久化 `paired_segment_id`/`echo_excerpt_original_id` 再派生 index，否则重排/分页/重识别/切句会指错。目标缺失/非隐藏/自指一律当无效。`echoExcerpt.original` 是麦克风行、`start/end` 属于会议行 `text`，方向别写反。
3. **重跑/恢复**：74 开跑先清 excerpt/paired，`echoReviewed==true` 的 `echoDuplicate` 不清；`restore` 要清 excerpt、清反向 `pairedIndex`、清 `echoReviewed`。Windows 必须在 `run_dedupe_job`/`reidentify` 事务内做全量更新（现只 UPDATE 3 列，易漏）；失败/取消不得写一半。`preserveSpeakerEdits`（74 `OfflineTranscription.swift:171-176`）复制 `echoRestored/echoReviewed`，`echoReviewed==true` 时恢复 duplicate/possible；重识别路径要复现。
4. **人工编辑保护**：74 `protectsReview` 比 Windows 现有 `is_protected` 多 `echoReviewed/rejectedVoices`；所有文本/说话人/术语变更后要 `validateEchoExcerpts`（否则 `readingText` 仍按旧 excerpt 裁剪）。Windows 的 `reviews` 来自 `text_reviews`，判断“无待确认”时不能只看 `display==raw`。合法改字后 `echoExcerpt` 应清、`echoReviewed` 不自动清（与原逻辑一致）。
5. **现有 66 测试会变**：#9/#10 的清理时序、#5 的“远端 restored 不阻止默认隐藏”在 74 下反过来；开启 `exclusiveMic` 后 E1/E4/E6 等需实测重录基线，不能把旧数字当 74 金标。先跑旧 16 个 + 记录差异，再改期望。
6. **词时间戳可得性**：`repeatedSpeech`、`compressSharedWords` 的 excerpt 分支依赖 Qwen 原始 JSON 的 `sentences[].words`；SenseVoice/FireRed 的句子无词界，绝不能按字数比例臆造切点。S5 对本地稿只能产生无词时间兜底的 `pairedIndex`；`reviewPairs` 的 `samePassage+reviewDelay` 不依赖 words。
7. **75 混淆**：`safeReturn/EventProof/matchingThirds/selfSupported/checkOverlap/shorter` 与 0.64/0.87/0.35 等阈值是 75-only；任何“顺手”并入都会悄悄改变 74 行为。用独立 policy 开关 + 版本日志 + 不混常量；`checkOverlap` 不落库。
8. **三套 loader 与 `display` 语义**：`util.rs`、`archive.rs`、`mcp_tools.rs` 各读一遍 segments；漏一处会出现 UI 裁剪但导出/MCP 不裁剪，或反之。`displayText` 不可被 `readingText` 替换（查找替换/证据/纪要仍用 display）。`display_segments` 视图是 `SELECT *`，不可依赖它自动带新列。
9. **性能/取消**：74 新增 `sharedEnvelope/mixedPlayback/residualSpeech/matchingThirds/isolatedPeaks/localSupport/repeatedSpeech/compressSharedWords`，2 小时长会 CPU 与内存需实测；Windows `echo.rs` 无取消 token（差异 #7），可先保持任务边界；`reviewDelay`/`reviewPairs` 计算较重，只读列表建议按需/可取消。
10. **导入 74 库**：`import.rs` 目前只读 `possibleEcho/echoDuplicate` 等（`RawSegment` 1205-1221；`AssignmentRaw` 2259-2264、2305-2310），会丢 `echoRestored/echoReviewed/pairedIndex/echoExcerpt/sharedEdge/automaticTurn/rejectedVoices`；若验收包含导入 Mac 74 库，需要补换算与字段映射（本次未验证现有 Mac74 导入样本）。
11. **`flagRepeatedSpeech` 未实现**：Windows 现状没有文本预筛；`OfflineTranscription.swift:126-147` 74 未改。单独决定是否补，别把它当作 74 新需求。
12. **`rejectedVoices/automaticTurn` 未移植时的口径**：`protectsReview` 会少 `rejectedVoices` 一项，所有 `automaticTurn == nil` 条件恒真；在 S6 落地前在代码注释/规格中标注，并保证字段一旦写入就被 `protectsReview` 与重复对守卫纳入（`TranscriptEcho.swift:127,168,175,958`）。

## 8. 未核对/待定事项

- 未实跑 Windows 测试、未编译；§5.2 命令与预期结果是设计目标，不是通过记录。§4 的“期望变化”来自源码对照，未跑出实际 diff。
- `exclusiveMic`、`reviewDelay`、`sharedEnvelope` 等在夹具上的**具体数值**未实测（Mac 74 未运行）；S3 实现后需把 `exclusive_mic`、`review_delay` 实测值写回 `echo_fixture.rs` 注释与容差。
- 74 `QwenTranscription.ResultFile.Sentence.words` 是否由 Windows 所用百炼模型默认返回尚未验证（Windows 以 raw JSON 保存；需一次真实 Qwen 响应确认含 `words`）。
- 74 `SpeechReview` 的说话人纠错是否纳入本轮需求未定；本计划将其列为独立 S6（不阻塞回声切片）。
- 74 `automaticTurn` 与 `rejectedVoices` 在 Windows 的精确 UI/数据落点未展开（仅预留 schema 与风险记录）；`SpeakerReviewEngine` 的 `reviewMatches` CAS 用 Windows 现有 `doc.revision` 是否足够，未定。
- Mac 库导入对 74 字段的兼容范围未验证（见 §7.10）。
- 74 `EchoExcerpt` 的 `sourceTime` API 是否保留秒字段还是统一 ms，待接口评审；本文建议内部 ms，如保留 74 命名则 `sourceTime = source_time_ms / 1000`。
