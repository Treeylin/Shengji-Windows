# 最终构建与安装验收记录

最终构建时间：2026-12-16 22:29（Asia/Shanghai，交互/UI 修复轮 `.3`）。构建环境：Windows 11 Home 中文 x64 22631；
Rust GNU 1.100.1（`D:\tools\rust`）；WinLibs MinGW GCC 16.2.0（`D:\tools\mingw64`）；
WebView2 149.0.4022.98；Tauri CLI 2.13.1；NSIS 3.13；Node 24/25；`tauri-plugin-notification` 2.8.1。
**没有 MSVC/Windows SDK，没有代码签名证书，安装包与 EXE 未签名。**

## GitHub Release

- **最新修复版**：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.3  
  标题：`声迹 1.0.0 · Windows 公开测试版（x64）交互修复版 3`；Pre-release；资产仅安装包、`SHA256SUMS.txt`、`THIRD-PARTY-NOTICES.md`；**未上传 Windows 源码**。
- 旧版：`v1.0.0-windows.1`、`.2`（均标注已由 `.3` 修复版替代）。
- 平台计算 digest 与本地一致：安装包 `sha256:b87848e1…e77c`。

## 产物与哈希（22:29 `.3` 修复版）

| 产物 | 字节数 | SHA-256 |
|---|---:|---|
| `target\release\bundle\nsis\声迹_1.0.0_x64-setup.exe` | 286,930,316 | `b87848e1b4572de60742fe5124729ff86ad9d455c79e10f0aeb240dd5e9be77c` |
| `target\release\shengji.exe`（构建目录，NSIS 封包后） | 21,498,880 | `dc5a3d4c21e22d0f807a773753b53c9891476fda074b888c38313a35b40a3652` |
| 安装包内实际安装出的 `shengji.exe`（实测） | 21,498,880 | `e509df800627d89db038313f30600c0624eee34ad98db49139b63ad8139737cf` |
| `target\debug\shengji.exe`（QA，`--features qa`，22:22；QA 允许多实例便于与已安装版并行走查） | 484,562,026 | `2a51ff3a3e60d6bf03ac0550bd2b2de1c53f7a7470f0262036e3494ed9e6e8fe` |
| `apps\desktop\dist\index.html` | 498 | `81d199c4e4a9012ecb7d6a11c8882a7754a93805c3fd571b260a45b96c646740` |
| `apps\desktop\dist\assets\index-BhuNBiHo.js` | 530,057 | `b10ae2b3a1b2cd5e4b44a82099fdcf39130dc060b5953a23d61ba59f4e92ac8b` |
| `apps\desktop\dist\assets\index-drKBbucB.css` | 143,376 | `4828d62edb543f8b2688dd0b473b7ed476313c5312c7730b9619617cd6be38e7` |

构建日志：`scripts\tauri-build-fix3.log`；QA 构建：`scripts\build-qa-fix4.log`。
Tauri 在 NSIS 封包后于 22:29 修改了 `target\release\shengji.exe`（bundle 元数据），因此构建目录 EXE 与安装包内实际安装出的 EXE 哈希不同，两者同为 21,498,880 B；安装验收使用安装包内 `e509df80…` 版本。随包 `resources/THIRD-PARTY-NOTICES.md` 含通知组件许可。

## 测试快照（2026-12-16 21:50–22:12）

- `cargo test --workspace`（21:58）：**180 passed / 34 ignored**；`test-workspace-fix1.log`。
- `jobs_long_qa --include-ignored`：**42 passed**（44.45s）；`test-jobs-fix1.log`。
- `cloud_qwen_mock --ignored`：**6 passed**（55.22s）；`test-cloud-fix1.log`。
- 前端：`tsc --noEmit` 通过；`vitest` **18 文件，113 passed / 14 skipped（127 总计）**——14 个 Mac 迁移 UI 测试随 V1.1 暂缓；`build` 通过；`frontend-check-fix7.log`、`frontend-test-fix7.log`、`frontend-build-fix7.log`。
- MCP：`mcp_smoke.py` PASS、`mcp_bridge_smoke.py` ALL PASS；`scripts/mcp-*-fix1.log`。
- 通知：最终安装包正常安装后完成/失败两条 Toast 写入 WPN 与事件 3052、`app.notify` 保留；QA/`--test-library` 抑制；标准 release 带 `--test-library` 退出 1；`notify-probe-release-fix1.log`、`notify-probe-qa-fix1.log`、`notify-testlib-reject-fix1.log`。
- 安装：`.2` 正常安装（无 `/NS`）exit 0、快捷方式/AUMID/卸载清理；`.3` 静默安装 `/S /NS /D=_qa_labs\install-fix2` exit 0，安装版 EXE `e509df80…`，随包许可存在，`/S` 卸载目录无残留；`--test-library` release 退出 1。通知探针 `.2`（22:10）已通过；`.3` 期间用户已安装版在运行，单实例会阻止重复通知探针（通知代码未改）。

## 交互/UI 修复轮（22:00）

1. **悬浮式左右菜单（Mac 风格）**：左侧栏与右侧检查器/窄栏统一为圆角、描边、阴影悬浮面板，左右底色统一为 `--bg-elevated`；主页/Live 移除空顶栏。
2. **侧栏收起按钮移入侧栏**：展开时在侧栏右上；收起后窄栏顶部为“展开边栏”、其下为“新录音”；顶栏不再有收起按钮。
3. **侧栏去重**：删除底部重复“资料库”图标，保留“录音库 N 条”（打开资料库）。
4. **右侧菜单收放与置顶**：右侧菜单与左侧栏顶部对齐并铺满全高；收起为悬浮窄栏、展开为检查器；三个按钮全部在右侧菜单内，顺序为“收起/展开（间距图标）→ 归档 → 更多”；顶部不再留空。
5. **HUD**：默认右上角；展开/收起改为顶部固定向下放大缩小，并做工作区夹取；停止成功后销毁窗口（下次录音重建），ended/idle 视图保留“关闭”按钮与 `hud.close`；实测停止后 HUD 目标与窗口消失（`meeting`/`hud` 截图与日志）。
6. **归档**：右侧菜单按钮改为“归档 / 立即更新归档”，未配置时选文件夹后直接归档；无逐字稿时明确 toast；修复原生文件夹选择器在 COM MTA 派发线程中 STA 初始化失败（RPC_E_CHANGED_MODE）而不弹出的根因——原生对话框移到独立线程；实测“选择文件夹”对话框出现、取消返回 `{ok:true,data:null}`，归档写入与二次同步通过。
7. **转写模型三选一**：SenseVoice / FireRedASR2 / Qwen 3.1 百炼云端单选框；FireRed 未安装时禁用并保留下载；Qwen 未配置时提示先填写并保存；`settings-transcription.png`。
8. **纪要 Skill**：新建/导入按钮移到“我的 Skill”标题旁，删除下方两个重复按钮；`settings-skill.png`。
9. **归档与集成**：移除“从 Mac 声迹导入”入口（V1.1 暂缓，后端与测试保留）；移除“连接外部 AI”底部“打开术语库/查看权限”两个跳转。
10. **导入音频图标**：重绘为“音符 + 下箭头”的 `importAudio`；非音频导入改用 `importFile`；`home-icon.png`。

截图证据：`progress\evidence\fixes\`（main-home、main-home2、meeting-default、meeting-inspector2、meeting-collapsed、meeting-rail、meeting-more、settings-transcription、settings-skill、hud-compact、hud-expanded、home-icon、library）。

## V1.1 暂缓

- `SYS-04` 从 Mac 声迹导入 → `不适用/受阻`；记录见 `progress/V1.1-BACKLOG.md`。后端 `migration.*`、`import_mac` 15 例、`library_import` 7 例保留；前端迁移 UI 14 例 `describe.skip`。
- 当前统计：`已验证 139`、`已实现未实测 4`、`部分实现 1`、`未实现 1`、`不适用/受阻 1`。

## 仍存在的发布限制

1. 无 MSVC/Windows SDK 与代码签名；未签名内部候选版；SmartScreen/杀软/受控文件夹未验收。
2. 真实百炼/DeepSeek 云服务、真实飞书/FireRed 下载、HuggingFace 外网（用户暂缓）；Toast 真实点击/Action Center 未验证。
3. 未在干净 VM/标准用户/默认路径/多屏高 DPI 下完整验收；升级覆盖/回滚、自动更新（SYS-03）未实现。
4. 部分交互未实测：15 秒本人声纹成功录入、跨应用焦点恢复、真实全局快捷键按键、真实设备/网络断线恢复（REC-08 失败态由权限注入）。
5. 未实测 4 项：HUD-07、SPK-10、SYS-01、SYS-08；部分实现 1 项：REC-13；未实现 1 项：SYS-03。

## Mac 74 对齐增量 `.4`（2026-12-17 20:20）

- 新增 GitHub Release：`v1.0.0-windows.4`（Pre-release，标题“Mac 74 对齐增量版 4”，仅安装包/校验单/第三方许可，未上传 Windows 源码）：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.4 ；`.3` 已标注由 `.4` 替代。平台 digest 与本地一致。
- 安装包：286,950,319 B / 273.66 MiB，SHA-256 `47f6fdc5cfdc311533cb42700ca92b220f815c6be4cd0583e36d065562cf5885`（未签名）；release 构建目录 exe 21,280,256 B `63770eed…aa95`；静默安装实际 exe 21,280,256 B `59b88d7c…3764`（`/S /NS` exit 0、随包许可存在、卸载干净）；`--test-library` release 退出 1。
- QA 调试版：485,803,962 B `8e8d4f42…8edf`（20:10，`--features qa`；r40 空态走查用）。
- 前端 dist：`index-orzARfBJ.js` 533,803 B `ffe6e8d7…4637`；`index-BKE4dLWA.css` 144,370 B `e25461a5…d706`；`index.html` 498 B `2987c497…f83e`。
- 本版包含本轮 74 对齐增量：EchoExcerpt 数据层/迁移 008、echoReviewed 重跑状态机、exclusiveMic 插话保护、reviewPairs/reviewDelay/echoPairs、echoResolve 与“双轨复核…”UI、A2B 码、term_choices 本场保留原文（迁移 009 / schema 9）、替换撤销归档 pending、W74-19 第二 priorUse、W74-23 视觉提示。**74 对齐未完成，不能称为完整 74 验收**。
- 验证：工作区 198 passed / 34 ignored（`-j 2`）；前端 115 passed / 14 skipped；QA r40 双轨复核入口/弹窗/空态/关闭无错误（无候选对，未点行内动作）；通知探针因用户已安装版在运行未重复，通知代码未改，沿用 `.2` 结果。
- 用户已安装的 `Program Files (x86)\shengji\声迹` 仍是上一轮旧安装（非本次 `.4`），本轮非提权无法覆盖；需安装 `.4`（或本地 `release-upload-windows-1.0.0\Shengji-1.0.0-windows-x64-setup.exe`）。

## Mac 74 对齐增量 `.5`（2026-12-17 21:04）

- GitHub Release：`v1.0.0-windows.5`（Pre-release，标题“Mac 74 对齐增量版 5”，仅安装包/校验单/第三方许可，未上传 Windows 源码）：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.5 ；`.4` 已标注由 `.5` 替代；平台 digest 与本地一致。
- 安装包：287,003,178 B / 273.71 MiB，SHA-256 `cea0774b0717919fce6be0ecc4b1142f6d5fb3a94d549cfaa43e39a183042386`（未签名）；release exe 21,588,992 B `38509dad…da3`；静默安装实际 exe 21,588,992 B `ed52f83f…2a86`（`/S /NS` exit 0、随包许可存在、卸载干净）；`--test-library` release 退出 1。
- QA 调试版：486,164,984 B `1de4ae62…81cd`（20:45）；前端 dist：`index-DAMiGq9h.js` 535,870 B `11f95942…b91e`；`index-GCUWg7XC.css` 145,148 B `e39d7674…f7e0`；`index.html` 498 B `4aff06ee…75f3`。
- 本版新增：Qwen 词时间 → `EchoExcerpt` 首切片、`readingText`/展开原句/回听另一轨；旧库迁移前 `VACUUM INTO` 备份（手动回滚文档）；右侧菜单收起态改为右上角一个 34px 悬浮“…”按钮，点开 32px 三按钮紧凑浮层（用户 20:50/20:56/21:00 连续反馈的最终形态）。
- 验证：工作区 202 passed / 34 ignored（`-j 2`）；前端 116 passed / 14 skipped；r40/r41 双轨复核空态/候选行保留/收起走查；r42 摘录展开走查与 r43–45 右侧按钮形态截图；通知探针因用户已安装版运行中未重复（通知代码未改，沿用 `.2`）。
- 仍非完整 74：`localSupport`/`consensus`、`sharedEdge`/`repeatedSpeech`、`SpeechReview`、68–70 声纹、旧稿归一、完整升级回滚验收未完成。

## Mac 74 对齐增量 `.6`（2026-12-17 21:22，并已覆盖安装）

- GitHub Release：`v1.0.0-windows.6`（Pre-release，仅安装包/校验单/第三方许可）：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.6 ；`.5` 标注已由 `.6` 替代；平台 digest 与本地一致。
- 安装包：286,974,255 B / 273.68 MiB，`157d72956d76f88a2e7c7b8f4e660d6901687a0ae8918570c2fdc4e055a87099`；release exe 21,663,232 B `3662bb47…582b`；安装后实际 exe `3edcd79b…a200`。
- 前端 dist：`index--gQ5j8rL.js` 535,476 B `bda9b289…fd71`；`index-i9WjIN80.css` 144,934 B `3012e23d…a4b2`；`index.html` 498 B `ba268b0d…94c0`。
- 新增/修正：右侧收起态最终为**直接展示三按钮的紧凑悬浮菜单**（104×40 胶囊，30px 按钮，x=1112,y=8；无“…”触发器/二级浮层，r46 截图）；另含 `repeatedSpeech(forReview)` 复核候选首切片（仅候选，不自动折叠；尚无独立测试/真机验证）。
- **已按用户要求覆盖安装**：关闭旧 pid 14716（.2/.旧版），运行 `.5`→`.6` 安装包到原路径 `D:\Program Files (x86)\shengji\声迹`；21:25 安装 exit 0、实际 exe 21,663,232 B `3edcd79b…a200`、应用已启动 pid 50024；用户库 `C:\Users\Lin Jia\AppData\Local\Shengji\Database\shengji.db` 从 schema 7 自动迁到 9，迁移前生成 `Backups/pre-migrate-v7-1797513058464.sqlite`（已验证），最近会议“新录音 12-16 21:31”保留，无进行中录音。
- 验证：工作区 202 passed / 34 ignored（含 `repeatedSpeech` 代码）；前端 `tsc` 通过 / 116 passed / 14 skipped；r46 右侧菜单 QA；`.6` 静默覆盖安装 exit 0、应用启动、数据/备份保留。未重新跑通知探针（用户应用运行中；通知代码未改）。

## Mac 74 对齐增量 `.7`（2026-12-17 21:45，已覆盖安装）

- GitHub Release：`v1.0.0-windows.7`（Pre-release，仅安装包/校验单/第三方许可）：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.7 ；`.6` 标注由 `.7` 替代；平台 digest 与本地一致。
- 安装包：286,978,915 B / 273.68 MiB，`80b540ca093b3dffb437b7c7f0e0dc8cca101c4dc9e3a925ae00fcfaac5c0dd8`；release exe 21,666,304 B `d0a813f7…e20c`；安装到用户原路径的 exe 21,666,304 B `b56348b4…5f36`。
- 新增相对 `.6`：旧稿读取时自动归一（W74-08 部分，`meeting.open` refresh glossary layer）；`repeatedSpeech(forReview)` 单元测试。工作区 **204 passed / 34 ignored**；前端 116 passed / 14 skipped。
- 已覆盖安装：关闭 `.6` pid 50024，`.7` 安装到 `D:\Program Files (x86)\shengji\声迹` exit 0；应用启动 pid 42696；用户库仍为 schema 9，最近会议保留，无进行中录音。
- 仍非完整 74：localSupport/consensus、sharedEdge/自动 repeatedSpeech、SpeechReview、声纹 68–70、完整升级回滚验收未完成。

## Mac 74 对齐增量 `.8`（2026-12-17 22:08，已覆盖安装）

- GitHub Release：`v1.0.0-windows.8`（Pre-release，仅安装包/校验单/第三方许可）：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.8 ；`.7` 标注由 `.8` 替代；平台 digest 与本地一致。
- 安装包：287,039,342 B / 273.74 MiB，`442dd676307bfa9ce85c329248201827e16719bb94e6c1ff7c35d0b574dcc47f`；release exe 21,676,032 B `3c2ca496…531a`；安装后实际 exe 21,676,032 B `63ab7424…6809`。
- 新增相对 `.7`：自动 `repeatedSpeech` 折叠（strict + 近邻佐证）、`bidirectionalSupport` / `isolatedPeaks` / `noIndependentPeaks` 移植与夹具测试、`transcript.select` 读取刷新。工作区 **208 passed / 34 ignored**；前端 116 passed / 14 skipped。
- 已覆盖安装：关闭 `.7` pid 42696，`.8` 安装到 `D:\Program Files (x86)\shengji\声迹` exit 0；应用启动 pid 15652；用户库 schema 9、最近会议保留、无进行中录音。
- 仍非完整 74：localSupport/consensus、sharedEdge 生成、keepMic 完整方向、SpeechReview、声纹 68–70、应用内回滚/干净机验收未完成。

## Mac 74 对齐增量 `.9`（2026-12-17 22:19，已覆盖安装；桌面锁屏中）

- GitHub Release：`v1.0.0-windows.9`（Pre-release，仅安装包/校验单/第三方许可）：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.9 ；`.8` 标注由 `.9` 替代；平台 digest 与本地一致。
- 安装包：286,977,425 B / 273.68 MiB，`d194028679d00e901ffdf950e5947b1257cbc1e32faa9b5f26e66f6163bdbac5`；release exe 21,677,056 B `a897e627…5515`；安装后实际 exe 21,677,056 B `3224e5f7…c3ff`。
- 新增相对 `.8`：repeatedSpeech 复核 `keepMic` 方向与 `samePassage`/`reviewableTracks` 校验；较早行 `pairedIndex` 的“回听另一轨”UI（不显示展开原句）。前端 117 passed / 14 skipped；后端目标单测通过；锁屏态全量 207 passed + 1 环境失败（MCP 鼠标访问被拒，锁屏前 208 passed）。
- 已覆盖安装：关闭 `.8` pid 15652，`.9` 静默安装 exit 0；进程 57892 已启动（桌面锁屏，无窗口交互验证）；未做 UI QA 截图（锁屏不可采样）。
- 仍非完整 74：localSupport/consensus、sharedEdge 生成、SpeechReview、声纹 68–70、应用内回滚/干净机验收未完成。

## Mac 74 对齐增量 `.10`（2026-12-17 22:38，已覆盖安装；桌面锁屏中）

- GitHub Release：`v1.0.0-windows.10`（Pre-release，仅安装包/校验单/第三方许可）：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.10 ；`.9` 标注由 `.10` 替代；平台 digest 与本地一致。
- 安装包：286,887,539 B / 273.60 MiB，`c9ea44b56cc5c41af5eecd6f25c6f4f68cd78cdf60c1a08c47732a958e04873c`；release exe 21,401,600 B `b22adb06…121e`；安装后实际 exe 21,401,600 B `d1b358e0…1bb4`。
- 新增相对 `.9`：摘录 `localSupport` 帧掩码、`consensus` 多近邻佐证、`compatible` 小编辑候选门槛（替代摘录候选的 samePassage）；echo 内部 13 passed；锁屏态排除 MCP 鼠标测试 209 passed / 34 ignored（锁屏前全量 210）。
- 已覆盖安装：关闭 `.9` pid 57892，`.10` 静默安装 exit 0；进程 26936 启动；桌面仍锁屏（LogonUI/LockApp），无 UI 采样。
- 仍非完整 74：Qwen 逐词切句/sharedEdge 生成、SpeechReview、声纹 68–70、应用内回滚/干净机验收未完成。

## Mac 74 对齐增量 `.11`（2026-12-17 22:50，已覆盖安装；桌面锁屏中）

- GitHub Release：`v1.0.0-windows.11`（Pre-release，仅安装包/校验单/第三方许可）：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.11 ；`.10` 标注由 `.11` 替代；平台 digest 与本地一致。
- 安装包：286,909,392 B / 273.62 MiB，`da712e9e8a1ae1c35c2c1d2865b9fcad735494ca4f84163b0c8931ae06e3dfc1`；release exe 21,402,112 B `0aef0638…763e`；安装后实际 exe 21,402,112 B `9dc4d7c8…e363`。
- 新增相对 `.10`：摘录 fixed/kept 守卫（confirmed/automatic 命名说话人、kept 行不生成摘录）；W74-14 改标“已实现待补74验收”；锁屏排除 MCP 鼠标测试 209 passed / 34 ignored。
- 已覆盖安装：关闭 `.10` pid 26936，`.11` 静默安装 exit 0；进程 44180 启动；桌面仍锁屏。
- 仍非完整 74：W74-15 的 Qwen 逐词切句/sharedEdge、SpeechReview、声纹 68–70、应用内回滚/干净机验收未完成。

## Mac 74 对齐增量 `.12`（2026-12-17 23:09，已覆盖安装；桌面已恢复）

- GitHub Release：`v1.0.0-windows.12`（Pre-release，仅安装包/校验单/第三方许可）：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.12 ；`.11` 标注由 `.12` 替代；平台 digest 与本地一致。
- 安装包：286,954,330 B / 273.66 MiB，`8c563e5a3d704f8b793c09067dd3d4a5a644938aff52c8a6bb75ad9524c4c225`；release exe 21,450,240 B `c326df32…650c`；安装后实际 exe 21,450,240 B `21046141…fa4b`。
- 新增相对 `.11`：声纹 W74-11 **automatic** 分支（verifiedSamples/两条 query 一致/≥2 trusted 独立组；match=automatic 且改名，不置 confirmed）；仍缺 suggested。全量 **211 passed / 34 ignored**（桌面恢复，MCP 测试通过）。
- 已覆盖安装：`.12` 静默安装 exit 0 到原路径；应用启动 pid 37952。
- 仍非完整 74：声纹 suggested、W74-15 的 Qwen 逐词切句/sharedEdge、SpeechReview、W74-12 同人建议、应用内回滚/干净机验收未完成。

## 用户反馈 UI 修正 `.13` / `.14` / `.15`（2026-12-18 00:12–00:31，均已覆盖安装）

- `.13`：收起态右侧三按钮胶囊改为绝对定位覆盖（`top:8px; right:8px`），不再占用布局列；正文滚动容器 `detail-scroll` 右缘等于内容区右缘（r55 实测 1216），消除空白竖条/滚动条左移。安装包 286,918,284 B `555e7e9e…d534`，安装后 `51bc55f4…3d8d`。
- `.14`：三按钮不再位于检查器头部，始终悬浮在会议根容器右上角；收起/展开实测胶囊 rect 均 `x=1104,y=16,w=104,h=40`、按钮 `x=1109/1141/1173,y=21`；检查器顶部留 48px 空白头。安装包 287,109,677 B `c60ee9fd…d82c`，安装后 `c070c7a1…cc6b`；r56 几何与截图验证。
- `.15`：`library-count` 去掉 `margin-left:auto`，“录音库 4 条”紧邻（label 右 89.5、count x=95.5、unit x=108.4）；右侧导入/设置不动；r57 截图验证。安装包 286,930,523 B `c4d25da8…2483`，release exe 21,450,240 B `0181b73d…9523`，安装后 exe `fd122918…0c30a`。
- `.15` Release：https://github.com/Treeylin/Shengji/releases/tag/v1.0.0-windows.15 （`.13`/`.14` 标注由 `.15` 替代；`.13` 首次创建遇 GitHub 500，资产补传后成功发布）。前端 dist：`index-DaBziMEa.js` 535,589 B `08f7e04f…8108`；`index-ogLejhs1.css` 144,994 B `7178a899…e682`；`index.html` 498 B `5eb56c9c…1990`。
- 已覆盖安装 `.15`：进程 36904；用户库 schema 9，会议保留。前端 117 passed / 14 skipped；桌面恢复后后端全量 211 passed / 34 ignored。
