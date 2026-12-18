# 声迹 Windows 版关键决策记录

审计快照：2026-12-15 20:13（Asia/Shanghai；20:30 由 lead 补充最终构建/安装事实）。只记录能由代码、配置、测试或日志确认的事实；未确认的推测不写入。

## D1 桌面壳：Tauri 2 + WebView2 + React/Vite

- 采用 Tauri 2 + React 18 + Zustand + Vite 6，使用系统 WebView2（运行中的 WebView 进程来自 `msedgewebview2.exe`）。
- 主窗、设置、资料库、HUD、快门、截图灯箱均为同一前端产物按 `?win=` / label 区分的窗口；生产桥只走 `invoke('dispatch')` + `listen('sj-event')`，不回落假数据；`VITE_SJ_FIXTURE=1` 的 fixture 仅用于 UI 开发/截图。
- 依据：`apps/desktop/src-tauri/tauri.conf.json`、`apps/desktop/src-tauri/src/main.rs`、`apps/desktop/src/api/bridge.ts`、`crates/engine/src/dispatch.rs`。
- 快照状态：真实 Tauri 调试构建 + 真实 QA 库已验收一轮：11 张 progress/evidence/real-ui-*.png、31 张 progress/evidence/ui/*.png（含 fixture 模式）、16 张 scripts/ui-*.png；覆盖首页/逐字稿/纪要/设置/资料库/HUD/向导第 1 步+跳过/崩溃恢复/播放/录音转写/截图。真实 UI 完成一次 197,544 ms 录音保存、一次强退恢复、3 次截图/笔记/重点落盘与自动转写；无前端单测、pnpm check/pnpm test 日志，scripts/ui-real-app.log 未落盘（以 CDP/DB/截图为据）。

## D2 构建工具链、资源目录与安装包

- 构建走 `scripts\cargo.cmd` 设置的 `D:\tools\rust` + `D:\tools\mingw64` GNU 工具链；未配置 MSVC 构建；未配置签名证书或签名步骤。
- 安装包目标：NSIS（bundle.targets: nsis，installMode: currentUser）。最终构建 06:00 产出 `target\release\bundle\nsis\声迹_1.0.0_x64-setup.exe`（286,930,910 B / 273.64 MiB，未签名，SHA-256 `a840805c…fb67`）；正常安装与隔离目录 `/S /NS /D=...` 静默安装/启动/卸载通过，详细哈希与步骤见 `progress/FINAL-BUILD.md`；无签名证书、无 MSVC/Windows SDK，未做干净 VM/默认路径/升级/覆盖安装验收。
- 打包资源目录已修正为 `tauri.conf.json → bundle.resources["../../../resources"] = "resources"`；QA 启动显式传 `--resources D:\shengji-win\resources`，`target\debug\resources` 已由构建复制。旧日志中的资源路径问题不应再作为当前结论。
- 依据：`apps/desktop/src-tauri/tauri.conf.json`、`scripts/cargo.cmd`、`scripts/env.ps1`、`scripts/build-app-qa.log`、`target\debug\shengji.exe`。

## D3 单可执行文件多入口

- 同一个 `shengji.exe` 通过命令行切换：`--meeting-mcp`（读写，可加 `--read-only`）、`--glossary-mcp`、`--worker-job <id>`（后台任务子进程入口）、`--test-library <dir>`（仅 `qa` feature 接受）、`--resources <dir>`、`--version`。
- 主实例与 worker 子进程通过 SQLite 任务行协作；`--test-library` 对正式构建拒绝，且检查与正式资料库路径交叠。
- 依据：`apps/desktop/src-tauri/src/main.rs`、`crates/engine/src/worker.rs`、`crates/engine/src/jobs.rs`。

## D4 资源随包 vs 用户库下载

- 随包资源：`resources\sherpa`（sherpa-onnx、onnxruntime）、`resources\llama`（llama.cpp 及 CPU 后端 DLL）、`resources\models\SenseVoice`、`Punctuation`、`Speaker`、`resources\licenses`。
- 用户库下载资源：Qwen3-VL 文本模型（1,107,409,952 字节）、Qwen3-VL 视觉投影（445,053,216 字节）、FireRedASR2（约 1.23 GB），定义在 `crates/engine/src/resources.rs`，由 `assets.install` 下载到 `Models\<asset>\<manifest>`；未打进安装资源。
- 真实验收时 Qwen 模型来自本机缓存 `D:\tools\_dl\models`，`crates/engine/tests/windows_flow.rs` 的 `install_local_models` 以 hardlink/copy 放入 QA 库；应用内下载器未完成一次真实下载验证。
- 依据：`resources/`、`crates/engine/src/resources.rs`、`crates/engine/src/ops_ai.rs`、`crates/engine/tests/windows_flow.rs`。

## D5 数据与命令幂等

- 数据落 SQLite（`Database\shengji.db`，WAL + synchronous FULL + foreign_keys），迁移 001–003；会议音频为 48 kHz 单声道 s16le PCM，时间轴附件在 `Meetings\<id>\Timeline\`。
- 写命令经 `requests` 表做 requestId 指纹幂等：同 id 同载荷重放原结果，不同载荷拒绝；`expectedRevision` 做乐观并发检查。
- 依据：`crates/store/migrations/*.sql`、`crates/engine/src/dispatch.rs`、`crates/engine/tests/windows_flow.rs`（重复 `meeting.rename` 重放断言）。

## D6 Mac 导入边界与已知缺口

- 导入对象是 Mac 导出的会议目录（`meeting.json`、两轨 PCM、`Timeline`、逐字稿/纪要/人工层）；只读源、预检、导入报告、重复导入跳过、UUID 冲突隔离、失败回滚已由 15 个 `import_mac` 用例覆盖（另 `windows_flow` 覆盖 Mac-Example 导入与读取幂等）。
- 明确不导入：`Glossary` 词库（仅报告，`imported:false`）、`Voiceprints` 声纹（仅报告兼容性，需单独同意，`isOwner` 不跨机沿用）、`summary-settings.json` 中的连接配置与 Mac 密钥。自定义模板/Skill 只做计划报告，当前未自动写入。
- `meeting.json` 的 `findings_json` 等字段按兼容方式读取；`text-edits` 按 revision 匹配，多个候选/不匹配时降级报告而非强改——该路径未用真机导出数据校准。
- 事后任务（post-meeting job）导入为静态历史，不自动续跑。
- 依据：`crates/engine/src/import.rs`（约 4065–4110、4588–4720 行及报告逻辑）、`crates/engine/tests/import_mac.rs`、`crates/engine/tests/windows_flow.rs`。

## D7 回声去重与“待确认”语义

- 隐藏回声的判定是 `hidden_echo && !restored && !needs_review && manual_text.is_none() && !speaker_override`；`possible_echo` 单独不隐藏。人工文本、人工改派、人工恢复、待确认都优先于自动隐藏。
- 恢复状态由恢复命令写入 `restored`；重跑去重时被人工保护的 M 段保留，不会重新隐藏。双轨缺轨或音频不足时 fail-closed，保留双轨。
- 依据：`crates/engine/src/echo.rs`（`is_hidden_echo`、`paragraph_groups`）、`crates/engine/tests/echo_fixture.rs`（16 用例）、`docs/specs/echo.md`。

## D8 双轨采集方案与验证边界

- 麦克风轨取默认输入设备；会议轨用 WASAPI 进程回环抓取飞书/飞书进程树（`feishu.exe`/`lark.exe`，QA 环境可用 `SHENGJI_TEST_AUDIO_TARGET` 指定目标进程），两轨独立写盘、不混音；会议进程离开后保持同一文件组等待/重连，记录中断事件。
- 平台探针（`Temp\rec-probe*.log`）验证过会议轨可独立捕获目标进程声音；`windows_flow::engine_dual_track_recording_isolates_target_process`（`scripts/test-dual-track.log`，19:39 通过）经 `engine.record_start/stop` + 440 Hz tone 助手验证两轨均落盘、帧数一致。
- 真实 UI 后续已两次录制并保存（_qa_labs/ui-real：“截图验证2”197,544 ms、mic 9,487,200 帧；另一场强退后恢复为 interrupted）；两次都只有麦克风轨，会议轨显示“正在连接飞书”，真实飞书会议、蓝牙/耳机切换、手动重连仍未实测。
- 依据：`crates/platform/src/recorder.rs`、`crates/engine/tests/windows_flow.rs`、`scripts/test-dual-track.log`、`Temp/rec-probe*.log`。

## D9 HUD 与截图柔光窗口

- HUD 为独立 Tauri 窗口（360×84，展开 480 高），透明、置顶、不抢焦点（`set_window_no_activate`）、不进任务栏、`exclude_window_from_capture`；默认停在主显示器工作区右下，`hud.move` 按显示器工作区夹取。
- 截图反馈用独立 `shutter` 窗口覆盖目标显示器，约 430 ms 后自动隐藏，并带 generation 防止上一帧光效串到下一张；截图落盘为 PNG + 附件 + 时间轴事件（`timeline.capture`）。
- 依据：`apps/desktop/src-tauri/src/main.rs`、`apps/desktop/src-tauri/src/hooks.rs`、`crates/engine/src/ops.rs`（`timeline_capture`）。
- 边界：真实 UI 已显示 HUD 紧凑条、spinner、正常态、展开态（ui-hud-1/2/3/4/expanded.png）；HUD 截图 3 次写入时间轴且 PNG 落盘（_qa_labs/ui-real 中 3 个 screenshot.png，画面为桌面且不含 HUD），录制期间保存了笔记与重点事件；gdi_display_capture_returns_valid_png 通过。GDI 原实现 DeleteObject 后读像素触发 0xc0000005（UAF），已修复；Mac 附件 Meetings/<id>/Timeline/... 路径已由 resolve_attachment_path 修复，真实缩略图正常。黑屏/权限拒绝、多显示器、DPI、绿勾/0.38 秒柔光、HUD 拖拽/收起/跟手性未验收；init_process_dpi 未见调用点。

## D10 全局快捷键

- 使用 Win32 `RegisterHotKey` 在独立消息线程注册四个动作：开始/结束录音、截图、记一笔、标记重点；设置页先试注册，失败保留旧键并记录 `hotkeyIssue`；默认键值来自 `HotAction::default_combo()`。
- 会中热键由处理函数检查当前会话：无会话时只有“录音”启动，其余动作忽略；`Ctrl+Shift+E` 也出现在向导示例中。
- 依据：`crates/platform/src/global_hotkeys.rs`、`crates/engine/src/ops_ai.rs`（`settings_hotkey`）、`apps/desktop/src-tauri/src/main.rs`、`apps/desktop/src-tauri/src/hooks.rs`。
- 边界：冲突提示、改键后同步托盘/向导/MCP、热键占用/吞键行为未实测。

## D11 云端转写与外部纪要模型

- 外部纪要模型走 OpenAI 兼容 `/chat/completions`（预设：百炼/DeepSeek/other），HTTPS 或 loopback HTTP；外部转写只支持 Qwen/百炼文件转写（工作空间专属 HTTPS 地址 + API Key），分轨上传 WAV、提交任务、轮询、回本机后处理；API Key 存 SecretStore，不写入导出/配置。
- 外发前必须取得 consent（`consent.issue`/`consent_valid`）；未确认则拒绝上传；云端稿重做命中缓存时不重复上传。
- 快照无真实 API Key/工作空间凭据，真实云端转写与外部模型 HTTP 仍未验收；720 s 注入时钟、限流/超时重试未验证。21:00 起以本机协议 mock 验证了 Qwen 转写（`cloud_qwen_mock` 3 passed：上传/提交/轮询/空轨回退/缓存/FAILED/未知状态）与自定义 OpenAI 兼容纪要（`remote_summary_provider_minutes_end_to_end`），并修复 provider.model 被忽略；真实百炼/DeepSeek 仍未验收。`cloud.rs` 的 5 个原有单元测试于 19:50 通过。
- 依据：`crates/engine/src/cloud.rs`、`crates/engine/src/intelligence.rs`、`crates/engine/src/ops_ai.rs`、`crates/engine/src/worker.rs`。

## D12 本机大模型与纪要生成

- 本机纪要使用 `resources\llama\llama-server.exe` 加载用户库中的 Qwen3-VL GGUF（可选视觉投影），由 `intelligence.rs` 启动/调用；缺模型时明确报 `MODEL_MISSING` 并指向设置，不静默切云。
- 真实生成已跑通（`scripts/test-local-minutes.log`，19:36，`review_wav_minutes_local_model` 通过；日志含纪要 markdown、任务、8 条引用与 1 条复核记录）。该测试只断言产出 markdown，未断言内容正确性、任务/负责人/期限质量或引用逐条校验；实测纪要存在负责人/期限偏差，不构成产品级质量验收。
- 依据：`crates/engine/src/intelligence.rs`、`crates/engine/src/worker.rs`、`scripts/test-local-minutes.log`。

## D13 声纹与说话人

- 声纹向量由 Speaker embedding 模型计算，向量经保护后存 SQLite；支持本人录入、从会议片段“记住声音”、手动绑定、候选确认/忽略、忘记。`voice.review` 接口支持确认/忽略候选；`voice.forget` 只删样本/档案，不清除历史手动改名。
- Windows 实时分人只做 diarization + 说话人候选名（“说话人 N”），`speaker.reidentify` 只重新分人并把标签映射回原说话人，不生成新的声纹候选建议；Mac 导入的既有 `voiceMatch`/`matchState` 可保留。
- 依据：`crates/engine/src/ops_voice.rs`、`crates/engine/src/worker.rs`（`run_reidentify_job`）、`crates/engine/src/import.rs`。
- 边界：声纹模型加载、录入、匹配、绑定/复核均未真实运行；候选自动建议在当前 Windows 流程中不完整（见矩阵 SPK-08）。

## D14 前端实现策略与当前缺口

- 页面/组件已覆盖：主窗壳与侧栏、准备页、录音页、HUD、会议详情（逐字稿/回放/检查器/替换/会话/事件/截图灯箱）、纪要、设置（常规/转写与纪要/模板/归档与集成/权限）、资料库（声纹/术语）、向导、截图灯箱/快门；CSS 分片与 `index.css` 已于 19:46–19:50 落盘，19:50:11 构建出 `dist`。
- 真实 UI 与 fixture 模式 UI 已验收并留存 24 张 real-ui（含 CDP 模拟浅/深色/高对比/reduced-motion、真实 Tauri QA 迁移预览/声纹/完成/库级 only、真实预检/向导重看/权限页/热键模态）、43 张 evidence/ui 截图（含 AI-04 stale/候选/历史/采用链）；观察到强退恢复、HUD 展开/截图/笔记/重点、真实录音结束保存与自动转写、向导第 1 步+跳过、真实播放推进、设置迁移/诊断入口与 `app.activate` 路由。前端 14 个测试文件/114 个单测通过（01:45 快照），check/build 有日志；仍缺端到端 UI 自动化、原生选择器点击与逐项规范对照。
- 依据：`apps/desktop/src/`、`apps/desktop/dist/`、`apps/desktop/src/styles/`、`scripts/cdp.mjs`。

## D15 测试与验收方式

- 引擎侧以 fixture 测试为主：`crates/engine/tests/{import_mac,archive_fixture,echo_fixture,windows_flow}.rs`，及 `crates/engine/src` 内 13 个单元测试。20:11 全量回归：13 单测 + 26 archive + 16 echo + 15 import_mac + windows_flow 2 passed/5 ignored；20:12 `--ignored` 5 用例重跑 5 passed（57.39s）。
- 测试中真实模型用例依赖本机资源：`resources/` 的 SenseVoice/Speaker、`Temp/tone-target.exe`（由 `crates/platform/examples/tone_player.rs` 构建）、以及 `D:\tools\_dl\models` 的 Qwen GGUF。它们不是通用 CI 自足测试。
- 规范包中的 scripts/verify-pack.py 是参考包清点脚本（引用 09-data、12-coverage 等目录）；scripts/mcp_smoke.py 也是参考包契约脚本。09-data/*.tools.json 已补齐，smoke 默认路径与 --prepared-lab 均可运行（scripts/mcp-smoke.log PASS）。
- 依据：`scripts/verify-pack.py`、`scripts/mcp_smoke.py`、`crates/engine/tests/`。

## D16 安装、升级、卸载与灰度

- 快照没有升级器（无 updater 插件/命令/协议）、没有灰度发布；最终 NSIS 安装包 21:12 已产出（含卸载程序）；本机隔离目录静默安装/启动/卸载基础路径已通过，但干净机、默认路径、快捷方式、升级/覆盖、保留用户库未验证；`SYS-01`/`SYS-05` 仍按保守口径记为已实现未实测，`SYS-03` 未实现；签名/MSVC 仍缺。
- 依据：`apps/desktop/src-tauri/Cargo.toml`、`tauri.conf.json`、`target/`、`scripts/`。

## D17 诊断包与通知

- 诊断包内容限定为版本、平台/架构、QA 模式、会议状态计数、任务 kind/stage/errorCode、模型状态/大小、音频与显示器摘要；不含录音、截图、逐字稿、姓名、路径、密钥。引擎命令 `diagnostics.export` 已实现；21:00 起前端在设置「归档与集成」提供入口，后端 zip 脱敏与前端 15 个迁移/诊断测试已通过；原生文件夹选择器未自动化点击。
- 后台完成/失败提示：保留 `app.notify` 事件，同时接入 `tauri-plugin-notification` 2.8.1 原生 Windows Toast（文案白名单仅「会后整理完成/失败」两对 spec 文案；`extra.meetingId`；`on_action` 调 `open_route`）。release 正常安装后实测 WPN 数据库与 PushNotification 事件 3052 收到两条通知；QA/test-library 不发送；锁屏未真实点击，Action Center 点击不走 `on_action`，取消/导入等其它文案未接 → `REC-13` 保持 `部分实现`。
- 依据：`crates/engine/src/ops_ai.rs`（`diagnostics_export`）、`apps/desktop/src-tauri/src/hooks.rs`、`tray.rs`、`apps/desktop/src/`。

## D20 通知与任务/回听/复核收尾（22:15）

- **通知**：见 D17；`hooks.rs::JOB_NOTIFY_COPY` 白名单防止逐字稿/路径/密钥误入通知；测试库/QA 只记录 `Logs/notify.log`；发送失败不影响任务。
- **任务/回听/复核**：`ops_coverage.rs`（13 普通 + 6 ignored 真实设备）验证真实 WASAPI 播放/切轨/seek/巡听/单重点/补记，取消/重试/模型切换/版本恢复/回声恢复，真实剪贴板/回收站/Skill 导入，纪要引用重算与 stale/误引/过期，`minutes.multi` 2–30 场/无稿提示，`vision.analyze` 本机视觉与远端门控。修复 `jobs.retry` 完成态、`transcript.select/restore/echo` 边界、`minutes` 引用、`minutes.multi` 校验、`skill.import` 解析、`clipboard.copy` 目标/格式、vision prompt OCR。
- **保留部分实现（22:15 快照；后续见 D23/D24）**：`JOB-06` 缺模型/资产/音频签名与长文分块检查点校验；`AI-12` 缺多会结果读取端口；`REC-13` 点击/Action Center 与多文案；`AI-10` 无独立前端入口与真实远端图片；`SPK-08` 无实时候选；`REC-01` 截图预检固定 ready。
- **测试**：workspace 普通测试（含 domain/store/engine 22/archive 26/echo 16/import 15/ops_coverage 13/windows_flow 5/shengji 4/assets 合约 1）通过；真实 ignored 9 用例 136.73s、ops ignored 6 用例 81.02s、cloud mock 3、FireRed mock 2 均通过；MCP smoke 与桥接 smoke 再次 ALL PASS。

## D18 MCP 实现方式与未验证状态

- MCP 采用同可执行文件内的 stdio JSON-RPC 2.0 服务：`--meeting-mcp`（全量 68 工具）、`--meeting-mcp --read-only`（21 个只读工具，第二层鉴权）、`--glossary-mcp`（仅术语候选导入）；工具 schema 内嵌在 `crates/engine/assets/mcp/*.json`。
- 21:00 起 L 3 + M 18 通过主实例命名管道桥接（`mcp_bridge.rs`）：bridge 文件在 `<root>/Temp/mcp-bridge.json`（无路径/密钥，仅 pipe/token/pid/库哈希），当前用户 ACL，每次启动随机 token/pipe；`mcp_bridge_smoke.py` 对真实 QA 桌面 ALL PASS。F/O 仍在 MCP 进程内执行、不转发；`--glossary-mcp` 提交仅入待审、会议工具被拒。`scripts/mcp_smoke.py` 仍 PASS（meeting 68 / glossary 1 / readonly 21 / statistics+T5+timeline+非法写拒绝）。MCP-02/03/04/05、TERM-04 均升为已验证；MCP 写回负责人/归档联动与源端差异、F/O 不取租约仍如实记录。
- 依据：`crates/engine/src/mcp.rs`、`crates/engine/src/mcp_tools.rs`、`crates/engine/assets/mcp/`、`scripts/mcp_smoke.py`、`progress/mcp.csv`。

## D19 最终收尾补强（21:15）

- **云与下载的本机协议验证**：`cloud_qwen_mock` 用本机 HTTP mock 覆盖 getPolicy、OSS multipart、提交、轮询、结果下载、两轨（meeting 云 6 段 + microphone 空轨回退 SenseVoice 2 段）、缓存重跑不重传、FAILED 删回执、未知状态留回执；`remote_summary_provider_minutes_end_to_end` 覆盖自定义 OpenAI 兼容端点与 Bearer Key；`assets_firered_mock` 用本机镜像覆盖真实 FireRed 文件/哈希、Range 续传、取消/重试，并随后真实跑 FireRed ASR（8 段/2 人/5 段落，与 SenseVoice 金标相似度 1.000）。两个 QA 开关（`SHENGJI_QA_CLOUD_ORIGIN`、`SHENGJI_QA_ASSET_ORIGIN`）均只在 `debug_assertions` + 显式 env 下生效，release 编译关闭；`cargo test --release -p shengji-engine --lib qa_loopback_hook` 通过。真实百炼/HuggingFace 仍无凭据/外网验收，相关条目证据列均写明 mock/镜像范围。
- **真实语音/数据操作**：真实声纹 learn/bind/forget（修复 clips 重叠判断符号错误）、真实 Qwen 命名、worker OCR+视觉纪要、timeline/speaker/skill/glossary/minutes/archive/diagnostics dispatch 测试通过；真实 ignored 9 用例 155.50s。15 秒本人声纹录入/候选、Mac 库级 Glossary/Voiceprints 仍是缺口。
- **前端**：新增 Mac 迁移与诊断包入口（设置「归档与集成」），fixture/测试同步；12 文件/94 用例通过；生产 JS 无 fixture 字符串；dist `index-BQbD0Lfe.js` / `index-Da32nFMm.css`。
- **最终构建**：NSIS 06:00 产出 286,930,910 B（SHA-256 `a840805c…fb67`，未签名）、release exe 21,460,480 B；正常安装与 `/S /NS /D=...` 静默安装/启动/卸载复验通过（含原生 Toast 投递与清理）；干净 VM、默认路径/升级覆盖/卸载保留库、MSVC/签名仍未验收。详见 `progress/FINAL-BUILD.md`。

## D21 Mac 库级导入与真实 QA 迁移（23:20）

- **契约**：`migration.run` 新增 `includeGlossary`（默认 true）、`includeInbox`/`includeVoiceprints`/`voiceConsent`（默认 false）；preview 把前三项绑定 token，确认须一致（不一致 `STALE_REVISION`）；`voiceConsent` 仅确认时生效，声纹勾选未同意→`NO_CONSENT`；preview/confirm 的 `Migration.library` 与报告 `library` 同形。`Migration` 增可选 `library`（JSON Value，故只保留 PartialEq）。
- **实现**：Glossary 分类（内置 3 + 自定义、上限 6、重名跳过）、术语按规范化标准合并/补缺/不覆盖 policy/category/note、冲突报告；Inbox 仅 `includeInbox` 时建 `pending` 批次（不自动应用）；Voiceprints 按 version=1+Windows 模型版本/维度整库兼容判定、仅本次新导入会议/已确认/非回声/帧区间有效样本、consent 记录、DPAPI 向量、owner 不沿用、verified 重算、唯一键幂等、档案不覆盖；`summary-settings` 模板导入为未激活项，connection/密钥不导入；库级与会议同事务提交，失败全回滚（`library_import` 7 + `import_mac` 15 通过）。
- **真实 QA 迁移**：QA-only env `SHENGJI_QA_MIGRATION_SOURCE` 替代原生选择器（仅 `cfg.qa`；release 不读），真实 Tauri 窗口完成预览→切 Inbox 自动重预检→声纹同意门控→确认；DB：meeting 1、terms 3、categories 6、term_batches 1 pending、skills 4（Mac 周报 origin=mac-import active=0）、profiles 0；库级 only 二次导入与主窗/Skill/资料库刷新通过。截图与日志见 `progress/evidence/real-ui-migration-*.png`、`migration-ui-probe.log`。
- **未做**：已提交导入的库级用户级撤销（无来源映射）；原生 Windows 文件夹选择器自动化；Mac 库级 Voiceprints 的真实模型正例（engine 注入维度通过；QA 源 owner 无样本按规则跳过）；text-edits revision 实机校准。

## D22 长会/任务优先级与 retry 校验（23:20）

- **长会/纪要**：`jobs_long_qa` 20 用例（10+9 mock 端到端 + 真实 JOB-09）：75/120 分钟 900/1440 段，6/9 chunks，37 refs valid、32 tasks/1 decision/2 points/6 pending/5 findings；修复跨 chunk 引用越权、跨 doc 多 active minutes、queued cancel 卡 cancelling、retry 活动 Job 的 UNIQUE→INTERNAL、空稿先建 Job。AI-04 有 manualText 直接 active/无 stale/adopt、AI-11 审计窗/跨窗 reconcile/checkpoint 表等缺口如实保留 `部分实现`。
- **JOB-02**：store v4 增 `priority`/`enqueue_seq`（v3→v4 回填）；auto=50、交互/retry=80、FIFO；同请求合并、同键不同模板 BUSY、queued mode 升级合并、跨 kind 单写锁；录音/导入/输入检查/声纹登记期间暂停 dequeue（QA hook + 真实 enrollment/import 验证）；retry 保留高 priority。仍缺真实桌面运行中让路/worker 串行、`dedupe_key`、scheduler 子进程实测 → `部分实现`。
- **JOB-06**：retry 前只读校验（失败不改 Job/attempt/时间、0 模型调用）：consent/`NEEDS_CONFIRMATION` 新同意门槛、模型/资产、音频/import 源/截图、目标版本/模板/笔记/输入哈希；旧 attempt 迟到结果忽略。仍缺 `NEEDS_CONFIRMATION` 生产端、`checkpoints` 表/output_sha256/阶段续跑、部分快照与真实路径 → `部分实现`。

## D23 AI-12 跨会读取 / MCP 跨会行为与 REC-01 真实预检（00:10）

- **`minutes.multiRead`**：新增只读 dispatch 端口（`jobId` → `job_results`），返回 jobId/kind/stage/attempt/createdAt + markdown/meetingIds/sources/missing/truncated/partial（可选 references 透传）；错误：缺 jobId `INVALID_REQUEST`、非 multi `WRONG_SCOPE`、未完成/无结果/不存在 `NOT_FOUND`；不查首场 meeting、不泄漏 path、不写表。`jobs_long_qa` 覆盖 3 会（A 正常/B 截断 12k/C 无稿）、失败陈旧结果、重试 attempt 2、首场被 trash 仍可读。`minutes.read` 单会语义不变。
- **MCP 跨会工具**：`get_multi_meeting_context`（1–30 场按 mcp.md；预算截断/缺失/不串会/只读）与 `generate_multi_meeting_summary`（remote `confirm_external` + consent、未覆盖会议兜底行、同步返回不落库；真实本机 Qwen3-VL 通过；不建 Job/不改单场 minutes）行为测试；68 工具未增删。`minutes.multi` worker 不持久化逐条 references、无版本快照哈希/逐条 bigram 校验，属范围外缺口。
- **REC-01**：`record.preflight` 改为执行真实主屏捕获（`capture_display`+`validate_png`），失败返回 error；QA 首屏实际返回 screenshot ready（2880×1800），新增 ignored 测试 `record_preflight_probes_real_screenshot`；捕获失败注入未测。
- **SPK-10**：真实 UI 15 秒录入尝试（TTS→麦克风）完成采样并正确给出失败文案“没有足够一致、清晰的独立发言片段，未保存声纹。”，DB 无半成品；真实成功录入仍未达成，维持 `已实现未实测`（`voice-enroll-probe.log`）。
- **统计**：140 已验证 / 4 已实现未实测 / 1 部分实现 / 1 未实现。

## D24 SPK-08 实时候选 + 真实 UI 小项与最终包（01:00）

- SPK-08：`Engine::voice_candidate_decisions` 接入初转写与重新分人；阈值 0.66/0.60/0.06、轨罚 0.05、同场排除、占用名/同档案多候选全丢、维度兼容；只写 candidate+profile_id，不改名/不写 samples；6 纯函数 + 5 真实模型 ignored（review.wav avg=0.9375、Mac 克隆 1.0、同场排除/唯一性/拒绝与确认保护）；未做 automatic 自动改名/suggested/确认补样本/is_owner/source 链/Windows 金标校准。
- BOOT-04 单例、BOOT-02 向导重看、SET-04 权限页、SET-05 热键模态、LIB-12 打开会议目录均真实 UI 实测；证据见 `boot04-single-instance.log`、`boot02-guide-reopen.log`、`set04-permissions-ui.log`、`set05-hotkey-ui.log`、`lib12-reveal-ui.log` 与对应截图。
- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；workspace 140/29；正常安装/Toast/卸载与静默安装通过。统计 103/36/6/1；部分实现：REC-13。

## D25 JOB-02 排队收口、PLAY-04/SET-02 与最终包（01:30）

- JOB-02：schema v5 `dedupe_key`（全量回填、job_dedupe_live 全局单飞、旧重复行保最早+后缀、直插 trigger、yield_requested）；minutes_multi/title/vision/import 单飞；运行中让路（QA hook + DB flag；30min 两 chunk 暂停/恢复/取消/retry/recover）；真实桌面录音 gating（v4→v5 迁移后复测）；`jobs_long_qa` 24 passed。未做：进程/IO 降优先级、真实子进程 scheduler/2s 杀进程、终态复用旧 Job、旧重复活动行自动合并。
- PLAY-04：真实 UI 时间轴截图/笔记/重点点击回听定位（6180/8690/12690ms）。SET-02：真实 UI 悬停 tooltip。
- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；workspace 145/29；正常安装/Toast/卸载与静默安装通过；统计 106/34/5/1；部分实现：REC-13。

## D26 AI-10 按功能范围复核（01:40）

- 本机真实 OCR+Qwen3-VL vision、文字非空仍分析画面、远端禁图/仅 OCR/data URL 门控（mock）、worker 纪要读图/证据通过；无独立 UI（功能经 worker 集成）、真实远端图片服务暂缓（仅 mock）、内容质量需人工复核 → AI-10 升 `已验证`（范围明示）；部分实现 4：REC-13、AI-04、AI-11、JOB-06；统计 107/34/4/1。

## D27 AI-04 收口与前端历史/采用 UI（01:50）

- 后端 schema v6 + `Minutes.active/stale` + 候选/adopt/stale/edit-owner 历史；mock provider 测试通过；范围：manualText 触发候选、仅人工负责人仍承接 active、base URL/审计版本不在 stale 快照、adopt 无 expectedRevision。
- 前端 18 文件/127 用例 + fixture 操作链（stale→manual→候选→历史→采用）；新 dist `index-DB9aCT_q.js`/`index-B1vuofMp.css`；真实 Tauri 生成未点击（标准 resources 无本机 Qwen）。AI-04 升 `已验证`；部分实现 3：REC-13、AI-11、JOB-06；统计 108/34/3/1。

## D28 AI-04 收口后的最终包（02:00）

- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；workspace 147/29；jobs 26、windows 9、cloud 3；前端 18 文件/127 用例；正常安装/Toast/卸载与静默安装通过。
- AI-04 已验证（候选/adopt/stale/edit-owner 历史；真实 Tauri 生成未点击）；部分实现 3：REC-13、AI-11、JOB-06；统计 108/34/3/1。

## D29 真实 UI 补验、AI-09 修复与 JOB-06 A/B（02:40）

- 真实 UI 12 项升 `已验证`；AI-09 修复引擎/Mac 纯文本引用不可点（`lib/markdown.tsx` + 3 测试；前端 15/117）；JOB-06 A NEEDS_CONFIRMATION 生产端 + B job_checkpoints v7/minutes chunk 校验落地，C 快照校验等剩余 → 保持 `部分实现`。
- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；workspace 149/31；jobs 28、cloud 5、windows 9；正常安装/Toast/卸载与静默安装通过；统计 121/21/3/1。

## D30 ARC-06 与 JOB-06 恢复/检查点/UI 映射（03:10）

- ARC-06 升已验证；JOB-06 B host 崩溃恢复 + Qwen 篡改续查 + 前端 NEEDS_CONFIRMATION 确认后重试落地，A 五类快照校验/ASR 检查点专项/真实云未做 → 保持部分实现；前端 18 文件/127 用例；统计 122/20/3/1。

## D31 ARC-06/SYS-07 与 JOB-06 恢复/UI 后的最终包（03:20）

- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；workspace 150/32；jobs 29、cloud 6、windows 9；前端 18/127；正常安装/Toast/卸载与静默安装通过。
- ARC-06、SYS-07（模拟媒体范围）升已验证；JOB-06 保持部分实现（A 五类快照校验、ASR 检查点专项、host accepted 全链路、真实云未做）；统计 123/19/3/1。

## D32 JOB-06 收口与 TXT-16 修复（03:50）

- JOB-06 已验证（A 五类快照/retry STALE、B ASR 检查点续跑/篡改、前轮 host 恢复/Qwen 篡改/UI 映射；真实云/旧 checkpoints 表/运行期二次校验为范围外）；TXT-16 修复后已验证（真实 UI 复测 + engine 9 用例；金额旧语义）。
- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；workspace 160/33；jobs 30、cloud 6、windows 10；前端 18/127；正常安装/Toast/卸载与静默安装通过；统计 126/17/2/1；部分实现：REC-13。

## D33 SYS-05 与 AI-11 审计子集（04:20）

- SYS-05 升已验证（自定义路径卸载保留用户库/模型/归档哨兵、无 Run 残留；默认路径/干净 VM 未验）；AI-11 补审计窗/保守 reconcile/检查点/STALE/时间格式，仍部分实现（仅 ≥1h 审计、本地无 grammar、reconcile 子集、无结构化覆盖字段）；统计 127/16/2/1。

## D34 SYS-05 与 AI-11 审计子集后的最终包（04:30）

- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；workspace 172/33；jobs 36、cloud 6、windows 10；frontend 18/127；正常安装/Toast/卸载与静默安装通过。
- SYS-05 已验证；AI-11 仍部分实现（审计仅 ≥1h、本地无 grammar、reconcile 子集、无结构化覆盖字段/合并检查点、真实云审计质量）；统计 127/16/2/1。

## D35 AI-11 审计覆盖/grammar 与 QA 音频注入（05:10）

- AI-11：审计覆盖所有内置会议（含短会；改过的内置模板/自定义 Skill 跳过）；本地审计 GBNF grammar（远程不发）；结构化覆盖写入 findings.reason（无 schema 变化）；合并为确定性本地步骤并记录元数据；引用紧凑空格保持既有约定；仍部分实现（§5.7 全量 reconcile、真实云/远程审计质量、typed 覆盖字段、失败窗明细/位图、本地无重试）。
- QA-only `SHENGJI_QA_AUDIO_SOURCE` 替代音频选择器（仅 cfg.qa；release 不读），用于 LIB-06 真实 UI 导入复测；LIB-06/MODEL-07/SPK-05 升已验证；HUD-07 焦点回原应用不可测（锁屏）保持未实测。
- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；workspace 176/33；jobs 39、cloud 6、windows 10；前端 18/127；统计 130/13/2/1。

## D36 AI-11 §5.7 核心与最终包（05:50）

- AI-11 升已验证（附范围）：owner/due 证据抽取/验证、跨段改派/改期/取消 verify、12s/echo 去重、五段摘要兜底；保留结构化首稿而非 Mac Markdown 首稿 review；真实云/长录音质量未测。
- TXT-08、HUD-02 升已验证；SPK-10 仍因音频会话不可用未成功；最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；workspace 180/33；jobs 42、cloud 6、windows 10（168.58s）；统计 133/11/1/1；部分实现：REC-13。

## D37 HUD-09/SPK-12/MODEL-08 补验（06:00）

- HUD-09、SPK-12、MODEL-08 按范围升已验证；HUD-10 实际全局按键因锁屏/SendInput 失败未测；产物仍为 06:00 最终包（无代码改动）；统计 136/8/1/1；剩余未实测 REC-06/07/08、HUD-07/10、SPK-10、SYS-01/08；部分实现 REC-13；未实现 SYS-03。

## D38 REC-06 target 离开/返回真实测试（06:20）

- Windows 全局 target 离开/返回真实引擎测试通过（waiting→手动 reconnect→live、同文件组续写、incident 收尾）；REC-06 升已验证（UI 未点）；测试仅新增，无产物改动；windows ignored 11 passed、workspace 180/34；统计 137/7/1/1。

## D39 REC-07 真实输入设备切换（06:30）

- 系统默认输入 AMD→UU 虚拟切换：Live 中断提示/incident/继续录音/收尾通过，默认已恢复；REC-07 升已验证；REC-08 UI 重连按钮未稳定触发（保持未实测）；统计 138/6/1/1；产物仍 06:00 最终包。

## D40 HUD-10 冲突/失败保留与 REC-08 轮询（06:40）

- HUD-10 升已验证（Win32 占用→BUSY/prefs 不变/issue 记录；释放后重试/恢复默认；真实按键触发未测）；REC-08 UI 按钮 25ms 轮询未捕获（保持未实测）；统计 139/5/1/1；产物仍 06:00 最终包。

## D41 通知文案/取消通知与最终包（07:00）

- REC-13 文案对齐完成/失败并新增运行中取消通知；WPN XML 新文案与 QA 取消日志已验证；排队取消/单文案/真实点击仍缺；仍部分实现。
- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；workspace 180/34；jobs 42、cloud 6、windows 11（225.20s）；前端 18/127；统计 139/5/1/1。

## D42 REC-08 失败态 UI 重连（07:10）

- 权限拒绝制造 meeting failed → Live 立即重连 → 恢复权限再点 → silent/按钮消失/incident 收尾；只重连会议轨、mic 持续；REC-08 升已验证（失败态注入，真实设备故障未测）；统计 140/4/1/1；产物仍 06:00 最终包。

## D43 剩余项阻塞与目标 blocked（07:20）

- SPK-10 以 UU 虚拟扬声器/麦克风再试仍因音频输出不可用失败；HUD-07/SYS-01/SYS-08 受锁屏/无干净 VM/单显示器限制；REC-13 点击/Action Center 与 SYS-03 更新端点/签名基础设施缺失。
- 140/146 已验证；剩余 4 项未实测 + 1 项部分实现（REC-13）+ 1 项未实现（SYS-03）均需外部条件；目标标记 blocked，条件满足后可恢复。

## D44 GitHub Release 上传（08:50）

- 应用户要求仅上传软件、不上传源码：在现有公开仓库 `Treeylin/Shengji` 创建 Pre-release `v1.0.0-windows.1`（target main，未新增仓库文件/未上传 Windows 源码），资产为安装包、SHA256SUMS、THIRD-PARTY-NOTICES；平台 digest 与本地哈希一致。
- 发布链接：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.1

## D45 交互/UI 修复与 V1.1 暂缓（22:00）

- 悬浮侧栏/检查器、右侧菜单三按钮收放、HUD 向下展开与停止销毁、归档按钮语义与原生选择器 COM 线程修复、转写三选一单选框、Skill 按钮归位、迁移入口 V1.1 暂缓、外部 AI 卡片重复入口移除、导入音频图标重绘。
- `SYS-04` → 不适用/受阻（V1.1 暂缓，后端保留）；统计 139/4/1/1/1；前端 113 passed/14 skipped；后端 180/34、jobs 42、cloud 6。

## D46 基线切换为 Mac 构建 74（2026-12-17）

- 交接包（`D:\R\ShengjiHandoff\Shengji-Handoff`）验包 PASS；正式基线改为 Mac 1.0.0（构建 74）；构建 75 只作候选实验，不默认并入。
- 63 对双轨“听辨”分类为待复核线索，**不作为人工真值**；不得引用 24 对可折叠、旧准确率或 75 改进率作为验收依据。
- 旧 146 项继续按 59–66 口径保留；新 28 行 W74/W75 矩阵单独跟踪：`progress\WINDOWS-74-MATRIX.csv`、`progress\WINDOWS-74-ALIGNMENT.md`。
- 差距结论：W74 9 项有旧证据待复验、4 项已实现待补验收、11 项部分实现、1 项未实现；W75 3 项为实验。S1 已落 EchoExcerpt 数据层（迁移 008、schema 8、稳定 id 映射、TS readingText）；生成算法/复核 UI 待做。先补 74 echo 数据层/插话保护，再 67 术语本场范围、68–70 声纹、71–72 复核。



