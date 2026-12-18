# 声迹 Windows 版进度状态

最终快照：2026-12-16 22:45（Asia/Shanghai，交互/UI 修复轮）。逐条结论见 `progress/ACCEPTANCE-MATRIX.md`，证据索引与复现命令见 `progress/evidence/README.md`，最终产物哈希/安装验收见 `progress/FINAL-BUILD.md`，关键取舍见 `progress/DECISIONS.md`，V1.1 暂缓见 `progress/V1.1-BACKLOG.md`。

> **2026-12-17 基线更新（新交接包）：** 正式对齐基准改为 **Mac 1.0.0 构建 74**；构建 75 只作候选实验。交接包已在 `D:\R\ShengjiHandoff\Shengji-Handoff` 验包 PASS（仅资料/源码/夹具，不代表 Windows 应用验收）；当前工程基线测试 180 passed / 34 ignored、前端 113 passed / 14 skipped。新的 28 行增量矩阵见 `progress\WINDOWS-74-MATRIX.csv`，盘点结论见 `progress\WINDOWS-74-ALIGNMENT.md`，移植设计见 `progress\handoff-74-75\ECHO74-PORT-PLAN.md`。**W74 盘点（2026-12-17 22:55 快照）：有旧证据需按74复验 9、已实现待补验收 6（W74-05/07/10/14/18/19）、部分实现 9（W74-08/09/11/13/15/16/17/23/25）、未实现 1（W74-12）；W75 三项为实验项，不纳入正式。当前 74 增量未验收**；旧 146 项仍是 59–66 口径。最优先缺口是 67 术语本场范围、68–70 声纹状态机、71–72 单句/批量复核、72–74 双轨插话保护与 EchoExcerpt 局部折叠。2026-12-17 已先补 W74-19：旧库有会议历史但 guide=false 时不再误弹首用向导，仍消费标记（`guide_guard` 2 测试通过）；Mac 的“已保存纪要配置”信号尚未映射。另补 W74-10：`text.undo` 现在把归档置 pending（此前只有替换本身置 pending），新增回归测试通过。S1 数据层已落：EchoExcerpt/echoReviewed/pairedIndex/sharedEdge 类型、迁移 008（schema 8）、稳定 id→索引 loader、TS readingText；尚无逐词切分/EchoExcerpt 生成与复核 UI。S2 状态机部分已落：74 开跑清 excerpt/paired、echoReviewed 保留、restored 远端保护、恢复清 excerpt/反向 paired、dedupe 重跑持久化新列。S2 增加 load_segments 的 excerpt 校验（literal/sourceTime/保护字段）与 74 开跑清理/重跑持久化；W74-08 已补 A2B 码规则（D to V / D 2 V → D2V），`text_review` 15 passed。W74-14 已补 74 exclusiveMic（sharedEnvelope/mixedPlayback/residualSpeech）并加本地叠加能量反例；`echo_fixture` 18 passed。W74-15 已补 samePassage/reviewDelay/reviewPairs 与只读 transcript.echoPairs API；并补 transcript.echoResolve（fold/keep）与 Inspector“双轨复核…”对话框（回听两轨/保留两条/收起一行）。`echo_fixture` 19、`text_review` 16 passed；工作区 196 passed / 34 ignored、前端 115 passed / 14 skipped。UI 尚未 QA 手工走查。W74-19 已补“已保存 summary 配置” priorUse；W74-23 已补“未启用/画面分析失败”显式提示。W74-09 已补 term_choices 本场选择：reject 仅本场（Mac remember=false），accept/manual 仍按 Mac remember=true 写共享词库；proof 读 choices；A 场保留原文不扩大到 B 场；`text_review` 17 passed。工作区 208 passed / 34 ignored、前端 116 passed / 14 skipped。

> **诚实声明：当前尚未达到完整发布验收；目标因外部条件已标记 blocked（2026-12-16 07:20）。** 146 项矩阵统计为 `已验证 139`、`已实现未实测 4`、`部分实现 1`、`未实现 1`、`不适用/受阻 1`。真实 UI、本机 ASR/分人/纪要/声纹/截图/OCR、播放/任务/复核、归档/导入/去重、MCP 离线与主实例桥接、前端诊断、原生 Toast 与安装/卸载已有实测；但真实百炼/DeepSeek 云服务与 HuggingFace 外网下载未验收（云转写/云端纪要/下载器的 `已验证` 仅指本机协议 mock/镜像端到端）、无真实飞书会议、Toast 真实点击/Action Center 未验证、15 秒本人声纹成功录入未达成（候选链路已实测；automatic/suggested/确认补样本未做）、无 MSVC/Windows SDK 与代码签名、无干净 VM 安装/升级/卸载验收、自动更新未实现。Mac 库级迁移（SYS-04）已按用户要求移入 V1.1（1.0.0 入口移除、后端保留）。解除条件：交互式桌面/音频设备、干净 VM、第二显示器、代码签名/MSVC、真实云/飞书/HuggingFace 凭据与许可、更新服务端点。

## 当前阶段

最终候选构建完成并复验：

- GitHub Release 最新版（2026-12-18 00:35）：`Treeylin/Shengji` 的 `v1.0.0-windows.15`（Mac 74 对齐增量版，Pre-release，仅安装包/校验单/第三方许可，未上传 Windows 源码）：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.15

- 安装包：`target\release\bundle\nsis\声迹_1.0.0_x64-setup.exe`（286,930,523 B / 273.64 MiB，2026-12-18 00:31，未签名，SHA-256 `c4d25da8…2483`）。
- Release：`target\release\shengji.exe`（21,450,240 B，构建目录 `0181b73d…9523`；实际安装到用户旧路径的 EXE 为 `fd122918…0c30a`，等大；差异来自 Tauri NSIS 封包后元数据补丁）。用户机已覆盖安装 `.15`（进程 36904），库 schema 9；最新 UI 修正：右侧三按钮固定位置、空栏消除、滚动条最右、录音库计数靠近标签。
- QA 调试版：`target\debug\shengji.exe`（`--features qa`，484,568,084 B，SHA-256 `6795fcfe…f8bb`）。
- 前端：`apps\desktop\dist`（`index-BhuNBiHo.js` 530,057 B、`index-drKBbucB.css` 143,376 B；18 测试文件，113 passed / 14 skipped；迁移 14 例 V1.1 暂缓）。
- 00:25 补记：AI-12 升 `已验证`（`minutes.multiRead` + MCP 跨会两工具行为/真实本机 Qwen；无独立前端入口）；REC-01 升 `已验证`（真实主屏预检 2880×1800 + QA 首屏）；SPK-10 真实 15 秒录入尝试失败但验证失败文案/不留半成品，成功录入仍未达成；细项见 `multi-read-qa.log`、`preflight-ui-probe.log`、`voice-enroll-probe.log`。
- 01:20 补记：JOB-02 补齐 dedupe_key/v5/全局单飞/运行中让路/真实桌面录音 gating，升 `已验证`（进程/IO 优先级、真实子进程 2s 杀进程、终态复用旧 Job 未做）；PLAY-04 时间轴三项、SET-02 tooltip 升 `已验证`；当前 140 已验证 / 4 已实现未实测 / 1 部分实现 / 1 未实现。
- 00:50 补记：SPK-08 接入保守 candidate（初转写+重新分人；0.66/0.60/0.06、轨罚、同场排除、唯一性、维度兼容），6 纯函数 + 5 真实模型 ignored 通过，升 `已验证`（automatic/suggested/确认补样本未做）；当前 140 已验证 / 4 已实现未实测 / 1 部分实现 / 1 未实现。
- 00:40 补记：BOOT-04 二次启动单例、BOOT-02 向导重看/跳过退出、SET-04 权限页真实检查/截图测试、SET-05 热键模态真实改键、LIB-12 更多菜单打开会议目录（Explorer）均升 `已验证`；真实 UI 截图 24 张、fixture 37 张；当前 140 已验证 / 4 已实现未实测 / 1 部分实现 / 1 未实现。
- 最终安装包已完成：正常安装（无 `/NS`，创建 Start Menu/Desktop 快捷方式与 AUMID `com.shengji.windows`）→ 启动 → 触发完成/失败两条原生 Toast → 路由验证 → 静默卸载清理；以及 `/S /NS /D=...` 静默安装、安装版 EXE 哈希核对与卸载。干净 VM/默认路径/升级覆盖/卸载保留用户库仍未验收。

## 已完成（有日志、测试或真实运行证据）

| 项目 | 证据 |
|---|---|
| 构建/安装 | GNU 工具链 + Tauri 2.13.1 + `tauri-plugin-notification` 2.8.1；最终 release+NSIS 06:00 产出；正常/静默安装、启动、通知、卸载均通过；未签名、无 MSVC/Windows SDK。 |
| 前端 | 18 个测试文件/127 用例通过；`tsc`/`vite build` 通过；设置「归档与集成」Mac 迁移（术语/Inbox/声纹/模板选项、自动重预检、同意门控、库级 only）与诊断入口；生产 JS 无 fixture 字符串；37 张 fixture UI 截图；24 张真实 UI 截图（含浅/深色、迁移预览/声纹/完成/库级 only、真实预检、向导重看、权限页、热键模态）。 |
| 真实 UI | 首页、逐字稿（缩略图）、AI 纪要、设置（通用/转写/归档）、资料库、HUD、向导、崩溃恢复、真实播放、197 秒录音保存+自动转写、HUD 截图/笔记/重点、`app.activate` 打开导入会议；最终 release 内嵌前端与设置页验证。 |
| MCP | `mcp_smoke.py` PASS（meeting 68 / glossary 1 / readonly 21 / statistics+T5+timeline+非法写）；`mcp_bridge_smoke.py` ALL PASS（3 L + 18 M 经真实桌面命名管道，真实 Recorder/Playback/Engine/声纹/任务）；`mcp_protocol_probe.py` 协议边界通过；F/O 写工具 3 个抽样通过；`--glossary-mcp` 提交仅入待审。 |
| 本机 AI/视觉 | 真实 SenseVoice+Speaker（8 段/2 人）；真实 FireRedASR2（8 段/2 人/5 段落，与金标相似度 1.000）；本机 Qwen3-VL 纪要/命名；真实 Windows OCR + Qwen 视觉；`vision.analyze` 本机与远端门控（禁图/仅 OCR/data URL）。 |
| 任务/回听/复核 | 真实 WASAPI 播放切轨/seek/巡听/单重点/补记；排队/运行中取消、失败重试、模型切换、上版恢复、回声恢复；真实剪贴板/回收站/Skill 导入；纪要引用重算/stale/误引审计；`minutes.multi` 2–30 场/无稿提示。修复 `jobs.retry` 完成态、`transcript.select/restore/echo`、纪要引用、`minutes.multi`、`skill.import`、`clipboard.copy`、vision prompt OCR 等既有 bug。 |
| 长会/任务 | `jobs_long_qa` 20 用例：75/120 分钟 900/1440 段/6–9 chunks/37 refs/32 tasks/5 findings；AI-03 取消/重试/检查点/提交竞态；AI-04 重新生成/历史/模板；AI-01 空稿拒绝；JOB-09 真实短会重分人；store v4 priority/enqueue_seq 与录音/导入/声纹登记 gating；retry 前 consent/模型/资产/音频/源/模板/目标校验。 |
| Mac 库级迁移 | `library_import` 7 + 真实 Tauri QA 迁移：术语 3/分类 3/Inbox 1 pending/模板 1 未激活/会议 1；库级 only 二次导入；DB 与主窗/Skill/资料库刷新核对；声纹按版本/维度/样本/consent 规则实现（注入维度测试；QA owner 无样本跳过）。 |
| 会话生命周期/主题 | 最终 release 实测关窗到托盘/重新打开、录音中退出 BUSY/cancel 不停录/保存后退出；CDP 模拟深色/forced-colors/reduced-motion 样式；真实 OS 高对比/旁白/多屏未测。 |
| 通知 | release 正常安装后任务完成/失败两条原生 Toast 写入 WPN 数据库与 PushNotification 事件 3052，Toast XML 仅含 spec 标题/正文；QA/`--test-library` 抑制、`app.notify` 保留；`on_action` 注册、`extra.meetingId` 单测与同路由 `app.activate` 验证；卸载清理。 |
| 声纹/导入 | 真实 sherpa 嵌入 + Mac fixture：`voice.learn`（3 样本）/`voice.bind`/`voice.forget`；修复 clips 重叠判断；Mac 导入 15 用例、Python 迁移 UI/诊断测试、附件路径修复；真实 UI 缩略图。 |
| 归档/去重/模型 | archive 26、echo 16、import 15；archive.folder/sync、diagnostics 脱敏 zip、timeline/speaker/skill/glossary/minutes 操作；FireRed 本机镜像下载器（真实文件/哈希/续传/取消/重试）；真实 FireRed ASR。 |
| 云端 mock | `cloud_qwen_mock` 3 passed（10 请求、两轨、空轨回退、缓存、FAILED/未知状态）；远端 OpenAI 兼容纪要 mock；真实百炼/DeepSeek 未测。 |
| 测试回归 | `cargo test --workspace`（22:02）：shengji bin 4、domain 2、store 2、engine lib 22、archive 26、echo 16、import 15、ops_coverage 13、windows_flow 5、assets 合约 1 通过；真实 ignored：windows_flow 9/136.73s、ops_coverage 6/81.02s、cloud mock 3/17.12s、FireRed mock 2/166.70s；MCP smoke/bridge 再次 PASS。 |

## 未完成 / 阻塞

1. **真实云端**：无百炼/DeepSeek API Key；真实签名上传、时延、限流、超时/720 s 时钟、真实响应格式与计费未验收（仅本机协议 mock）。
2. **真实飞书与设备**：无飞书客户端；真实会议音源双轨、中途入会/离会再入、蓝牙/有线切换、磁盘满未测；托盘菜单/全局热键实际按键、HUD 绿勾/0.38 s 柔光/连拍、多屏/DPI、深色/辅助未测。
3. **通知点击**：锁屏未真实点击 Toast；`tauri-plugin-notification` 2.8.1 在 Action Center 点击不走 `on_action`，未做额外激活协议；仅完成/失败两对文案。
4. **声纹/导入**：15 秒本人声纹成功录入未达成（真实失败文案/不留半成品已验证）；声纹候选（candidate）已在初转写/重新分人实测（真实模型 avg=0.9375/1.0），automatic 自动改名/suggested/确认补样本/is_owner/source 证据链未做；跨会复核全链路未验收；Mac 库级 Glossary/Inbox/Voiceprints/模板导入已实现并通过 engine + 真实 QA 迁移流程，但真实模型正例声纹导入、原生选择器和已提交导入的库级撤销未验收；`text-edits` revision 未实机校准。
5. **部分实现**：`REC-13`（Toast 真实点击/Action Center/多文案）、`AI-11`（审计窗/跨窗 reconcile/checkpoint 表）、`JOB-06`（`NEEDS_CONFIRMATION` 生产端、`checkpoints` 表/完整快照）。
6. **其他 UI/功能**：`minutes.audit`、`minutes.multi`、`transcript.dedupe`、`vision.analyze` 前端入口未接；归档 UI、下载器 UI、跨会、findings 明细、部分回放拖动/切会草稿、多屏/真实 OS 高对比/旁白、托盘/热键实际按键未验收；`controls.csv` 1427 行仍 TODO。
7. **发布链路**：无 MSVC/Windows SDK、无代码签名；未在干净 VM/标准用户/中文名/空格路径验证默认安装路径、WebView2 缺失引导、升级/覆盖、卸载保留用户库/模型；自动更新 SYS-03 未实现；CSP 仍为 null。
8. **模型质量**：本机 Qwen3-VL 2B 生成的行动项/负责人/期限和截图解读仍需人工复核；FireRed 输出无标点。

## 验证命令

```powershell
# 引擎/工作区与真实设备用例
.\scripts\cargo.cmd test --workspace
.\scripts\cargo.cmd test -p shengji-engine --test windows_flow -- --ignored --test-threads=1 --skip assets_download_firered_verifies_hashes
.\scripts\cargo.cmd test -p shengji-engine --test ops_coverage -- --ignored --test-threads=1 --nocapture
.\scripts\cargo.cmd test -p shengji-engine --test cloud_qwen_mock -- --ignored --nocapture
.\scripts\cargo.cmd test -p shengji-engine --test assets_firered_mock -- --ignored --nocapture

# 前端
.\scripts\pnpm.cmd check; .\scripts\pnpm.cmd test; .\scripts\pnpm.cmd build

# MCP 与通知（需 QA 构建；桥接/通知探针会起停桌面实例）
.\scripts\cargo.cmd build -p shengji --features qa
python .\scripts\mcp_smoke.py .\target\debug\shengji.exe
python .\scripts\mcp_bridge_smoke.py
python .\scripts\notify_probe.py --mode qa
python .\scripts\notify_probe.py --mode release   # 需先构建最终安装包

# 发布构建
Set-Location apps\desktop; ..\..\scripts\tauri.cmd build --bundles nsis
```

## 诚实声明

- 本状态只反映 2026-12-15 22:15 的最终候选快照；所有“已验证”的范围与限制以 `progress/ACCEPTANCE-MATRIX.md` 各条证据列和 `progress/audit-notes.md` 为准。
- 云转写/云端纪要/下载器的“已验证”仅指本机 mock/镜像端到端；不代表真实百炼、DeepSeek 或 HuggingFace 公网验收。
- 真实 UI 通过 Tauri 调试/生产构建 + 真实 QA 库 + CDP/截图/DB/Windows 通知数据库验证；原生文件选择器、Toast 实际点击、托盘/热键、真实飞书与多屏仍未逐项验收。
- **当前不具备发布条件；完整发布验收尚未完成。** 仍需代码签名/MSVC 构建、干净机安装升级卸载、真实云端凭据与真实飞书环境。




## 2026-12-18 00:35 最终快照（本轮）

- 最新发布/已安装：`.15`（`v1.0.0-windows.15`，安装包 286,930,523 B，SHA-256 `c4d25da8…2483`；安装于 `D:\Program Files (x86)\shengji\声迹`，pid 36904）。
- 测试：后端 **212 passed / 34 ignored**（桌面恢复后全量）；前端 **117 passed / 14 skipped**。
- W74 矩阵：有旧证据需按 74 复验 8；已实现待补 74 验收 7（W74-05/07/10/14/18/19/24）；部分实现 9（W74-08/09/11/13/15/16/17/23/25）；未实现 1（W74-12）；W75 三项为实验项。
- 已实现并测试的 74 增量：echo 数据层/状态机、exclusiveMic/插话保护、bidirectionalSupport/noIndependentPeaks/localSupport/consensus/compatible、Qwen 词时间摘录与 readingText、自动/复核 repeatedSpeech+keepMic、pairedIndex 回听、术语本场 choices/A2B 码、旧稿读取归一、迁移前备份、声纹 automatic 分支。
- 仍缺/未验收：声纹 suggested；Qwen 逐词切句/sharedEdge；SpeechReview；W74-12；W74-08 自动学别名；W74-25 应用内回滚/干净机/签名；真实云/飞书/多屏/Toast 点击/15s 声纹录入；真实 Qwen 会议回归。
- 用户反馈 UI 已实测：右侧三按钮收起/展开位置固定（x=1104,y=16,w=104,h=40）；收起态无空白栏、滚动条最右；录音库计数紧邻标签；本机运行 `.15`。

- 2026-12-18 00:38 最终回归：桌面/用户应用运行中，后端全量 **211 passed / 34 ignored**；前端 **117 passed / 14 skipped**；安装版 exe `fd12291895a452197a2f6c11b4cdaa318b57a886c59dd708fa8b532d8e70c30a` 与 `.15` 一致（进程 36904）。

## 2026-12-18 最终回归（第 60 轮）

- 最新安装/发布仍为 `.15`（无产品代码变化；本轮新增 W74-24 测试）。后端 **212 passed / 34 ignored**（桌面、用户应用运行中）；前端 **117 passed / 14 skipped**；安装版 exe `fd122918…0c30a` 一致（进程 36904）。
- 矩阵最终：有旧证据 8；已实现待补 74 验收 7（05/07/10/14/18/19/24）；部分实现 9（08/09/11/13/15/16/17/23/25）；未实现 1（12）；W75 实验 3。**仍未完整 74 验收；目标保持 active。**
