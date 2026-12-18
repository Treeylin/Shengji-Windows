# Windows 版 Mac 74 对齐 · 交接快照（2026-12-18 00:35）

## 结论

当前 Windows 版已把 74 的**回声/插话保护/局部折叠/双轨复核/术语本场范围/读取归一/迁移备份/部分声纹自动匹配**做了窗口内最大增量；**不是完整 74 验收**，不得把 `.15` 或矩阵中“已实现待补 74 验收”写成 74 已验收。W75 三项实验未并入正式。

## 机器状态

- 最新安装：`D:\Program Files (x86)\shengji\声迹`（`.15`，运行中进程 36904）。
- 最新 Release：`v1.0.0-windows.15` — https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.15
  - 安装包 286,930,523 B，SHA-256 `c4d25da8cc1da6481a680ce9c0b93a3e6926d6b73ab19eabd9af609afd752483`。
- 用户数据：`C:\Users\Lin Jia\AppData\Local\Shengji\Database\shengji.db`（schema 9）；首次真实升级 v7→9 前备份 `Backups/pre-migrate-v7-1797513058464.sqlite`。用户应用运行中时不要随意杀；安装前确认无进行中录音。
- 桌面解锁时：后端全量 **212 passed / 34 ignored**；前端 **117 passed / 14 skipped**。锁屏时 `mcp::tests::main_instance_recording_flow` 会因系统拒绝鼠标位置（0x80070005）失败，属环境；排除后为 209/208 等（随新增测试变化）。

## 已实现（有测试/证据）

### 回声链（W74-14 已实现待补验收；W74-15/17 部分）

- 数据层：`EchoExcerpt`（UTF-16）、`pairedIndex`、`sharedEdge`、`echoReviewed`；迁移 008/009；稳定 id loader 校验；`readingText`/`compactEcho`。
- `exclusiveMic`、`sharedEnvelope`、`mixedPlayback`、`residualSpeech` 插话保护。
- `bidirectionalSupport`、`isolatedPeaks`/`noIndependentPeaks`、`localSupport`（FFT1024、156 bins、帧安全掩码）。
- `compressSharedWords`：`compatible` 小编辑门槛、anchor、`consensus`（median/MAD）、localSupport 源帧区间、fixed/kept 守卫；`EchoExcerpt` 生成；`text.range`/new INSERT 持久化。
- `repeatedSpeech`：自动折叠（strict + ≥2 近邻同向佐证；earlier.pairedIndex/later hidden）与 `forReview` 复核候选（keepMic=delay>0；samePassage + reviewableTracks）。
- `transcript.echoPairs`/`transcript.echoResolve`；r40/r41 双轨复核弹窗空态、候选行、保留两条、收起一行已实点；r42 `readingText`/展开原句已实点；Sentence 支持 `pairedIndex` “回听另一轨”。
- 测试：echo 内部 13 passed；text_review 20 passed；带 3 段复制夹具（auto repeated、摘录 consensus、fixed/kept、localSupport）。

### 术语/归档/读取/备份

- W74-09：`term_choices` 本场选择、reject 仅本场、accept/manual 写共享词库；A2B 码；proof 读 choices。
- W74-10：替换撤销→归档 pending 已修；矩阵改“已实现待补验收”。
- W74-08：`meeting.open` + `transcript.select` 读取时 refresh `glossary_text`（raw/manual/echo/archive 不动、不 bump revision、不建 pending）；manual 行保持原样。
- W74-25：旧 schema 迁移前 `VACUUM INTO Backups/pre-migrate-v{old}-{ms}.sqlite`；真实用户库 v7→9 已验证；无应用内恢复入口。
- W74-19 首用向导 priorUse；W74-23 视觉未启用/失败提示。

### 声纹 W74-11（部分）

- 保留 automatic 分支（新）：`VoiceProfileSampleVector` 增 origin/frames；verifiedSamples（同场同轨不重叠≥0.68 成对；跨场 straight/crossed≥0.76）；≥2 query 互相≥0.68；≥2 trusted 独立组（mean≥0.83、weakest≥0.76、lead≥0.13）；`match=automatic`、改名、不置 confirmed。
- **仍缺** Mac 74 suggested 分支（0.54/0.50/0.13 + corroboratedHint/竞争组）；真实声纹/多设备未验收。

### 用户反馈 UI（r55–r57 + `.13/.14/.15`）

- 右侧收起态三按钮胶囊绝对定位覆盖、不占布局列、无空白竖条；正文滚动条最右。
- 三按钮收起/展开位置固定（胶囊 x=1104,y=16,w=104,h=40；三按钮 x=1109/1141/1173,y=21）。
- “录音库 4 条”计数紧邻标签；`library-count` 不再 margin-left:auto。

## 矩阵（28 行，`progress/WINDOWS-74-MATRIX.csv`）

- 有旧证据需按 74 复验 8：W74-01/02/03/04/06/20/21/22。
- 已实现待补 74 验收 7：W74-05/07/10/14/18/19/24（W74-24 	ranscript_raw_includes_hidden_echo_rows_74 已通过）。
- 部分实现 9：W74-08/09/11/13/15/16/17/23/25。
- 未实现 1：W74-12。
- W75-01/02/03 实验项，不纳入正式。

## 明确未完成 / 不能宣称

1. **W74-15**：Qwen 逐词切句 / `sharedEdge` 生成未做；Qwen 真实会议全链路回归未做；摘录/自动 repeated 目前为合成夹具单测。
2. **W74-11**：suggested 分支；真实说话人/多设备；UI 自动匹配验收。
3. **W74-13**：SpeechReview 单句纠错/TurnCorrection/protectsReview 的 rejectedVoices 部分未做。
4. **W74-12**：SpeakerReviewEngine same-speaker VoicePair 聚类/批量合并/撤销未做。
5. **W74-08**：自动学别名（GlossaryAliasLearning.relations/learnAliases）、旧稿 Qwen 金额归一未做；manual/amount 读取归一保持现状。
6. **W74-25**：应用内备份恢复/回滚、干净 VM、标准用户、签名/自动更新未做/未验。
7. **外部验收**：真实百炼/DeepSeek 云、真实飞书/FireRed、多屏高 DPI、Toast 真实点击、15 秒声纹成功录入、真实用户库上完整归档流程未验收。
8. **W75**：EventProof/safeReturn/matchingThirds 等 75 候选未并入。

## 继续工作入口

- 工程：`D:\shengji-win`；主要文件 `crates/engine/src/echo.rs`、`crates/engine/src/ops_text.rs`、`crates/engine/src/ops_voice.rs`、`crates/engine/src/ops.rs`、`crates/domain/src/types.rs`、`apps/desktop/src/components/meeting/MeetingPage.tsx`、`Sentence.tsx`、`styles/meeting.css`、`styles/shell.css`。
- 构建/测试：`scripts\cargo.cmd test --workspace -j 2`（**必须 -j 2**，默认并行曾触发页面文件 mmap 错误）；`scripts\pnpm.cmd test --run` / `build`；`scripts\tauri.cmd build --bundles nsis`（约 8–10 分钟）。
- 发布：`release-upload-windows-1.0.0`；`SHA256SUMS.txt`、`FINAL-BUILD.md`、`STATUS.md`、`evidence/README.md` 同步；`.15` 当时 GitHub 首次 500，draft 补传资产后 `gh release edit --draft=false` 成功，可参考。
- QA：`target\debug\shengji.exe --test-library <rXX-ui> --resources resources`，独立 `WEBVIEW2_USER_DATA_FOLDER`/`LOCALAPPDATA`，CDP 9223；r42 合成摘录库、r40/r41 双轨复核库、r55–r57 UI 验证日志在 `progress/evidence`。
- 安装：用户明确要求覆盖原路径时，先确认无 active 录音，关闭旧 shengji，再 `installer /S /D=D:\Program Files (x86)\shengji\声迹`；校验安装后 exe hash 与数据/备份。
