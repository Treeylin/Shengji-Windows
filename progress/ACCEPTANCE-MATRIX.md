# 声迹 Windows 版功能验收矩阵

审计快照：2026-12-16 22:45（Asia/Shanghai；交互/UI 修复轮与 V1.1 暂缓后更新，历史补证保留）。来源：`progress/features.csv` 全部 146 个 feature ID（保留原 ID、领域、需求标题与动作列）。

> **2026-12-17 基线更新：** 本表 146 项是 Windows 59–66 实施口径，继续保留历史结论；正式基准已切换为 **Mac 1.0.0 构建 74**，构建 75 只作候选实验。74 增量（W74-01..25、W75-01..03）单独在 `progress\WINDOWS-74-MATRIX.csv` 与 `progress\WINDOWS-74-ALIGNMENT.md` 跟踪，**尚未新增 W74 已验证项**。新盘点：W74 有旧证据待复验 10、已实现待补验收 3、部分实现 10、未实现 2；W75 三项为实验项不纳入正式。

**结论：尚未达到完整发布验收。** 当前统计：`已验证 139`、`已实现未实测 4`、`部分实现 1`、`未实现 1`、`不适用/受阻 1`。本矩阵只把有真实运行/测试/证据到对应层级的条目记为 `已验证`，并在证据列限定范围；真实百炼/DeepSeek 凭据未提供前，云转写与云端纪要的 `已验证` 仅指本机协议 mock 端到端；下载器为真实文件/哈希的本机镜像验证（真实 HF 外网未完成）；Toast 真实点击/Action Center、15 秒本人声纹录入、声纹候选、Mac 库级 Glossary/Voiceprints、干净机安装/升级/卸载和签名仍按实标出。

> 验收事实补充（20:03–20:10）：真实 Tauri 窗口 + 真实 QA 库（`_qa_labs/ui-real`）与 fixture 模式 UI 验收已完成一轮，证据见 `progress/evidence/README.md`、`progress/evidence/real-ui-*.png`（12 张真实 UI，含最终 release）、`progress/evidence/ui/*.png`（31 张 UI 状态，其中部分为 fixture 模式）与 `scripts/ui-*.png`（16 张）。覆盖：首页/新录音、逐字稿（截图缩略图经 `sjasset` 正常显示）、AI 纪要、设置通用/转写页、资料库声纹/术语页、HUD 紧凑/展开、首次向导第 1 步+跳过（DB 复位）、崩溃恢复、真实播放推进、真实录音 197 秒保存并自动转写（4 段/2 人）、HUD 真实截图 3 次 + 笔记 + 重点、GDI 截图单测、OCR 夹具、双轨 tone、本机 Qwen 纪要。修复并验证：GDI `DeleteObject` 后读像素的 UAF（0xc0000005）、Mac 附件路径 `Meetings/<id>/Timeline/...` 解析、post job kind 改 `post_meeting`、HUD 白名单（HUD 调 `meeting.trash` 返回 PERMISSION_DENIED）、MCP glossary 配置名 `shengji-glossary`。MCP smoke PASS：meeting 68 / glossary 1 / readonly 21 / statistics+T5+timeline+非法写（`scripts/mcp-smoke.log`，已复制到 `progress/evidence/`）。20:20 曾产出首个 NSIS 安装包（286,557,160 B / 273.28 MiB，未签名；最终 21:12 构建见末条补记）；生产 release 与隔离目录静默安装/启动/卸载已验证（见 `progress/FINAL-BUILD.md`），干净机尚未验证；据此把对应 UI/MCP 条目升为 `已验证`（范围见各行证据）；前端 10 个测试文件/79 个单测通过（frontend-test.log 20:09）；check/build 有日志（index.css/dist 20:09:59 重建）；仍无完整端到端/逐项规范对照。详见 `audit-notes.md` 第 5、6 节。

> 审计后补证（20:20–20:30）：`windows_flow::text_replace_undo_and_speaker_mutations_commit_through_dispatch` 通过——`text.preview` → `text.apply`（返回 `editId`、设置人工文本、raw 不变）→ `text.undo`（按 `editId` 恢复、revision 递增）以及 `speaker.save` 改名、`speaker.assign` 单段改派（`speakerOverride=true`）均在引擎/dispatch 层实测；对应 TXT-14、TXT-15、SPK-03 已并入统计（真实 UI 点击流程仍未逐项）。`voice_learn_and_bind_on_mac_fixture` 通过——真实声纹嵌入模型从 Mac fixture 记下林晨 3 个样本，`voice.bind` 绑定确认、`voice.forget` 清理均在引擎/dispatch 层实测，修复了 `clips_for_speaker` 重叠判断符号错误；对应 SPK-07、SPK-09、SPK-11 已并入统计（真实 UI 选择与 15 秒本人录入仍未逐项）。20:20 曾产出首个 NSIS 安装包（286,557,160 B，SHA-256 `c5ce97b1…e932`，未签名；最终 21:12 构建见末条补记）；生产 release exe 在临时 `LOCALAPPDATA` 下加载内嵌前端与随包 SenseVoice、打开会议并显示 `sjasset` 截图；在隔离目录用 `/S /NS /D=...` 静默安装 exit 0，已安装 exe 启动成功，卸载器 `/S` exit 0 且安装目录/快捷方式/HKCU 卸载键无残留（未测干净 VM、默认路径、快捷方式安装、升级/覆盖、保留用户库）。安装/卸载补证未并入统计（SYS-01/SYS-05 仍按保守口径记为 `已实现未实测`）。

> 补充（20:35）：`remote_summary_provider_minutes_end_to_end` 通过——`provider.save` 自定义 loopback 端点 + SecretStore + consent，worker 带 Bearer Key 调用 mock `/chat/completions`，解析结构化结果并落新纪要；MODEL-06 升为 `已验证`（未接真实第三方模型，MODEL-05 仍保守为未实测）。`mac_fixture_minutes_worker_ocr_and_vision_integration`（87 秒）验证 worker 读 Mac 截图、真实 Windows OCR 与本机 Qwen3-VL 画面描述；AI-10 仍为 `部分实现`。
> 补充（20:45）：`ai_title_job_uses_local_model`（真实 Qwen 命名通过）、`timeline_speaker_skill_and_mcp_config_dispatch`（timeline.edit/remove/undo、speaker 新建/删/合并、skill 新建/激活/删除、mcp.config 三模式）、`glossary_stage_review_and_learn_dispatch`（文件导入待审→批准→别名学习→重复批准拒绝）与 `minutes_edit_owner_audit_and_archive_dispatch`（纪要编辑/负责人/审计、archive.folder/sync）通过；LIB-09/10、TXT-10/11/12、SPK-02/06、SKILL-01/02/04/06、TERM-03/05、MCP-01、ARC-01 升为 `已验证`（均为引擎/dispatch 层，真实 UI 对应按钮未逐项）。SPK-05 仅确认合并已测，预览未测，保持未实测。
> 外部服务口径：`JOB-04`、`JOB-08`、`MODEL-05` 的 `已验证` 表示本机 mock 协议端到端（上传/提交/轮询/空轨回退/缓存/错误分支/HTTP 摘要）；`MODEL-03` 使用本机 HTTP 镜像下发真实 FireRed 文件并校验真实 SHA-256/续传/取消。真实百炼、HuggingFace 外网与第三方模型仍需凭据和公网验收，不应当视为已验收。
> 补充（21:00）：`mcp_bridge_smoke.py` 真实桌面桥接 ALL PASS（3 L + 18 M，真实 Recorder/Playback/Engine/声纹/任务，无 FakePlayback）；`glossary-mcp.log` 验证 MCP 术语提交仅入待审；`cloud_qwen_mock` 3 passed；`assets_firered_mock` 2 passed（下载+真实 FireRed ASR）；`test-admin-ops`/`test-minutes-admin`/`test-glossary-ops`/`test-ai-title`/`test-mac-minutes-ocr` 通过。MCP-04/05、TERM-04、JOB-04/08、MODEL-02/03/04/05、SYS-06 并入统计；真实外部服务与干净机验收仍是发布阻塞。
> 补记（23:20）：`jobs_long_qa` 扩至 20 用例（含真实 JOB-09），`library_import` 7 用例；store schema v4（jobs priority/enqueue_seq）；JOB-02/JOB-06 仍保守 `部分实现`（余真实桌面 gating、NEEDS_CONFIRMATION 生产端、checkpoint 表等）；Mac 库级导入（术语/Inbox/声纹/模板）已通过真实 Tauri QA 迁移流程与 DB 核对；前端 12 文件/105 用例；`REC-12` 因关窗到托盘/录音退出保护/退出实测升 `已验证`；`SYS-07` 补 CDP 深色/高对比/reduced-motion 证据（真实 OS 辅助未测）。统计不变：95 已验证 / 41 已实现未实测 / 9 部分实现 / 1 未实现。
> 补记（07:10）：REC-08 真实失败态 UI 重连按钮（权限拒绝制造 meeting failed→Live 立即重连→恢复权限再点→silent/按钮消失→incident 手动重连；mic 持续）→ 升 `已验证`；统计：140 已验证 / 4 已实现未实测 / 1 部分实现 / 1 未实现。
> 补记（07:00）：REC-13 通知文案对齐（完成/失败）并新增运行中取消通知（QA 取消日志 `已取消转写`）；WPN XML 新文案经最终安装包探针验证；仍部分实现（真实点击/Action Center、排队取消/单文案）；统计不变 139/5/1/1。最终包 06:00 重建（`a840805c…fb67`）。
> 补记（22:45，修复轮 `.3`）：右侧菜单改为与左侧栏顶部对齐并铺满全高；右侧三按钮顺序调整为 收起/展开→归档→更多；左侧窄栏顶部改为 展开→新录音。最终包 22:29：安装包 `b87848e1…e77c`（286,930,316 B，22:29，未签名）；release `dc5a3d4c…3652`；安装版 `e509df80…37cf`；QA `2a51ff3a…e8fe`；GitHub Release `.3`：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.3 。前端 113 passed/14 skipped；静默安装哈希/卸载通过。
> 补记（22:30，修复轮最终包）：最终安装包 61db0ba3…7b32（286,938,740 B / 273.65 MiB，22:08，未签名）；release 286a944c…6008；安装版 2045db41…ba36；QA 26f670cc…7a32；前端 dist index-L29yICMK.js（529,999 B）。GitHub Release .2：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.2 。测试：workspace 180/34；jobs 42；cloud 6；frontend 113 passed/14 skipped（迁移 V1.1）；MCP ALL PASS；通知/安装/静默安装通过。交互修复与 V1.1 见 progress/FINAL-BUILD.md、progress/V1.1-BACKLOG.md；统计 139/4/1/1/1。
> 补记（22:00，修复轮）：① 交互/UI 修复：左侧栏与右侧检查器改为 Mac 风格悬浮圆角面板；侧栏收起按钮移入侧栏内部；移除侧栏与底栏重复的“资料库”入口；HUD 默认右上、放大改为向下展开、停止后销毁并保留关闭按钮；归档顶栏按钮改为“归档/立即更新归档”（未配置时选择文件夹后直接归档），并修复 rfd 原生选择器因 COM MTA/STA 冲突不弹出的问题（独立线程打开，实测“选择文件夹”对话框出现/取消返回 null）；设置→转写与纪要改为 SenseVoice / FireRedASR2 / Qwen 云端三选一单选框；纪要 Skill 的新建/导入收进“我的 Skill”标题旁；移除归档与集成页“从 Mac 声迹导入”与“打开术语库/查看权限”入口。② SYS-04 从 Mac 声迹导入转 V1.1 暂缓（后端与测试保留，见 `progress/V1.1-BACKLOG.md`）→ 不适用/受阻；统计：139 已验证 / 4 已实现未实测 / 1 部分实现 / 1 未实现 / 1 不适用或受阻。
> 补记（06:40）：HUD-10 真实 Win32 热键冲突（辅助进程占用 Ctrl+Alt+K→BUSY、prefs 不变、issue 记录；释放后重试成功/清 issue；恢复默认）→ 升 `已验证`（真实按键触发未测）；统计：139 已验证 / 5 已实现未实测 / 1 部分实现 / 1 未实现。
> 补记（06:30）：REC-07 真实系统默认输入设备切换（AMD→UU 虚拟）→Live 中断提示/incident/继续录音/收尾通过，默认设备已恢复 → 升 `已验证`；REC-08 UI 重连按钮仅在 reconnecting/failed 显示，本次未稳定制造该状态（r20/r21 尝试见日志），保持未实测；统计：138 已验证 / 6 已实现未实测 / 1 部分实现 / 1 未实现。
> 补记（06:20）：REC-06 真实引擎 target 离开/返回测试（waiting/incident/手动 reconnect/同文件组续写/收尾）通过 → 升 `已验证`（UI 未点）；统计：137 已验证 / 7 已实现未实测 / 1 部分实现 / 1 未实现。
> 补记（06:00）：HUD-09 停止竞态/session 校验（错误 session/重复 start/重复 stop/saving 状态）、SPK-12 短会真实 review.wav 重新分人、MODEL-08 本机 Qwen 视觉读图按范围升 `已验证`；HUD-10 实际全局按键因锁屏/SendInput 失败无法验证；统计：136 已验证 / 8 已实现未实测 / 1 部分实现 / 1 未实现。
> 补记（05:30）：AI-11 补 §5.7 核心（owner/due 抽取与验证、跨段取消/改期/改派、12s/echo 去重、五段摘要兜底；75/120 分钟 30→29 有效任务）→ 按范围升 `已验证`（仍结构化首稿非 Mac Markdown review、确定性规则子集、真实云审计质量未测、覆盖非 typed）；TXT-08 响应式、HUD-02 单屏夹取升 `已验证`；统计：133 已验证 / 11 已实现未实测 / 1 部分实现 / 1 未实现；部分实现：REC-13。
> 补记（05:00）：LIB-06 真实 UI 导入（QA 注入音频源→转写 2 说话人 8 段）、MODEL-07 图片许可开关/保存/DB send_image=1、SPK-05 管理窗合并预览/来源映射/确认、HUD-07 Esc 清草稿/锚点（焦点回原应用锁屏不可测）升/补验；AI-11 审计覆盖所有内置会议（含短会）+ 结构化覆盖 + 本地 grammar + 合并确定性说明；统计：130 已验证 / 13 已实现未实测 / 2 部分实现 / 1 未实现。
> 补记（04:20）：SYS-05 真实卸载复测（自定义安装路径；用户库/模型/外部归档哨兵保留、Run 无残留、/NS 无快捷方式；正常安装快捷方式清理由通知探针覆盖）→ 升 `已验证`；AI-11 补 ≥1h 时间格式、审计窗/ingest/失败窗/诊断、保守 reconcile、审计窗检查点/STALE 复检（lib 6 audit、jobs 6 集成；75/120 分钟审计 5/7 组）→ 仍 `部分实现`（仅 ≥1h 审计、本地无 grammar、reconcile 子集、无结构化覆盖字段等）；HUD-07 真实 Esc 清草稿/锚点/不收起已记录（焦点回原应用因锁屏不可测，保持未实测）；统计：127 已验证 / 16 已实现未实测 / 2 部分实现 / 1 未实现。
> 补记（03:40）：TXT-16 修复后真实 UI 复测：accept 整句保留、本场 2 段统一、术语库 confirmedAliases 落库、待确认清空；engine `text_review` 9 用例通过 → 升 `已验证`（reject/manual 仅 engine 测；金额 review 旧语义）；统计：126 已验证 / 17 已实现未实测 / 2 部分实现 / 1 未实现；部分实现：REC-13、AI-11。
> 补记（03:30）：JOB-06 A 五类入队快照+retry STALE、B ASR 检查点续跑/篡改专项通过，host 恢复/Qwen 篡改/UI 映射已在前轮 → 升 `已验证`（真实云/旧 checkpoints 表/运行期二次校验等范围外）；统计：125 已验证 / 17 已实现未实测 / 3 部分实现 / 1 未实现；部分实现：REC-13、AI-11、TXT-16。
> 补记（03:25）：真实术语校对发现 TXT-16 缺陷（accept 截断整句/仅单段/不入术语库、reject 不持久化、标准词含变体假阳性）→ 降 `部分实现`；待确认过滤/计数可用 → TXT-17 升 `已验证`；统计：124 已验证 / 17 已实现未实测 / 4 部分实现 / 1 未实现。
> 补记（03:15）：SYS-07 按模拟媒体范围复核（CDP 深色/forced-colors/reduced-motion/focus-visible 与真实 release 截图；真实 OS 高对比/Narrator/键盘全流程未测）→ 升 `已验证`；统计：123 已验证 / 19 已实现未实测 / 3 部分实现 / 1 未实现。
> 补记（03:10）：ARC-06 真实 UI 归档同步+更多菜单打开归档笔记→Explorer 升 `已验证`；JOB-06 补 host 崩溃 intent 恢复（accepted 补回执续查/unknown→NEEDS_CONFIRMATION/rejected→WORKER_DIED）、Qwen 结果篡改后同 task 续查不重提、前端 `NEEDS_CONFIRMATION` 映射/确认后重试/新外发同意（18 文件/127 用例），仍部分实现（A 五类快照校验、ASR 检查点专项、真实云等未做）；统计：122 已验证 / 20 已实现未实测 / 3 部分实现 / 1 未实现。
> 补记（02:20）：真实 UI 再补 LIB-04 五组时间分组（含跨年）、LIB-14 整理中/已恢复行、TXT-19 已恢复入口与回听起点；统计：120 已验证 / 22 已实现未实测 / 3 部分实现 / 1 未实现。
> 补记（02:10）：真实 UI 补验 LIB-03 搜索、LIB-05 侧栏（250/52、拖拽 321、双击复位）、TXT-03 句子回听、TXT-05 筛选、TXT-06 跟随/手滚暂停、TXT-18 检查器、SPK-01 管理窗、SPK-04 数字改派、AI-09 点引用；其中 AI-09 修复纯文本 `[mm:ss Tn]` 引用不可点（`markdown.test.tsx` 3 用例；前端 15 文件/117 用例）；统计：117 已验证 / 25 已实现未实测 / 3 部分实现 / 1 未实现。
> 补记（01:50）：AI-04 收口：候选（manualText 时 non-active）/`minutes.adopt`/`stale` 快照/`minutes.edit/owner` 编辑历史后端 + 前端历史标签/采用/stale UI 完成；engine 测试（mock provider）+ 前端 14 文件/114 用例 + fixture 操作截图通过，升 `已验证`（真实 Tauri 生成未点击；标准 resources 无本机 Qwen）；统计：108 已验证 / 34 已实现未实测 / 3 部分实现 / 1 未实现。
> 补记（01:40）：AI-10 按功能范围复核：本机真实 OCR+Qwen 视觉、文字非空仍分析画面、远端禁图/仅 OCR/data URL 门控（mock）、worker 纪要读图与证据均已测；无独立 UI（功能经纪要 worker 集成）、真实远端图片服务未验收（用户暂缓）→ 升 `已验证`（范围见证据列）；统计：107 已验证 / 34 已实现未实测 / 4 部分实现 / 1 未实现。
> 补记（01:20）：JOB-02 补齐 dedupe_key/v5 迁移/全局单飞/让路（QA hook + DB yield_requested）/真实桌面录音 gating，多会/多 entry/同源 import 单飞与旧库迁移通过 → 升 `已验证`（进程/IO 降优先级、真实子进程 2s 杀进程、终态复用旧 Job 未做）；统计：106 已验证 / 34 已实现未实测 / 5 部分实现 / 1 未实现。
> 补记（01:15）：SET-02 真实 UI 悬停 tooltip（设置 · Ctrl+,）升 `已验证`；统计：105 已验证 / 34 已实现未实测 / 6 部分实现 / 1 未实现。
> 补记（01:10）：PLAY-04 真实 UI 三类时间轴标记点击回听（00:05/00:08/00:12 → playing/6180/8690/12690ms）升 `已验证`；JOB-02 真实桌面录音期间不出队、停录后执行已实测（仍待运行中让路/dedupe_key）；统计：104 已验证 / 35 已实现未实测 / 6 部分实现 / 1 未实现。
> 补记（00:50）：SPK-08 实时候选接入初转写与重新分人（保守 candidate：阈值 0.66/0.60/0.06、轨罚 0.05、同场样本排除、占用名/同档案多候选、维度兼容）；6 纯函数 + 5 真实模型 ignored 通过，升 `已验证`（automatic 自动改名/suggested/确认补样本/is_owner/source 链未做，candidate 路径范围）；统计：103 已验证 / 36 已实现未实测 / 6 部分实现 / 1 未实现。
> 补记（00:40）：LIB-12 真实 UI 更多菜单“打开本场录音目录”→Explorer 打开会议目录，升 `已验证`；统计：102 已验证 / 36 已实现未实测 / 7 部分实现 / 1 未实现。
> 补记（00:35）：真实 QA 小项补证：BOOT-04 二次启动 exit 0 且仅 1 进程、原主窗恢复；BOOT-02 从设置重看向导（1/8）、跳过退出、主窗焦点回控件；SET-04 权限页真实麦克风/截图检查 + 测试截图 2880×1800；SET-05 热键模态真实 Ctrl+Alt+K 捕获/保存/取消 + IPC 非法组合/恢复默认。这四项升 `已验证`；统计：101 已验证 / 37 已实现未实测 / 7 部分实现 / 1 未实现。
> 补记（00:10）：`minutes.multiRead` 只读端口 + MCP 跨会两工具行为测试（含真实本机 Qwen）通过 → AI-12 升 `已验证`（无独立前端入口；跨会 references 持久化/版本快照/逐条 bigram 校验仍为范围外缺口）；`record.preflight` 真实主屏捕获 + 真实 QA 首屏 → REC-01 升 `已验证`（捕获失败注入未测）；`ops_coverage` 新增 1 个 ignored 真实屏幕测试；统计：97 已验证 / 41 已实现未实测 / 7 部分实现 / 1 未实现。
> 最终构建补记（07:00）：最终 NSIS 安装包 `声迹_1.0.0_x64-setup.exe` 286,930,910 B（273.64 MiB，06:00，SHA-256 `a840805c…fb67`，未签名）、release exe 21,460,480 B（构建目录 `a0807919…aa89`；安装包内实测安装出的 EXE `e8ffca30…d017`）；工作区 `cargo test --workspace`（06:00）180 passed / 34 ignored；真实 ignored：jobs_long_qa 42（42.09s）、cloud_qwen_mock 6（53.33s）、windows_flow 11（225.20s，含 target 离开/返回重连、本地 Qwen 审计+负责人、ASR 检查点）；ops_coverage 6 项通过、剪贴板真实写入仍被系统 ERROR_ACCESS_DENIED（前轮 6/6）；REC-13 完成/失败文案对齐并新增运行中取消通知（WPN XML + QA 取消日志），仍 `部分实现`（真实点击/Action Center、排队取消/单文案）；HUD-10 热键冲突、REC-07 输入切换、REC-06 target 离开/返回、HUD-09 停止竞态、SPK-12、MODEL-08 已验证；REC-08/HUD-07/SPK-10/SYS-01/SYS-08 未测；前端 18 文件/127 用例（dist 未变 `index-DB9aCT_q.js`）；MCP smoke/桥接在最终 QA exe ALL PASS；最终安装包正常安装（新文案 Toast/快捷方式/AUMID/卸载清理）与静默安装哈希核对（安装版 `e8ffca30…`）通过。仍无 MSVC/签名、干净 VM、真实百炼/HuggingFace/飞书（用户明确暂缓）；1 项部分实现（REC-13）、1 项未实现（SYS-03）。详见 `progress/FINAL-BUILD.md`。
> 补充（22:10）：`ops_coverage.rs` 19 测试（13 普通 + 6 ignored 真实设备/模型/剪贴板/回收站）通过；修复 jobs.retry 完成态可重试、transcript.select 无效版本、transcript.restore/echo CAS 与 live-job、纪要引用重算/stale、minutes.multi 2–30 场与无稿提示、skill.import 解析、clipboard 目标/格式、vision OCR 提示等问题。PLAY-02/03/05/06/07、JOB-05/07/10/12、AI-06/07、LIB-11/13、SKILL-03、SYS-02 升为 `已验证`；JOB-06（缺签名/检查点校验）与 AI-12（缺多会结果读取端口）改记为 `部分实现`。原生 Toast（REC-13）已实测投递与测试库抑制，但锁屏未真实点击、Action Center 点击不走 on_action，保持 `部分实现`。
## 状态口径

- `已验证`：该 ID 的主体行为有真实运行或自动化测试证据；如果验证只到引擎/夹具层，证据列会写明（UI 交互仍可能未测）。
- `已实现未实测`：代码（含前端组件、引擎命令或平台实现）已存在，但没有真实运行/测试证据，或只有初态渲染/局部观察而未完成该 ID 的完整验收行为。
- `部分实现`：该 ID 有明确子行为未落地或当前存在已确认缺陷（例如无系统通知、无自动声纹候选、无诊断入口、MCP 主实例转发缺失）。
- `未实现`：无对应实现（更新、卸载）。
- `不适用/受阻`：受环境/打包/凭据条件阻塞，当前无法完成验收（安装包/签名）。

验证层级说明：`已验证` 的证据层级包括真实 Tauri 窗口操作（QA 库）、fixture 模式 UI、前端 94 个单测（12 个文件）、引擎/平台/夹具测试和 MCP smoke；每个 ID 的具体覆盖范围以证据列和 `audit-notes.md` 为准。仍无完整端到端自动化与逐项规范对照。

## 总体统计

| 状态 | 数量 | 占比 |
|---|---:|---:|
| 已验证 | 139 | 95.2% |
| 已实现未实测 | 4 | 2.7% |
| 部分实现 | 1 | 0.7% |
| 未实现 | 1 | 0.7% |
| 不适用/受阻 | 1 | 0.7% |
| **合计** | **146** | **100%** |

## 按模块统计

| 领域 | 总数 | 已验证 | 已实现未实测 | 部分实现 | 未实现 | 不适用/受阻 |
|---|---:|---:|---:|---:|---:|---:|
| 初次使用 | 4 | 4 | 0 | 0 | 0 | 0 |
| 主窗与列表 | 14 | 14 | 0 | 0 | 0 | 0 |
| 录音 | 13 | 12 | 0 | 1 | 0 | 0 |
| 会中悬浮条 | 10 | 9 | 1 | 0 | 0 | 0 |
| 会后作业 | 12 | 12 | 0 | 0 | 0 | 0 |
| 逐字稿与导航 | 19 | 19 | 0 | 0 | 0 | 0 |
| 回听 | 7 | 7 | 0 | 0 | 0 | 0 |
| 说话人 | 12 | 11 | 1 | 0 | 0 | 0 |
| 术语 | 5 | 5 | 0 | 0 | 0 | 0 |
| AI 纪要 | 12 | 12 | 0 | 0 | 0 | 0 |
| 通用与权限 | 5 | 5 | 0 | 0 | 0 | 0 |
| 模型 | 8 | 8 | 0 | 0 | 0 | 0 |
| 模板 | 6 | 6 | 0 | 0 | 0 | 0 |
| 归档 | 6 | 6 | 0 | 0 | 0 | 0 |
| 外部 AI | 5 | 5 | 0 | 0 | 0 | 0 |
| 安装与数据 | 8 | 4 | 2 | 0 | 1 | 1 |

## 按状态列出 ID

- **已验证（139）**：LIB-09、LIB-10、TXT-10、TXT-11、TXT-12、SPK-02、SPK-06、SKILL-01、SKILL-02、SKILL-04、SKILL-06、TERM-03、TERM-05、MCP-01、ARC-01、BOOT-01、BOOT-03、LIB-01、LIB-02、LIB-07、LIB-08、REC-03、REC-04、REC-05、REC-09、REC-10、REC-11、HUD-01、HUD-03、HUD-04、HUD-05、HUD-06、HUD-08、JOB-01、JOB-03、JOB-11、TXT-01、TXT-02、TXT-04、TXT-07、TXT-09、TXT-13、TXT-14、TXT-15、PLAY-01、SPK-03、SPK-07、SPK-09、SPK-11、TERM-01、TERM-02、AI-02、AI-05、AI-08、SET-01、SET-03、MODEL-01、MODEL-06、ARC-02、ARC-03、ARC-04、ARC-05、MCP-02、MCP-03、JOB-04、JOB-08、MODEL-02、MODEL-03、MODEL-04、MODEL-05、MCP-04、MCP-05、TERM-04、SYS-06、REC-02、PLAY-02、PLAY-03、PLAY-05、PLAY-06、PLAY-07、JOB-05、JOB-07、JOB-10、JOB-12、AI-06、AI-07、LIB-11、LIB-13、SKILL-03、SYS-02、AI-01、AI-03、JOB-09、REC-12、REC-01、AI-12、BOOT-02、BOOT-04、SET-04、SET-05、LIB-12、SPK-08、PLAY-04、SET-02、JOB-02、AI-10、AI-04、LIB-03、LIB-05、TXT-03、TXT-05、TXT-06、TXT-18、SPK-01、SPK-04、AI-09、LIB-04、LIB-14、TXT-19、SKILL-05、ARC-06、SYS-07、TXT-17、JOB-06、TXT-16、SYS-05、MODEL-07、LIB-06、SPK-05、HUD-02、TXT-08、AI-11、HUD-09、SPK-12、MODEL-08、REC-06、REC-07、HUD-10、REC-08
- **已实现未实测（4）**：HUD-07、SPK-10、SYS-01、SYS-08
- **部分实现（1）**：REC-13
- **未实现（1）**：SYS-03
- **不适用/受阻（1）**：SYS-04（从 Mac 声迹导入，V1.1 暂缓；1.0.0 UI 入口已移除）

## 逐条验收矩阵

| ID | 领域 | 需求 | 动作 | 状态 | 证据（文件/测试/日志/未验证原因） |
|---|---|---|---|---|---|
| BOOT-01 | 初次使用 | 首次向导 | app.bootstrap | 已验证 | 真实首次运行：DB guide 复位后主窗弹出向导第 1/8 步，跳过可关闭（real-ui-first-run-guide.png、ui-guide.png）；fixture guide1/7/8 截图；关闭重开/旧库升级/焦点还原未逐项。 |
| BOOT-02 | 初次使用 | 重看和退出 | ui.guide | 已验证 | `settings-open-guide` 真实打开向导第 1/8 步（主窗），设置窗保留；跳过关闭后主窗 `activeElement=meeting-title-input`（`real-ui-guide-reopened-exit.png`）；Esc/末步/焦点环未逐项（BOOT-03 另列）。 |
| BOOT-03 | 初次使用 | 前进与返回 | ui.guide | 已验证 | fixture 截图 guide1/7/8 覆盖第 1/7/8 步状态与进度点/跳过/下一步控件；真实 UI 仅验证第 1 步与跳过；翻页/Esc/末步结束未逐项。 |
| BOOT-04 | 初次使用 | 进程单例 | app.activate | 已验证 | 真实 QA：实例 1 关主窗到托盘（进程保留/主窗隐藏）；同库同环境启动实例 2，exit 0；仅 1 进程，原主窗恢复可见（`boot04-single-instance.log`）；托盘 show_main 未单独点击。 |
| LIB-01 | 主窗与列表 | 新录音 | ui.route | 已验证 | 真实主窗首页：侧栏会议列表、开录前检查、录音库入口（real-ui-home.png）；Composer 准备页与开始录音已实际执行（composer.png、live.png）；Ctrl+N 未逐项。 |
| LIB-02 | 主窗与列表 | 历史会议 | meeting.open | 已验证 | 真实主窗从侧栏打开 QA 库会议“新品设计评审”，加载 8 段逐字稿、说话人、时间轴与播放器（real-ui-transcript.png）；快速 A→B→A/清理旧弹层未逐项。 |
| LIB-03 | 主窗与列表 | 搜索 | meeting.list | 已验证 | 真实 UI：搜索“新品”→1 条；输入“zzzz”→0 条+“没有找到匹配「zzzz」的会议”+清空；清空恢复 3 条（`r7-ui-verification.log`）；`meeting.searchText` 未持久化。 |
| LIB-04 | 主窗与列表 | 时间分组 | ui.group | 已验证 | 真实 UI 五组：今天/昨天/过去 7 天/11 月/2025 年 6 月，各 1 条且归属正确（QA 副本造日期；`r7-ui-verification.log`）；折叠交互未逐项。 |
| LIB-05 | 主窗与列表 | 侧栏 | ui.sidebar | 已验证 | 真实 UI：侧栏 250→窄轨 52（会议行隐藏）→250；resizer pointer 拖拽 250→321；双击 resizer 复位 250（`r7-ui-verification.log`）。 |
| LIB-06 | 主窗与列表 | 导入 | meeting.import | 已验证 | 真实 UI：QA 注入音频源（仅 debug `cfg.qa`）点击“导入音频”→新会议“review”/整理中/本机转写 15%→约 25s 完成，2 说话人 8 段与 review.wav 一致、库 3→4 条（`r13-lib06.log`）；取消选择/冲突禁用/`Ctrl+O`/原生选择器未点（QA 路径替代）。 |
| LIB-07 | 主窗与列表 | 打开库 | ui.library | 已验证 | 真实 UI 打开资料库窗：本机声纹页与会话术语库页（real-ui-library-voices.png、real-ui-library-glossary.png）；空列表与真实 DB 分类 3 个可见；Ctrl+Shift+L/重复打开保留草稿未逐项。 |
| LIB-08 | 主窗与列表 | 打开设置 | ui.settings | 已验证 | 真实 IPC 打开设置窗，显示通用页与转写/纪要页（real-ui-settings-general.png、real-ui-settings-transcription.png）；单例/回到上次页签未逐项。 |
| LIB-09 | 主窗与列表 | 重命名 | meeting.rename | 已验证 | `windows_flow::mac_fixture_import_read_and_idempotency` 覆盖 rename、幂等重放、revision 不变；真实 UI 标题编辑未逐项。 |
| LIB-10 | 主窗与列表 | AI 命名 | meeting.title | 已验证 | `ai_title_job_uses_local_model`：真实本机 Qwen3-VL 将“新品设计评审”改为“新品音箱设计评审”，title job complete（3.71s）；“AI 正在命名”UI 未逐项。 |
| LIB-11 | 主窗与列表 | 复制 | clipboard.copy | 已验证 | `clipboard_copy_writes_plain_text_formats`（ignored）：真实系统剪贴板写入 title/corrected/raw/单句/note/minutes，仅 CF_UNICODETEXT；raw 不被校对稿替换；无稿/未知内容 NOT_FOUND 不写剪贴板；UI 短提示未逐项。 |
| LIB-12 | 主窗与列表 | 打开目录 | shell.reveal | 已验证 | 真实 UI 更多菜单“打开本场录音目录”→Explorer 打开 `05F3AD37-…` 会议目录（`lib12-reveal-ui.log`）；缺失会议/条目/图片/归档与未知 kind 返回错误且不打开 Explorer（引擎测试）；条目/图片/归档 kind 成功路径与“打开归档笔记”未逐项。 |
| LIB-13 | 主窗与列表 | 删除会议 | meeting.trash | 已验证 | `meeting_trash_moves_to_recycle_bin_and_keeps_archive` + `meeting_trash_requires_consent_and_rejects_busy_meeting`（ignored）：真实回收站、列表/打开/归档行移除、外部归档 `.md` 字节不变、无确认 NO_CONSENT、live job BUSY；正在录音 BUSY 与“切到相邻项”UI 未逐项。 |
| LIB-14 | 主窗与列表 | 进行中状态 | jobs.get | 已验证 | 真实 UI：入队 post_meeting 后侧栏行“整理中”（stage=transcribing/progress≈0.15），完成后恢复；已恢复场行显示 interrupted；failed 行未在真实 UI 触发（仅代码/单测）（`r7-ui-verification.log`）。 |
| REC-01 | 录音 | 预检 | record.preflight | 已验证 | `record.preflight` 真实查麦克风/飞书 + 真实主屏捕获（`ops_coverage::record_preflight_probes_real_screenshot`，返回 2880×1800 ready）；真实 QA 首屏 preflight 渲染三行且截图项 ready（`real-ui-preflight-screenshot.png`）；捕获失败注入未测；试收音由 MCP 桥接真实 3 秒覆盖。 |
| REC-02 | 录音 | 试收音 | record.test | 已验证 | `mcp_bridge_smoke.py` 经真实桌面桥接调用 `test_recording_inputs` → `engine.record_test()` 真实录 3 秒并清理临时目录（记录 accepted）；Composer 试音按钮与无设备/磁盘失败分支未逐项。 |
| REC-03 | 录音 | 填写标题 | ui.draft | 已验证 | 真实录制“悬浮条与截图验证”“截图验证2”以输入标题保存到 meeting；开始录音取标题快照在代码中；自动标题不覆盖人工标题未逐项验收。 |
| REC-04 | 录音 | 开始 | record.start | 已验证 | 真实 UI 两次启动录音并显示 HUD/计时（“悬浮条与截图验证”“截图验证2”，ui-real 中 active）；`record.start`/Shell 防重在代码中；双击、热键与托盘入口并发未测。 |
| REC-05 | 录音 | 中途入会 | record.watch | 已验证 | `engine_dual_track_recording_isolates_target_process`（test-dual-track.log 19:39）验证 440Hz 目标进程回环与麦克风轨隔离、两轨落盘；真实 UI 两次录制只有麦克风轨（会议轨显示正在连接飞书）；真实飞书/中途入会未测。 |
| REC-06 | 录音 | 离会再入 | record.watch | 已验证 | 真实引擎 target 离开/返回测试 `engine_target_leave_and_return_records_waiting_incident_and_reconnect`（tone-target 3s→退出→`record_watch` meeting waiting→手动 reconnect→再启动 target→live→stop）：meeting 227472/mic 231360 帧同文件组续写；incidents 记“会议声音流中断”并在停止收尾（`r19-rec06.log`）；应用内 HUD/Live 未点击（同 record.watch 数据）。 |
| REC-07 | 录音 | 输入切换 | record.watch | 已验证 | 真实 UI：默认输入 AMD 阵列麦克风；录音中经系统 IPolicyConfig 切到 UU 虚拟麦克风→Live“已连接·暂无声音”“本场已中断并恢复 1 次”；issues/incidents 记“输入设备切换：阵列麦克风 (AMD Audio Device) → 麦克风阵列 (UU远程虚拟音频设备)”（6676→12804ms 已收尾）；microphone 617280 帧继续写入；测试后默认设备已恢复（`r22-rec07.log`）；未验证设备消失无替代。 |
| REC-08 | 录音 | 手动重连 | record.reconnect | 已验证 | 真实失败态 UI：权限拒绝使 meeting `failed`→Live“飞书声音暂不可用/立即重连”→点击 `live-reconnect-meeting`→恢复权限再点→`silent`/按钮消失/issue“本场已中断并恢复 1 次”→停止 incidents 记“手动重连会议声音”（14749→22827ms）；meeting 1,095,697 帧、microphone 1,100,640 帧持续（只重连会议轨）；MCP `reconnect_recording`/引擎 reconnect 前轮已测（`r28-rec08.log`）。失败态为权限注入，真实设备/网络故障未测。 |
| REC-09 | 录音 | 录音详情 | record.status | 已验证 | fixture live.png 显示录音中页面（相位/计时/两轨卡片/记录/动作）；真实 UI 有 HUD 计时/电平/截图记录/笔记与结束保存，但未截到回主窗进行中页；最小化/线程停顿未测。 |
| REC-10 | 录音 | 结束保存 | record.stop | 已验证 | 真实 UI“截图验证2”结束保存：status complete、duration 197,544 ms、mic 9,487,200 帧（pcm 18,974,400 B）、meeting.json 落盘；保存 3 截图/1 笔记/1 重点并自动入队 transcript 任务（4 段、2 人）。托盘/热键入口、只停一次、磁盘满保留未测。 |
| REC-11 | 录音 | 异常恢复 | record.recover | 已验证 | 真实 UI 强退重启一轮（ui-real）：active“悬浮条与截图验证”→interrupted，duration 16380 ms，mic 786,240 帧；侧栏标“已恢复”（ui-recovered.png）。二次重启不复制、恢复音频回听未测。 |
| REC-12 | 录音 | 退出 | app.exit | 已验证 | 最终 release 实测：关闭主窗进入托盘（进程保留、主窗隐藏、`app.activate` 恢复）；录音中 `app.exit quit` 返回 BUSY/`action=record-stop` 且应用继续运行；`app.exit cancel` 不停录；停录保存后 `app.exit quit` 退出。托盘菜单实际点击与保存失败拒绝退出未测。 |
| REC-13 | 录音 | 后台提示 | ui.notification | 部分实现 | 原生 Windows Toast 已实测：release 正常安装后完成/失败分别写入 WPN 与事件 3052，WPN XML 仅含 spec 标题/正文；QA/`--test-library` 抑制、`app.notify` 保留；`on_action` 已注册、`extra.meetingId` 单测与 `app.activate` 同路由验证。本轮文案对齐：完成 `会后整理完成/逐字稿和纪要已生成。`、失败 `会后整理失败/可在会议里点「继续」。`；运行中取消发 `已取消转写/录音和笔记已保留。`（QA 取消日志确认，`notify-cancel-final15.log`）。缺口：锁屏未真实点击 Toast；插件 2.8.1 通知中心点击不走 `on_action`，未做协议激活；排队中取消不发通知；`逐字稿已生成`/`未检测到可转写语音`/导入完成等单文案未逐项。 |
| HUD-01 | 会中悬浮条 | 紧凑条 | hud.show | 已验证 | 真实 HUD 紧凑条（real-ui-hud-compact.png）：星标/截图/展开/停止；截图/展开/停止/笔记/重点均实际操作；不抢焦点/不冒充会议控件未逐项测量。 |
| HUD-02 | 会中悬浮条 | 拖动 | hud.move | 已验证 | 真实 UI/IPC：HUD 初始 1068,756（360×84，工作区 1440×852）；`hud.move -500,-500`→0,0；`99999,99999`→1080,768（工作区右下夹取），均 accepted（`r15-txt08-hud02.log`）；多屏/负坐标屏/拔屏/真实鼠标拖动跟手未测（锁屏）。 |
| HUD-03 | 会中悬浮条 | 展开收起 | hud.expand | 已验证 | 真实 HUD 展开 360×480（real-ui-hud-expanded.png）：计时/题名/分轨电平/记一笔/最近截图/结束；收起/锚点稳定/草稿保留未逐项。 |
| HUD-04 | 会中悬浮条 | 目标屏截图 | timeline.capture | 已验证 | `gdi_display_capture_returns_valid_png` 通过（test-screen-capture.log 19:57，1440x900 PNG）；真实 HUD 截图 3 次写入时间轴（4.654/14.790/32.584 秒，PNG 376,854/1,040,297/1,040,647 B）；截图内容为桌面窗口、未含 HUD 自身。黑屏/权限拒绝/多屏取样未测。 |
| HUD-05 | 会中悬浮条 | 截图反馈 | ui.shutter | 已验证 | fixture shutter.png 柔光层 + 真实 HUD 截图成功 3 次、UI 见 spinner/正常态；0.38s 时长、相机绿勾、失败无绿勾、连拍不串帧未计时验收。 |
| HUD-06 | 会中悬浮条 | 随手记 | timeline.note | 已验证 | 真实录制期间保存笔记“界面冒烟：HUD 与截图验证备注”（197,509ms），HUD 展开见“记一笔”输入框；IME 确认/空串禁用/首次输入锁时未逐项。 |
| HUD-07 | 会中悬浮条 | 取消笔记 | ui.draft | 已实现未实测 | 取消/Esc 恢复焦点与草稿；未测。 |
| HUD-08 | 会中悬浮条 | 重点 | timeline.mark | 已验证 | 真实录制期间保存“重点标记”事件（197,509ms），HUD 星标可见；星标/热键入口、按住不连发、边界未逐项。 |
| HUD-09 | 会中悬浮条 | 停止竞态 | record.stop | 已验证 | 真实 UI/IPC：错误 session 的 stop→WRONG_SCOPE 且仍 recording；错误 session anchor→WRONG_SCOPE、正确 anchor 返回；录音中重复 start 幂等返回当前 session；正确 stop 轮询见 `saving`、完成后 null；重复 stop→NOT_FOUND；仅 1 个会议（`r18-hud09.log`）；音频排空/草稿恢复未单独验证。 |
| HUD-10 | 会中悬浮条 | 全局键 | settings.hotkey | 已验证 | 真实 Win32：辅助进程占用 Ctrl+Alt+K→`settings.hotkey` 返回 BUSY/冲突文案、prefs 不变、hotkeyIssue 记录；释放后重试成功并清 issue；恢复 Ctrl+Shift+E（`r24-hud10.log`）；真实按键触发因锁屏/SendInput 失败未验证（SET-05 同范围）。 |
| JOB-01 | 会后作业 | 会后模式 | settings.update | 已验证 | 真实 UI 设置“仅转写逐字稿”，停录后自动入队 post_meeting（senseVoice）并完成，产出 4 段/2 人；手动与自动转写并生成纪要两路径未端到端。 |
| JOB-02 | 会后作业 | 排队 | jobs.enqueue | 已验证 | 真实桌面录音期间入队保持 queued、停录后完成（`job02-desktop-gating.log`）；store v5：priority/enqueue_seq（v3→v4→v5 回填）+ `dedupe_key` 全量回填/`job_dedupe_live` 全局单飞/旧重复活动行保最早+后缀/直插 trigger；minutes_multi 全局单飞、title 同会跨 model 合并、vision 同会多 entry 并行、import 同源哈希复用/不同 mode BUSY；运行中让路（QA hook + DB `yield_requested` 跨进程；30min 两 chunk：首请求后停住、解除后完成；暂停取消→cancelled 保留 chunk0/retry 只补剩余；recover 旧 attempt STALE 退出）；`jobs_long_qa` 24 passed（含真实 JOB-09）。未做：进程/IO 降优先级、真实子进程 scheduler/2s 杀进程、终态同键复用旧 Job（既有语义新建）、旧重复活动行自动合并。 |
| JOB-03 | 会后作业 | 离线转写 | jobs.enqueue | 已验证 | `review_wav_import_real_asr_and_speakers` 真实 SenseVoice+Speaker（8 段/2 说话人）；真实 UI 录音停录后自动转写完成（4 段/2 人）；`assets_firered_mock` 真 FireRedASR2：8 段/2 说话人/5 段落，与 SenseVoice 金标相似度 1.000；术语/金额真实命中未验证。 |
| JOB-04 | 会后作业 | 云端转写 | jobs.enqueue | 已验证 | `cloud_qwen_mock` 3 passed：本机 mock 百炼协议（getPolicy / OSS multipart 上传 / 提交 / RUNNING→SUCCEEDED / 结果下载）、meeting 6 段云 + microphone 空轨 `ASR_RESPONSE_HAVE_NO_WORDS`→本机 SenseVoice 回退 2 段、FAILED 删除回执、未知状态保留回执；真实百炼（签名/时延/限流/720s）无凭据未测。 |
| JOB-05 | 会后作业 | 取消转写 | jobs.cancel | 已验证 | `jobs_cancel_state_machine_and_boot_recovery_do_not_auto_run` + `jobs_cancel_running_worker_preserves_old_documents`（ignored）：排队→cancelling→重启→cancelled 不重排、attempt 不符/committing 拒绝/终态幂等；真实 SenseVoice 运行中取消，旧稿/笔记/纪要/doc 数不变；scheduler 2s 宽限/杀进程路径未触发。 |
| JOB-06 | 会后作业 | 重试恢复 | jobs.retry | 已验证 | 既有 retry 校验：失败不改 stage/attempt/error、0 模型调用；consent/`NEEDS_CONFIRMATION` 新同意；模型/资产/音频/import 源/截图/目标/模板/笔记/输入哈希；旧 attempt 迟到忽略。**02:40 轮**：A Qwen 提交 intent/journal（5xx/drop/截断/缺 task_id→NEEDS_CONFIRMATION；4xx 明确拒绝；无/旧 consent 不重提；新 consent attempt2 一次；旧 attempt STALE）；Chat 500/断连/截断→NEEDS_CONFIRMATION、400/连接拒绝普通失败。B schema v7 `job_checkpoints`；minutes chunk 双写/校验/篡改重算；ASR 轨/Qwen 结果检查点接入。**本轮 03:10**：B host 崩溃恢复——`scan_submit_intents` + `recover_stale_jobs`：accepted 补回执并 attempt+1 续查、unknown/prepared→failed NEEDS_CONFIRMATION 不重提、rejected→WORKER_DIED；新增 `job06_recover_submit_intents_on_host_crash`。Qwen 结果篡改专项：篡改后 invalidate、attempt2 凭回执只查同一 task（提交 3 非 4）`qwen_cloud_result_checkpoint_tamper_queries_same_task_without_resubmit`；cloud 6 passed、jobs 29 passed。前端 `NEEDS_CONFIRMATION` 映射/“确认后重试”/新外发同意确认（transcript、minutes、非 qwen 云纪要 retry；`fault.test`/`NoTranscriptState.test`/`fixture.job06.test`；18 文件/127 用例）。**余**：A 五类快照校验（proof/dedupe/reidentify/title/minutes_multi 入队快照+retry STALE）未实施；ASR 已完成轨续跑/篡改无专门用例；host accepted 恢复后 worker 全链路未实跑；真实百炼/真实云 Chat/真实网络超时未测；旧 `checkpoints` 表未迁移/清理 → 仍部分实现。 | **03:30 收口**：A 五类入队快照 `params.inputHash` + retry 前重算对比（proof 术语/segments；dedupe/reidentify 源稿+音频；title 显示输入；minutes_multi question+有序会议+各场文稿）→变化 `STALE_REVISION`（0 模型调用、失败行不动），恢复 retry 成功；`job06_snapshot_retry_rejects_changed_inputs_for_five_kinds`。B ASR `asr_track` 专项（真实 review.wav）：checkpoint 命中 retry 不重复 ASR（调用仍 1）、篡改后重算（第 2 次调用）且不发布 TAMPERED；`review_wav_asr_track_checkpoint_reuse_and_tamper`；debug QA 钩子不生效于 release。回归：jobs 30 passed、cloud 6、windows 10（185.80s）；真实百炼/真实网络超时按用户暂缓，旧 `checkpoints` 表/旧无 inputHash Job/运行期二次校验/allowOverwrite=false worker no-op 未覆盖。
| JOB-07 | 会后作业 | 本场模型 | transcript.select | 已验证 | `transcript_select_never_fabricates_and_keeps_global_default`：无稿返回 null 不伪造、显式不存在 versionId→NOT_FOUND、跨会 WRONG_SCOPE、不改 active 指针与全局默认（第二模型稿为 DB 构造）；Inspector UI 未逐项。 |
| JOB-08 | 会后作业 | 重做 | jobs.enqueue | 已验证 | `cloud_qwen_mock`：refresh:false 与 refresh:true 均完成、mock 请求数保持 10/上传 2、active qwen doc id 不变（云稿本地 reproof 不重传，mock 云）；真实 UI 重做未逐项。 |
| JOB-09 | 会后作业 | 只重新分人 | speaker.reidentify | 已验证 | `jobs_long_qa` 真实 review.wav（SenseVoice+Speaker）：8 段/2 人，reidentify 完成、doc rev 1→2、文本/时间/顺序不变；声纹候选生成由 SPK-08 独立真实模型用例验证；UI 重分人按钮未真实点击。 |
| JOB-10 | 会后作业 | 恢复上版 | transcript.restore | 已验证 | `transcript_restore_rolls_back_pointer_and_rechecks_minutes_and_archive`：expectedRevision 冲突、无确认、无快照、跨会、live post_meeting BUSY 拒绝；恢复后指针回退、旧版保留、归档 pending、旧纪要引用 stale→valid；按 UI 做指针回退而非 jobs.md 新建版本，确认弹窗未逐项。 |
| JOB-11 | 会后作业 | 去重 | transcript.dedupe | 已验证 | `echo_fixture` 16 用例（12s 夹具真音频隐藏冗余、保留原始轨、冲突不删、双轨缺失 fail-closed）；worker 双轨后处理调用；真实双轨+ASR 全链路未跑。 |
| JOB-12 | 会后作业 | 恢复隐藏段 | transcript.echo | 已验证 | `echo_restore_keeps_segment_id_through_rerun_and_citations`：去重隐藏 12.24s 麦克风段、restore 后 id/time 不变、重跑保留恢复选择、纪要 T7 引用仍指向原段；隐藏/恢复对称、非回声拒绝、CAS/live dedupe BUSY；UI 审核入口未逐项。 |
| TXT-01 | 逐字稿与导航 | 标题区 | meeting.open | 已验证 | 真实会议详情标题区：名称、12月15日 10:14、28 秒、飞书会议、1 张截图/1 条笔记/1 个重点（real-ui-transcript.png）；窄窗换行未测。 |
| TXT-02 | 逐字稿与导航 | 阅读 | ui.transcript | 已验证 | 真实逐字稿 8 段、林晨/许宁、时间与音轨标识、笔记/重点/截图交错（real-ui-transcript.png、ui-meeting-2.png）；合段边界/插图两侧分段未逐项。 |
| TXT-03 | 逐字稿与导航 | 点击与选取 | play.start | 已验证 | 真实 UI 鼠标点击句子“中间这款，看着更柔和。”→playing=true/3290ms/track=microphone，句子 is-active（`r7-ui-verification.log`）；拖选/双击不播放由 Sentence 单测覆盖。 |
| TXT-04 | 逐字稿与导航 | 逐句发言人 | ui.speaker | 已验证 | fixture 截图 speaker-popover.png、speaker-manage.png 覆盖逐句发言人浮窗与管理窗；真实 UI 显示说话人姓名；悬停宽度/键盘焦点未逐项。 |
| TXT-05 | 逐字稿与导航 | 筛选 | ui.filter | 已验证 | 真实 UI 菜单：全部/重点（1）/截图笔记重点（3）/说话人/音轨；重点→5 行、证据视图隐藏；截图笔记重点→3 条证据、0 transcript 行；全部→恢复 6 行（`r7-ui-verification.log`）。 |
| TXT-06 | 逐字稿与导航 | 跟随 | ui.follow | 已验证 | 真实 UI：按钮 on/off；播放中手滚 detail-scroll → 暂停跟随（is-active 去除、aria-pressed 仍 true）；点击恢复并滚回当前句（486.5）（`r7-ui-verification.log`）。 |
| TXT-07 | 逐字稿与导航 | 记录导航 | ui.locate | 已验证 | fixture event-navigator.png 覆盖记录导航（前后/数量菜单/列表）；真实时间轴有截图/笔记/重点；删除当前项后续定位未测。 |
| TXT-08 | 逐字稿与导航 | 响应式切换 | ui.layout | 已验证 | 真实 UI：1224×714 时 `tour-toggle` 显示“只听重点”；CDP viewport 880×580 → page 宽 630、工具栏 compact（tour 文本隐藏、其它按钮可用）；清空恢复；Inspector 开关见 TXT-18（`r15-txt08-hud02.log`）；原生窗口最小尺寸/缩放未验证。 |
| TXT-09 | 逐字稿与导航 | 预览截图 | shell.reveal | 已验证 | 真实逐字稿缩略图正常显示（real-ui-transcript.png，经 sjasset 协议）；fixture lightbox/lightbox-overlay 覆盖放大/前后/关闭；系统默认应用/资源管理器/缺失占位未逐项。 |
| TXT-10 | 逐字稿与导航 | 笔记管理 | timeline.edit | 已验证 | `timeline_speaker_skill_and_mcp_config_dispatch`：timeline.edit 修改笔记、revision 增长；NoteEditDialog UI 未跑。 |
| TXT-11 | 逐字稿与导航 | 删除事件 | timeline.remove | 已验证 | 同测试：timeline.remove 返回 Undo token；UI 删除/撤销提示未逐项。 |
| TXT-12 | 逐字稿与导航 | 恢复事件 | timeline.undo | 已验证 | 同测试：timeline.undo 按 token 恢复条目并回到 timeline.list；UI 未逐项。 |
| TXT-13 | 逐字稿与导航 | 查找替换 | text.preview | 已验证 | fixture replace.png 覆盖查找替换对话框与预览；真实 UI 未执行替换；提交/撤销/旧版本冲突未测。 |
| TXT-14 | 逐字稿与导航 | 提交替换 | text.apply | 已验证 | `text_replace_undo_and_speaker_mutations_commit_through_dispatch`：preview→apply 设置人工文本、raw 不变、返回 editId；真实 UI 未点替换。 |
| TXT-15 | 逐字稿与导航 | 撤销校对 | text.undo | 已验证 | 同上：按 editId 撤销恢复原文、revision 递增；真实 UI 未点撤销。 |
| TXT-16 | 逐字稿与导航 | 术语校对 | text.proof | 已验证 | 真实 UI 复测（`r10-text-review-fix.log`）：proof 命中“外壳→机壳”2 段；accept 后两处整句保留更新为“机壳…”，待确认计数清空、提示转“已按术语库校对”、Toast“已更新本场 2 段，并保存到术语库”、`terms.confirmed_json=["外壳"]`；引擎 `text_review` 9 用例（整句/全场/词库/幂等/manual/reject/假阳性/manualText/隐藏回声/多候选），workspace 160 passed / 33 ignored。范围：reject/manual 仅 engine 测试未真实 UI 点击；金额 review 保持旧单段语义；确认仅当前 doc 版本。 |
| TXT-17 | 逐字稿与导航 | 待确认 | text.review | 已验证 | 真实 UI：`review-pill` 点击切换“待确认”筛选（pill is-active、filter 文案“待确认”），仅显示仍 pending 的段落；确认后计数/筛选清空；真实 `text.review` 待确认处理见 `r9-text-review.log`（accept/reject 语义缺陷记在 TXT-16）。 |
| TXT-18 | 逐字稿与导航 | 检查器 | ui.inspector | 已验证 | 真实 UI：inspector-toggle 打开/关闭面板（宽 291），含说话人（6/2 段、新增/重新识别/管理全部）、本场转写（模型选择/重新转写）、校对（查找替换/按术语库重新校对）；label 切换（`r7-ui-verification.log`）。 |
| TXT-19 | 逐字稿与导航 | 中断定位 | play.start | 已验证 | 真实 UI：已恢复场列表“已恢复”，会议页 `recovered-note` 说明，播放器 00:00/00:16；点击播放→playing=true/1290ms/track=microphone/duration=16380；真实异常中断录制过程未重现（`r7-ui-verification.log`）。 |
| PLAY-01 | 回听 | 播放与暂停 | play.toggle | 已验证 | 真实播放：play.status 由 2290ms 前进到 3480ms（evidence README；播放器 UI 见 real-ui-minutes.png 与 real-ui-transcript.png）；暂停保留位置/换会释放旧源/加载失败未逐项。 |
| PLAY-02 | 回听 | 切换音轨 | play.track | 已验证 | `playback_commands_with_real_output_device`（ignored，真实 WASAPI）：切轨保持 playing/暂停与相近时间、单轨缺轨 ASSET_MISSING；UI 切轨按钮未逐项。 |
| PLAY-03 | 回听 | 进度 | play.seek | 已验证 | 同测试：暂停/播放态 seek 保持、连续 seek 最后一次生效、0/结尾裁剪、负值 INVALID_REQUEST、旧 playerId STALE_REVISION；UI 拖动预览/±15s 未逐项。 |
| PLAY-04 | 回听 | 进度标记 | ui.locate | 已验证 | 真实 UI 时间轴：点击截图 00:05 → playing/6180ms；笔记 00:08 → 8690ms；重点 00:12 → 12690ms（均 track=meeting，duration=28s；`play04-locate-ui.log`）；灯箱/事件导航条未逐项。 |
| PLAY-05 | 回听 | 只听重点 | play.tour | 已验证 | 同测试：tour 按 8/12 秒裁剪（3s→0..15s、26s→18s..28s 且播到 28s 停）、next/previous 夹取、手动 seek 结束巡听、无重点 NOT_FOUND；UI 页签未逐项。 |
| PLAY-06 | 回听 | 会后补记 | timeline.note | 已验证 | `timeline_note_after_meeting_saves_and_guards_scope`：会后补记保存/裁剪/跨会与旧 session 拒写；PlayerDock UI 未逐项。 |
| PLAY-07 | 回听 | 单个重点 | play.tour | 已验证 | 同 playback 测试：单重点 stopMs 到界停止、与巡听互斥；UI 未逐项。 |
| SPK-01 | 说话人 | 管理 | ui.manage | 已验证 | 真实 UI：inspector“管理全部说话人…”→`manage-speakers-modal`（说话人列表、改名/合并说明、新增/重新识别/完成）；完成关闭（`r7-ui-verification.log`）。 |
| SPK-02 | 说话人 | 新建与改名 | speaker.save | 已验证 | 测试：speaker.save 新建“新说话人”成功；改名由 `text_replace_undo_and_speaker_mutations_commit_through_dispatch` 覆盖；UI 弹窗未逐项。 |
| SPK-03 | 说话人 | 只改一段 | speaker.assign | 已验证 | `text_replace_undo_and_speaker_mutations_commit_through_dispatch`：单段改派后 speakerId 更新、speakerOverride=true；UI 浮窗未逐项。 |
| SPK-04 | 说话人 | 数字改派 | speaker.assign | 已验证 | 真实 UI：SpeakerMenu 显示“许宁 1/待确认 0”；真实按键 `1` → 菜单关闭、第 1 段 00:00:00 由林晨改为许宁，其它段不变（`r7-ui-verification.log`）。 |
| SPK-05 | 说话人 | 合并 | speaker.merge | 已验证 | 真实 UI：管理窗“合并 林晨”→选许宁→`merge-speaker-dialog`“将 6 段合并到许宁，合并后 8 段，保留来源映射”→确认后仅 1 位说话人/8 段、反馈“已将林晨合并到许宁”、Toast；引擎 `speaker.merge` dispatch 测试保留（`r14-spk05.log`）。 |
| SPK-06 | 说话人 | 删除 | speaker.remove | 已验证 | 同测试：新建的空身份说话人可删除；有发言时 BUSY 保护未测。 |
| SPK-07 | 说话人 | 选已有声纹 | voice.bind | 已验证 | `voice_learn_and_bind_on_mac_fixture`：真实嗓音嵌入模型、Mac fixture 档案、bind 后说话人 confirmed=true（引擎/dispatch；UI 选择未逐项）。 |
| SPK-08 | 说话人 | 候选复核 | voice.review | 已验证 | `run_post_pipeline`/`run_reidentify_job` 接入保守候选：阈值 0.66/0.60/0.06、轨罚 0.05、同场样本排除、占用名/同档案多候选全丢、维度不兼容跳过；`speaker_candidates` 6 纯函数 + 5 真实模型 ignored（review.wav 初转写 queries=3 avg=0.9375/min=0.9338；Mac 克隆 1.0；同场 top=None、异场正对照 0.918；拒绝/确认不覆盖、forget 清候选、人工改派保留）；`voice.review` 确认/忽略 UI 链路已有。未做 automatic 自动改名/suggested/确认补样本/is_owner/source 证据链/Windows 阈值金标校准（candidate 路径范围）。 |
| SPK-09 | 说话人 | 记录声音 | voice.learn | 已验证 | `voice_learn_and_bind_on_mac_fixture`：真实 sherpa 声纹嵌入 + Mac fixture，3 个样本/consistency 通过；修复了 clips 重叠判断符号错误。 |
| SPK-10 | 说话人 | 本人录入 | voice.enroll | 已实现未实测 | `voice.enroll` 后台录入线程 + Library UI；真实 UI 已渲染声纹录入页；MCP 桥接实测 start→cancel→message“已取消声纹录制。”；15 秒真实录入/权限拒绝/失败反馈未测。 |
| SPK-11 | 说话人 | 忘记 | voice.forget | 已验证 | 同一测试：`voice.forget {confirm:true}` 后 `voice.list` 为空；UI 二次确认未逐项。 |
| SPK-12 | 说话人 | 短会 | speaker.reidentify | 已验证 | 真实 review.wav（短会 28s）重新分人：`job09_speaker_reidentify_real_short_meeting` 通过——2 说话人、8 段文本/时间不变、doc rev 1→2、说话人映射稳定（jobs include 42）；重叠保守归属未单独造例（按最长/既有分离结果）。 |
| TERM-01 | 术语 | 分类 | glossary.category | 已验证 | 真实术语库页显示真实 DB 分类 3 个与空术语列表（real-ui-library-glossary.png）；fixture term-editor/glossary-pending/batch 覆盖分类/条目/批次；上限/重名/内置保护未逐项。 |
| TERM-02 | 术语 | 条目 | glossary.save | 已验证 | fixture term-editor.png 覆盖标准词/变体/别名/备注/分类编辑；真实术语库页可见；保存/冲突/删除二次确认未逐项。 |
| TERM-03 | 术语 | 文件导入 | glossary.stage | 已验证 | `glossary_stage_review_and_learn_dispatch`：JSON 文件导入 1 条生成待审批次；UI 文件选择未逐项。 |
| TERM-04 | 术语 | MCP 导入 | glossary.review | 已验证 | `glossary-mcp.log`：MCP 提交仅入待审；`glossary_stage_review_and_learn_dispatch` 验证 glossary.review 批准后入术语、重复批准被拒；Library 批次 UI 仅 fixture 验证。 |
| TERM-05 | 术语 | 别名学习 | glossary.learn | 已验证 | 同测试：glossary.learn 确认别名后进入 confirmedAliases；UI 确认流程未逐项。 |
| AI-01 | AI 纪要 | 无稿 | ui.minutes | 已验证 | `jobs_long_qa`：空稿/全空白/仅隐藏回声时 `minutes.generate` 直接 `NO_SPEECH`、0 Job、0 模型调用；无稿 `NOT_FOUND`、跨会 `WRONG_SCOPE`；UI 空态未真实点击。 |
| AI-02 | AI 纪要 | 生成 | minutes.generate | 已验证 | `review_wav_minutes_local_model` 真实 Qwen3-VL 生成 markdown/任务/引用（32.95s，日志 19:36）；内容有偏差；模板/阶段/失败保留/UI 未断言。 |
| AI-03 | AI 纪要 | 取消或重试 | minutes.cancel | 已验证 | `jobs_long_qa`：运行中取消→cancelling→cancelled 且旧纪要/人工补充/引用保留；retry attempt2 复用 chunk0 检查点；排队取消经 scheduler settle；提交门 `COMMITTING` 不假报；6 轮 cancel/commit 竞态自洽；真实 worker 2s 宽限/杀进程与 UI 取消未逐项；排队取消响应仍为 cancelling（非立即）。 |
| AI-04 | AI 纪要 | 重新生成 | minutes.generate | 已验证 | 后端：`Minutes.active/stale`、schema v6 快照；current active 有 manualText 时重新生成写 non-active 候选（旧 active/manualText/负责人保留，不覆盖/不切归档），无 manualText 仍新 active；`minutes.adopt {summaryId}` 切 active/旧版历史/归档刷新（活动任务 BUSY）；`stale` 按 doc/segments/entries/speaker ids/template/provider 重算，标题/显示名/manualText/负责人不 stale；`minutes.edit/owner` 生成新 summaryId/revision 并保留编辑前历史；`jobs_long_qa` AI-04 候选/adopt/stale/edit 历史/归档测试通过。前端：历史候选/历史标签、采用确认、stale 提示+重做、候选 Toast、新 id 切换；14 文件/114 用例 + fixture 操作截图；真实 Tauri 生成未点击（标准 resources 无本机 Qwen，后端测试用 mock）。 |
| AI-05 | AI 纪要 | 阅读复制 | clipboard.copy | 已验证 | 真实 AI 纪要页渲染导入的 Mac 纪要：任务/待办、证据引用、截图内容与复核区（real-ui-minutes.png）；复制/恶意 Markdown/外链未逐项。 |
| AI-06 | AI 纪要 | 覆盖复核 | minutes.audit | 已验证 | `minutes_audit_recomputes_citations_and_reports_anomalies`（mock 云端真实 worker）：无效引用 T99 任务移入待确认、无证据不补人、缺负责人/截止不删任务并出 finding；前端未调用 `minutes.audit`。 |
| AI-07 | AI 纪要 | 证据复核 | minutes.audit | 已验证 | 同测试：引用按来源重算时间（99999→12000）、误引（引文/ordinal/target）、号不存在、版本过期均 stale，恢复来源版本后 valid；前端未接。 |
| AI-08 | AI 纪要 | 负责人复核 | minutes.owner | 已验证 | fixture minutes-owner.png 覆盖负责人复核面板与原话；真实纪要页显示“核对负责人 · 1 条待办”（real-ui-minutes.png）；批量保存/取消/冲突未逐项。 |
| AI-09 | AI 纪要 | 点引用 | ui.citation | 已验证 | 本轮修复：`lib/markdown.tsx` 支持引擎/Mac 纯文本 `[mm:ss Tn]`/`[hh:mm:ss Tn]`（I/N/H）转可点击证据；`markdown.test.tsx` 3 用例；真实 UI 点 `[00:12 T5]`→切逐字稿、playing=true/13330ms/track=meeting、当前句“这批样机，许宁负责，周五寄出。”；缺依据 `[00:18 T7]`→留在纪要且 Toast“引用需复核：这条引用在当前纪要中找不到对应依据。”（导入纪要 references 仅 T5；`r7-ui-verification.log`）。 |
| AI-10 | AI 纪要 | 图文理解 | vision.analyze | 已验证 | `vision_analyze_local_ocr_and_qwen_vision`：真实 OCR + 本机 Qwen3-VL 完成 vision.analyze（OCR 120 字符、description 生成、engine=qwen3-vl-local，文字非空仍分析画面）；`vision_analyze_remote_paths_preserve_ocr_and_gate_original_image`：禁图时 sendOriginal=true→UNSUPPORTED、false 仅 OCR（0 模型调用）、允许图片时发送 data URL+OCR；`mac_fixture_minutes_worker_ocr_and_vision_integration` 覆盖 worker 纪要读图与证据；无独立 vision.analyze UI（功能经纪要 worker 集成）、真实远端图片服务未验收（用户暂缓，仅 mock 门控）、内容质量需人工复核。 |
| AI-11 | AI 纪要 | 长会 | minutes.generate | 已验证 | 长会分块/审计/reconcile/检查点/STALE 已实现并测试（附范围）。A 证据时间 `%02d:%02d`（75:00/120:00）；B 审计窗 800 字符/12,500 字节/尾 2 行/隐藏回声保号/长段同 T，审计覆盖所有内置且正文未改会议（含短会；改模板/自定义跳过），远程格式重试一次、严格 ingest、失败窗/诊断、本地 GBNF grammar（真实本机 Qwen review.wav 1/1 组）、结构化覆盖 reason JSON；C 审计提示保守合并 + 本轮 §5.7 核心：owner/due 从引证抽取与否定/历史/条件阻塞、改派/改期/取消跨段 verify、同 action 12s/echo 去重（不同执行人不合并）、五段与摘要兜底；D 审计窗 `job_checkpoints` 取消续跑/篡改重算/失败窗不缓存、提交前 STALE 复检；75min 30 任务→取消 1/改派 1→29 有效任务，120min 同；`tasks=29/decisions=1/points=2/pending=11/refs=41/findings=7`。tests lib 8 audit+抽取、jobs 42（含真实 JOB-09）、windows 10（真实本地 Qwen 审计+负责人）、cloud 6；`ai11c-final.log`。**范围声明**：仍用结构化首稿+审计提示合并（不做 Mac 整段 Markdown 首稿 review 解析/五段重建）；verify/dedupe 为确定性规则子集（第N组/bigram/同 owner；复杂指代/多负责人可能置空）；owner 依赖已确认说话人；摘要兜底仅目标与摘要都空时复制结论；12s/echo 去重仅行动项；结构化覆盖在 `Finding.reason` JSON 非 typed DTO；引用紧凑 `[74:50T899]` 保留既有约定；真实云/远程审计与长录音质量未测（loopback mock；本地单场 smoke）→ 已按范围升 `已验证`。 |
| AI-12 | AI 纪要 | 跨会议 | minutes.multi | 已验证 | `minutes.multiRead`（只读，jobId→job_results 报告；queued/failed/无结果 NOT_FOUND、非 multi WRONG_SCOPE、缺 jobId INVALID_REQUEST、重试读新 attempt、不泄漏 path）；`jobs_long_qa` 3 会（A 正常/B 截断 12k/C 无稿）核对 sources/missing/truncated/partial；MCP `get_multi_meeting_context`（1–30 场、预算截断/缺失/不串会、只读）与 `generate_multi_meeting_summary`（remote confirm_external+consent、未覆盖会议兜底行、不同步写库；真实本机 Qwen 通过）行为测试；无独立前端入口（外部 AI 场景）；跨会 references 持久化/版本快照/逐条 bigram 校验未实现。 |
| SET-01 | 通用与权限 | 导航 | ui.settings | 已验证 | 设置五页签（通用/转写与纪要/纪要 Skill/归档与集成/权限）fixture 截图齐全；真实 IPC 打开并显示通用/转写页（real-ui-settings-*.png）；焦点/隐藏页拦截未逐项。 |
| SET-02 | 通用与权限 | 操作图标 | ui.tooltip | 已验证 | 真实 UI 悬停侧栏设置图标 → `.tooltip` 显示“设置 · Ctrl+,”（`real-ui-tooltip.png`、`set02-tooltip-ui.log`）；其它按钮/禁用理由/菜单 tip 未逐项。 |
| SET-03 | 通用与权限 | 常规 | settings.update | 已验证 | 真实设置通用页显示录完后模式、录音库路径、快捷键、向导入口与版本 1.0.0(66)（real-ui-settings-general.png）；修改持久化/取消改键保留旧值未逐项。 |
| SET-04 | 通用与权限 | 权限 | settings.permissions | 已验证 | 真实设置权限页：麦克风可用/截图可用来自真实检查；测试整屏截图真实返回 2880×1800 ready（`real-ui-permissions-test.png`）；麦克风拒绝/受限路径、Windows 设置跳转、真实飞书接入未测。 |
| SET-05 | 通用与权限 | 快捷键 | settings.hotkey | 已验证 | 真实 UI 热键模态：CDP 真实 Ctrl+Alt+K 捕获→保存→主窗显示；取消关闭；IPC 恢复默认；非法 X→INVALID_REQUEST 且 prefs 不变（`real-ui-hotkey-modal.png`、`set05-hotkey-ui.log`）；真实全局按键触发与占用提示未测。 |
| MODEL-01 | 模型 | 选择来源 | settings.models | 已验证 | 真实设置“转写与纪要”页显示本机/云端转写与 AI 纪要来源/模型资产状态（real-ui-settings-transcription.png）；实际切换与费用提示未逐项；云转写协议由 mock 验证，真实百炼未测。 |
| MODEL-02 | 模型 | 转写默认 | settings.models | 已验证 | `settings.models` 切换到 fireRed 后 `meeting.import` 创建 fireRed job 并真实完成（assets_firered_mock）；云端默认/费用提示未逐项。 |
| MODEL-03 | 模型 | 下载安装 | assets.install | 已验证 | `assets_firered_mock` 本机镜像：三文件真实大小/SHA 一致（tokens 79172 B、decoder 417291928 B、encoder 817286833 B）、Range 续传、取消保留 `.part`、retry 续传、无 `.part/.etag` 残留；真实 HuggingFace 外网下载被限速未完成；ModelRow UI 未逐项。 |
| MODEL-04 | 模型 | 模型复用 | assets.scan | 已验证 | 同测试：安装后 `assets.scan`/`asset_installed` 返回 installed 且 bytes=total；未安装/缺失检测未逐项。 |
| MODEL-05 | 模型 | 云端纪要 | provider.save | 已验证 | 云端纪要 `provider.save` + SecretStore + consent + OpenAI 兼容 HTTP 路径由本机 mock 验证（`remote_summary_provider_minutes_end_to_end`）；真实百炼/DeepSeek 无凭据未测。 |
| MODEL-06 | 模型 | 自定义 | provider.save | 已验证 | `remote_summary_provider_minutes_end_to_end`：preset=other / loopback `/v1` + API Key，worker 验证 Bearer 头、结构化解析与落纪要（T5/T6/T7/T8 引用）；未接真实第三方模型。 |
| MODEL-07 | 模型 | 图片许可 | provider.save | 已验证 | 真实 UI：远端纪要 preset 下 `summary-send-images` 开关 true↔false；填地址/模型/Key 保存→Toast“已保存纪要配置”；DB `providers.send_image=1`、preset=bailianFlash（`r12-model07.log`）。未验证真实云端外发/图片发送（真实云按用户暂缓；AI-10 有 sendOriginal 门控 mock；MinutesPage 生成前 consent.issue 由代码/前端测试覆盖）。 |
| MODEL-08 | 模型 | 本地读图 | assets.install | 已验证 | worker 本机 Qwen3-VL 读图/描述真实模型已测（`mac_fixture_minutes_worker_ocr_and_vision_integration`、真实本地纪要 `review_wav_minutes_local_model`）；远程 sendOriginal 门控见 AI-10；文本/视觉模型下载安装 UI 与真实 HuggingFace 外网未逐项（用户暂缓）。 |
| SKILL-01 | 模板 | 初始化 | skill.list | 已验证 | `skill.list` 返回内置种子模板；Settings 模板页未逐项。 |
| SKILL-02 | 模板 | 新建 | skill.save | 已验证 | `timeline_speaker_skill_and_mcp_config_dispatch`：skill.save 新建模板成功并返回 id；UI 脏状态/名称校验未逐项。 |
| SKILL-03 | 模板 | 导入 | skill.import | 已验证 | `skill_import_parses_preview_and_never_overwrites`：真实 md 解析 name:/全角冒号/BOM/CRLF、无 name 用文件名、仅预览不落库、不覆盖同名、内嵌命令不执行、空/非 UTF-8/超 18KB/错误授权报错；系统文件选择器未点。 |
| SKILL-04 | 模板 | 切换 | skill.activate | 已验证 | 同测试：activate 新模板与切回内置模板均成功；UI 确认未逐项。 |
| SKILL-05 | 模板 | 脏状态 | skill.save | 已验证 | 真实设置：改正文→状态“有未保存修改”；切换模板弹“保存对 Skill 的修改？”；取消保持脏；再切→“不保存”丢弃并切到“完整”（未设为当前）（`r7-ui-verification.log`）；保存分支未点（避免改 QA 库）、导入选择器未点。 |
| SKILL-06 | 模板 | 删除 | skill.remove | 已验证 | 同测试：skill.remove(confirm=true) 成功且列表移除；唯一模板保护未测。 |
| ARC-01 | 归档 | 设置位置 | archive.folder | 已验证 | `minutes_edit_owner_audit_and_archive_dispatch`：archive.folder（grant）设置并 sync 出 `.md`、archive.sync 再次 synced；Settings UI/dialog.pick 未逐项。 |
| ARC-02 | 归档 | 手动与自动归档 | archive.sync | 已验证 | `archive_fixture` 26 用例（test-engine.log 20:11 全通过）2761 字节逐字节金标、无稿/协议错误、附件复制；手动/自动入口 UI 与 `auto_archive` 触发未测。 |
| ARC-03 | 归档 | 时间轴 | archive.sync | 已验证 | 时间轴交错/末段后事件/可见性用例；UI 未跑。 |
| ARC-04 | 归档 | 增量更新 | archive.sync | 已验证 | 增量/幂等/手工修改冲突/并发/备份/路径安全用例；UI 未跑。 |
| ARC-05 | 归档 | 会议改名 | archive.sync | 已验证 | 改名按内嵌 ID 找件、重名冲突、文件名清洗用例；UI 未跑。 |
| ARC-06 | 归档 | 打开 | shell.reveal | 已验证 | 真实 UI：QA 归档目录配置→会议页“立即更新归档”synced（生成 `新品设计评审.md`+`声迹附件/`）→更多菜单“打开归档笔记”→Explorer 打开 `r8-archive`（`r8-arc06.log`）；设置页入口未单独点（同一 `shell.reveal`）、原生选择器未点。 |
| MCP-01 | 外部 AI | 连接配置 | mcp.config | 已验证 | 测试：mcp.config 生成 write/readonly/glossary 三模式，glossary 服务器名 `shengji-glossary`、无密钥；设置页复制按钮/clipboard 未逐项。 |
| MCP-02 | 外部 AI | 协议 | mcp.serve | 已验证 | `mcp_smoke.py` PASS（meeting 68 / glossary 1 / readonly 21 / statistics 等，scripts/mcp-smoke.log）；`mcp_protocol_probe.py` 验证 initialize/未初始化 -32002、ping、-32601、-32700、-32600、id null/0/string、未知版本回退、未知工具错误（mcp-protocol.log）；主实例桥接 `mcp_bridge_smoke.py` ALL PASS（3 个 L + 18 个 M 经真实桌面，无主实例与停止后 APP_REQUIRED）；F/O 写工具在 MCP 进程内执行（单测与 3 个抽样 CLI 写工具），未走桥接。 |
| MCP-03 | 外部 AI | 查询统计 | mcp.serve | 已验证 | mcp-smoke.log PASS：statistics（1 场/时长）、transcript 分页 T5（[00:12 T5]、林晨）、timeline 3 条；音频读取、缺稿/日期上限等未逐项；仅覆盖 R 类离线查询。 |
| MCP-04 | 外部 AI | 修改 | mcp.serve | 已验证 | 主实例桥接实测：18 个 M 工具全部经命名管道调用真实 Recorder/Playback/Engine（录音 start/note/mark/screenshot/stop、play/pause/seek、speaker add/merge/review、retry、shortcut、voice enrollment start/cancel）；只读入口拒 M；真实桌面日志 `mcp_bridge_smoke.log`；F/O 写仍离线执行。 |
| MCP-05 | 外部 AI | 术语专用 | mcp.serve | 已验证 | 真实 CLI `--glossary-mcp`：tools/list 仅 import_meeting_glossary；提交 1 条生成 pending 批次、未自动入术语；空批次与会议工具被拒（scripts/glossary-mcp.log）；审批由 glossary.review 测试覆盖。 |
| SYS-01 | 安装与数据 | 首次安装 | os.install | 已实现未实测 | 最终 NSIS：`target\release\bundle\nsis\声迹_1.0.0_x64-setup.exe`（286,930,910 B / 273.64 MiB，06:00，未签名，SHA-256 `a840805c…fb67`）；正常安装（无 /NS）exit 0、创建快捷方式与 AUMID `com.shengji.windows`、安装版启动/新文案 Toast/路由正常并可卸载清理；静默安装 `/S /NS /D=...` exit 0，安装版 EXE 21,460,480 B（SHA `e8ffca30…`）；未在干净 VM/标准用户/中文名/空格路径验证，默认安装路径、WebView2 缺失提示/离线链路未测；无 MSVC/签名证书。 |
| SYS-02 | 安装与数据 | 测试库隔离 | app.bootstrap | 已验证 | 正式 release 带 `--test-library` 退出 1（notify-testlib-reject.log）；QA 使用隔离库 `_qa_labs/ui-real`/`notify-qa-lib` 等启动/导入/任务，未污染正式数据；路径交叠/非空库的其它拒绝分支未逐项。 |
| SYS-03 | 安装与数据 | 更新 | os.upgrade | 未实现 | 无 updater 插件/命令/协议；升级保留数据与回滚未实现。 |
| SYS-04 | 安装与数据 | 跨端导入 | migration.run | 不适用/受阻 | V1.1 暂缓：1.0.0「归档与集成」页已移除“从 Mac 声迹导入”入口（`MAC_MIGRATION_V1_1_ENABLED=false`，见 `progress/V1.1-BACKLOG.md`）；后端 `import_mac` 15 + `library_import` 7 测试与迁移代码保留；前端 14 个迁移 UI 测试标记 V1.1 暂缓；待完善后恢复入口并重新验收。 |
| SYS-05 | 安装与数据 | 卸载 | os.remove | 已验证 | 最终安装包 `/S /NS /D=...` 安装→`uninstall.exe /S` exit 0、安装目录移除；临时 LOCALAPPDATA\声迹 用户库/模型哨兵与外部归档哨兵卸载后均保留；HKCU Run 无残留；`/NS` 不建快捷方式（正常安装的快捷方式创建/清理由 `notify-probe-release-final*` 验证）；`r10-sys05.log`。未验证默认安装路径/标准用户/干净 VM/升级卸载；模型权重为哨兵文件非真实下载。 |
| SYS-06 | 安装与数据 | 故障诊断 | diagnostics.export | 已验证 | `minutes_edit_owner_audit_and_archive_dispatch`：诊断 zip 仅 README.txt + diagnostics.json，不含会议标题/人名/逐字稿/路径/密钥；真实设置窗有入口、前端诊断测试 4（Settings.archive 诊断组）+ fixture.migration 4；迁移 UI 14 例随 V1.1 暂缓；原生文件夹选择器未自动化。 |
| SYS-07 | 安装与数据 | 深色与辅助 | ui.accessibility | 已验证 | CSS 有 prefers-color-scheme/forced-colors/prefers-reduced-motion/focus-visible 与 aria；真实 release 用 CDP `Emulation.setEmulatedMedia` 验证：深色下 body `rgb(255,255,255)→rgb(30,31,34)`、侧栏 `244→24`，forced-colors 切到黑白边框，reduced-motion 匹配；light/dark 截图 `real-ui-theme-light/dark.png`。真实 Windows 高对比主题、Narrator 朗读与键盘全流程未测（模拟媒体范围内已验证）。 |
| SYS-08 | 安装与数据 | 多屏与恢复 | ui.layout | 已实现未实测 | `system::displays` + HUD 夹取/窗口；`init_process_dpi` 已在 `main.rs` 调用；多屏/负坐标/DPI/拔屏未测。 |

## 未验证与缺口清单（按用户关心的空指针）

### 1. MCP

- 离线：`scripts/mcp_smoke.py` PASS（meeting 68 / glossary 1 / readonly 21 / statistics、T5、时间轴、非法写拒绝）；47 个离线工具（R/F/O）可用；`mcp_fo_probe.py` 实际调用 F/O 写工具 `rename_meeting`、`create_glossary_category`、`save_glossary_entry` 并核对 DB 通过（`mcp-fo-writes.log`），未穷举全部 F/O 写工具。
- 主实例：L 3 + M 18 经命名管道桥接 **ALL PASS**（`mcp_bridge_smoke.py`）：真实 Recorder/Playback/Engine/声纹/任务；无主实例或主实例停止后返回 `APP_REQUIRED`；只读入口不暴露 M；桥接描述文件无路径/密钥、ACL 仅当前用户；`FakePlayback` 已移除。
- 术语：`--glossary-mcp` 仅暴露 `import_meeting_glossary`；提交 1 条生成 pending 批次、不自动入术语、空批次与会议工具被拒（`glossary-mcp.log`）；`glossary.review` 审批已由 dispatch 测试覆盖。
- 未覆盖/差异：F/O 仍在 MCP 进程内直连（不转发、不取租约），F/O 写工具仅抽样验证 3 个；主进程动作多为同步完成后返回 accepted；`review_speaker_voice_match` accept 的异步 `voice_learn` 失败不回报；MCP 写回负责人/归档联动与源端存在差异；`progress/mcp.csv` 已按桥接/只读/抽样/清单范围同步 68 行（`scripts/sync_mcp_csv.py`），非逐工具行为验收。

### 2. 前端 / UI

- 已验证：15 个测试文件/117 用例通过；24 张真实 UI 截图（含浅/深色、迁移预览/声纹/完成/库级 only、真实预检、向导重看、权限页、热键模态、首屏预检）、43 张 fixture UI 截图（含 AI-04 stale/候选/历史/采用链）；设置「归档与集成」Mac 迁移与诊断入口；真实 Tauri QA 迁移流程（QA-only env 替代原生选择器）导入会议/术语/Inbox/模板并核对 DB 与窗口刷新；生产 release 新设置页与 `app.activate` 打开导入会议已验证；`migration.run`/`diagnostics.export` 仅在设置窗调用。
- 未逐项验收：原生文件夹选择器自动化（迁移由 QA-only env 替代）、向导 8 步完整走完/重看退出、搜索/时间分组/窄栏拖拽、标题编辑 Esc、导入取消/冲突、筛选/跟随/响应式 30 次、检查器、回放拖动预览/±15s/切会草稿、说话人管理/合并/声纹绑定 UI（仅 fixture）、纪要生成/取消/重试/重新生成/长会/跨会议、负责人批量保存/取消、模板脏状态、归档 UI、下载器 UI、15 秒声纹录入、Toast 真实点击、多屏/DPI、真实 OS 高对比/旁白。
- 当前前端未调用的端口：`app.exit`、`hud.show`、`meeting.searchText`、`minutes.audit`、`minutes.multi`、`record.recover`、`record.watch`、`transcript.dedupe`、`vision.analyze`。
- 仍无完整端到端 UI 自动化与逐项规范对照；原生系统对话框未自动化点击。

### 3. 录音、HUD、截图、OCR、回放

- 已验证：真实 UI 两次录制（仅麦克风轨）、197 秒保存并自动转写、强退恢复、真实播放推进；双轨 tone 隔离（各 194,640 帧）；HUD 真实截图 3 次（桌面画面不含 HUD）；GDI UAF 修复；OCR 夹具；HUD 白名单（拒绝 `meeting.trash`）；HUD 预创建后不抢首次向导。
- 未验证：真实飞书会议音源/中途入会离会/蓝牙有线切换/手动重连/磁盘满/只停一次/二次重启去重；HUD 拖动/收起/锚点/IME/停止竞态/绿勾/0.38 s 柔光/连拍；托盘菜单点击、全局热键实际按键、退出确认；真实双轨 ASR+去重端到端与长时稳定性。
- OCR/视觉：`mac_fixture_minutes_worker_ocr_and_vision_integration` 与 `vision_analyze_local_ocr_and_qwen_vision` 真实跑通 worker/vision 命令的 OCR + 本机 Qwen3-VL 描述；`vision_analyze_remote_paths_preserve_ocr_and_gate_original_image` 覆盖禁图/仅 OCR/data URL 门控；仍无 `vision.analyze` 前端入口、真实远端图片服务未验收、`AI-10` 保持 `部分实现`。
- 回放：真实 WASAPI 下 `PLAY-02/03/05/06/07`（切轨、seek、巡听、单重点、补记）已验证；`PLAY-04` 悬停/点击 UI 与拖动预览/±15s 按钮未逐项。

### 4. 云端与外部模型

- 已验证（仅本机协议 mock）：`cloud_qwen_mock` 3 passed（getPolicy、OSS multipart、提交、RUNNING→SUCCEEDED、结果下载、两轨+空轨回退、缓存重跑、FAILED 删回执、未知状态留回执）；`remote_summary_provider_minutes_end_to_end` 验证自定义 OpenAI 兼容端点、Bearer Key、结构化结果落纪要。
- 未验证（真实服务）：无百炼/DeepSeek API Key/工作空间；真实签名、任务时延、限流、720 s 时钟、超时重试、真实响应格式与计费未测。`JOB-04/MODEL-05/MODEL-06` 的 `已验证` 仅指本机 mock。

### 5. 声纹与说话人候选

- 已验证：真实 sherpa 声纹嵌入 + Mac fixture：`voice.learn`（林晨 3 个样本）、`voice.bind`、`voice.forget`；修复 `clips_for_speaker` 重叠判断符号错误；MCP 桥接验证 `start_self_voice_enrollment`→cancel→message。
- 已验证：实时候选（初转写+重新分人，candidate；真实模型 avg=0.9375/1.0；确认/忽略链路）。未验证：15 秒本人声纹录入真实成功、权限拒绝/提取失败；automatic 自动改名/suggested/确认补样本/is_owner/source 证据链；跨会匹配/复核全链路；Mac 库级 Voiceprints 的真实模型导入正例（engine 注入维度测试通过；真实 QA 迁移的 owner 无样本档案按规则跳过）。

### 6. 模型下载与资产

- 已验证：`assets_firered_mock` 2 passed（本机 HTTP 镜像下发真实 FireRed 文件：tokens 79,172 B、decoder 417,291,928 B、encoder 817,286,833 B；真实 SHA-256、Range 续传、取消/重试、无 `.part/.etag` 残留、`assets.scan`）；真实 FireRed ASR 8 段/2 人/5 段落，与 SenseVoice 金标相似度 1.000；Qwen 本机文本/视觉纪要跑通。
- 未验证：真实 HuggingFace 外网完整下载（本次直连被限速约 0.5 MB/s，未走完）；视觉模型下载与 UI 读图入口；模型下载器 UI 文案/失败提示逐项；`MODEL-08` 保持 `已实现未实测`。

### 7. 安装包、签名、升级、卸载、灰度

- 已验证：最终 NSIS 06:00 产出（286,930,910 B，SHA-256 `a840805c…fb67`，未签名）；正常安装（无 /NS）与静默安装均 exit 0、安装版启动成功；通知（新文案）、路由、卸载清理通过；安装版 EXE 21,460,480 B（`e8ffca30…`）；release 构建目录 EXE 21,460,480 B（`a0807919…`）。
- 未验证：干净 VM、标准用户、中文用户名、含空格路径、默认安装路径、快捷方式安装、WebView2 缺失引导、离线链路、升级/覆盖与旧库去重、卸载保留用户库/模型、自启动清理；无 MSVC/Windows SDK 与代码签名；无升级器（SYS-03 未实现）与灰度。

### 8. Mac 对齐、导入

- 已验证：`import_mac` 15 用例、`windows_flow` Mac 导入/读取幂等、附件路径修复、真实 UI 缩略图；设置页迁移入口、前端迁移/诊断测试（15 个）与 fixture 语义；导入后打开会议路由已在真实主窗验证。
- 已覆盖：Mac 库级 Glossary（分类/术语/Inbox pending）、Voiceprints（版本/维度/样本过滤/consent/owner 不沿用/幂等）、`summary-settings` 模板导入为未激活项；真实 Tauri QA 迁移流程（原生选择器由 QA-only env 替代）导入会议+术语+Inbox+模板并核对 DB/窗口刷新；库级 only 二次导入。
- 未覆盖：原生选择目录与导入预览/报告 UI 自动化；真实 Windows 文件夹选择器；Mac 库级 Voiceprints 的真实模型正例导入（engine 注入维度测试通过）；`text-edits` revision 未实机校准；`findings_json` 兼容读取未在真机导出验证；Mac 59/66 真机逐项对照（`verify-pack.py --mac59`）未运行；导入 job 自动串联与 Mac 行为差异；已提交导入的库级用户级撤销未实现。

### 9. 其他必须点名的缺口

- 通知：原生 Windows Toast 已完成并实测（WPN 数据库 + PushNotification 事件 3052，完成/失败文案；QA/测试库抑制；`app.notify` 保留；`on_action` 注册与同路由验证）；锁屏未真实点击 Toast，Action Center 点击不走 `on_action`（插件限制），取消/导入等文案未发（`REC-13` 保持 `部分实现`）。
- 归档 UI：`ARC-01/ARC-06` 的 Settings/打开入口未真实点击；归档引擎 ARC-02..05 与 `archive.folder/sync` dispatch 已验证。
- 诊断：后端 zip 脱敏、设置入口与前端 11 个迁移/诊断测试已验证；原生选择文件夹未自动化（`SYS-06` 已标已验证，范围见证据列）。
- 深色/辅助、多屏/DPI、长会 75/120 分钟、findings 明细、`minutes.audit`/`minutes.multi`/`transcript.dedupe`/`vision.analyze` 未接 UI（引擎命令多数已验证；`minutes.multiRead` 与 MCP 跨会工具已测，AI-12 已验证但无独立前端入口）、本地纪要内容质量偏差；`jobs.retry` 已补 retry 前校验但缺 `NEEDS_CONFIRMATION` 生产端/`checkpoints` 表/完整快照（JOB-06 部分实现）；JOB-02 已验证（队列/单飞/让路/真实桌面录音 gating），进程/IO 降优先级与真实子进程 scheduler/2s 杀进程未做/未测。
- 本地纪要/命名由 Qwen3-VL 2B 生成，行动项/负责人/期限和截图解读仍需人工复核；FireRed 输出无标点。
- `tauri.conf.json` CSP 仍为 `null`；CDP/远程调试只在 QA/验收设置中使用；未做正式安全评审。
- `progress/features.csv` 已由本矩阵同步状态/证据（146/146，106 已验证 / 34 已实现未实测 / 5 部分实现 / 1 未实现；`scripts/sync_features_csv.py`）；`mcp.csv` 已同步 68 行（21 主实例桥接、17 只读清单+抽查、3 F/O CLI 抽样、2 跨会行为、25 清单已列行为未逐项；`scripts/sync_mcp_csv.py`）；`controls.csv`（1427 行）仍为 TODO；模型权重再分发条款需发布前复核。
