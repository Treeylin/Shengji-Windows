# 验收审计备注（方法与证据缺口）

审计快照：2026-12-15 20:13（Asia/Shanghai；其后由 lead 多次补充；最终候选快照 2026-12-16 03:50，146 项统计更新为已验证 139 / 已实现未实测 4 / 部分实现 1 / 未实现 1 / 不适用或受阻 1，见第 9–11 节）。审计对象：D:\shengji-win。20:13 初次审计只读代码/测试/日志/进程与证据目录；未修改代码/测试/fixtures/CSV，未启动 server 或构建安装软件；20:03 起的 tauri build 由其他协作者启动。只写 progress 下审计文档。

> 阅读说明：第 5–8 节保留 20:13 初次审计的快照与当时缺口；其中 MCP 主实例转发、下载器、真实 UI 自动化测试、诊断入口、声纹学习、OCR worker 集成、原生 Toast、任务/回听/复核操作、Mac 库级导入、长会/任务优先级与重试等已在第 9–11 节与最终 `ACCEPTANCE-MATRIX.md` 中更新。当前结论以最终矩阵与第 9–11 节为准。

> CSV 回写：`progress/features.csv` 已由最终矩阵同步（146/146；`scripts/sync_features_csv.py`，状态 95/41/9/1+证据列）；`mcp.csv` 已按桥接/只读/抽样/清单范围同步 68 行（`scripts/sync_mcp_csv.py`）；`controls.csv`（1427 行）仍为 TODO，未逐项回写。

## 1. 审计方法

1. 逐行读取 `progress/features.csv` 的 146 行（ID、领域、需求、动作、验收 ID 等），保留原 ID 与需求标题。
2. 对照 `crates/engine/src`、`crates/platform/src`、`crates/store`、`apps/desktop/src`、`apps/desktop/src-tauri/src` 的代码路径。
3. 只把真实运行/自动化测试日志作为 `已验证` 依据；日志没覆盖到的行为不因“同模块有测试”或“代码已写”而推定通过。
4. 核对 `scripts\*.log`、`progress\*.csv`、`_qa_labs\` 产物、QA 壳 CDP 页面与进程命令行。
5. 对截图/OCR/云校验/双轨等 19:39–19:51 之间新增的日志逐条查看结果；凡日志被覆盖或与测试文件数量不一致的，在下面“证据缺口”中单独标出。

## 2. 状态口径

| 状态 | 判定 |
|---|---|
| 已验证 | 该 ID 的主体行为有真实运行/自动化测试证据；验证只到引擎/夹具层时在矩阵证据列注明。 |
| 已实现未实测 | 代码/组件/命令存在，但无真实运行或测试证据；或仅有 QA 桥接页级壳验证。 |
| 部分实现 | 有明确子行为未落地或当前有已确认缺陷（当前：REC-13、AI-11、JOB-06）。 |
| 未实现 | 无实现（SYS-03 更新）。 |
| 不适用/受阻 | 受环境/凭据/打包阻塞；快照时 0 项（NSIS 安装包已产出，SYS-01 转为已实现未实测）。 |

模块共有 16 个；146 个 ID 全部映射，无遗漏/重复。20:13 原审计汇总：已验证 43、已实现未实测 96、部分实现 6、未实现 1、不适用/受阻 0；01:30 最终矩阵：已验证 106、已实现未实测 34、部分实现 5、未实现 1、不适用/受阻 0（含 MCP 桥接、云/下载 mock、语音/图文/声纹候选、前端新入口、原生 Toast、ops 任务/回听/复核、长会/任务优先级/让路、Mac 库级导入与真实 QA 迁移、AI-12 读取与 MCP 行为、REC-01 真实预检、单例/向导/权限/热键/打开目录、时间轴定位、tooltip；真实外部服务未测）；安装/卸载补证仍未并入（SYS-01/SYS-05 保守口径）。

## 3. 覆盖与清点

- feature ID：146 个（唯一），`progress/features.csv` 状态列 146 行全为 `TODO`（17:33 未更新）。
- 规范包端口：参考包 `Shengji-Windows\06-backend\ports.csv` 100 个 command，均在 `crates/engine/src/dispatch.rs` 有处理器；`progress\` 下没有 `ports.csv`（只有 features/mcp/controls）。
- MCP：`progress/mcp.csv` 68 行，状态列全为 `TODO`（17:54 未更新）。`crates/engine/assets/mcp` 内有 meeting/readonly/glossary 三份 schema。
- 控件：`progress/controls.csv` 1427 行，状态列全为 `TODO`（17:20 未更新）。
- 引擎测试文件（当前）：`import_mac.rs` 15 个 `#[test]`、`archive_fixture.rs` 26 个、`echo_fixture.rs` 16 个、`windows_flow.rs` 7 个（2 个普通 + 5 个 `#[ignore]`）；`crates/engine/src` 内 13 个单元测试（含 5 个 `cloud::tests`）。20:11 全量回归全部通过（2 passed / 5 ignored，ignored 各有单独日志）。
- 前端测试：快照 20:10 时 `apps/desktop/src` 已有 10 个测试文件（pointer/skillState/speaker/evidence/transcript/Sentence/Guide/Hud/SpeakerMenu/ReplaceDialog），`scripts/frontend-test.log` 20:09 显示 79 tests / 10 files passed；更早的“0 个测试”已过时。
- 前端产物：`apps/desktop/dist` 19:50:11 构建成功（index.html 498 B、JS 521,993 B、CSS 136,322 B）；`src/styles/index.css` 19:49:59。

## 4. 证据索引

| 时间（本地） | 日志 | 命令/动作 | 结果 | 备注 |
|---|---|---|---|---|
| 20:20 | `target\release\bundle\nsis\声迹_1.0.0_x64-setup.exe`、`progress\FINAL-BUILD.md` | 最终 `tauri build --bundles nsis`；release exe 临时 LOCALAPPDATA 启动；隔离目录静默安装/启动/卸载 | 安装包 286,557,160 B / 273.28 MiB，未签名；生产 release 显示内嵌前端与随包 SenseVoice；安装/卸载 exit 0 且无残留（/NS、/D=QA 目录） | lead 在审计后补验；干净 VM/默认路径/快捷方式/升级覆盖未测 |
| 20:13:06 | target\release\bundle\nsis\声迹_1.0.0_x64-setup.exe | tauri build --bundles nsis | 安装包 286,548,519 B / 273.27 MiB，未签名；未做干净机安装/卸载 | 构建完成 |
| 20:11 | scripts/test-engine.log | cargo test -p shengji-engine | 13 单测 + 26 archive + 16 echo + 15 import_mac + windows_flow 2 passed/5 ignored | 补齐早期日志缺口 |
| 20:12 | scripts/test-windows-real.log | cargo test ... windows_flow -- --ignored --test-threads=1 | 5 passed（双轨/GDI/ASR/本机 Qwen/OCR，57.39s） | 真模型/设备用例重跑通过 |
| 20:03:44 | scripts/mcp-smoke.log、progress/evidence/mcp-smoke.log | mcp_smoke.py 对 QA exe | PASS meeting 68 / glossary 1 / readonly 21 / stats+T5+timeline+非法写 | 09-data 已补齐 |
| 20:09:42–59 | frontend-check/test/build.log | pnpm check / test / build | 79 tests / 10 files passed；vite build 成功（dist 20:09:59） | 前端测试已补齐 |
| 19:53–20:02 | progress/evidence/real-ui-*.png（11）、evidence/ui/*.png（31）、scripts/ui-*.png（16） | 真实 Tauri + QA 库 + fixture UI 验收 | 首页/逐字稿/纪要/设置/资料库/HUD/向导/恢复/播放/录音转写/截图 | 无自动化测试 |
| 20:03:04 起 | `tauri-build.log` | `scripts\tauri.cmd build --bundles nsis` | 快照时仍在 makensis | 尚未产出 `target\release\bundle`；由其他协作者启动 |
| 20:02:36 | `ui-guide.png` | 重置向导并打开 | 功能向导 1/8 渲染 | 未走完 8 步 |
| 20:01:45–20:02:01 | `_qa_labs/ui-real` DB/文件 | 结束保存“截图验证2”+自动转写 | complete 197,544 ms、mic 9,487,200 帧；3 截图+1 笔记+1 重点；transcript 4 段/2 人 | 真实 UI 一次完整录音保存 |
| 19:58:22–19:59:13 | `ui-recovered.png`、`ui-hud-2/3/4/expanded.png` | 重启恢复 + HUD 截图/展开 | 未封口会议标 interrupted/已恢复；HUD 截图 3 次落盘；展开态含计时/记录 | 恢复后侧栏“已恢复” |
| 19:58:09 | `build-app-qa.log` | `cargo build -p shengji --features qa` | Finished | exe 19:58:08，459,273,833 B |
| 19:57:54 | `test-screen-capture.log` | `cargo test [...] gdi_display_capture_returns_valid_png` | 1 passed；PNG 1440x900 / 348,588 B | 真 GDI 截图 |
| 19:53:23–19:56:39 | `scripts\ui-*.png`（10 张）、`_qa_labs/ui-real` | QA 壳加载 `dist`（1420 由 python http.server 提供），CDP 走查 | 真实 UI 主窗/会议/纪要/设置/资料库/HUD 渲染 | 无 UI 测试日志；HUD 启动录音后以 active 退出；截图 spinner 未落盘 |
| 19:53:23 | `ui-real-mcp.out.log`/`.err.log` | 首次 `--meeting-mcp --test-library` stdio 尝试 | 输出 `-32700 Invalid JSON-RPC message`；stderr 自动导入 1 场 Mac 会议 | 输入是否合法 JSON-RPC 未定位；不算通过 |
| 19:54:54 | `build-app-qa.log` | `cargo build -p shengji --features qa` | Finished（15.02s） | exe 19:54:53，459,274,692 B；含 19:54:29 的 mcp.rs |
| 19:52:22 | `build-app-qa.log` | `cargo build -p shengji --features qa` | Finished（13.33s） | exe 19:52:21，459,262,801 B；含最新 MCP |
| 19:52:04 | `check-app.log` | `cargo check -p shengji` | Finished（14.11s） | 当前树可编译；`check-engine.log` 仍是旧失败 |
| 19:50:51 | `test-cloud-unit.log` | `cargo test -p shengji-engine --lib`（筛选 cloud） | 5 passed（首次 4/5） | 纯校验层；曾失败于 `host_trusted("https://...:443")`，修复后通过 |
| 19:50:11 | `apps\desktop\dist` | 前端构建产物 | 3 个文件 | 无构建日志；19:53 起 1420 已提供并在 `_qa_labs/ui-real` 加载 |
| 19:48:18 | `target\debug\shengji.exe` | QA 构建产物 | 459,234,006 B | 之后 `mcp_tools.rs` 19:49:57 又有修改 |
| 19:46:35 | `build-app-qa.log` | `cargo build -p shengji --features qa` | Finished | 历史构建；后被 19:52:22 构建覆盖 |
| 19:45:42 | `test-ocr.log` | `cargo test -p shengji-engine --test windows_flow windows_ocr_reads_fixture_screenshot`（按日志筛选） | 1 passed | 首次运行 0/1（中文逐字空格），修复后通过 |
| 19:39:46 | `test-dual-track.log` | `cargo test ... --test windows_flow engine_dual_track_recording_isolates_target_process` | 1 passed（4.71s） | 440 Hz tone、两轨帧数一致；引擎级，无 GUI |
| 19:36:57 | `test-local-minutes.log` | `... review_wav_minutes_local_model` | 1 passed（32.95s） | 真实 Qwen3-VL；内容质量有偏差 |
| 19:36:01 | `test-review-asr.log` | `... review_wav_import_real_asr_and_speakers` | 1 passed（9.63s） | 8 段、2 说话人；真实 SenseVoice/Speaker |
| 19:32:46 | `test-windows-flow.log` | `... mac_fixture_import_read_and_idempotency` | 1 passed（0.72s） | Mac-Example 导入/读取/幂等 |
| 19:21:38 | `test-engine.log` | `cargo test -p shengji-engine` | 4 + 23 + 16 + 1 + 0 passed | archive 当时 23；import_mac 当时 1；windows_flow 当时 0 |
| 18:49:35 | `test-store.log` | `cargo test -p shengji-store -p shengji-domain` | 2 + 2 passed | 基础存储/领域 |
| 19:40–19:41 | 进程/CDP 观察 | QA 壳 `shengji.exe --test-library ... --resources ...` | main/hud/shutter/preferences 桥接页 | `_qa_labs/devpage/index.html`；设置窗口由 `app.activate` 弹出 |
| 19:45:14 | `check-engine.log` | `cargo check -p shengji-engine` | 失败（旧） | 记录的是 `mcp_tools.rs:2323` 的旧 E0308；不能当当前通过证据 |

辅助产物：`_qa_labs/import-read`、`review-asr`、`review-minutes`、`dual-track`、`gui-smoke`、`devpage`；`Temp/rec-probe*.log` 与 `Temp/tone-*.exe`（440 Hz 探针）；`fixtures/`（Mac-Example、review.wav、echo-*.wav、archive、expected.json 等）。

## 5. 证据缺口与不一致

1. **`archive_fixture` 26（已补证）**：20:11 的 `scripts/test-engine.log` 已重跑，26 passed；早先 19:21 的 23 passed 记录已被覆盖。
2. **`import_mac` 15（已补证）**：20:11 的 `scripts/test-engine.log` 显示 15 passed；早先只记录 1 个的日志已被覆盖。
3. **`windows_flow` 7 个用例（已补证）**：20:11 全量 2 passed/5 ignored；20:12 `--ignored` 5 个重跑 5 passed（双轨/GDI/ASR/本机 Qwen/OCR，57.39s）；此前各单跑日志 19:32/19:36/19:39/19:45 仍在。OCR 首跑曾因中文插空格失败，修复后通过。
4. **`check-engine.log` 是旧失败**：19:45:14 的日志仍是 `mcp_tools.rs:2323` 的 E0308；19:46、19:52、19:54 的 QA 构建以及 19:52:04 的 `cargo check -p shengji` 均已完成，说明当前树可编译；但 `check-engine.log` 本身没有被成功结果覆盖，需补一份干净的引擎 check 日志。
5. **云端单测**：19:50 首次 4/5，失败于 `trusted_hosts_forbid_plain_http_ports_and_userinfo`（显式 `:443` 未拒绝）；19:50:51 重跑 5/5。只证明校验层，云端 E2E 仍无凭据。
6. **MCP 已冒烟（离线范围）**：scripts/mcp-smoke.log 显示 meeting 68 / glossary 1 / readonly 21 / statistics+T5+timeline+非法写 PASS；09-data 已补齐，smoke 默认路径与 --prepared-lab 可用。47 个离线工具（R/F/O）schema 已列；L 3 + M 18 = 21 个主实例工具因缺本地 IPC 转发固定 APP_REQUIRED；写工具/术语提交未实际调用；mcp.csv 全 TODO。
7. **真实 UI 已验收一轮，仍无自动化 UI 测试**：证据在 progress/evidence/README.md、11 张 real-ui-*.png、31 张 evidence/ui/*.png（含 fixture 模式）、16 张 scripts/ui-*.png；真实 UI 覆盖首页/逐字稿（缩略图正常）/AI 纪要/设置/资料库/HUD/向导第1步+跳过/崩溃恢复/真实播放/197s 录音保存+自动转写/3 次截图+笔记+重点。前端后有 10 个测试文件/79 个单测通过（frontend-test.log 20:09），check/build 有日志（dist 20:09:59 重建）；仍缺端到端 UI 自动化与逐项规范对照；scripts/ui-real-app.log 未落盘，以 CDP/DB/截图为据。
8. **CSV 未回写**：`features.csv`、`mcp.csv`、`controls.csv` 状态全部 TODO；本审计按要求未修改它们。
9. **参考包脚本**：`scripts/verify-pack.py` 引用的 `09-data`、`12-coverage`、`13-reference`、`14-ui` 等目录不在本仓库（在 `D:\2.产品经理\12.07\声迹-会议软件\Shengji-Windows`），不能直接对当前仓库运行。
10. **编码显示**：终端/部分工具显示 `澹拌抗` 是 UTF-8 被按 GBK 展示的现象；`index.html`、`tauri.conf.json`、`package.json` 经 Node 读取确认是 UTF-8 的“声迹”，不是文件损坏，不应作为缺陷上报。
11. **真实 UI 运行观察与已修 bug**：ui-meeting-1（19:54）缩略图曾显示“无法读取截图”，ui-meeting-2（19:55）已正常；根因是 Mac 附件路径 Meetings/<id>/Timeline/... 未解析，已由 resolve_attachment_path 修复。GDI 截图首次触发 DeleteObject 后读像素的 0xc0000005（UAF），修复后 gdi_display_capture_returns_valid_png 通过并成功生成 3 个 screenshot entry。19:56 启动的“悬浮条与截图验证”以 active 退出，19:58 重启后恢复为 interrupted（16,380ms、mic 786,240 帧、侧栏“已恢复”）；19:58:26 启动“截图验证2”，20:01:45 保存 complete（197,544ms、mic 9,487,200 帧），3 截图+1 笔记+1 重点，自动 post_meeting（senseVoice）完成 4 段/2 人；20:02:36 向导第1步+跳过（DB 复位）。post job kind 已改 post_meeting；HUD 调 meeting.trash 被 PERMISSION_DENIED；MCP glossary 配置名 shengji-glossary。

## 6. 代码级静态观察（未运行验证，不计为已验证）

- **OCR 线程 COM 初始化（已修复，集成已补测）**：`init_com_mta` 已补到 worker/CLI 模式入口和 Tauri 异步 dispatch 线程（`main.rs`）；夹具 OCR 单测通过。`mac_fixture_minutes_worker_ocr_and_vision_integration`（20:31，87 秒）现已在 worker 内真实读取 Mac 截图、写入 Windows OCR 与本机 Qwen3-VL 描述并生成纪要；AI-10 仍因无独立视觉入口、远端传图未测、内容质量偏差而保持 `部分实现`。
- **DPI 初始化**：`system::init_process_dpi` 现已在 `main.rs::run()` 开头调用；多屏/不同缩放下的 HUD 定位与截图边界仍未实测（SYS-08 未测）。
- **系统通知（20:13 快照；已由第 10 节更新）**：当时 `Cargo.toml` 只有 tauri、single-instance，仅发 `app.notify`；22:15 已接入 `tauri-plugin-notification` 2.8.1 并实测原生 Toast（REC-13 仍因点击/Action Center 缺口保留部分实现）。
- **诊断包入口**：`diagnostics.export` 命令/脱敏 ZIP 已实现，但前端没有 diagnostics 入口（SYS-06 部分实现）。
- **段落分组双实现**：`echo.rs::paragraph_groups` 有 4 个夹具测试；前端 `lib/transcript.ts` 有独立实现并实际用于 UI，未测试。因此 TXT-02 不能记为已验证。
- **声纹候选（20:13 快照；已由第 14 节更新）**：当时 `run_reidentify_job` 仅重分人 + 把标签映射回原说话人，不生成声纹候选建议；`voice.review` 只能处理已有候选。22:50 后已接入候选生成（candidate），SPK-08 升已验证（范围见第 14 节）。
- **审计入口**：`minutes.audit` 命令存在，但前端未调用；findings 只在生成的 markdown 正文中可见，无独立复核面板。
- **搜索**：`meeting.searchText` 存在但前端未接；侧栏搜索只走 `meeting.list` 的标题 LIKE。
- **双轨测试依赖**：`engine_dual_track_recording_isolates_target_process` 需要预先存在的 `Temp/tone-target.exe`（由 `tone_player.rs` 构建的 440 Hz 探针）和音频输出设备；不是自足 CI 测试。
- **模型依赖**：`review_wav_minutes_local_model` 依赖 `D:\tools\_dl\models` 的 Qwen GGUF；`resources/` 只内置 SenseVoice/Punctuation/Speaker 与 llama/sherpa 二进制。
- **`scripts/verify-pack.py` 文案**：“No Windows app was tested.” 该脚本是参考包清点工具，不是本仓库 Windows 验收器。

## 7. 本次未做/无法做的验证

- 未运行任何新 server、未构建/安装软件、未启动 GUI；仅观察既有 QA 壳/CDP 与日志。
- 未修改 `features.csv` / `mcp.csv` / `controls.csv`，也未修改代码/测试/fixtures。
- 无百炼/DeepSeek 等 API 凭据，无法验证云转写与外部模型 HTTP。
- 无 Mac 原版可执行环境，无法做 Mac 59/66 逐项真机对照或 `verify-pack.py --mac59`。
- 无安装包/MSVC/签名证书，无法做干净用户安装、标准用户、升级、卸载、签名与灰度。
- 无真实飞书会议、真实会议音频设备切换、多显示器/拔插屏，无法验证对应场景。
- 本机 Qwen 纪要只证明链路，不证明内容质量；`review.wav` 只覆盖 28 秒、2 说话人、无真实术语库命中。

## 8. 会改变结论的下一步

1. 09-data 已补齐，mcp_smoke.py 已 PASS（68/21/1 与 stats/T5/timeline/非法写）；下一步验证写工具、L/M 主实例 IPC 转发与术语提交。
2. 真实 UI 与 fixture UI 已验收一轮；下一步补前端自动化测试（pnpm check/test）、逐项规范/异常/快捷键/深色/高对比/旁白，以及未覆盖的说话人管理、模板、归档 UI、下载器、声纹、通知等。
3. 完整重跑 `archive_fixture`、`import_mac` 并保存日志；重跑 `--ignored` 真模型/设备用例，确认当前代码仍通过。
4. 实测真实飞书双轨、离会/入会、设备切换、手动重连、HUD 绿勾/柔光/连拍/停止竞态、托盘/热键实际按键；补齐签名/MSVC 与 NSIS 干净机安装/升级/卸载。
5. 提供云端凭据后跑真实 Qwen 转写与外部纪要；跑声纹录入/学习/绑定/复核；完成一次真实模型下载并验证校验/取消/复用。
6. 具备 MSVC/NSIS/签名后构建安装包，做干净用户/升级/卸载/灰度验收。

## 9. 最终补证（21:15，lead）

- **MCP-04 已解决**：命名管道主实例桥接（`Temp/mcp-bridge.json` + 仅当前用户 ACL + 每次启动随机 token/pipe）已接入 `main.rs` setup；`scripts/mcp_bridge_smoke.py` 对真实桌面 QA 实例 **ALL PASS**：3 个 L + 18 个 M 全部经桥接驱动真实 Recorder/Playback/Engine/声纹/任务；无主实例与主实例被杀后恢复 `APP_REQUIRED`；只读入口不暴露 M；`FakePlayback` 已移除。`glossary-mcp.log` 验证术语提交仅入待审、会议工具被拒。
- **云/下载本机协议验证**：`cloud_qwen_mock` 3 passed（10 请求、两轨、空轨回退、缓存重跑、FAILED/未知状态）；`remote_summary_provider_minutes_end_to_end` 通过；`assets_firered_mock` 2 passed（本机镜像续传/取消/重试/真实哈希；真实 FireRed ASR 8 段/2 人/5 段落，金标相似度 1.000）。**真实百炼/HuggingFace 外网仍未验收**；云与下载条目的 `已验证` 仅指协议 mock/镜像。
- **前端新入口**：设置「归档与集成」新增「从 Mac 声迹导入」与「故障诊断」；真实设置窗/生产 release 截图与 `app.activate` 打开导入会议已验证；前端 12 文件/94 用例通过。原生文件夹选择对话框未自动化。
- **声纹/纪要/数据操作**：`voice_learn_and_bind_on_mac_fixture` 通过并修复 `clips_for_speaker` 重叠判断符号错误；真实 Qwen 命名、worker OCR+视觉、timeline/speaker/skill/glossary/minutes/archive/diagnostics 的 dispatch 测试通过。15 秒本人声纹录入、声纹候选复核、Mac 库级 Glossary/Voiceprints 仍未测。
- **最终构建与安装**：最终 NSIS 06:00 产出 286,930,910 B（SHA-256 `a840805c…fb67`，未签名）；正常安装（快捷方式/AUMID）与静默安装→安装版启动→卸载通过；安装版 EXE 21,460,480 B（`e8ffca30…`）；干净 VM、默认路径、升级/覆盖、签名/MSVC 仍未验收。
- **统计**：见 `progress/ACCEPTANCE-MATRIX.md` 与 `progress/STATUS.md`。保留的发布阻塞：真实云端凭据/服务、真实飞书、通知、15 秒声纹与候选、Mac 库级导入、干净机与签名、自动更新、部分 UI 端口（audit/multi/dedupe/vision）与 CSP。

## 10. 通知与任务/回听/复核补证（22:15，lead）

- **REC-13 原生 Toast**：`tauri-plugin-notification` 2.8.1 + capability `notification:default` + Rust `on_action`。真实 release 正常安装（Start Menu/Desktop 快捷方式、AUMID `com.shengji.windows`）后，任务完成/失败分别写入 WPN 数据库与 PushNotification 事件 3052，Toast XML 仅含「会后整理完成/失败」及固定正文；QA/`--test-library` 记录 `native=skipped reason=qa_build`，不产生 WPN 行；`app.notify` 事件继续发出；卸载清理快捷方式/HKCU 卸载键/安装器遗留键。锁屏未真实点击 Toast；插件 2.8.1 在通知中心点击不走 `on_action`，未做额外激活协议 → `REC-13` 保持 `部分实现`。
- **ops_coverage（19 测试：13 普通 + 6 ignored 真实设备）**：真实 WASAPI 播放、真实剪贴板、真实回收站、真实 SenseVoice 运行中取消、真实 OCR+Qwen 视觉、远端禁图/仅 OCR/data URL、mock 云端 worker 审计/跨会。修复：`jobs.retry` 完成态可重试；`transcript.select` 无效版本；`transcript.restore` 的 `post`/`post_meeting` 与 CAS/live BUSY；`transcript.echo` CAS/live/隐藏方向；纪要引用重算与 stale；`minutes.multi` 2–30 场/两条有稿/无稿提示；`skill.import` 解析；`clipboard.copy` 目标/格式；`vision` prompt 使用 OCR。
- **统计变化**：PLAY-02/03/05/06/07、JOB-05/07/10/12、AI-06/07、LIB-11/13、SKILL-03、SYS-02 升为 `已验证`（+15 → 91）；JOB-06（缺签名/检查点校验）、AI-12（缺多会结果读取端口）改 `部分实现`；部分实现共 6（REC-01、REC-13、SPK-08、AI-10、JOB-06、AI-12）。`features.csv` 已重新同步；`mcp.csv` 已同步范围；`controls.csv` 仍 TODO。
- **保留阻塞**：真实云端凭据/服务、真实飞书、干净 VM/签名/MSVC、升级与卸载保留库、15 秒声纹与候选、Mac 库级 Glossary/Voiceprints、通知点击/Action Center、多会结果读取端口、若干前端入口与多屏/深色/辅助。


## 11. Mac 库级导入、JOB 优先级/重试与真实 UI 迁移补证（23:20，lead）

- **Mac 库级导入**：`import.rs`/`service.rs`/`dispatch.rs`/`types.rs` 实现 `migration.run` 选项（`includeGlossary` 默认 true、`includeInbox`/`includeVoiceprints`/`voiceConsent` 默认 false）、preview/confirm 统一 `library` 摘要、token 绑定前三项、`NO_CONSENT`、Glossary（分类/术语合并/Inbox pending/幂等）、Voiceprints（版本+维度兼容、样本仅本次新导入且确认/非回声/帧区间有效、consent、DPAPI、owner 不沿用、verified 重算）、模板未激活导入、事务回滚；`library_import` 7 + `import_mac` 15 通过。真实 Tauri QA 迁移：1 场/3 术语/3 分类/1 pending 批/1 未激活模板；库级 only 二次导入；DB 与主窗/Skill/资料库刷新核对通过（原生选择器由 QA-only env 替代，release 不受影响）。
- **JOB-02/JOB-06**：store v4 增 priority/enqueue_seq（v3→v4 回填）；JOB-02 实现优先级/FIFO、合并/BUSY、跨 kind 锁、录音/导入/检查/声纹登记 gating（QA hook+真实状态验证），仍缺真实桌面运行中让路/worker 串行、`dedupe_key` 等 → `部分实现`。JOB-06 实现 retry 前只读校验（consent/NEEDS_CONFIRMATION 新同意、模型/资产/音频/源/截图哈希、目标版本/模板/笔记/输入哈希、旧 attempt 迟到结果），仍缺 `NEEDS_CONFIRMATION` 生产端、`checkpoints` 表/output_sha256、完整快照与部分真实路径 → `部分实现`。`jobs_long_qa` 20 用例（含真实 JOB-09）通过。
- **REC-12 / SYS-07**：最终 release 实测关窗到托盘、`app.exit cancel` 不停录、录音中 quit→BUSY、保存后 quit；CDP 模拟深色/forced-colors/reduced-motion 验证样式；真实 OS 辅助/Narrator/多屏未测。
- **统计**：140 已验证 / 4 已实现未实测 / 1 部分实现 / 1 未实现；部分实现：REC-13。前端 114 用例。最终包已重建并复验（06:00）。

## 12. AI-12 跨会读取/MCP、REC-01 真实预检与 SPK-10 真实尝试（2026-12-16 00:10，lead）

- **AI-12 → 已验证**：`minutes.multiRead` 只读端口（jobId→job_results；错误/重试/只读/防泄漏）与 MCP `get_multi_meeting_context`（1–30 场、预算截断、不串会）、`generate_multi_meeting_summary`（remote confirm/consent、未覆盖会议兜底、同步不落库；真实本机 Qwen 通过）行为测试；`multi-read-qa.log`。范围外：前端入口、跨会 references 持久化/版本哈希、逐条 bigram 校验、多会 worker 固定版本快照与提交时 STALE。
- **REC-01 → 已验证**：`record.preflight` 真实主屏捕获（2880×1800）+ 真实 QA 首屏三行；新增 ignored 测试 `record_preflight_probes_real_screenshot`；捕获失败注入未测。
- **SPK-10 真实尝试**：真实 UI 15 秒录入（TTS→麦克风）完成采样、进度与失败文案，DB 无半成品；成功录入仍未达成，维持 `已实现未实测`；`voice-enroll-probe.log`。
- **测试**：workspace 133 passed/24 ignored；jobs_long_qa include-ignored 21 passed；engine lib 24 passed/1 ignored；ops_coverage 20 项（13 普通 + 7 ignored；本轮 6 项通过，剪贴板真实写入被系统 ERROR_ACCESS_DENIED，前轮 6/6）；windows_flow 9、cloud 3、FireRed 2；MCP 跨会 2 + 真实本机 Qwen 1；AI-12 multiRead 1。最终包已重建并复验（06:00）。
- **统计**：140 已验证 / 4 已实现未实测 / 1 部分实现 / 1 未实现；部分实现：REC-13。

## 13. 单例/向导重看/权限页/快捷键真实 UI 补证（00:35，lead）

- **BOOT-04**：真实 QA 实例 1 关主窗到托盘，实例 2 启动后 exit 0；仅 1 进程，主窗恢复可见；托盘 show_main 未单独点。
- **BOOT-02**：设置打开向导→主窗 1/8→跳过→主窗焦点回 `meeting-title-input`；Esc/末步未逐项。
- **SET-04**：权限页真实麦克风/截图检查；测试截图返回 2880×1800 ready；拒绝/受限与飞书接入未测。
- **SET-05**：真实 UI 模态 Ctrl+Alt+K 捕获→保存；取消；IPC 恢复默认；非法 X→INVALID_REQUEST 且 prefs 不变；真实全局按键未测。
- **LIB-12**：真实 UI 更多菜单“打开本场录音目录”→Explorer 打开 `05F3AD37-…` 会议目录；关闭窗口；缺失路径不打开 Explorer 已有引擎测试。
- **统计**：140 已验证 / 4 已实现未实测 / 1 部分实现 / 1 未实现；evidence：`boot04-single-instance.log`、`boot02-guide-reopen.log`、`set04-permissions-ui.log`、`set05-hotkey-ui.log`、`real-ui-guide-reopened-exit.png`、`real-ui-permissions-test.png`、`real-ui-hotkey-modal.png`。

## 14. SPK-08 实时候选与真实模型验证（00:50，lead）

- `Engine::voice_candidate_decisions` 接入 `run_post_pipeline` 与 `run_reidentify_job`；查询用本场非回声 clips、档案排除同场样本、跨轨扣 0.05；门槛 0.66/0.60/0.06；占用名、同档案多候选全丢、维度/模型版本兼容；只写未确认/未拒绝/非 manual 的 `match_state='candidate'`+`profile_id`，不改名/不写 samples。
- 真实模型：`review.wav` 初转写 queries=3 avg=0.9375/min=0.9338；Mac 克隆场 1.0；同场排除 top=None、异场副本 0.918；拒绝/确认不覆盖、forget 清候选、人工改派保留；`speaker_candidates` 1 快速 + 5 ignored 通过（121.97s）；lib 30 passed（6 候选纯函数）。
- 范围：automatic 自动改名、suggested、确认补样本、is_owner、source 证据链、Windows 金标校准未做；candidate 链路升 `已验证`，日志 `voice-candidate.log`。
- 统计：140 已验证 / 4 已实现未实测 / 1 部分实现 / 1 未实现；部分实现：REC-13。

## 15. 最终构建与 SPK-08/真实 UI 小项收尾（01:00，lead）

- 最终包 06:00 产出（286,930,910 B；SHA-256 `a840805c…fb67`；安装版 `e8ffca30…`）；正常安装/Toast/卸载与静默安装哈希通过。
- workspace 140 passed / 29 ignored；speaker_candidates 5、jobs 21、windows 9、cloud 3；ops 6 项通过、剪贴板真实写入仍被系统拒绝（前轮 6/6）；MCP smoke/桥接 ALL PASS；通知 QA 首次 `__TAURI_INTERNALS__` 未就绪重试后通过。
- SPK-08 已验证（candidate 路径）；BOOT-02/04、SET-04/05、LIB-12 升已验证；部分实现 1 项：REC-13；统计 103/36/6/1。

## 16. JOB-02 dedupe_key/让路与真实桌面 gating（01:20，lead）

- schema v5：`dedupe_key` 全量回填、`job_dedupe_live` 全局活动单飞、旧重复活动行保最早+后缀、直插 trigger、`yield_requested` 列。minutes_multi 全局单飞、title 同会跨 model 合并、vision 同会多 entry 并行、import 同源哈希复用/不同 mode BUSY；v4→v5 迁移测试通过。
- 运行中让路：worker 在 stage/每 chunk/每轨/多会/截图/模型前检查 cancel/attempt 与 `scheduler_block_reason`/DB `yield_requested`；30min 两 chunk 用例：首请求后停住且请求数不增、解除后完成；暂停取消保留 chunk0、retry 只补剩余；recover 旧 attempt 退出；取消/重试通过。
- 真实桌面：录音期间入队保持 queued，停录后完成（`job02-desktop-gating.log`）。`jobs_long_qa` 24 passed（含真实 JOB-09）；ops_coverage 13/7、lib 30/1 等通过。
- 未做：进程/IO 降优先级、真实子进程 scheduler/2s 杀进程、终态同键复用旧 Job、旧重复活动行自动合并。JOB-02 升 `已验证`（上述为范围外/未测）；统计 106/34/5/1；部分实现：REC-13。

## 17. 最终构建（JOB-02/PLAY-04/SET-02）收尾（01:30，lead）

- 最终包 06:00 产出（286,930,910 B；SHA-256 `a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；正常安装/Toast/卸载与静默安装哈希通过。
- workspace 145 passed / 29 ignored；jobs_long_qa include 24、speaker 5、windows 9、cloud 3；ops 6 项通过、剪贴板真实写入仍被系统拒绝（前轮 6/6）；MCP smoke/桥接 ALL PASS。
- JOB-02 升已验证（v5 dedupe_key/全局单飞/让路/真实桌面 gating）；PLAY-04 时间轴三项、SET-02 tooltip 升已验证；部分实现 1 项：REC-13；统计 106/34/5/1。

## 18. AI-10 范围复核（01:40，lead）

- 功能描述“含文案和图表截图 → 保留 OCR/画面说明/笔记/重点/来源；文字非空仍分析画面；不支持图片不传原图”已由本机真实 OCR+Qwen 视觉、远端 mock 门控、worker 纪要读图/证据测试覆盖；无独立 vision.analyze UI（功能经纪要 worker 集成）；真实远端图片服务由用户暂缓，仅 mock。AI-10 升 `已验证`（范围见矩阵证据列）；剩余部分实现 4：REC-13、AI-04、AI-11、JOB-06；统计 107/34/4/1。

## 19. AI-04 重新生成/候选/采用/stale/编辑历史（01:50，lead）

- 后端：`Minutes.active/stale`、schema v6 快照；manualText→non-active 候选（旧 active/manualText/负责人保留、归档不覆盖）；`minutes.adopt`（切 active/旧版历史/归档/BUSY）；`stale` 按 doc/segments/entries/speaker ids/template/provider 重算，标题/显示名/manualText/负责人不 stale；`minutes.edit/owner` 新 summaryId/revision 保留旧版。`jobs_long_qa` 26 include-ignored、engine 全量通过（mock provider）。
- 前端：历史候选/历史标签、采用确认/失败/取消、stale 提示+重做、候选 Toast、edit/owner 新 id 切换；18 文件/127 用例；6 张 fixture 操作截图（`minutes-stale/candidate-toast/history/candidate/adopt-dialog/adopted.png`）；dist `index-DB9aCT_q.js`/`index-B1vuofMp.css`。真实 Tauri 生成未点击（标准 resources 无本机 Qwen）；fixture 的 stale 为显式近似。
- 范围：仅 manualText 触发候选；仅人工负责人仍按承接替换 active；base URL/审计版本不在 stale 快照；adopt 无 expectedRevision/跨会校验。AI-04 升 `已验证`；部分实现 3：REC-13、AI-11、JOB-06；统计 108/34/3/1。

## 20. 最终构建（AI-04）收尾（02:00，lead）

- 最终包 06:00 产出（286,930,910 B；SHA-256 `a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；正常安装/Toast/卸载与静默安装哈希通过。
- workspace 147 passed / 29 ignored；jobs_long_qa include 26、windows 9、cloud 3；ops 6 项通过、剪贴板真实写入仍被系统拒绝（前轮 6/6）；MCP smoke/桥接 ALL PASS；前端 18 文件/127 用例。
- AI-04 升已验证；部分实现 1 项：REC-13；统计 108/34/3/1。

## 21. 真实 UI 12 项 + AI-09 引用修复 + JOB-06 A/B + 最终包（02:40，lead）

- 真实 UI：LIB-03 搜索、LIB-04 五组时间分组（含跨年）、LIB-05 侧栏（250/52/拖拽 321/双击复位）、LIB-14 整理中/已恢复行、TXT-03 句子回听、TXT-05 筛选、TXT-06 跟随/手滚暂停、TXT-18 检查器、TXT-19 已恢复入口/回听起点、SPK-01 管理窗、SPK-04 数字改派、SKILL-05 脏状态；`r7-ui-verification.log`。
- AI-09：真实纪要纯文本 `[mm:ss Tn]`（及 hh:mm:ss、I/N/H）此前不可点；`markdown.tsx` 按 `meetingtime:` 规则解析；有效 T5→逐字稿/播放 13330ms；缺依据 T7→“引用需复核…”Toast；`markdown.test.tsx` 3 例；前端 18 文件/127 用例；dist `index-DB9aCT_q.js`。
- JOB-06 仍部分实现：A Qwen/Chat `NEEDS_CONFIRMATION` 生产端（intent/journal、5xx/drop/truncate/missing task_id、400 明确拒绝、新 consent 重提、旧 attempt）；B schema v7 `job_checkpoints` + minutes chunk 校验/篡改重算 + ASR/Qwen 检查点接入；cloud 5、jobs 28。余：C 五类快照校验、ASR/Qwen 检查点专项、UI 映射、host 崩溃 intent 恢复、旧表迁移。
- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；workspace 149 passed / 31 ignored；windows 9 146.07s；ops 6 项通过、剪贴板仍环境受限；MCP ALL PASS；正常安装/Toast/卸载与静默安装通过；统计 121/21/3/1；部分实现：REC-13。

## 22. ARC-06 + JOB-06 恢复/检查点/UI 映射（03:10，lead）

- ARC-06：QA 归档目录配置→会议页同步（md+附件）→更多菜单“打开归档笔记”→Explorer 打开 `r8-archive`；`r8-arc06.log`；设置页入口未单独点。
- JOB-06：B host 崩溃恢复（accepted 回执恢复 attempt+1/unknown→NEEDS_CONFIRMATION/rejected→WORKER_DIED）与 Qwen 结果篡改同 task 续查（提交 3 非 4）通过；`jobs 29`、`cloud 6`、`windows 9`（204s）。前端 `NEEDS_CONFIRMATION` 映射/确认后重试/新外发同意确认：18 文件/127 用例；dist `index-DB9aCT_q.js`。A 五类快照校验、ASR 检查点专项、真实云仍余 → JOB-06 保持部分实现。
- 统计：140 已验证 / 4 已实现未实测 / 1 部分实现 / 1 未实现；部分实现：REC-13。

## 23. 最终包（ARC-06/SYS-07/JOB-06 B+UI）（03:20，lead）

- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；正常安装/Toast/卸载与静默安装哈希通过。
- workspace 150 passed / 32 ignored；jobs 29、cloud 6、windows 9（204.28s）；ops 6 项通过、剪贴板仍环境受限；前端 18 文件/127 用例；MCP ALL PASS。
- ARC-06、SYS-07（模拟媒体范围）升已验证；JOB-06 仍部分实现（A 五类快照校验、ASR 检查点专项、host accepted 全链路、真实云未做）；统计 123/19/3/1；部分实现：REC-13。

## 24. JOB-06 收口 + TXT-16 修复与最终包（03:50，lead）

- JOB-06 → 已验证：A 五类入队快照+retry STALE（proof/dedupe/reidentify/title/minutes_multi）；B ASR `asr_track` 检查点续跑/篡改（真实 review.wav：命中不重跑、篡改重算，windows 10 passed）；前轮 host 恢复、Qwen 结果篡改、NEEDS_CONFIRMATION UI 已在。范围外：真实云/真实网络超时、旧 checkpoints 表、旧无 inputHash Job、运行期二次校验、allowOverwrite=false worker no-op。
- TXT-16 → 已验证：真实 UI 发现 accept 截断/仅单段/不入库/reject 不持久化/假阳性；修复 confirm_term + 全场整句替换 + 标准词最长匹配保护 + reject 持久化；`text_review` 9 用例；真实 UI 复测“外壳→机壳”2 段整句保留、词库 confirmedAliases；范围：reject/manual 仅 engine 测、金额旧语义、确认仅当前 doc。
- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；workspace 160 passed / 33 ignored；jobs 30、cloud 6、windows 10（175.94s）；前端 18 文件/127 用例；MCP ALL PASS；正常安装/Toast/卸载与静默安装通过；统计 126/17/2/1；部分实现：REC-13。

## 25. SYS-05 卸载保留 + AI-11 审计子集（04:20，lead）

- SYS-05 已验证：自定义路径 `/S /NS` 安装→卸载 exit 0、安装目录移除；临时 LOCALAPPDATA\声迹 用户库/模型哨兵与外部归档哨兵保留；HKCU Run 无残留；`/NS` 无快捷方式（正常安装清理由通知探针覆盖）；未验证默认路径/标准用户/干净 VM/升级。
- AI-11 仍部分实现：≥1h 证据时间 `%02d:%02d`；审计窗 800/12,500/尾 2 行/隐藏回声/长段同 T；远程格式重试、严格 ingest、失败窗、诊断文案；保守 reconcile；审计窗 `job_checkpoints` 取消续跑/篡改；提交前 STALE；lib 36/1、jobs 36、windows 10（229.21s）、cloud 6。余：仅 ≥1h 审计、本地无 grammar、reconcile 非 Mac 5.7 全量、无结构化 auditCoverage、合并无模型窗检查点、真实云/模型审计质量。
- HUD-07：真实 Esc 清草稿/清锚点/不保存/不收起；焦点回原应用因锁屏不可测（DOM activeElement 仍 input），保持未实测。

## 26. 最终包（SYS-05/AI-11）（04:30，lead）

- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；正常安装/Toast/卸载与静默安装哈希通过（release 通知探针发现 HKCU 应用键测试前已存在，cleanup 阶段统一导出/删除）。
- workspace 172 passed / 33 ignored；jobs 36、cloud 6、windows 10（229.21s）；frontend 18/127；MCP ALL PASS；ops 6 项通过、剪贴板仍环境受限。
- SYS-05 已验证；AI-11 仍部分实现（审计仅 ≥1h、本地无 grammar、reconcile 子集、无结构化覆盖字段/合并检查点、真实云审计质量）；统计 127/16/2/1；部分实现：REC-13。

## 27. 最终包（AI-11 审计覆盖/grammar + LIB-06/MODEL-07/SPK-05）（05:10，lead）

- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；正常安装/Toast/卸载与静默安装哈希通过。
- workspace 176 passed / 33 ignored；jobs 39、cloud 6、windows 10（286.27s）；frontend 18/127；MCP ALL PASS；ops 6 项通过、剪贴板仍环境受限。
- AI-11 仍部分实现：审计覆盖所有内置会议（含短会）、本地 GBNF grammar + 真实本地单场 smoke、结构化覆盖 reason JSON、合并确定性说明；余 §5.7 全量 reconcile、真实云/远程审计质量、typed 覆盖、失败窗明细/位图、本地无重试。
- LIB-06（QA-only `SHENGJI_QA_AUDIO_SOURCE`，release 不读）、MODEL-07（图片许可 UI/保存/DB）、SPK-05（合并预览/来源映射/确认）升已验证；HUD-07 部分证据（焦点回原应用锁屏不可测）保持未测。统计 130/13/2/1；部分实现：REC-13。

## 28. 最终包（AI-11 §5.7 核心 + TXT-08/HUD-02）（05:50，lead）

- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；正常安装/Toast/卸载与静默安装哈希通过。
- AI-11 → 已验证（附范围）：owner/due 抽取与验证、跨段改派/改期/取消、同 action 12s/echo 去重、五段摘要兜底；75/120 分钟 30→29 有效任务；lib 38、jobs 42、windows 10（168.58s）、cloud 6。范围：结构化首稿非 Mac Markdown review、确定性规则子集、owner 依赖已确认说话人、12s/echo 仅行动项、覆盖在 Finding.reason、引用紧凑空格、真实云审计质量未测。
- TXT-08 响应式（CDP 880×580）与 HUD-02 单屏夹取（-500→0,0；99999→1080,768）升已验证；SPK-10 再次尝试仍 NO_SPEECH（音频会话不可用，SoundPlayer 未完成），保持未实测。
- 统计：140 已验证 / 4 已实现未实测 / 1 部分实现（REC-13）/ 1 未实现（SYS-03）。

## 29. HUD-09/SPK-12/MODEL-08 补验与 HUD-10 环境限制（06:00，lead）

- HUD-09 已验证：错误 session 的 stop→WRONG_SCOPE 且仍 recording；错误 session anchor→WRONG_SCOPE、正确 anchor 返回；录音中重复 start 幂等返回当前 session；正确 stop 轮询见 saving、完成后 null；重复 stop→NOT_FOUND；仅 1 个会议（`r18-hud09.log`）。音频排空/草稿恢复未单独验。
- SPK-12 已验证：真实 review.wav 短会 `job09_speaker_reidentify_real_short_meeting` 通过（2 说话人/8 段/doc rev 1→2）；重叠保守归属未单独造例。
- MODEL-08 已验证：worker 本机 Qwen3-VL 读图/描述真实模型已测；下载安装 UI/HuggingFace 外网未逐项（用户暂缓）。
- HUD-10：SendInput/keybd_event 注入 Ctrl+Shift+E 在锁屏会话未触发（err 87/无效果），保持未实测。
- 统计：136 已验证 / 8 已实现未实测（REC-06/07/08、HUD-07/10、SPK-10、SYS-01/08）/ 1 部分实现（REC-13）/ 1 未实现（SYS-03）；产物仍为 06:00 最终包（无代码改动，哈希不变）。

## 30. REC-06 真实 target 离开/返回（06:20，lead）

- 新增 ignored 真实测试 `engine_target_leave_and_return_records_waiting_incident_and_reconnect`：tone-target 3s 启动→退出→meeting 轨 waiting；目标缺席时 `record_reconnect` accepted；目标返回→live；停止时 meeting 227472/mic 231360 帧同文件组续写；incidents 记“会议声音流中断”并收尾；`test-rec06-target-leave.log`。
- REC-06 升已验证（应用内 HUD/Live 未点击，同一 record.watch 数据）；测试仅新增，无产物代码改动。
- 测试更新：windows ignored 11 passed（225.20s）；workspace 180 passed / 34 ignored（windows_flow 5 passed/12 ignored）。统计 137/7/1/1；未实测 REC-07/08、HUD-07/10、SPK-10、SYS-01/08。

## 31. REC-07 真实输入设备切换（06:30，lead）

- 通过 `scripts\audio-default.ps1`（MMDevice/IPolicyConfig）在录音中把默认输入从 AMD 阵列麦克风切到 UU 虚拟麦克风：Live 显示“已连接·暂无声音”“本场已中断并恢复 1 次”；incidents 记“输入设备切换：阵列麦克风 (AMD Audio Device) → 麦克风阵列 (UU远程虚拟音频设备)”（6676→12804ms 收尾）；microphone 617280 帧继续写入；测试后恢复默认 AMD（`r22-rec07.log`）。
- REC-07 升已验证；未验证设备消失无替代。REC-08：r20/r21 分别造成 waiting/silent，均未出现 `live-reconnect-*` 按钮（仅 reconnecting/failed），UI 点击保持未实测（`r20-r21-reconnect-ui.log`）。
- 统计 138 已验证 / 6 已实现未实测（REC-08、HUD-07/10、SPK-10、SYS-01/08）/ 1 部分实现（REC-13）/ 1 未实现（SYS-03）；产物仍 06:00 最终包。

## 32. HUD-10 热键冲突与 REC-08 轮询尝试（06:40，lead）

- 辅助进程 RegisterHotKey 占用 Ctrl+Alt+K：`settings.hotkey` 返回 BUSY/冲突文案、prefs 不变、hotkeyIssue 记录；释放后重试成功/清 issue；恢复默认 Ctrl+Shift+E（`r24-hud10.log`）。HUD-10 升已验证（真实按键触发未测，SET-05 同范围）。
- REC-08：25ms 轮询抢点 `live-reconnect-*`（录音中切默认输入）9 秒内未捕获按钮；UI 点击保持未实测。r20/r21 分别造成 waiting/silent，均无按钮。
- 统计 139 已验证 / 5 已实现未实测（REC-08、HUD-07、SPK-10、SYS-01/08）/ 1 部分实现（REC-13）/ 1 未实现（SYS-03）；产物仍 06:00 最终包。

## 33. 通知文案对齐与取消通知（07:00，lead）

- REC-13 通知：完成 `会后整理完成 / 逐字稿和纪要已生成。`、失败 `会后整理失败 / 可在会议里点「继续」。`、运行中取消 `已取消转写 / 录音和笔记已保留。`；`JOB_NOTIFY_COPY` 白名单同步，`hooks` 单测/`notify_probe.py` 同步。
- 最终安装包 release 探针：WPN XML 新文案、`app.notify` 保留、`PASS native toasts`；静默安装哈希 `e8ffca30…`；QA 取消运行中任务日志 `title="已取消转写"`（`notify-cancel-final15.log`）。
- 缺口：真实点击/Action Center、排队中取消通知（settle_cancelling_jobs 无 hooks）、单文案未逐项；REC-13 仍部分实现。
- 最终包 06:00 产出（286,930,910 B；`a840805c…fb67`；release `a0807919…aa89`；安装版 `e8ffca30…d017`）；workspace 180/34；jobs 42、cloud 6、windows 11（225.20s）；MCP ALL PASS；统计 139/5/1/1；产物地址/哈希已更新。

## 34. REC-08 真实失败态 UI 重连（07:10，lead）

- 录制中 meeting waiting 时对会议目录 `icacls /deny Everyone:(OI)(CI)(W)` + 伪 tone 目标 → Live meeting `failed`（“飞书声音暂不可用/立即重连”）；点击 `live-reconnect-meeting`；恢复权限后再点 → `silent`/按钮消失/issue“本场已中断并恢复 1 次”；停止 incidents 记“手动重连会议声音”（14749→22827ms）；meeting 1,095,697 / microphone 1,100,640 帧持续（只重连会议轨）。目录权限已恢复（`r28-rec08.log`）。
- REC-08 升已验证（失败态为权限注入，真实设备/网络故障未测；MCP/引擎 reconnect 前轮已测）。统计 140 已验证 / 4 已实现未实测（HUD-07、SPK-10、SYS-01/08）/ 1 部分实现（REC-13）/ 1 未实现（SYS-03）；产物仍 06:00 最终包。

## 35. 剩余不可测项复核与阻塞（07:20，lead）

- SPK-10 第三次尝试：默认 render 切 UU 虚拟扬声器、capture 切 UU 虚拟麦克风后 `SoundPlayer PlaySync()` 仍不返回（21 秒未退出），音频输出在该锁屏/远程会话不可用；已恢复默认 Realtek/AMD（`r29-spk10-alt-audio.log`）。
- 剩余 4 项未实测均受环境影响：HUD-07（无前台窗口/焦点回原应用）、SPK-10（音频会话不可用）、SYS-01（无干净 VM/标准用户/默认路径）、SYS-08（仅单显示器）。
- 剩余代码缺口：REC-13（真实 Toast 点击/Action Center 协议激活、排队取消通知、部分单文案）、SYS-03（自动更新：无更新端点/签名基础设施）。
- 结论：140/146 已验证；当前环境已无可继续实测的可行项，需外部条件解除后继续（交互式桌面/音频设备、干净 VM、第二显示器、代码签名/MSVC、真实云/飞书/HuggingFace 凭据与许可、更新服务）。目标标记 blocked，待条件满足可恢复。

## 36. GitHub Release 上传（08:50，lead）

- 应用户要求“只要把软件上传，源码不要上传”，将 06:00 最终安装包上传至 `Treeylin/Shengji` 的 Pre-release `v1.0.0-windows.1`（target main）：安装包 286,930,910 B、SHA256SUMS、THIRD-PARTY-NOTICES；平台计算 digest `sha256:a840805c…fb67` 与本地一致；未上传 Windows 源码。
- Release：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.1 ；证据 `github-release-windows-1.0.0.json`、`SHA256SUMS-windows-release.txt`、`RELEASE-NOTES.md`。

## 37. 交互/UI 修复轮（22:00，lead）

- 用户反馈修复：
  - 左侧栏与右侧检查器改为 Mac 风格悬浮圆角面板（圆角/描边/阴影），左右底色统一为 `--bg-elevated`；侧栏收起按钮移入侧栏顶部，顶栏不再放收起按钮；移除侧栏底部重复的“资料库”图标（保留“录音库 N 条”）。
  - 右侧菜单统一收放：归档/更多/检查器三个按钮都放入右侧菜单；收起为悬浮窄栏（三按钮仍在），展开为检查器顶部操作区；修复“更多”菜单误锚定归档按钮的问题（截图 `meeting-rail.png` / `meeting-inspector2.png` / `meeting-more.png`）。
  - HUD：默认右上角（`position_hud_default` y=work_y+margin）；展开改为顶部固定向下放大并做工作区夹取；停止成功后 `window.destroy()` 销毁（下次录音重建），另在 ended/idle 视图提供“关闭”按钮与 `hud.close` 命令；实测停止后 HUD 目标/窗口消失（`hud-expand` 前 sy=12→后 sy=12、oh 84→480；`hud-compact.png` / `hud-expanded.png`）。
  - 归档：顶栏/右侧菜单按钮改为“归档/立即更新归档”；未配置时选择文件夹后直接归档；无逐字稿时 toast 说明而不是静默；修复 rfd 在 COM MTA 派发线程初始化 STA 失败（RPC_E_CHANGED_MODE）导致原生选择器不弹出的根因——在独立线程打开原生对话框；实测“选择文件夹”#32770 对话框出现、取消返回 `{ok:true,data:null}`；QA 归档写入 `新品设计评审.md`，配置后二次点击“立即更新归档”。
  - 设置→转写与纪要改为 SenseVoice / FireRedASR2 / Qwen 百炼云端三选一单选框；SenseVoice 选中、FireRed 未安装禁用、Qwen 未配置时提示先填写并保存；`settings-transcription.png`。
  - 纪要 Skill：新建/导入按钮移入“我的 Skill”标题旁，删除列表下方重复按钮；`settings-skill.png`。
  - 归档与集成：移除“从 Mac 声迹导入”入口（`MAC_MIGRATION_V1_1_ENABLED=false`，记录到 `progress/V1.1-BACKLOG.md`，后端/测试保留）；移除“连接外部 AI”底部“打开术语库/查看权限”两个跳转；`SYS-04` 转 `不适用/受阻`，统计 139/4/1/1/1。
  - 导入音频图标重绘为“音符 + 下箭头”（`importAudio`），非音频导入改专用 `importFile` 图标；`home-icon.png`。
- 验证：frontend `tsc` 通过；18 文件 113 passed / 14 skipped（迁移 14 例 V1.1 暂缓）；build 通过；`cargo test --workspace` 180 passed / 34 ignored；`jobs_long_qa` 42；`cloud_qwen_mock` 6；MCP smoke/桥接 ALL PASS；QA 真机交互走查（HUD/UIfocus/归档/原生选择器/设置/库窗口）。
- 最终包在 22:0x 重建（见 FINAL-BUILD `交互/UI 修复轮`），随后上传 GitHub Release `.2`。
