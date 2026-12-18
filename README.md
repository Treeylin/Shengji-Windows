# 声迹 Windows 版（候选实现）

本仓库是 Windows 11 x64 版声迹的源码仓（Tauri 2 + React 18 桌面壳、Rust 本地引擎、本机 ASR/分人/声纹、本机 Qwen3-VL 纪要、Glossary 校对、Markdown 归档、Mac 资料导入和 MCP stdio 服务），当前以 **Mac 1.0.0 构建 74** 为正式对齐基线；Mac 构建 75 仅作候选实验参考，未并入正式。

> **当前状态：内部候选版，不是完整 74 验收。** 最新发布/安装为 Windows 增量 `.15`（2026-12-18）；W74 28 行矩阵：有旧证据待复验 8、已实现待补 74 验收 7、部分实现 9、未实现 1（W74-12）、W75 实验项 3。当前源码的 echo 链、术语本场范围、读取刷新、迁移备份、声纹 automatic 与 UI 反馈修正已实现；声纹 suggested、Qwen 逐词切句/`sharedEdge`、SpeechReview、W74-12、自动学别名、应用内回滚/干净机/签名等仍未完成。以 [progress/WINDOWS-74-ALIGNMENT.md](progress/WINDOWS-74-ALIGNMENT.md)、[progress/WINDOWS-74-MATRIX.csv](progress/WINDOWS-74-MATRIX.csv)、[progress/STATUS.md](progress/STATUS.md) 和 [progress/handoff-74-75/FINAL-HANDOFF-2026-12-18.md](progress/handoff-74-75/FINAL-HANDOFF-2026-12-18.md) 为准。本仓库为**源码快照**：不包含 `resources/` 模型与运行时二进制、安装包、QA 库、日志/截图证据（见 `.gitignore`）；换机器构建前需准备 `resources/`（从原机复制或按文档准备模型）。

## 产物

| 产物 | 路径 |
|---|---|
| 未签名 NSIS 安装包（构建后） | `target\release\bundle\nsis\声迹_1.0.0_x64-setup.exe` |
| Release 可执行文件 | `target\release\shengji.exe` |
| QA 构建（支持 `--test-library`） | `target\debug\shengji.exe`（`cargo build -p shengji --features qa`） |
| 前端生产构建 | `apps\desktop\dist\` |
| 真实 UI / 夹具 / 测试证据 | `progress\evidence\` |
| 第三方许可与声明 | `THIRD-PARTY-NOTICES.md`、`licenses\`、`resources\THIRD-PARTY-NOTICES.md` |

## 环境

- Windows 11 x64（本机验收：22631，中文，普通用户）。
- WebView2 Runtime（本机 149.0.4022.98）。
- 本机使用 Rust GNU stable 1.100.1（`D:\tools\rust`）与 WinLibs MinGW GCC 16.2.0（`D:\tools\mingw64`）；Node 24/25；Tauri CLI 2.13.1；NSIS 3.13 由 Tauri 打包器下载。
- 发布规范要求 Rust MSVC stable + Visual Studio C++ 构建工具 + Windows SDK 与代码签名；当前机器没有 MSVC/Windows SDK、无管理员、无签名证书，本构建因此是 **GNU 未签名内部候选版**。`scripts\cargo.cmd`、`scripts\pnpm.cmd`、`scripts\tauri.cmd` 封装了本机工具路径；换机器请按环境修改或直接使用 PATH 中的命令。
- 本机运行时资源位于 `resources\`：SenseVoice、Speaker（pyannote segmentation-3.0 + 3D-Speaker ERes2Net）、Silero VAD、标点模型、sherpa-onnx 1.13.8、llama.cpp b13146 及许可文件。Qwen3-VL 与 FireRedASR2 模型不随包，由设置页下载（本机验收用手工缓存就位，下载器未完成真实下载验收）。

## 构建与测试

```powershell
# 前端
.\scripts\pnpm.cmd check    # tsc --noEmit
.\scripts\pnpm.cmd test     # vitest：12 个文件 / 107 个用例
.\scripts\pnpm.cmd build    # 生产 dist（不含 fixture）

# 引擎/工作区
.\scripts\cargo.cmd test --workspace -j 2   # 必须 -j 2；默认并行曾触发页面文件 mmap 错误
.\scripts\cargo.cmd test -p shengji-engine --test windows_flow -- --ignored --test-threads=1 --skip assets_download_firered_verifies_hashes
.\scripts\cargo.cmd test -p shengji-engine --test cloud_qwen_mock -- --ignored --nocapture
.\scripts\cargo.cmd test -p shengji-engine --test assets_firered_mock -- --ignored --nocapture

# MCP 冒烟与主实例桥接（需 QA exe；桥接冒烟要求无其它声迹实例运行）
.\scripts\cargo.cmd build -p shengji --features qa
python .\scripts\mcp_smoke.py .\target\debug\shengji.exe
python .\scripts\mcp_bridge_smoke.py
# 期望 PASS meeting 68 / glossary 1 / readonly 21 / statistics...

# 生产 release + NSIS（约 10 分钟）
.\scripts\pnpm.cmd build
Set-Location apps\desktop
..\..\scripts\tauri.cmd build --bundles nsis
```

真实模型/设备用例（`windows_flow --ignored`）需要 `D:\tools\_dl\models` 中的 Qwen 模型（或设置 `SHENGJI_MODEL_CACHE`）、音频输出设备，以及 `Temp\tone-target.exe`（可由 `crates\platform\examples\tone_player.rs` 构建后复制）。详见 [progress\evidence\README.md](progress/evidence/README.md)。

## 运行

- 安装包/EXE 正常启动后使用 `%LOCALAPPDATA%\Shengji`（或安装器选择的资料库位置）作为默认资料根。首次进入显示 8 步向导；主窗关闭隐藏到托盘，HUD 在录音时显示。
- QA 构建可用 `--test-library <绝对路径>` 指向隔离库；正式构建拒绝该参数，也会拒绝与正式库重叠的测试库。
- 隔离验收示例：

```powershell
# 1) 准备真实库（Mac 样例可直接由 MCP 自动导入，仅 QA + 测试库）
New-Item -ItemType Directory -Force D:\shengji-win\_qa_labs\ui-real | Out-Null
Copy-Item D:\shengji-win\fixtures\Mac-Example\* D:\shengji-win\_qa_labs\ui-real -Recurse -Force
.\target\debug\shengji.exe --meeting-mcp --test-library D:\shengji-win\_qa_labs\ui-real

# 2) 调试/验收窗口（WebView2 远程调试，仅测试使用）
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS='--remote-debugging-port=9223 --remote-allow-origins=*'
.\target\debug\shengji.exe --test-library D:\shengji-win\_qa_labs\ui-real --resources D:\shengji-win\resources
# 另开脚本联调：node scripts\cdp.mjs --list / --shot ...
```

生产 release 加载内嵌的 `apps\desktop\dist`，不依赖开发服务器。直接 `cargo build` 的调试二进制按 Tauri 约定加载 `devUrl`（`http://localhost:1420`），需另起静态服务（指向 `apps\desktop\dist`）或 Vite 开发服务；上面的 QA 示例即通过本地静态服务加载真实前端。MCP 配置可在设置页「归档与集成」复制，或由 `mcp.config` 输出。

## 目录

```
crates/domain      DTO/枚举/领域常量
crates/store       SQLite 迁移（001–003）、WAL、outbox、请求幂等
crates/platform    Win32：双轨录音/进程回环、播放、GDI 截图、WinRT OCR、DPAPI、全局热键、窗口/剪贴板
crates/engine      ASR/分人/回声/术语/纪要/本机 Qwen/云端适配/归档/导入/worker/dispatch/MCP
apps/desktop       React 前端与 Tauri 2 壳（窗口、托盘、HUD、快门、单例、事件泵）
resources          随包模型与二进制；licenses/ 为许可文本
fixtures           真实样例（Mac-Example、review.wav、echo、归档样例）
docs/specs         从规范包提取的权威行为说明
progress           状态、验收矩阵、决策、审计笔记、证据
```

## 已实现并验证的主链路

- **导入/转写**：Mac 资料导入（15 个测试，金标字段/冲突/回滚/人工层）；真实 SenseVoice + Speaker 分人 + 术语校对（review.wav → 8 段、2 说话人）；真实 UI 录音结束保存后自动入队并完成转写。
- **本机 AI**：llama.cpp 启动 Qwen3-VL（文本/视觉）生成纪要、任务、引用与复核；真实生成已跑通，内容质量未达金标（例如个别任务/依据需要重试）。
- **音频与截图**：双轨隔离（440 Hz 目标进程 + 麦克风）、真实 HUD 截图 3 次、GDI 使用后释放崩溃已修复并回归、WinRT OCR 夹具识别、真实播放推进。
- **任务/回听/复核**：真实 WASAPI 播放下切轨、seek、巡听、单重点与补记；排队/运行中取消、失败重试、模型切换、上版恢复、回声恢复；真实剪贴板、回收站、Skill 导入；纪要引用重算/过期/误引审计、跨会议 `minutes.multiRead` + MCP 上下文/生成（mock 与真实本机 Qwen）、`vision.analyze` 本地 OCR+Qwen 视觉与远端门控。
- **长会/任务复核**：75/120 分钟分块/合并/引用/findings、纪要取消/重试/检查点、重新生成与历史、空稿拒绝、真实短会重分人；jobs 优先级/FIFO/合并/跨 kind 锁与录音/导入/声纹登记 gating；retry 前校验（consent/模型/资产/音频/源/模板/目标版本）。
- **声纹候选**：初转写与重新分人后按阈值生成 candidate（review.wav avg=0.9375、Mac 克隆 1.0；同场排除/唯一性/拒绝与确认保护），UI 候选确认/忽略链路；automatic 自动改名/suggested/确认补样本未做。
- **Mac 库级迁移**：真实 Tauri QA 流程导入 1 场会议 + 术语 3/分类 3/Inbox 1(pending)/模板 1（未激活），库级 only 二次导入；DB/主窗/Skill/资料库刷新核对；声纹按版本/维度/样本/consent 规则实现（engine 注入维度测试；QA 源 owner 无样本按规则跳过）。
- **会话与设置小项**：二次启动单例激活原窗、设置重看向导/跳过退出、权限页真实麦克风/截图检查、热键模态真实改键、更多菜单打开会议目录（Explorer）、关窗到托盘/录音退出保护、CDP 深色/高对比/reduced-motion；均已实测（部分按证据列限定范围）。
- **后台通知**：原生 Windows Toast 对任务完成/失败实测投递（WPN 数据库与事件 3052），QA/测试库抑制，`app.notify` 兼容，`on_action` 注册并用同路由验证打开会议。
- **声纹与模型**：真实 sherpa 声纹嵌入 + Mac 样例完成学习（3 个样本）/绑定/忘记；FireRedASR2 真实转写 8 段/2 人（与 SenseVoice 金标相似度 1.000）；模型下载器经本机镜像验证 Range 续传、取消/重试、哈希与扫描。
- **归档/去重**：Markdown 归档 2761 字节逐字节金标与 26 个测试；回声去重 16 个真实固件测试。
- **桌面**：真实 Tauri 窗口与 IPC：首页、逐字稿（含缩略图）、AI 纪要、设置、资料库、HUD 紧凑/展开、首次向导、崩溃恢复、强退恢复；设置「归档与集成」已接入从 Mac 迁移与诊断包导出；HUD 命令白名单（不能删除会议/导出/改设置）。
- **MCP**：stdio JSON-RPC、68 会议工具 + 1 术语入口 schema 与 `mcp_smoke.py` 全 PASS；只读 21 个工具；47 个离线工具可执行；L 3 + M 18 共 21 个工具已通过主实例命名管道桥接驱动真实桌面（真实录音/播放/声纹/任务，`mcp_bridge_smoke.py` ALL PASS）；`get_multi_meeting_context`/`generate_multi_meeting_summary` 行为已测（含真实本机 Qwen）；`--glossary-mcp` 提交仅入待审。

## 已知缺口与阻塞

1. **MCP 边界**：L/M 经主实例桥接；F/O 仍在 MCP 进程内直连（未走桥接/租约），主实例运行时 F 写未跨进程；MCP 工具写回纪要负责人/归档联动与源端仍有差异。
2. **真实云端**：百炼 Qwen 云端转写、外部 OpenAI 兼容纪要与 FireRed 外网下载均只在本机 mock/镜像通过协议/缓存/错误分支/真实文件哈希；真实百炼/DeepSeek/HuggingFace 需凭据与公网验收。
3. **Windows 发布**：无 MSVC/Windows SDK、无代码签名、未在干净 VM/默认路径/快捷方式/升级覆盖/卸载保留用户库场景验收；自动更新未实现；未做灰度。
4. **通知/声纹/导入**：原生 Toast 已实测投递，但锁屏未真实点击，Action Center 点击不走 `on_action`（插件限制），取消/导入等多文案未接；15 秒本人声纹成功录入未达成、声纹候选（candidate）已实测但 automatic/suggested/确认补样本未做；Mac 库级 Glossary/Inbox/Voiceprints/模板已实现并通过真实 QA 迁移流程，但真实模型正例声纹导入、原生文件夹选择器和已提交库级撤销未验收。
5. **UI/任务缺口**：`minutes.audit`、`minutes.multi`、`transcript.dedupe`、`vision.analyze` 等前端入口未接（`minutes.multiRead` 已提供后端读取，MCP 跨会工具已测）；`jobs.retry` 已补 retry 前校验但缺 `NEEDS_CONFIRMATION` 生产端与 `checkpoints` 表/完整快照，JOB-02 缺真实桌面 gating 与运行中让路；部分控件仅 fixture 测试；多屏/DPI、真实 OS 高对比/旁白、托盘/热键实际按键、HUD 绿勾/柔光/连拍未验；HUD 隐藏仅本地胶囊、无独立灯箱窗口（主窗内覆盖层可用）。
6. **本机模型质量**：Qwen3-VL 2B 生成的行动项/结论可能需人工复核；内容不应当自动发布。
7. **安全**：`tauri.conf.json` CSP 仍为 null；HUD 白名单在 dispatch 层实现，其余窗口共享能力；未做正式安全评审。

## 许可

见 [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)。模型权重再分发条款在对外发布前必须由发布负责人复核。
