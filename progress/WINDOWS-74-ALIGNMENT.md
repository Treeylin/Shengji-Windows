# 声迹 Windows × Mac 74 对齐盘点（2026-12-17）

## 结论

**正式对齐基准改为 Mac 1.0.0（构建 74），构建 75 只作候选实验。** 之前 Windows 工程的口径是“构建 59 底稿 + 66 增量”；本轮已按 2026-12-17 交接包重新验包、复跑现有测试并逐条盘点 `04-Windows增量验收矩阵.csv` 的 28 行。旧 146 项矩阵继续作为 59–66 已有证据保留；**不得**把本轮盘点写成 74 已验收。

一句话：**01–07、19–24 多数能沿用旧证据但需按 74 复跑；08–17 是真正的 67–74 增量缺口**——术语只有人工校对、声纹只有 candidate、单句/批量复核基本没有、双轨去重仍是 66 整句隐藏口径，没有 `echoExcerpt / pairedIndex / sharedEdge / protectsReview / reviewPairs / SpeechReview`。

## 已实际执行

| 动作 | 结果 | 证据 |
|---|---|---|
| 交接包自检 | PASS（原文含 `No Windows app was tested.`，只证明资料/源码/夹具自洽） | `progress/handoff-74-75/verify-handoff.log` |
| 工作区全量（S1 后） | 改动前 180 passed / 34 ignored；W74-19 后 182；W74-10 后 183；S1 数据层后 188 passed / 34 ignored；**S2 状态机后 192 passed / 34 ignored；A2B 规则后 193 passed / 34 ignored；**exclusiveMic 后 194 passed / 34 ignored；**reviewPairs 后 195 passed / 34 ignored；**echoResolve/复核 UI 后 196 passed / 34 ignored；W74-19/W74-23 后 197 passed / 34 ignored；**本场术语 choice 后 198 passed / 34 ignored**（前端 115/14 skipped）**（前端 115 passed / 14 skipped）******（前端 115 passed / 14 skipped） | `progress/handoff-74-75/baseline-workspace-tests.log`、`progress/evidence/after-guide-workspace-tests.log` |
| 前端 | S1 前 18 文件 113 passed / 14 skipped；S1 后 **115 passed / 14 skipped**（新增 2 个 `readingText` 用例） | `progress/evidence/baseline-frontend-tests.log`、`progress/evidence/after-s1-frontend.log` |
| 74/75 源码差异 | 生成 3 个文件的 diff：`TranscriptEcho.swift` 450 行、`SpeechReview.swift` 10 行、`UISpeakerReview.swift` 13 行、`Info.plist` 11 行 | `progress/handoff-74-75/75-minus-74-*.diff` |
| 逐条盘点 | 28 行（W74-01..25、W75-01..03）；W74-19 本轮补 meetings 历史保护，分类由“有旧证据”改为“部分实现” | `progress/WINDOWS-74-MATRIX.csv`、`progress/handoff-74-75/W74-GAP.md` |
| 去重/单句复核移植设计 | 字段、UTF-16、持久化、分阶段、测试扩展、75-only 清单 | `progress/handoff-74-75/ECHO74-PORT-PLAN.md` |

**盘点口径**：`有旧证据可沿用但需按74复验` 9 项（W74-01/02/03/04/06/20/21/22/24）；`已实现待补74验收` 4 项（W74-05/07/18/19）；`部分实现` 11 项（W74-08/09/10/11/13/14/15/16/17/23/25）；`未实现` 1 项（W74-12）；`实验项不纳入正式` 3 项（W75-01/02/03）。未新增任何“已验证”项。

## 关键缺口（按产品影响）

| 项 | 当前 Windows 实查 | 74 要求 | 依据 |
|---|---|---|---|
| 撤销与归档 W74-10 | `text.apply` 会置归档 pending，`text.undo` 未置 pending；已修并加 `replacement_undo_marks_previously_synced_archive_pending`（替换→模拟已同步→撤销→pending，`text_review` 10 passed） | 替换→撤销→归档一致（含人工区/勾选/附件与 UI 走查仍待） | `crates/engine/src/ops_text.rs`、`crates/engine/tests/text_review.rs` |\n| 双轨去重/插话保护 W74-14/16 | `echo.rs` 是 66 移植：整句候选/隐藏、声纹辅助；无 `exclusiveMic` 门，无 74 残差保护 | 双讲/残差/独立人声保护，`exclusiveMic && energy >= 0.60`，受保护行不得被折 | `mac-reference\74\Source\TranscriptEcho.swift` |
| 局部折叠 W74-15/17 | 无逐词时间切句、无 `EchoExcerpt`、`pairedIndex`、`sharedEdge`、`echoReviewed`；只能整行隐藏/恢复 | 只收句首/句尾可证片段；`EchoExcerpt` 指原始句字符范围；`pairedIndex` 双向回听；重跑保留恢复/已复核 | `TranscriptEcho.swift:57-137,780-982`、`OfflineTranscription.swift:20-90` |
| 单句/批量复核 W74-12/13 | 只有手动 `speaker.assign`/`speaker.merge`；无 `SpeechReview`、`TurnCorrection`、`automaticTurn`、`rejectedVoices`、`SpeakerReviewEngine`、`VoicePair` | 71–72：单句错分/双轨复核、自动高把握纠正与撤销、保留叠音 | `SpeechReview.swift`、`UISpeakerReview.swift`、`MeetingSpeechReview.swift` |
| 声纹 68–70 W74-11 | 只有 candidate 确认；无 automatic/suggested、稳定样本来源、确认后补样、`isOwner/sources` | 真实发言稳定取样，待验证跨会只提示，确认后补样，拒绝后不再自动落名 | `Voiceprints.swift`、`GlossaryAliasLearning.swift` 等 |
| 术语 67 W74-08/09/10 | 有校对/替换/撤销；缺读旧稿自动归一、本场 `choices`、A2B 码规则；“保留原文”写全局词条而非仅本场 | 明确别名自动归一；歧义本场确认不扩大到别场；替换→撤销→归档一致 | `MeetingGlossary.swift`、`GlossaryAliasLearning.swift`、`TranscriptReplacement.swift` |
| 界面/其他 | 悬浮左右栏已按反馈落地（`.3` 置顶、三按钮、左侧按钮对调）；**W74-19 已补 meetings 历史保护（2026-12-17，2 个新测试通过；Mac 的已保存纪要配置信号未映射）**；W74-23 视觉不可用区分、W74-25 升级/回滚缺失 | 按 74 复验；干净机/真实飞书/真实云仍属外部受阻 | `progress\evidence\fixes\`、旧 146 矩阵 |

## S1 数据层进度（2026-12-17 本轮）

- `crates/domain/src/types.rs`：新增 `EchoExcerpt { original, start, end, source_time_ms }`（UTF-16 code unit）与 `Segment` 的 `echo_excerpt / paired_index / shared_edge / echo_reviewed`；实现 `protects_review()`、`compact_echo()`、`reading_text()`；UTF-16 切片按 grapheme cluster 边界校验，代理对/组合字符/越界/整行回退 display。
- `crates/store/migrations/008-echo-excerpt.sql`：`segments` 增 `echo_reviewed / paired_segment_id / shared_edge / echo_excerpt_*`；`SUPPORTED_VERSION=8`，`library.json schema=8`；v3/v4 旧库迁移测试通过。
- `crates/engine/src/util.rs::load_segments`：读新列，用稳定 id 映射出 `pairedIndex` / `echoExcerpt.original`，自指/缺失目标不产生索引。
- 前端：`contracts.ts` 增 `EchoExcerpt` 与可选字段；`lib/transcript.ts` 增 `segmentReadingText()`（UTF-16 + grapheme 边界/隐藏/人工/待确认/echoReviewed 守卫；`display` 不变），`transcript.test.ts` 25 项通过。
- **尚未做**：逐词时间切句、`EchoExcerpt`/`sharedEdge` 生成、`validateEchoExcerpts` 全量、`echoReviewed` 重跑保留、恢复清 excerpt/反向 paired、`resolveTracks`/复核 UI。S1 仍为“只读数据层 + 类型/迁移/构建块”，不改变 66 自动隐藏决定。
- 验证：`cargo test -p shengji-domain` 4 新测试通过；`text_review` 11 passed；`store` 2 passed；`jobs_long_qa` 41 passed / 1 ignored；`cargo test --workspace` **188 passed / 34 ignored**；前端 `tsc` 通过、**115 passed / 14 skipped**。日志：`progress/evidence/domain-echo-excerpt-tests.log`、`echo-roundtrip-test.log`、`after-s1-workspace.log`、`after-s1-frontend.log`。
## S2 状态机进度（2026-12-17 本轮）

- `echo.rs`：开跑先清 `echo_excerpt`/`paired_index`（单轨 guard 之前）；`hidden_echo` 只对 `echo_reviewed != true` 清；`is_protected` 纳入 `echo_reviewed=true`、`shared_edge=false`、`restored`；远端命中改为同一 `protected`（restored 远端现在整候选拒绝，74 行为）。
- `transcript.echo`：restore 清 excerpt、echoReviewed 与反向 `paired_segment_id`；hide 置 `echo_reviewed=1` 并清 excerpt（对齐 74 显式折叠）；`resolveTracks` 复核 UI 尚未做。\n- `load_segments` 增加 74 `validateEchoExcerpts` 的当前字段部分：源行存在/未隐藏/未保护/无 excerpt/display==raw/sourceTime 一致且 literal 仍在源 raw 中，否则清 excerpt；fixed speaker/automaticTurn 检查待 S6。
- `worker.rs`：dedupe job 即使缺音频也调用去重（74 先清派生字段再判音频），并把 `paired_segment_id / echo_reviewed / shared_edge / echo_excerpt_*` 用稳定 id 持久化；reidentify 路径同步写回。
- 验证：`echo_fixture` 17 passed（含 reviewed 重跑保留、restored 远端保护）；`text_review` 14 passed（恢复清理、dedupe 重跑持久化、无效 excerpt 校验）；工作区 **192 passed / 34 ignored**。日志 `progress/evidence/echo-fixture-after-s2.log`、`text-review-after-s2b.log`、`after-s2-workspace.log`。
- 尚未做：`exclusiveMic`/残差/双向延迟、`sharedEdge` 生成、逐词切分/excerpt 生成、`reviewPairs`/`reviewDelay`、双轨复核 UI、`SpeechReview`/单句纠错；`validateEchoExcerpts` 的 fixed speaker/automaticTurn 部分待 S6。
## 67 术语增量（2026-12-17 本轮补 A2B）

- `glossary.rs::apply_to_text` 补 Mac 74 的 A2B 码规则：标准 `D2V（说明）` 且非 review/人员分类时，`D to V` / `D 2 V` / `D2V` 归一到 stem `D2V`；显式 review 词仍不自动改写，只提示复核；普通文本不受影响。
- 新测试 `a2b_code_standard_recognizes_spoken_forms` 通过；`text_review` 15 passed；工作区 **193 passed / 34 ignored**。
- 仍未做：读旧稿自动归一；本场 `choices`（“保留原文”不再写全局词条）；确认/手动改写的本场作用域；`GlossaryAliasLearning` 自动学习。
## S3 插话保护进度（2026-12-17 本轮）

- `echo.rs` 补 74 `exclusiveMic`：`sharedEnvelope`（16-band 频谱/音量包络相关、局部 unmatched 连续阈值、音量环境）；`mixedPlayback`（48k→8k 平均、±96 帧细对齐、归一化相关）；`residualSpeech`（20-tap 归一化 LMS，在前/后半各自拟合、双讲暂停更新、残差与持续能量判断）。
- 去重主循环在 ownName/keepMic 后加入 Mac 74 门：`!ev.exclusive_mic || ev.energy < 0.60 => continue`；`AlignMatch` 新增 `exclusive_mic`。
- 测试：`local_energy_on_the_microphone_blocks_echo_folding_exclusive_mic`：清洁 12s 回声 `exclusiveMic=true` 并隐藏；在麦克风叠本地 440Hz 后 `exclusiveMic=false`、`hidden=0`；`echo_fixture` 18 passed；工作区 **194 passed / 34 ignored**。
- 尚未做：`bidirectionalSupport`/`noIndependentPeaks`/窄带残差/多次反射、`repeatedSpeech`（local-first pairedIndex）、`reviewPairs/reviewDelay`、逐词 `EchoExcerpt` 生成、双轨复核 UI；`exclusiveMic` 阈值为 Mac 74 对照值，需 Windows 样本人工复听重标定。
## 双轨复核候选进度（2026-12-17 本轮）

- `echo.rs` 补 74 `samePassage`（时长/重叠/10–200 词/关键字符一致/编辑差异≤6 且≤10%）、`reviewDelay`（预期时延 ±0.2s、16-band 谱相关 ≥0.56、sharedEnvelope、三段相关 ≥0.32）、`reviewPairs` 候选与 `reviewableTracks`。
- 新增只读 API `transcript.echoPairs`（`ops_text::transcript_echo_pairs` → `Vec<TrackReview>`），TS 合约 `TrackReview`；尚未接 UI 的“双轨复核”弹窗/回听/保留/折叠状态机。
- 测试：`review_pairs_finds_the_12s_echo_and_skips_independent_speech`：12s 对 `delay=-0.24`、8s 独立不提议；`echo_fixture` **19 passed**；工作区 **195 passed / 34 ignored**；前端 `tsc` 通过（未改 UI）。
- 尚未做：`repeatedSpeech`（forReview，需 Qwen 词时间）、`resolveTracks` 的复核动作与 `echoReviewed` 状态切换 UI、`excerpt`/`sharedEdge` 生成、`SpeechReview`。
## 双轨复核动作与 UI（2026-12-17 本轮）

- 后端 `transcript.echoResolve`（`ops_text::transcript_echo_resolve`）：校验当前可见/未保护/无待确认且 `samePassage`；fold 隐藏指定行并置 `echoReviewed=1`/`possible=1`，keepMic 时给 mic 写 `paired_segment_id`；keep 两条时清 duplicate/恢复两行、`restored=1` 并清 excerpt/paired；事务内 bump revision、归档置 pending、发 transcript.changed。
- 前端 `EchoReviewDialog`：Inspector 校对区新增“双轨复核…”入口；逐对显示麦克风/会议时间与原句，支持两条分别回听、保留两条、确认重复收起一行；空态/加载/错误/关闭，ESC 与 Modal 焦点沿用现有组件。fixture.ts 增 echoPairs/echoResolve mock。
- 测试：`echo_resolve_fold_then_keep_updates_review_flags_and_archive` 通过（fold→mic hidden/echoReviewed/归档 pending；keep→两行 visible+restored）；`text_review` **16 passed**；`echo_fixture` **19 passed**；前端 `tsc`/build 通过、**115 passed / 14 skipped**；工作区 **196 passed / 34 ignored**（重跑后；首次全量遇 known MCP bridge 偶发失败，单测通过、重跑全绿）。
- QA 走查（2026-12-17 20:10 r40 空态；20:26 r41 合成候选对）：r40 库：Inspector 校对区出现“双轨复核…”入口 → 弹窗 → 空态“没有发现需要复核的双轨发言。”→ 关闭无错误（`fixes/echo-review-dialog.png`、`r40-app.log`）。r41（r40 副本 + 28s 回声夹具 PCM + 两条同文行，非真人样本）：弹窗显示“约 0.24 秒时差”、麦克风/会议两行文字、回听链接与两个动作；点“保留两条”后弹窗刷新为空态且两行仍可见（`fixes/echo-review-row.png`、`fixes/echo-review-kept.png`）；重置后重新打开并点“确认重复，收起一行”，弹窗刷新为空态、关闭后逐字稿仅留会议行（`fixes/echo-review-folded.png`）。候选行/两个动作已实点。`repeatedSpeech(forReview)` 与 Qwen 词时间生成的 `EchoExcerpt`/`sharedEdge`、keepMic 方向完整复核、`SpeechReview` 单句纠错仍未做；r41 是合成夹具，不代表真实会议人工复听验收。

- QA 摘录 UI（r42，20:45，重建 QA 后）：预置 `echoExcerpt`（prefix 0..11、source 12240）的合成会议：逐字稿显示 `…接着大家开始讨论`，旁有“展开原句 / 回听另一轨”；点“展开原句”后后端 `transcript.echo restore` 接受 excerpt-only 行并清 excerpt，界面恢复完整 `这批样机由许宁负责寄出接着大家开始讨论`，按钮消失（`fixes/excerpt-compact.png`、`fixes/excerpt-expanded.png`、`r42b-app.log`）。QA 二进制 486,164,984 B `1de4ae62…81cd` 含 excerpt restore/生成/备份等最新 Rust；`.4` 安装包是 20:20 构建，不含这些改动。
## W74-19 / W74-23 补记（2026-12-17 本轮）

- W74-19：`has_prior_use` 除会议历史外，读取 `providers.summary` 非默认配置（preset/base_url/model/secret_ref/send_image）作为已保存纪要配置；fresh/历史/已保存配置三态由 `guide_guard` 3 个测试覆盖。分类改“已实现待补74验收”（仍需 74 UI 走查）。
- W74-23：`ensure_screenshot_analysis` 的摘要证据在有 OCR/描述时保留原内容；视觉未获准/未启用时补“（未启用画面分析）”，已启用但未成功时补“（画面分析失败）”。提示是当次证据文本，不写回 `attachments.description`，后续任务仍可重试；真实远端视觉仍受阻。
- 验证：`guide_guard` 3 passed；工作区 **197 passed / 34 ignored**（`-j 2` 重跑；此前 `-j` 默认并行遇到 Windows 页面文件 mmap 压力，已先 `cargo clean -p shengji-engine` 释放 18.3GB 并以 `-j 2` 重编译通过）。
- 计数更新：有旧证据待复验 9、已实现待补验收 4、部分实现 11、未实现 1、实验 3。
## W74-09 术语本场选择（2026-12-17 本轮）

- 新增迁移 `009-term-choices.sql`（`term_choices(meeting_id,key,target,created_at)`，schema 9）；`glossary::choices/set_choice/apply_to_text_with_choices`；`text.review` 的 reject 不再写共享词库，改存本场 choice；`proof_doc_tx` 与 `apply_confirmed_terms_to_document` 读 choices，抑制本场规则/待确认；toast 与 tooltip 改为“仅本场，不写入共享术语库”。
- 新测试 `keep_original_is_local_to_one_meeting_and_does_not_leak_to_another`：A 场 reject 后重证 quiet，B 场同词仍出现待确认，共享 terms 不增；旧 reject 测试改成本场 choice 期望。
- 结果：`text_review` **17 passed**；工作区 **198 passed / 34 ignored**；前端 `tsc`/build、**115 passed / 14 skipped**。
- 与 Mac 74 对齐：`RecorderApp.confirmTranscriptTerm` 以 `remember: original != standard` 决定是否写共享词库——accept/manual 写共享词库、reject 仅本场；当前 Windows 即此语义。尚未做：从逐字稿自动学别名、完整 UI 走查；“读旧稿自动归一”仍缺。
## 75 候选边界

- 75-delta 只有 4 个文件差异；核心在 `TranscriptEcho.swift`（约 450 行 diff）：`EventProof/proof`、`safeReturn`、`matchingThirds`、`selfSupported`、`checkOverlap`、`corroborated/returnPath/scanPhrases`、`shorter` 回退等。
- `SpeechReview.swift` 只加 `checkOverlap` 字段；`UISpeakerReview.swift` 只加提示“主句相似。请分别回听，两轨有不同内容或插话时保留两条。”；`Info.plist` 版本 75。
- 这些是**实验项，不默认并入正式版**；需要独立开关、63 对/45 点/新会的人工复听与误折叠指标后才能评估。
- 63 对旧 A/B/C/D 分类只是待复听线索；原记录中“AI 听辨/已听取”的表述已撤回，**不能**作为真人真值、24 对可折叠或 75 改进率依据。

## 实施顺序（先做可独立测试的切片）

1. **S1 数据与只读显示**（不改 66 自动隐藏决定）：`EchoExcerpt`/`pairedIndex`/`sharedEdge`/`echoReviewed` 契约与持久化，UTF-16 与稳定 id；`compactEcho`/`readingText`；`validateEchoExcerpts`；三套 segment loader 同步。建议迁移 `008`，同步 `user_version` 断言。
2. **S2 复核状态机**：`resolveTracks`（fold/keep/keepMic）、`echoReviewed` 重跑保留、恢复时清 excerpt/反向 `pairedIndex`，新增 `echoPairs/echoResolve` 与“双轨复核”入口。
3. **S3 插话保护**：`exclusiveMic`、残差/独立峰值、`sharedEdge` 收紧；用真实夹具重标定 66 期望。
4. **S4 词时间与 `sharedEdge`**：只对带 Qwen 逐词时间的新稿切句；无词时间绝不按字数臆造切点。
5. **S5 `repeatedSpeech` / `compressSharedWords` / `excerpt`**：74 `reviewPairs/reviewDelay`、局部折叠。
6. **S6 `SpeechReview`**：单句纠错/批量复核/撤销，独立于回声切片。

另起并行线：W74-08/09/10 术语本场范围与 A2B 规则 → W74-11 声纹状态机 → W74-12 同人建议。75 候选只在上述 74 路径稳定、且取得人工标注后再评估。

## 参考与证据入口

- 输入交接：`D:\R\ShengjiHandoff\Shengji-Handoff`（`00-先读我.md`、`03-Windows移植与验收.md`、`04-Windows增量验收矩阵.csv`）
- Mac 74 正式源码：`D:\R\ShengjiHandoff\Shengji-Handoff\mac-reference\74\Source`
- 75 候选：`...\75-delta\Source`；差异：`D:\shengji-win\progress\handoff-74-75\`
- 静态验收报告：`D:\R\ShengjiAudit\声迹本机验收报告.md`
- 逐条盘点：`progress\WINDOWS-74-MATRIX.csv`（28 行，10 列）
- 移植设计：`progress\handoff-74-75\ECHO74-PORT-PLAN.md`
- 旧 59–66 矩阵：`progress\ACCEPTANCE-MATRIX.md`（146 项，保留原结论）
- 当前构建/发布：`progress\FINAL-BUILD.md`（`.3`，2026-12-16 22:29）












- W74-17 局部显示 UI：`Sentence` 改用 `segmentReadingText`；有 compact excerpt 时显示“展开原句”和“回听另一轨”按钮（分别调用 restore 与播放 source 行，不触发本句回听）；`Sentence.test` 6 passed，前端 116 passed / 14 skipped。生成/校验数据仍待 Qwen 词时间流水线。

## Qwen 词时间 → EchoExcerpt 首切片（2026-12-17 本轮）

- `echo.rs`：`track_qwen_words` 读 `Qwen原始转写/{microphone,meeting}.json` 的 `transcripts[].sentences[].words[]`；`tokens_for` 校验词时间在段内/单调/拼接等于 raw；`excerpt_for_pair` 找前缀或后缀的逐词可证共同片段（对齐 ≤0.11s、literal 唯一、留 ≥1/3 上下文、UTF-16 偏移）；`compress_shared_words` 在 dedupe 末尾运行（要求 samePassage、对齐 ±0.32s、energy≥0.71、peak≥0.25、`exclusiveMic`、无并发重叠行），只给可见会议行加 `echoExcerpt`，不改 flags/PCM。
- 新稿 INSERT 持久化新 echo 字段；`transcript.echo restore` 现在允许只有 excerpt 的行（无需 duplicate/possible）展开并清 excerpt。
- 验证：内部单测 7 passed（含合成 Qwen 词时间 + 夹具 PCM 端到端，得到 `original=mic index,start=0,end=11,sourceTimeMs=12240`，`reading_text` 为 `…接着…`）；`echo_fixture` 19 passed；`text_review` 18 passed；工作区 **202 passed / 34 ignored**；前端 **116 passed / 14 skipped**。
- 限制：未移植 74 `localSupport` 谱掩码（以 `exclusiveMic` 强门替代）、`consensus`；`sharedEdge`、`repeatedSpeech`、`reviewDelay` 组合与 75 的 EventProof/safeReturn/matchingThirds 未并入；当前切片比 Mac 74 更保守/简化，不能称完整 W74-15 验收。`.4` 安装包尚未包含本轮 excerpt/readingText UI 改动。


## 升级前备份（W74-25 部分，2026-12-17 本轮）

- `Store::open` 在旧 schema 迁移前 `VACUUM INTO Backups/pre-migrate-v{old}-{ms}.sqlite`；失败阻止迁移。v3 测试库备份 409,600 B，`user_version=3`、含旧会议 `legacy-meeting`；迁移后 v9。手动回滚步骤见 `progress/BACKUP-ROLLBACK.md`；无应用内恢复入口，完整升级/回滚/干净机仍未验收。

- 右侧菜单收起态（2026-12-17 20:50，用户反馈）：不再显示整条悬浮菜单，三个按钮改为右上角独立悬浮圆角按钮（38px，白底+阴影）；展开后仍进入检查器顶部。QA 实测 rail x=1172,y=8,w=44,h=130、背景透明；按钮 `inspector-toggle/archive-button/more-menu` 各自白底，坐标 y=8/54/100。截图 `fixes/right-floating-buttons.png`；`r43-app.log`。

- 右侧按钮改为**横向展示**（2026-12-17 20:56，用户反馈）：rail 变为 x=1086,y=8,w=130,h=38 的透明横向容器；三按钮 x=1086/1132/1178 同一行 y=8（38px，白底+阴影），仍在右上角；无整条菜单背景。截图 `fixes/right-floating-horizontal.png`；`r44-app.log`。

- 右侧按钮合并（2026-12-17 21:00，用户反馈）：收起态只保留右上角 34px 悬浮“…”按钮（x=1182,y=8）；点开在下方显示 116×44 浮层，内含 32px 的 inspector-toggle/archive-button/more-menu 三按钮；点 inspector 后浮层关闭并打开检查器，收起检查器后回到单按钮；Escape 关闭浮层。截图 `fixes/right-single-popover.png`；`r45-app.log`。当前 `.5` 构建包含此最终版。

- 右侧按钮最终交互（2026-12-17 21:14，用户反馈“直接展示三个按钮的悬浮按钮菜单”）：撤销“…”触发器/二级浮层，收起态直接显示一个 104×40 紧凑悬浮胶囊（白底/细边/阴影），内含 30px 的 inspector-toggle/archive-button/more-menu 三按钮，右上角 x=1112,y=8；不再需要二次点击。QA r46 实测三按钮在同一容器内直接可见；截图 `fixes/right-direct-menu.png`；`r46-app.log`。`.6` 构建包含此最终形态。

## 旧稿读取时自动归一（W74-08 部分，2026-12-17 本轮）

- `meeting.open` 改为事务，打开活动文档时调用 `refresh_glossary_display`：按当前共享词库 + 本场 `term_choices` 从 raw 重算 `glossary_text`；只更新派生显示层，不改 raw/speaker/echo flags/archive，不 bump revision，不新建 pending review；manual/amount 行保持不变（限制）。
- 测试 `meeting_open_refreshes_old_display_from_current_terms_without_proof`：旧稿 `暖白板今天讨论` → 打开后显示 `暖白色板今天讨论`，raw 不变、revision=1、无 pending；工作区 **203 passed / 34 ignored**。未进入 `.6` 安装包；需下次重建。

## repeatedSpeech(forReview) 复核候选与测试（2026-12-17 本轮）

- `review_pairs` 在原有 samePassage/reviewDelay 之外，接入 Qwen 逐词时间复核路径：本地句≥10 词、2–24s、远程同文同时长±0.25s、对齐 peak≥0.32/energy≥0.78、时延 0.24–1.5s、起始/结束对齐≤0.2s、逐词时间误差 90 分位≤0.08s/最大≤0.18s；只产生 `TrackReview` 候选，不改 flags、不自动折叠。自动折叠仍需 `bidirectionalSupport`/`noIndependentPeaks` + 近邻佐证。
- 测试 `repeated_speech_for_review_uses_qwen_ticks_even_when_speakers_differ` 通过（confirmed 不同说话人让 samePassage 路径不成立，Qwen ticks 仍出候选）；工作区 **204 passed / 34 ignored**。`.6` 安装包不含这两轮的 read refresh / 该测试对应的完整源状态（`.6` 已含 repeatedSpeech 候选代码，但未含 read refresh）；待下次重建。

- W74-08 补充边界：read-refresh 测试新增 manual 行场景——manual 显示保持原样、manual/raw 均不被改写；无 pending review。
- 矩阵状态校正：W74-10 标为“已实现待补验收”（撤销→归档 pending 已补并回归，真实归档全文待 74 实机复验）；W74-25 增记用户库真实 v7→9 与 pre-migrate-v7 备份。

## 2026-12-17 21:55 快照（作业状态）

- 最新发布/已安装：`.7`（`v1.0.0-windows.7`，286,978,915 B，SHA-256 `80b540ca…0dd8`，安装于 `D:\Program Files (x86)\shengji\声迹`，pid 42696）。
- 测试：工作区 **204 passed / 34 ignored**（`-j 2`）；前端 **116 passed / 14 skipped**；`tsc` 通过。
- 矩阵 28 行：有旧证据需按 74 复验 9；已实现待补 74 验收 5（W74-05/07/10/18/19）；部分实现 10（W74-08/09/11/13/14/15/16/17/23/25）；未实现 1（W74-12）；W75 三项为实验项、不纳入正式。
- 主要剩余缺口（不得写成完成）：W74-12 同人复核；W74-11 声纹 automatic/suggested 与 verifiedSamples；W74-13 SpeechReview/单句纠错；W74-15/17 localSupport/consensus、sharedEdge 生成、自动 repeatedSpeech、keepMic 完整方向；W74-08 旧稿 manual/amount 与自动学别名；W74-25 应用内回滚/干净机/签名；真实云、飞书、多屏、Toast 真实点击等外部验收。
- 已真机验证的 74 增量：r40/r41 双轨复核空态/候选行/保留两条/收起一行；r42 摘录 readingText/展开；r43–r46 右侧按钮形态（最终 r46 直显三按钮胶囊）；`.4/.5/.6/.7` 覆盖安装；用户库 v7→9 自动迁移与 pre-migrate-v7 备份保留；`.5/.6` 通知探针未重复（用户应用运行中，通知代码未改）。

- W74-08 读取路径补全：`transcript.select`（模型/历史切换）也改为事务并调用 `refresh_glossary_display`；新增 `transcript_select_refreshes_old_display_too`。`text_review` 20 passed；工作区 **205 passed / 34 ignored**。本轮未重建安装包（`.7` 不含 select 刷新，待下次）。

## bidirectionalSupport 移植（W74-14/15 部分，2026-12-17 本轮）

- `EchoAudio.bidirectional_support`：按 Mac 74 规则在对齐后比较双向 20ms 帧（≥100 帧；10 分位能量；无连续 3 帧 unmatched；全段 16-band support≥0.78 且每个 12 帧窗口≥0.75；先排除 mixedPlayback）。负延迟按 shift 交换两轨索引，修复了把 offset 直接转 usize 的溢出。
- 测试 `bidirectional_support_accepts_the_echo_fixture`：夹具在 -0.24s 接受、0.9s 拒绝。工作区 **206 passed / 34 ignored**。
- 尚未接入自动 repeatedSpeech 折叠：仍缺 `noIndependentPeaks`（窄带谱峰）与近邻佐证对；本轮未重建安装包（`.7` 不含 bidirectionalSupport 与 select 刷新）。

## noIndependentPeaks / isolatedPeaks 移植（W74-14/15 部分，2026-12-17 本轮）

- `isolated_peak_bands`：按 Mac 74 读取 48k PCM 每帧 1920B、每 3 采样求均值、960 点 Hann taper、1024 FFT、bin 5..160 共 156 bins、RMS 归一；`isolated_peaks` 在双向 3 帧邻域计算 6× 峰残差；`no_independent_peaks` 要求所有 residual <0.14。
- 测试 `no_independent_peaks_accepts_the_echo_fixture`：夹具 -0.24s 通过、0.9s 拒绝。工作区 **207 passed / 34 ignored**。
- 至此 strict repeatedSpeech 所需的 `bidirectionalSupport` 与 `noIndependentPeaks` 均有 Windows 实现与夹具测试；尚未接入自动折叠（仍需近邻佐证逻辑与主流程接线）。`.7` 不含本段改动。

## 自动 repeatedSpeech 接入（W74-15/17 部分，2026-12-17 本轮）

- `apply_repeated_speech_auto` 在主回声折叠后、`compress_shared_words` 前执行：仅对 Qwen 双轨逐词时间完全一致（≥10 词、2–24s、同文同时长±0.25s、对齐/逐词误差门槛）的本地先发/会议后返重复做候选；strict 需无并发重叠、energy≥0.85、peak≥0.35、`bidirectionalSupport`、`noIndependentPeaks`，且附近 2..120s 有 ≥2 个不同文本、同向、时延差≤0.16s 的近邻独立对齐。
- 通过后：earlier 行 `paired_index=later`（保留两轨回听目标）、possible=false；later 行 hidden=true、possible=true（可恢复）；confirmed/命名说话人、keep、pending review 或已有 paired 行跳过。
- 测试 `repeated_speech_auto_folds_three_strict_corroborated_pairs`：复制 3 段夹具为 84s、交换两轨模拟本地先发 +0.24s、三段不同文本；通过并断言 3 个 earlier pairedIndex 与 later hidden。工作区 **208 passed / 34 ignored**。
- 仍未完成：`localSupport`、`consensus`（片段摘录路径）、`sharedEdge` 生成、keepMic 完整方向；`.7` 安装包不含本轮及前两轮改动，待重建。

## repeatedSpeech 复核方向与可复核边界（2026-12-17 本轮）

- `review_pairs` 的 repeatedSpeech 分支补 `keepMic = delay > 0`、`samePassage` 与 `reviewable_tracks(...keepMic)` 校验；同 id 的旧 samePassage 候选被替换（保留方向）。测试 `repeated_speech_for_review_uses_qwen_ticks_and_respects_reviewable_tracks`：本地先发 +0.24s → keepMic=true；已确认不同说话人 → 候选为空。
- 目标单测通过；全量在 **桌面锁屏**（LogonUI/LockApp 存在）时 `mcp::tests::main_instance_recording_flow` 因“无法读取鼠标位置：拒绝访问 0x80070005”失败（环境，非本轮代码）；锁屏前全量 208 passed / 34 ignored，锁屏时 207 passed / 1 failed（同项）。`.8` 安装包不含本轮 keepMic 修复。

## Echo 摘录 consensus（W74-15 部分，2026-12-17 本轮）

- `compress_shared_words` 在生成边缘 `EchoExcerpt` 前加入 Mac 74 `consensus`：被测对不自投；需 ≥2 个 2–120s 内、different remote、同向、anchor 的近邻对，取前 7 个不同文本 lag 的 median/MAD，容差 `min(0.16,max(0.08,2.5×MAD))`，且至少 2 个邻近 lag 在容差内。anchor = exact words + energy≥0.80/peak≥0.32，或 ≥14 词 + energy≥0.86/peak≥0.37。
- 单对夹具不再产生摘录；`compress_shared_words_reads_qwen_words_and_sets_valid_excerpt` 改为 3 段复制夹具（-0.24s、逐词时间漂移前缀），3 个摘录均通过。`text_review` 20 passed；锁屏态排除 MCP 鼠标测试后 **207 passed / 34 ignored**（锁屏前 208）。
- 仍缺 `localSupport` 谱掩码（现以 exclusiveMic 强门替代）；`.9` 安装包不含 consensus；待下次重建。

## localSupport 帧掩码接入（W74-14/15/17 部分，2026-12-17 本轮）

- 按 Mac 74 `localSupport`：n≥80 帧；`mixedPlayback(strongDirectOnly)` 失败即无掩码；`isolatedPeaks` peak>0.085 拒绝 ±12 帧；clip 或 |volume diff−median|>1.9 拒绝 ±4；任意 12 帧归一化 band 相关 <0.61 拒绝 ±5；`excerpt_for_pair` 要求候选源帧区间 [a,b) 全为 true 且 b−a≥36 才可折叠。
- 测试：`local_support_accepts_the_echo_fixture` 通过；`compress_shared_words_reads_qwen_words_and_sets_valid_excerpt` 在真实 mask 下 3 个摘录通过；echo 内部 12 passed；锁屏态排除 MCP 鼠标测试后 **208 passed / 34 ignored**（锁屏前全量将为 209）。
- W74-15 剩余：Qwen 逐词 split/sharedEdge 生成；`compress_shared_words` 仍是 Windows 保守简化（samePassage 而非 compatible；exclusiveMic 强门保留）。`.9` 不含本轮 localSupport/consensus；待重建。

- 摘录守卫补齐：`compress_shared_words` 增加 `speakers` 与 `kept` 参数，跳过 confirmed/automatic 命名的说话人与 kept 行；测试在同一 3 对夹具上加固定说话人与 kept 断言（fixed→无摘录；移除一对后 consensus 不足→无摘录）。W74-14 矩阵改标“已实现待补74验收”；W74-15 仍为部分实现（缺 Qwen 逐词切句/sharedEdge，且没有真实 Qwen 会议回归）。`.10` 不含本轮 fixed/kept 守卫。

- 矩阵差异列校正（2026-12-17 22:55）：W74-14/15/16/17 的“Windows全缺/仅 resterd”已更新为当前实现与剩余缺口；快照计数：有旧证据 9、已实现待补验收 6（W74-05/07/10/14/18/19）、部分实现 9（W74-08/09/11/13/15/16/17/23/25）、未实现 1（W74-12）、W75 实验 3。最新安装 `.11`；锁屏期间无新 UI 采样。

## 声纹 automatic 分支（W74-11 部分，2026-12-17 本轮）

- `VoiceProfileSampleVector` 增 origin_id/start_frame/end_frame；`voice_verified_samples` 实现 Mac 74 verifiedSamples（同场同轨不重叠≥0.68 成对；跨场 straight/crossed≥0.76 → trusted）；`voice_automatic` 要求 ≥2 条 query 互相≥0.68、≥2 个 trusted 独立组（mean≥0.83、weakest≥0.76、lead≥0.13）；`voice_candidate_decisions` 计算 automatic，`apply_speaker_voice_decisions` 置 match=automatic 并将 name 设为 profile name（confirmed 仍 false）。
- 测试 `automatic_requires_two_verified_groups_and_consistent_queries` 通过（2 组 automatic；单 query/单 origin 拒绝；apply 改名）；`voice_candidate_unit_tests` 7 passed；全量 **211 passed / 34 ignored**。
- 仍缺 Mac 74 suggested 分支（0.54/0.50/0.13 + corroboratedHint/竞争组）与真实声纹/多设备验收；`.11` 安装包不含该 automatic 改动。

## 右侧按钮位置固定 + 录音库数量靠近（2026-12-18 用户反馈，`.13/.14/.15`）

- `.13`：收起态右侧菜单从布局列改为绝对定位覆盖（`position:absolute; top:8px; right:8px`），不再产生空白竖条；`.detail-scroll` 右缘与内容区右缘一致（r55：root/shell/detail-scroll right 均 1216；rail 1104..1208；截图 `fixes/right-rail-overlay.png`）。
- `.14`：三按钮不再放在检查器头部；按钮组始终渲染为会议根容器的右上角绝对定位胶囊。收起与展开实测胶囊 rect 均 `x=1104,y=16,w=104,h=40`，三按钮 `x=1109/1141/1173,y=21` 完全一致；检查器顶部留 48px 空白头（r56：`fixes/right-buttons-fixed-open.png`、`right-buttons-fixed-closed.png`；`r56-app.log`）。
- `.15`：移除 `.library-count` 的 `margin-left:auto`；“录音库 4 条”紧邻（label 右 89.5、count x 95.5、unit x 108.4）；右侧导入/设置不动（r57：`fixes/library-count-near-label.png`；`r57-app.log`）。
- 以上为前端/UI 实测；后端全量 211 passed / 34 ignored（桌面恢复后），前端 117 passed / 14 skipped。

## 2026-12-18 00:35 最终快照（本轮）

- 最新发布/已安装：`.15`（`v1.0.0-windows.15`，安装包 286,930,523 B，SHA-256 `c4d25da8…2483`；安装于 `D:\Program Files (x86)\shengji\声迹`，pid 36904）。
- 测试：后端 **211 passed / 34 ignored**（桌面恢复后全量）；前端 **117 passed / 14 skipped**。
- W74 矩阵：有旧证据需按 74 复验 9；已实现待补 74 验收 6（W74-05/07/10/14/18/19）；部分实现 9（W74-08/09/11/13/15/16/17/23/25）；未实现 1（W74-12）；W75 三项为实验项。
- 已实现并测试的 74 增量：echo 数据层/状态机、exclusiveMic/插话保护、bidirectionalSupport/noIndependentPeaks/localSupport/consensus/compatible、Qwen 词时间摘录与 readingText、自动/复核 repeatedSpeech+keepMic、pairedIndex 回听、术语本场 choices/A2B 码、旧稿读取归一、迁移前备份、声纹 automatic 分支。
- 仍缺/未验收：声纹 suggested；Qwen 逐词切句/sharedEdge；SpeechReview；W74-12；W74-08 自动学别名；W74-25 应用内回滚/干净机/签名；真实云/飞书/多屏/Toast 点击/15s 声纹录入；真实 Qwen 会议回归。
- 用户反馈 UI 已实测：右侧三按钮收起/展开位置固定（x=1104,y=16,w=104,h=40）；收起态无空白栏、滚动条最右；录音库计数紧邻标签；本机运行 `.15`。

- W74-24 复核（2026-12-18）：对照 Mac 74 `MeetingMCPActions.transcriptRow`，Windows `get_meeting_transcript` 字段一致；新增 `transcript_raw_includes_hidden_echo_rows_74`（默认 total 7、raw=true total 8）。矩阵 W74-24 改标“已实现待补74验收”。全量 **212 passed / 34 ignored**。矩阵快照：有旧证据 8、已实现待补验收 7（05/07/10/14/18/19/24）、部分实现 9、未实现 1、W75 实验 3。
