# 声迹 Windows × Mac 74 增量验收差距盘点（草稿）

- 盘点日期：2026-12-17（Asia/Shanghai）
- 基线：`D:\R\ShengjiHandoff\Shengji-Handoff\04-Windows增量验收矩阵.csv`，Mac 1.0.0 构建 **74**；构建 **75 只是候选实验，不纳入正式验收**。
- 只读范围：交接指南 00–04、Mac 74 `Source` 与 75-delta、静态验收报告、`D:\shengji-win` 当前源码/测试/旧 146 项矩阵与证据。**本文件不改写旧 146 项任何结论，也不新增“已验证”项**；所有未实际执行的判断都按“实查代码/旧证据/待验证”分层标注。
- 基线复跑（交接盘点时由主流程产出，不是我本次重跑）：`progress/handoff-74-75/verify-handoff.log` 三行 PASS（原文含 `No Windows app was tested.`）；`progress/handoff-74-75/baseline-workspace-tests.log` 合计 **180 passed / 34 ignored**；`progress/handoff-74-75/baseline-frontend-tests.log` **18 文件，113 passed / 14 skipped（127）**。这些只证明当前工程与交接资料自洽，**不证明 74 增量已验**。

## 0. 现状分类口径

| 分类 | 本稿用法 |
|---|---|
| 有旧证据可沿用但需按74复验 | 59–66 旧矩阵/日志覆盖主体，Mac 74 对应锚点文件未改或改动不影响该判定；仍需在 74 口径下复跑/回归 |
| 已实现待补74验收 | Windows 代码已有 74 对应用法（含 74 之后新落地的代码），但没有按 74 判据运行的证据 |
| 部分实现 | 有可工作的子集，但 74 判据中的关键行为在实查代码里缺失或只实现旧口径 |
| 未实现 | 该行核心能力在 Windows 里没有对应实现/入口 |
| 实验项不纳入正式 | W75-xx，只作候选实验；不做正式验收口径 |
| 外部条件受阻 | 需要真实飞书/真实云/干净机等外部条件；本稿未用该项做整行归类，均在对应行的备注里标明阻塞 |

证据等级：**【实查】**＝本次直接读了文件/搜索了符号；**【旧证据】**＝`progress/ACCEPTANCE-MATRIX.md` 与其日志（59–66）；**【未验证/推测】**＝未运行、未听辨、无真实设备输出。路径约定：Windows 工程内用相对路径（根 `D:\shengji-win`）；交接包与 Mac 源码用绝对路径。

## 1. 总览（28 行）

| 分类 | 数量 | ID |
|---|---:|---|
| 有旧证据可沿用但需按74复验 | 10 | W74-01、02、03、04、06、19、20、21、22、24 |
| 已实现待补74验收 | 3 | W74-05、07、18 |
| 部分实现 | 10 | W74-08、09、10、11、13、14、16、17、23、25 |
| 未实现 | 2 | W74-12、15 |
| 实验项不纳入正式 | 3 | W75-01、02、03 |

一句话结论：**01–07、19–24 大多可以沿用 59–66 证据再按 74 复跑；08–17 是真正的 67–74 新增缺口，其中 67 术语仅“人工触发校对”可跑、68–70 声纹只有 candidate、71–72 复核基本缺失、71–74 双轨只有 66 整句隐藏口径；25 缺升级/回滚且干净机未验。**

### 逐行速览

| ID | 分类 | 最要紧的一句 |
|---|---|---|
| W74-01 | 有旧证据可沿用但需按74复验 | 音源隔离有 tone-target 真音频证据；真实飞书+第二进程同时讲话未验 |
| W74-02 | 有旧证据可沿用但需按74复验 | target 离会/重入、输入切换、权限失败重连有证据；长静音/耳机拔插/真实飞书未验 |
| W74-03 | 有旧证据可沿用但需按74复验 | 冲突 BUSY/恢复默认已验证；真实按键触发与升级保留旧值未验 |
| W74-04 | 有旧证据可沿用但需按74复验 | 取消状态机+真实本地运行中取消+重启恢复有证据；2s 宽限杀进程路径未触发 |
| W74-05 | 已实现待补74验收 | 有取消闭包/attempt 校验/回执；没有“云端已受理→取消→迟到回包”的专项测试，也无独立“已受理”状态展示 |
| W74-06 | 有旧证据可沿用但需按74复验 | 归档改名/手写区/勾选/附件链接有 26 例；UI 两次更新未点 |
| W74-07 | 已实现待补74验收 | 多屏/DPI/负坐标代码已写（DPI aware、按指针屏、截图后反馈、排除入图）；未实测 |
| W74-08 | 部分实现 | 有术语匹配/校对 job；缺“读旧稿自动归一”、本场 choices、A2B 码规则（D2V 等） |
| W74-09 | 部分实现 | “保留原文”被写成全局词条，不是 Mac 74 的“仅本场”；缺从逐字稿自动学别名 |
| W74-10 | 部分实现 | 替换/撤销有 dispatch 证据；撤销不置归档待更新，缺“替换→撤销→归档一致”实跑 |
| W74-11 | 部分实现 | 只有 candidate 复核；缺 automatic/suggested、跨会稳定样本、确认后补样、isOwner/sources |
| W74-12 | 未实现 | 无 SpeakerReviewEngine/VoicePair/同人合并建议；只有手动 speaker.merge |
| W74-13 | 部分实现 | 有单句手动改派；缺 TurnCorrection 自动建议、批量复核、自动校正撤销 |
| W74-14 | 部分实现 | 只有 66 整句隐藏；缺 71–74 双讲/残差/exclusiveMic/双向延迟保护 |
| W74-15 | 未实现 | 无逐词时间切句、EchoExcerpt、sharedEdge；无法只收句首/句尾可证片段 |
| W74-16 | 部分实现 | 旧 flags 保护 manual/speaker_override；缺 echoReviewed/rejectedVoices/sharedEdge 等 74 保护位与 excerpt 校验 |
| W74-17 | 部分实现 | 整行恢复+重跑+引用有证据；pairedIndex/excerpt 的展开与“已复核”持久化不存在 |
| W74-18 | 已实现待补74验收 | 浮动侧栏样式已落地，仅截图/旧响应式证据；窄宽窗开关与入口可达未逐项 |
| W74-19 | 有旧证据可沿用但需按74复验 | 首用/重看有证据；Mac 74 的 hasPriorUse 老用户保护在 Windows 缺（只查 guide 键） |
| W74-20 | 有旧证据可沿用但需按74复验 | 模板增/导入/切换/唯一 active 代码存在；“保持已有自定义模板”的升级场景未逐项 |
| W74-21 | 有旧证据可沿用但需按74复验 | AI-09 真实 UI 点引用→切稿/高亮/播轨已验证（旧口径） |
| W74-22 | 有旧证据可沿用但需按74复验 | 下载/续传/哈希/取消有镜像证据；中断与校验失败的失败态测试、下载器 UI 未逐项 |
| W74-23 | 部分实现 | OCR+本机视觉真实跑过；视觉“未启用/失败”无明确区分，仅“尚未分析截图内容”占位 |
| W74-24 | 有旧证据可沿用但需按74复验 | 68 tool/只读/桥接证据在；74 改过 MeetingMCPActions，产出不含 74 excerpt 阅读文本 |
| W74-25 | 部分实现 | 安装/卸载/保留数据有候选证据；无 updater/回滚，干净机与升级覆盖未验 |
| W75-01 | 实验项不纳入正式 | 63 对只有待复核分组，无原始音频；不得写“已听辨/真值” |
| W75-02 | 实验项不纳入正式 | 75 仅 4 文件 delta；Windows 无 75 实现，不按 74 验收 |
| W75-03 | 实验项不纳入正式 | 跨设备/陌生人分人声纹无数据、无 75 实现 |

## 2. 74 能力实查（Windows 当前到底有没有）

**结论：W74 点名核查的 6 个能力，在 Windows 运行代码、测试、前端里全部为 0 命中。** 检索范围：`crates/engine/src`、`crates/engine/tests`、`apps/desktop/src`（源码与测试），另查 `crates/domain/src`、`crates/platform/src`。

| 74 能力 | Windows 实查 | Mac 74 定义位置（实查） | 最近的旧口径替代 |
|---|---|---|---|
| `echoExcerpt` | **0**（无字段/无类型/无逻辑） | `...\74\Source\OfflineTranscription.swift:20-34` `struct EchoExcerpt`、`compactEcho`、`readingText` | `Segment.hidden_echo/possible_echo/restored`（`crates/domain/src/types.rs:405-407`） |
| `pairedIndex` | **0** | `OfflineTranscription.swift:52` 字段；`TranscriptEcho.swift:132` 写入；`SpeechReview.swift:77` | 无；旧口径只有整行 hide/restore |
| `sharedEdge` | **0** | `OfflineTranscription.swift:60`；`QwenTranscription.swift:518` 赋值；`TranscriptEcho.swift:33,57,915` | 无；Windows 没有逐词切句 |
| `protectsReview` | **0** | `SpeechReview.swift:17-21`（speakerOverride/manualText/priorEditsNeedReview/echoRestored/echoReviewed/rejectedVoices） | 旧保护：`manual_text`、`speaker_override`、`needs_review`、`restored` |
| `reviewPairs` | **0** | `TranscriptEcho.swift:232-256`（双轨复核候选，`TrackReview`） | 无；只有旧 `possible_echo` 提示与“已隐藏的回声”筛选 |
| `SpeechReview` | 运行代码 **0**（仅 `docs/specs/cloud.md` 提到 Mac 的 `MeetingSpeechReview`，是纪要审计，不是此能力） | `SpeechReview.swift` 全文；`UISpeakerReview.swift:242-389` | 只有手动 `speaker.assign`/`speaker.merge`（旧 146 项 SPK-03/04/05） |

连带缺失（同为 0）：`TurnCorrection`、`automaticTurn`、`TrackReview`、`echoReviewed`、`rejectedVoices`、`VoicePair`、`SpeakerReviewEngine`、`GlossaryAliasLearning`。Windows 的 `Segment` 只有：`id, ordinal, track, start_ms, end_ms, raw, display, speaker_id, manual_text, speaker_override, hidden_echo, possible_echo, restored, needs_review, reviews`（`crates/domain/src/types.rs:393-412`）；`Speaker` 只有 `id,name,confirmed,match,profile_id`（同文件 381-389）。

**可复现检索命令（只读）：**

```powershell
cd D:\shengji-win
Get-ChildItem crates\engine\src,crates\engine\tests,apps\desktop\src -Recurse -File -Include *.rs,*.ts,*.tsx |
  Select-String -SimpleMatch -Pattern 'echoExcerpt','pairedIndex','sharedEdge','protectsReview','reviewPairs','SpeechReview'
```

### 与旧 146 项的冲突提醒

`docs/specs/echo.md` 第 3 行仍写“取 66”；`docs/specs/speech.md` 第 3 行写“以 Mac 59/66 源码为行为参照”。它们不是 74 规格。**在按本稿改代码前，先改规格版本口径，否则实现/测试会继续以 66 为准。** 旧 146 项（`progress/ACCEPTANCE-MATRIX.md`）只保持原结论，不在本稿升级或降级。

## 3. 重点缺口：67–74

### 3.1 术语 67（W74-08 / W74-09 / W74-10）

**W74-08｜部分实现｜P0**

- Windows 实查：`crates/engine/src/glossary.rs:312` `apply_to_text`（variants/aliases/confirmed_aliases，automatic/review/conservative；`348-358` 建规则）；`crates/engine/src/worker.rs:873-922` `proof_doc_tx` 写 `glossary_text`/`text_reviews`；`ops_text.rs:518` `text.proof` 创建 proof job；`ops_text.rs:535-678` `text.review`。
- 旧证据：TXT-16（真实 UI 校对 2 段、`r10-text-review-fix.log`、`text_review.rs` 9 例），TXT-17（待确认筛选）；属 59–66 口径。
- **缺什么（实查）**：① Mac 74 在**读旧稿**时自动套术语（`OfflineTranscription.swift:317-334` `currentCorrections` 缓存 + `325`/`362` `apply`，三模型共用 `saved` 读路径）；Windows `ops.rs:173-201` `meeting_open` 只读已存的 `glossary_text`，**旧稿不重开 proof 就不会自动归一**。② Mac `MeetingGlossary.swift:39-79` 支持本场显式 `choices`（D2V/B2V 等）及 `^[A-Z]2[A-Z]$` 码型的 `D to V`/`D 2 V` 自动规则（47-61）、`confirmedStandard` 与优先级；Windows `glossary.rs` 无 `choices`、无码型规则、无 `confirmed_standard` 字段（schema 只有 variants/aliases/confirmed_json）。③ Mac 74 覆盖金额归一 `MonetaryNormalization`；Windows 保留旧单段金额语义（`ops_text.rs:625-653`，矩阵 TXT-16 已注明）。
- 下一步：P0 先补“读旧稿（三模型）自动套术语 + 本场 choices + 码型规则”，再补单测。

**W74-09｜部分实现｜P0**

- Windows 实查：`text.review` 的 `accept/reject/manual` 分支在 `ops_text.rs:573-624`；accept 会 `glossary::confirm_term` 并整场重放词库（615-623）；旧测试 `tests/text_review.rs:365`（accept 全文/全场/写库）、`:583` `reject_persists_original_standard_and_next_proof_is_quiet`。
- **缺什么（实查）**：① **“保留原文”被写成全局规则**：Windows `reject` 调 `confirm_term(original, original)`（`ops_text.rs:600-602` + `glossary.rs:193-220` 新建/保留 `standard=original` 词条）；Mac 74 `UIMeeting.swift:1846-1849` 明说“仅本场保留该写法，不新增全局规则”，`RecorderApp.swift:729-730` `remember: original != standard`，`OfflineTranscription.swift:424-427` 只写本场 `confirmedTerms`。这直接违背 W74-09 的“本场确认不扩大到其它会议”。② Mac `GlossaryAliasLearning.swift:11-36` 从逐字稿句子提取“简称是/也叫/又称…”别名（`MeetingAnalysis.swift:171 learnAliases(from:)`）；Windows **无自动别名学习**，`glossary_learn`（`ops_voice.rs:986`）只是手动加一条 alias。③ Mac 有 `choices` 本场层，Windows 无。
- 下一步：P0 先把“保留原文”改为只写本场（新增 per-doc confirmed choices 或同义字段），再补别名学习与不确定标记。

**W74-10｜部分实现｜P0**

- Windows 实查：`ops_text.rs:301` preview、`:364` apply（写 `manual_text`、`edit_id`、base_revision 校验、`archives pending` 433）、`:442` undo（按 `editId` 恢复，冲突拒绝）；`tests/windows_flow.rs:665` 只有 dispatch 级“替换→撤销+改派”；TXT-13/14/15。
- Mac 74：`TranscriptReplacement.swift`（revision 哈希、`stillMatches`）；`OfflineTranscription.swift:390-410` apply/undo **两边都立即 `GeneratedMeetingArchive.refresh`**。
- **缺什么（实查）**：`text_undo` 不置 `archives pending`（对比 `text_apply:432-436`），也没有替换/撤销后的归档一致测试；Windows 仅 `archive.sync` 手动/自动触发（`ops_ai.rs:1042`）。旧证据只到 dispatch，**“术语与人工修改保留 + 归档结果一致”无实跑**。
- 下一步：P0/P1 补 `text_undo` 后的归档待更新/刷新与端到端测试（apply→sync→undo→sync 对账文本/术语/手动层）。

### 3.2 声纹 68–70（W74-11）

**W74-11｜部分实现｜P1**

- Windows 实查：`ops_voice.rs:190` 注释写明 `conservative "candidate, never automatic" gate until calibrated`；`voice_candidate_decisions`（`:1038-1199`，阈值 0.66/0.60/0.06、轨罚、同场排除、唯一 profile）；`voice_review`（`:533-580`）accept 只改 speaker 的 name/confirmed/match_state='manual'/profile_id，**不加样本**；reject 写 `match_state='rejected'`（563）。测试：`tests/speaker_candidates.rs:558/740/839/925/1030`（跨会命中、确认不学样本、同场排除、重复 profile、初转写命中）；`progress/evidence/voice-candidate.log` 5 passed（真实模型）、`test-speaker-candidates-final7.log`。旧 SPK-07/08/09/10/11。
- Mac 74 差异：`Voiceprints.swift:3-8` `VoiceprintMatch.confidence` 有 `automatic/suggested`；`:331-363` `verifiedSamples` 需两段互证且由另一场录音佐证；`:365-414` `match` 的阈值/自动分支；`:10-45` `Profile.isOwner/sources/validatedSessions`；`Voiceprints.swift:96` `remember`、`RecorderApp` 确认后补样链路。Windows schema 的 `profiles` 无 is_owner/sources/validated_sessions（`crates/store/migrations/001-initial.sql:28-29`）。
- **缺什么**：automatic/suggested 状态机、verifiedSamples、isOwner/sources、确认后补样、跨会 68–69 状态流转。Windows 只有 candidate 提示→确认/拒绝；拒绝后不反复提示有测试（`voice_candidates_cross_meeting_match_rerun_and_reject`）。
- 下一步：P1 先补状态字段/“仅候选不自动落名”的 74 验收测试（两场隔离会、拒绝后重跑、确认不补样）；automatic 需 Windows 自己的盲测门槛，不照搬 Mac 阈值。

### 3.3 复核 71–72（W74-12 / W74-13）

**W74-12｜未实现｜P1**

- Windows 实查：只有 `speaker.merge`（手动合并、来源映射，SPK-05，`r14-spk05.log`）和 `voice.review`（候选确认/拒绝）；**没有** SpeakerReviewEngine/VoicePair、`reviewGroups`、同人建议、按建议回听/确认合并、异人强证据（`crates/engine/src` 全目录无 `VoicePair/ SpeakerReview / pair scores` 等符号）。
- Mac 74：`SpeakerReviewEngine.swift:63-75` `VoicePair`（keep/move/level corroborated|review/supplemented）；`:125-153` `pairs(in:)` 主/补选片段（70 动态补样）；`:175-241` 互最近邻+0.66/0.74+0.08 门槛；`UISpeakerReview.swift:158-200` 同人建议页；`:122-156` 待确认短句 `reviewGroups`/`applyBatch`；`combineReviewed`。
- **缺什么**：整条同人建议链（无实现），以及“按建议回听、确认仅改本场、异人不自动合并”的验收。另：`speaker.merge` 是用户显式合并，不能算同人建议证据。

**W74-13｜部分实现｜P1**

- Windows 实查：单句手动改派 `ops_text.rs:732-771 speaker_assign`（设 `speaker_override`）、`speaker.assign` 命令（`dispatch.rs:579`）；真实 UI 数字键改派 SPK-04（`r7-ui-verification.log`），dispatch 测试 `windows_flow.rs:665`；旧 SPK-03/04。
- Mac 74：`SpeechReview.swift:3-15` `TurnCorrection/TrackReview`；`:17-21` `protectsReview`；`:24-38` `freeTurn`；`:40-50 resolveTurn`；`:132-191 corrections`（自动建议，需 3 个核心/差距阈值）；`:195-241` `AutomaticTurn`/`undoTurn`/`applyStrong`；`UISpeakerReview.swift:242-389` “逐段纠错/双轨复核”。
- **缺什么**：自动单句纠错（`automaticTurn`）、撤销自动校正、批量复核入口、`protectsReview`；Windows 的 `speaker.assign` 只设人工改派，**不能撤回到原归属**（无 undo 命令/字段）。所以“分到用户选定对象并撤销，只改当句且原人工归属不变”目前只完成手动 assign 一半。

### 3.4 双轨去重 71–74（W74-14/15/16/17）

**总判断**：`crates/engine/src/echo.rs` 顶部（1-100 行）自述为 **build-66 `TranscriptEcho` 移植**（66 算法）；`dedupe_segments`（189）、`dedupe_segments_with`（207）只写 `hidden_echo/possible_echo`；`worker.rs:679/977/1121` 调用。**没有** 74 的 `EchoExcerpt/sharedEdge/pairedIndex/protectsReview/reviewPairs/双向延迟/repeatedSpeech/compressSharedWords`。

**W74-14｜部分实现｜P0**

- 有：整句 echo 折叠、文本覆盖 `covers`、音频对齐、声纹二次确认、`manual_text/speaker_override/needs_review/restored` 保护（`echo.rs:1-100`；`echo_fixture.rs` 16 例：`fixture_12s_echo_hides_only_the_mic_copy_and_keeps_pcm`、`negative_and_number_conflicts_do_not_hide`、`manual_layers_protect_rows_from_hiding`、`split_remote_rows_and_gap_rules`）。
- 缺：Mac 71–74 的双讲保护与残差判断：`TranscriptEcho.swift:65-81`（`exclusiveMic`、`energy>=0.60`、`corroborates`、`peak/energy` 组合、`keepMic`/`ownName` 分支）、`EchoAudio.align` 的 `exclusiveMic`（777）、`isolatedPeaks/noIndependentPeaks/bidirectionalSupport`（583、1042、987-...）、74 的 `repeatedSpeech`（150-216）与 `compressSharedWords`（910-982）都是 73/74 才加的保护。Windows 没有对“近端远端同时讲话/叠音”的 74 级保护；**能否保证独立人声不被整句遮挡没有 74 证据**。

**W74-15｜未实现｜P0**

- Windows 无逐词时间模型/无切句：`echo.rs` 没有 tokens/word-time 分支，`Segment` 无 `echoExcerpt/sharedEdge`；`Transcript.tsx:404-420` 只有“可能是双轨重复收音”提示与“恢复到逐字稿”按钮，没有“只收起可证片段/回听另一轨”。
- Mac 74：`QwenTranscription.swift:436-522`（按逐词时间 `split`，句首/句尾同文 `sharedEdge`，`QwenTranscription.swift:485-508`）；`TranscriptEcho.swift:869-908` `excerpt`（唯一、连续、边界、≥4 字、至少留 1/3 上下文）；`:910-982` `compressSharedWords`；`:781-799` `validateEchoExcerpts`；`UIMeeting.swift`/`OfflineTranscription.swift` 的 `readingText`（`…` 折叠）。这是 74 最重的未实现项。

**W74-16｜部分实现｜P0**

- 有：旧稿/人工层保护的一部分（`echo_fixture.rs::manual_layers_protect_rows_from_hiding`、`fixture_8s_same_text_over_different_audio_is_possible_but_not_hidden`、`fixture_8s_independent_speech_is_kept`）；旧 flags `restored` 参与 is-hidden 判断。
- 缺：Mac 74 保护集合 `protectsReview`（`SpeechReview.swift:18-21`：`echoReviewed`、`rejectedVoices?.isEmpty == false` 等）与 `sharedEdge==false`（`TranscriptEcho.swift:33`）；`echoReviewed`/`rejectedVoices` 在 Windows 无字段。无逐词时间/人工改过的旧稿在 Windows 只能按 66 整句隐藏，无法保证“保留独立内容 + 所有人工覆盖字段”的 74 口径。

**W74-17｜部分实现｜P0**

- 有：整行恢复 `transcript.echo`（`ops_text.rs:221`）、`ops_coverage.rs:2016 echo_restore_keeps_segment_id_through_rerun_and_citations`（隐藏→restore→id/time 不变→重跑保留→纪要 T7 引用仍指向原段）；旧 JOB-12。
- 缺：74 的“展开”有对象：`pairedIndex`（整句折叠仍保留另一行，`TranscriptEcho.swift:130-135`）与 `echoExcerpt`（局部收起）的恢复；`resolveTracks`（`SpeechReview.swift:65-80`）把 `echoReviewed=true/echoRestored=!fold` 并清 excerpt；Windows 只有整行 `restored`，没有 `echoReviewed`，恢复后没有 paired/excerpt 可展开。重启持久化目前只覆盖整行。

## 4. 其余行要点（01–07、18–25）

| ID | 分类 | Windows 实查（文件/证据） | Mac 74 差异与未验边界 |
|---|---|---|---|
| W74-01 | 有旧证据可沿用但需按74复验 | `crates/platform/src/recorder.rs`（WASAPI 进程回环，`917-...` `ActivateAudioInterfaceAsync`）；`ops.rs:75` 目标 `feishu.exe/lark.exe`；测试 `windows_flow.rs:479`；`test-dual-track.log`（440Hz 隔离、两轨落盘）；PLAY-02 切轨 | CoreAudioCapture.swift 未见 66→74 改动（file-diff）。缺真实飞书 + 第二个进程同时讲话，也未验真实会议；tone-target 不能替代真飞书 |
| W74-02 | 有旧证据可沿用但需按74复验 | `recorder.rs` silent/waiting/reconnect；`windows_flow.rs:525`；`r19-rec06.log`、`r22-rec07.log`、`r28-rec08.log`（离会/返回、AMD→UU 输入切换、权限失败重连）；REC-06/07/08 | RecordingSession.swift 未改；缺长静音计时、耳机拔插（设备消失无替代）、真实飞书重进；r22 是切虚拟设备 |
| W74-03 | 有旧证据可沿用但需按74复验 | `ops.rs` `settings.hotkey`；`crates/platform/src/global_hotkeys.rs`；`r24-hud10.log`（Win32 占用 BUSY、prefs 不变、释放重试清 issue）；`set05-hotkey-ui.log`（真实改键模态）；SET-05/HUD-10 | RecordingShortcut.swift 未改；真实全局按键因锁屏未验；升级保留已自定义值未逐项；默认 Ctrl+Shift+E 对应 Mac ⇧⌘E（62） |
| W74-04 | 有旧证据可沿用但需按74复验 | `ops_coverage.rs:2159/3039`（状态机/重启不重排/真实 SenseVoice 运行中取消保留旧稿）；`ops.rs` jobs.cancel；JOB-05 | PostMeetingQueue.swift 未改；真实 2s 宽限杀 worker 路径未触发；取消后重启的“原稿/音轨/队列”只在引擎级复验过 |
| W74-05 | 已实现待补74验收 | `cloud.rs:546-... transcribe_qwen`（`check_cancel` 727/757/758/845、`ensure_current_attempt` 113-134、receipt/submit intent）；`MeetingPage.tsx:1888-1914` 只有“正在用 Qwen 云端转写…”与“取消后已提交任务仍可能运行并计费”的提示；JOB-04/05/06 是就近旧证据（未覆盖“受理后取消+迟到回包”） | QwenTranscription.swift 66→74 改动为逐词切句 `sharedEdge`（436-522）；取消/迟到回包主断言需新增测试：受理后 cancel，再投递迟到结果，断言 stage=cancelled、旧 doc/音轨不变、不重复提交、显示受理状态 |
| W74-06 | 有旧证据可沿用但需按74复验 | `archive_fixture.rs` 26 例（`rename_follows_title_and_finds_manually_renamed_note_by_id`、`handwritten_suffix_ticks_and_new_note_survive_update`、`missing_attachment_conflicts...`）；ARC-04/05；`ops.rs:203 meeting_rename` 置 pending | ObsidianSync.swift 未改；缺真实 UI 两次更新与“勾选+相对附件链接”联动跑；改名后手动区保留已有引擎测试 |
| W74-07 | 已实现待补74验收 | `platform/src/screen.rs` GDI BitBlt 目标显示（来自 `cursor_info`：`ops.rs:1247-1252`）；`win/system.rs:36` DPI aware、`:64 displays`、`:125 cursor_info`；`ops.rs:1291-1318` 写盘成功后才发 `shutter.flash`；`hooks.rs:399-426` 按目标显示器定位 430ms；`main.rs:252/273` HUD/shutter 排除入图；HUD-04/05、SYS-08 | TimelineScreenshot.swift 未改；缺负坐标/混合 DPI/旋转/HDR 真多屏；`ShutterWindow.tsx` 只有柔光，无 74 的亮度自适应/相机绿勾逐项；修复前证据为单屏 |
| W74-18 | 已实现待补74验收 | `styles/meeting.css:1619-1662` `.inspector` 291px / `.inspector-rail` 52px（flex 占位，不覆盖正文）；`FINAL-BUILD.md:42-45` 悬浮样式、收起按钮、右栏顺序；截图 `progress/evidence/fixes/meeting-*.png`、`real-ui-transcript.png`；TXT-08 `r15-txt08-hud02.log`（880×580） | UIMeeting.swift 66→74 改过；Mac 74 `.glassEffect`（2808，宽 282+inset 8）；Windows 只是视觉悬浮，不是 overlay；缺宽窄窗实际开合/入口可达/滚动/焦点逐项 |
| W74-19 | 有旧证据可沿用但需按74复验 | `service.rs:470-505` guide 只查 `guide` 键；`crates/store/src/lib.rs:200-210` 旧库缺键插 `guide=false`；BOOT-01/02/03、`real-ui-first-run-guide.png`、`real-ui-guide-reopened-exit.png`、`boot02-guide-reopen.log` | UIFeatureGuide.swift 未改；Mac 74 `UIMainWindow.swift:123-127` 有 `hasPriorUse`（有历史/已存纪要设置的老用户跳过向导），Windows 无此判断，旧库无 guide 键时可能误弹【实查代码推断，未运行】；缺关闭重开/升级后行为 |
| W74-20 | 有旧证据可沿用但需按74复验 | `ops_ai.rs:557-561` `skill_activate` 先 `UPDATE skills SET active=0 WHERE active=1`；SKILL-01..06；`windows_flow.rs:1410`；`ops_coverage.rs` `skill_import_parses_preview_and_never_overwrites`；`r7-ui-verification.log` | MeetingSummarySkill.swift 未改；缺“新增/导入后保持已有自定义模板且唯一当前”的升级场景实跑；旧证据到 dispatch+部分真实 UI |
| W74-21 | 有旧证据可沿用但需按74复验 | AI-09：`markdown.test.tsx` 3 例 + `r7-ui-verification.log`（点 `[00:12 T5]`→切逐字稿、playing/13330ms/meeting、active 句；缺依据提示）；`lib/evidence.ts` | UIMeeting.swift 66→74 改过（`followCitation` 1127-1168、`revealCitation` 1160）；缺按 74 布局重跑“切换+高亮+指定音轨+筛选可见性”；旧证据成立但非 74 截图 |
| W74-22 | 有旧证据可沿用但需按74复验 | `ops_ai.rs:1247 assets_install`、`:1346 download_asset`、`:1478-1483` 哈希不符删 .part 并返 `HASH_MISMATCH`；`assets_firered_mock.rs` 真实镜像文件/大小/SHA/Range/取消续传；MODEL-03/04；`asset-firered-mock-final*.log` | UISettings.swift 未改；缺“下载中断→重试”与“校验失败”的失败态断言/UI（只有成功路径+代码分支）；真实 HF 仍受阻；`ModelRow` UI 未逐项 |
| W74-23 | 部分实现 | AI-10：`ops_coverage::vision_local_ocr_and_qwen_vision`、`vision_analyze_remote_paths_preserve_ocr_and_gate_original_image`、`test-mac-minutes-ocr.log`；`worker.rs:1564-1632` 截图→OCR/Qwen；`crates/engine/src/intelligence.rs:695-713` 证据串 | MeetingAnalysis.swift 未改；Mac `MeetingAnalysis.swift:291-313` 明确写“未启用画面分析。/画面分析失败。”；Windows 只在无 OCR/描述时写“（尚未分析截图内容）”（`intelligence.rs:712`），无“未启用/失败”区分与用户提示；远端读图仅 mock/用户暂缓 |
| W74-24 | 有旧证据可沿用但需按74复验 | MCP-01..05：`mcp-smoke.log`（meeting 68/glossary 1/readonly 21）、`mcp_bridge_smoke-final.log`、`mcp-protocol.log`、`mcp-fo-writes.log`；`mcp_tools.rs:1113-1163 get_meeting_transcript`（raw 过滤 hidden、`text_for_output`） | MeetingMCPActions.swift 66→74 改过；Windows MCP 没有 74 `echoExcerpt/pairedIndex/sharedEdge`，所以 74 阅读文本（局部收起+待确认后缀）不会出现；需按 74 重跑只读模式写拒绝/与 UI 同源，并确认新展示字段不泄漏 hidden 行 |
| W74-25 | 部分实现 | `FINAL-BUILD.md`：未签名 NSIS 安装包存在、正常/静默安装、卸载保留库；SYS-01 `已实现未实测`、SYS-03 `未实现`（无 updater/回滚）、SYS-05 已验证、SYS-02 隔离；`r10-sys05.log`、`notify-*` | RecordingLibraryLaunch.swift 未改；无升级/覆盖/回滚实现；干净 VM、默认路径、标准用户、中文/空格、WebView2 缺失、模型与人工编辑随升级保留均未验；**外部受阻：干净机/签名**，但升级/回滚是代码缺口 |

## 5. 关键缺口文件（实查）

**必须改/新增的 Windows 文件（按影响排序）**

1. `crates/domain/src/types.rs` — Segment 增 74 字段：`echo_excerpt`（original/start/end/source_time）、`paired_index`、`shared_edge`、`echo_reviewed`、`rejected_voices`、`automatic_turn`（或等价），并定义 JSON camelCase（供 `contracts.ts` 对齐）。
2. `crates/store/migrations/*` — 新列迁移 + 旧库兼容；profiles 的 is_owner/sources/validated_sessions（如做 68–69）。
3. `crates/engine/src/echo.rs` — 74 主链：保护集合 `protectsReview`、双讲/残差/exclusiveMic/双向延迟、`repeatedSpeech`、`compressSharedWords`、`excerpt`、`validateEchoExcerpts`、`reviewPairs`/`TrackReview`；旧 66 主链保留为回归。
4. `crates/engine/src/ops_text.rs` — `text_undo` 归档联动；`speaker.assign` 的 review/undo 语义；`transcript.echo` 扩展至 excerpt/paired；`text_review` 的“仅本场保留”。
5. `crates/engine/src/glossary.rs` / `worker.rs` — 读旧稿自动归一、`choices` 本场层、A2B 码规则、`confirmedStandard`；`proof_doc_tx` 与读路径。
6. `crates/engine/src/ops_voice.rs` / `worker.rs` — automatic/suggested、verifiedSamples、确认补样、isOwner/sources；新增 `SpeakerReviewEngine`（同人建议）与 `SpeechReview`（TurnCorrection/automaticTurn/undoTurn、reviewGroups/applyBatch）。
7. `crates/engine/src/dispatch.rs` + `crates/engine/src/mcp_tools.rs` — 新命令/新字段的 dispatch 与 MCP 输出（同一领域服务，避免只加 UI）。
8. `apps/desktop/src/api/contracts.ts`、`apps/desktop/src/api/fixture.ts`、`components/meeting/Transcript.tsx`、`MeetingPage.tsx`、`SpeakerMenu.tsx`、`Inspector.tsx`、`styles/meeting.css` — `echoExcerpt` 的 `readingText`（省略号/局部折叠）、配对展开/回听另一轨、双轨/同人/逐段纠错/待确认短句四类复核入口（Mac `UISpeakerReview.swift:51-66`）。
9. `docs/specs/echo.md`、`docs/specs/speech.md` — 版本依据从 66 改到 74（否则测试会继续锁 66 行为）。
10. `crates/engine/tests/echo_fixture.rs`、`text_review.rs`、`speaker_candidates.rs`、`ops_coverage.rs`、`windows_flow.rs` — 新增 74 测试；旧 180 例保持通过。

**依赖/模型层（不在本轮码改范围但要标风险）**：`crates/platform/src/recorder.rs`、`screen.rs`、`win/system.rs`、`ops_ai.rs`（下载完整性）、`worker.rs`（视觉/纪要）。`progress/STATUS.md`、`progress/ACCEPTANCE-MATRIX.md`、`docs/specs/*` 本稿未改。

## 6. 建议实施顺序（4 步，每步可运行验证）

> 命令都在 `D:\shengji-win` 下执行。带 `--ignored` 的会加载真实模型/设备；不要与录音/桌面操作并行。新测试文件名是建议名，落地后才有；现有命令当前可直接跑。

**第 1 步（P0）· 锁定 74 数据模型与旧证据回归（不改行为）**
- 做：更新两份 specs 到 74；给 Segment 加 74 字段/迁移；写“旧 66 行为不回归”的基线清单；保留 `hidden_echo/restored` 兼容。
- 验证：
```powershell
.\scripts\cargo.cmd test --workspace
.\scripts\pnpm.cmd check; .\scripts\pnpm.cmd test; .\scripts\pnpm.cmd build
.\scripts\cargo.cmd test -p shengji-engine --test echo_fixture
```
- 通过：180 passed/34 ignored 不倒退；前端 113 passed/14 skipped；新增列后旧库可打开、旧 flags 行为不变。

**第 2 步（P0）· 67 术语闭环（08/09/10）+ 归档联动**
- 做：读旧稿自动归一（三模型）+ 本场 choices/仅本场保留；A2B 码规则；`text_undo` 归档 pending/refresh；替换→撤销→归档一致断言。
- 验证：
```powershell
.\scripts\cargo.cmd test -p shengji-engine --test text_review
.\scripts\cargo.cmd test -p shengji-engine --test archive_fixture
.\scripts\cargo.cmd test -p shengji-engine --test windows_flow text_replace_undo_and_speaker_mutations_commit_through_dispatch
.\scripts\cargo.cmd test -p shengji-engine --test windows_flow glossary_stage_review_and_learn_dispatch
```
- 通过（新增测试）：旧稿不点 proof 也显示归一；`保留原文` 后另一场同词仍按通用词库；替换/撤销后归档文本=界面文本、人工层/术语保留。

**第 3 步（P0/P1）· 71–74 双轨去重（14/15/16/17）**
- 做：先做 `EchoExcerpt/sharedEdge/pairedIndex` 与 `readingText`（最小可收起），再做 74 保护/双讲/残差/双向延迟，最后 `reviewPairs`/恢复；用 74 的 63 对与受控插话数据但**只当待复核分组**，不写“已听辨”。
- 验证：
```powershell
.\scripts\cargo.cmd test -p shengji-engine --test echo_fixture
# 新增（建议名）：
.\scripts\cargo.cmd test -p shengji-engine --test echo_excerpt
.\scripts\cargo.cmd test -p shengji-engine --test windows_flow echo_restore_keeps_segment_id_through_rerun_and_citations
.\scripts\pnpm.cmd test -- src/components/meeting/Sentence.test.tsx
```
- 通过：句首/句尾新增插话只收可证片段、两条轨都能回听；无逐词/人工改/已复核/拒绝声纹行不被整句隐藏；展开、重跑、重启后 `echoRestored/echoReviewed/pairedIndex` 持久、引用时间不变。

**第 4 步（P1）· 68–70 声纹与 71–72 复核（11/12/13）+ 界面收口（18/19/23）**
- 做：candidate→suggested/automatic 状态（先只显示不自动落名，校准后再开）；确认补样/来源；`SpeakerReviewEngine.pairs`；`SpeechReview`（TurnCorrection/automaticTurn/undo）；`UISpeakerReview` 四页签；guide `hasPriorUse`；视觉不可用提示。
- 验证：
```powershell
.\scripts\cargo.cmd test -p shengji-engine --test speaker_candidates -- --ignored --test-threads=1 --nocapture
# 新增（建议名）：
.\scripts\cargo.cmd test -p shengji-engine --test speaker_review
.\scripts\cargo.cmd test -p shengji-engine --test speech_review
.\scripts\pnpm.cmd test
.\scripts\pnpm.cmd check; .\scripts\pnpm.cmd build
```
- 通过：两场隔离会同一声纹确认/拒绝后重跑不反复提示；未确认不补样；同人建议可回听、异人不自动并；自动单句仅改当句且可撤销；guide 老用户不误弹；视觉不可用有明确提示。

**收口/验收（不属于代码步）**：真实飞书 + 双进程、真实百炼/DeepSeek、干净机/签名/升级覆盖仍是外部门槛；在取得条件前，`04-Windows增量验收矩阵.csv` 的 28 行不能整体改成通过。W75 不进入正式验收，只有隔离实验结论可另存。

## 7. 本稿明确未做 / 不可引用为已验

- 未运行 `cargo test`/`pnpm test`/真实 UI/音频；仅使用了主流程刚生成的基线日志。未听辨 63 对、45 点或任何音频；不把 63 对叫人工真值（`D:\R\ShengjiAudit\声迹本机验收报告.md` 与 `D:\R\ShengjiHandoff\Shengji-Handoff\02-已试方案与评测结论.md:54` 已明确）。
- 未启动真实飞书/真实云/干净 VM；未验证安装签名、升级回滚、真实 HuggingFace、真实百炼/DeepSeek、真实多屏/DPI。
- W74-05 的“显示远端受理状态”、W74-08 的“读旧稿自动归一”、W74-09 的“本场保留变全局”、W74-10 的“撤销不置 pending”、W74-19 的“老用户可能误弹”均为**代码实查推断**，未通过真实 UI 复现；建议按对应测试先做 red。
- 本稿不修改 `progress/STATUS.md`、`progress/ACCEPTANCE-MATRIX.md`、`progress/audit-notes.md`、`progress/evidence/*`、`docs/specs/*` 或任何代码；只新增 `W74-GAP-DRAFT.md` 与本目录 `W74-GAP-DRAFT.csv`。

## 8. 关键 Mac 74 定位速查（供实现时对照）

- 术语：`MeetingGlossary.swift:39-79`（规则/choices/A2B 码）、`:97-162`（correction/review）；`GlossaryAliasLearning.swift:11-36`；`TranscriptReplacement.swift`；`OfflineTranscription.swift:317-334, 390-436, 572-574`。
- 声纹：`Voiceprints.swift:3-45, 96-156, 331-414`；`UISpeakerReview.swift:158-200`；`SpeakerReviewEngine.swift:63-75, 125-241`。
- 复核：`SpeechReview.swift:3-80, 132-241, 270-297`；`UISpeakerReview.swift:26-70, 122-156, 242-389`。
- 双轨：`TranscriptEcho.swift:17-138, 150-256, 583-779, 781-982, 987-1081`；`OfflineTranscription.swift:18-39, 58-66`；`QwenTranscription.swift:436-522`。
- 录音/截图/引导/归档：`CoreAudioCapture.swift`、`RecordingSession.swift`、`TimelineScreenshot.swift:9-205`、`UIFeatureGuide.swift:3-10`、`UIMainWindow.swift:123-127`、`ObsidianSync.swift`、`RecordingLibraryLaunch.swift`、`UISettings.swift`、`MeetingAnalysis.swift:291-313`、`MeetingMCPActions.swift:97-130, 691-696`。
- 75 候选只改 4 文件：`Info.plist`、`SpeechReview.swift`（`TrackReview.checkOverlap`）、`UISpeakerReview.swift`（重叠提示）、`TranscriptEcho.swift`（同一次发言证据组合/局部回退/共用保护）；`progress/handoff-74-75/75-minus-74-*.diff` 已存，**不纳入正式验收**。
