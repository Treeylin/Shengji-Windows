# 声迹 Windows 桌面前端

`apps/desktop` 是声迹 Windows 端的界面层：React 18 + TypeScript + Vite + Zustand。UI 不使用外部组件库、字体、图片或 CDN；图标全部是 `components/icons.tsx` 里的线性内联 SVG；颜色、字号与间距来自 `src/styles/tokens.css`。浅色 / 深色随系统主题切换，支持减少动画；布局按 100–200% 缩放使用弹性尺寸。

## 常用命令

在仓库根目录执行（缺少 pnpm 时用 `D:\shengji-win\scripts\pnpm.cmd`；根脚本直接调用 `apps/desktop/node_modules` 下的 CLI，因此通过该包装器也能运行）：

```powershell
pnpm install
pnpm check          # tsc --noEmit
pnpm test           # vitest run
pnpm build          # 生产构建（不启用 fixture）
pnpm build:fixture  # 构建 fixture 版本（仅测试/截图，不交付）
pnpm dev:web        # 开发服务（Tauri 生产桥）
pnpm dev:fixture    # fixture 开发服务（VITE_SJ_FIXTURE=1）
```

也可在 `apps/desktop` 内直接运行 `pnpm exec tsc --noEmit`、`pnpm exec vitest run`、`pnpm exec vite build`。生产构建输出在 `apps/desktop/dist`。

## 窗口与路由

`?win=` 决定渲染哪个窗口；生产环境由 Tauri 窗口 label 识别。`App` 启动前会写入 `html[data-window]`，快门与 HUD 的透明背景依赖该属性。

| 窗口 | `win` | 标题 | 说明 |
| --- | --- | --- | --- |
| 主窗 | `main` 或缺省 | 声迹 | 侧栏 + 首页 / 录音中 / 逐字稿 / AI 纪要 / 首次向导 |
| 设置 | `preferences` | 声迹设置 | 通用、转写与纪要、纪要 Skill、归档与集成、权限 |
| 资料库 | `library` | 本机声纹与术语库 | 本机声纹、会议术语库 |
| 录音悬浮条 | `hud` | 录音悬浮条 | 独立透明窗口；紧凑 / 展开 |
| 图片灯箱 | `lightbox` | 截图 | 独立灯箱窗口（默认 `meetingId` / `entryId`） |
| 截图柔光 | `shutter` | 截图 | 全屏透明、无文字、无鼠标事件；不初始化业务 store |

调试参数（仅 fixture 模式；设置/资料库窗也可用）：`route=home|live|transcript|summary`、`meetingId=`、`guide=1..8`、`inspector=1`、`demo=mcp|voice|review|noqwen|idle|voice-incompat|voice-owner-skip|nolibrary`、`fail=minutes|transcribe|title|asset|screenshot|capture|test|migration|migration-stale|diagnostics|needs-confirm-transcribe|needs-confirm-minutes`、`pick=cancel`、`consent=deny`、`archive=conflict`。这些参数只在 `VITE_SJ_FIXTURE=1` 时通过 `api/fixture.ts` 生效；生产构建中 `IS_FIXTURE` 被静态折叠，fixture 模块不会进入 bundle（可用 `dist/assets/*.js` 搜索 `fixture` / `mcp-batch-1` 验证）。`demo=voice-incompat` 让 Mac 声纹库版本不兼容；`demo=voice-owner-skip` 让本人声纹档案因无可用样本被跳过；`demo=nolibrary` 让 Mac 导出不含库级文件；`fail=migration` 让首次迁移请求失败一次；`fail=migration-stale` 在确认导入时返回 `STALE_REVISION` 并作废预检令牌；`fail=diagnostics` 让首次诊断包导出失败一次；`fail=needs-confirm-transcribe` / `fail=needs-confirm-minutes` 模拟外部请求结果不明：fixture 会为对应场景准备好 qwen 转写或云端纪要配置，首次任务以 `NEEDS_CONFIRMATION` 失败，旧同意/无同意重试仍被拒，失败后新签发的同意可重试完成（并保留 provider/model/耗时 详情）。

## 目录

```
src/
  api/          contracts.ts（与后端 06-backend/contracts.ts 对齐）、extensions.ts、bridge.ts、fixture.ts
  lib/          transcript（段落合并/边注/筛选/布局阈值）、evidence（引用解析）、pointer、escape、
                hotkey、preflight、speaker、skillState、models、markdown、format
  store/app.ts  Zustand 全局状态、事件、轮询、bootstrap、错误保留、撤销 Toast
  components/   Shell、Composer、Live、Hud、Guide、Settings、Library、LightboxWindow、ShutterWindow、
                ui.tsx、icons.tsx、ModelRow.tsx、meeting/*
  styles/       tokens / base / ui / shell / pages / meeting / overlays / settings-library
  test/         setup、fixtures、mockBridge
```

生产通信只走 `api/bridge.ts`：

- `invokePort(command, payload, expectedRevision?)` → Tauri `invoke('dispatch', { request: { apiVersion: 1, command, requestId, expectedRevision?, payload } })`
- `invokeExtension(...)` 仅用于 `guide.dismiss`、`clipboard.copyText`
- `subscribeEvents(...)` → `listen('sj-event')`
- 没有 Tauri runtime 时返回明确 `NO_RUNTIME` 错误，不回退演示数据。

fixture 仅用于测试与截图：`.env.fixture` 设置 `VITE_SJ_FIXTURE=1` 后 `fixtureDispatch` 才被动态导入，并实现同一套端口与事件。`pnpm dev:fixture` / `pnpm build:fixture` 才会走它。

## 已实现要点

- **主窗**：侧栏 250（可拖 220–340，或收成 52 轨）、搜索、分组历史、右键菜单、录音中返回条、底部录音库 / 导入 / 资料库 / 设置；详情页 sticky 页签、工具条（重点、只听重点、待确认、记录导航、筛选、跟随）、标题行内改名、元信息与收音中断浮层、播放条、检查器、说话人浮窗与管理、替换、术语确认、事件导航、主窗内灯箱。
- **逐字稿**：布局阈值（边注 860、长稿 500 段预留 291）、段落合并、重点打断、隐藏回声、边注归属、行内/边注记录卡、重点前后 8/12 秒回听、引用定位与闪烁、待确认筛选与术语/金额核对、回复回声、按术语库校对、撤销批量替换、AI 引用跳转（解除冲突筛选、切页签、滚动、播放一次；不可播放时仍定位并提示）。JOB-06：失败任务的 `NEEDS_CONFIRMATION` 用专门横幅说明“外部请求可能已被受理，可能已产生费用；不会自动重发；重试前需重新确认外发同意”，保留后端 provider/model/耗时详情；主重试按钮改为“确认后重试”，点击先弹新的外发同意/可能重复计费确认，取消不发请求并保留失败态；“重新转写”同样先确认；确认后才申请新的 `consent.issue` 并调用 `jobs.retry`（qwen 走转写同意；非 qwen 的 `transcriptAndSummary` 且配置云端纪要时补云端纪要同意），成功后刷新任务；普通失败仍保持原有“从失败的步骤继续”流程。
- **AI 纪要**：空态/生成中/失败/过期/候选与历史版本、人工补充、Markdown 渲染、T/I/N/H 引用跳转、负责人核对（候选确认、多选、恢复自动、保存/取消、旧版只读）、复制、取消生成；成功与失败均保留旧纪要。AI-04：`Minutes.active/stale` 驱动当前/候选/历史判定；当前 active 含非空 `manualText` 时重新生成只产生非 active 候选（保留当前显示，旧版与人工补充可回看），无 manualText 仍直接新 active；历史菜单区分“当前 / 候选 / 历史”，候选和历史均可查看；非 active 版本显示“采用此版本”，经确认后调用 `minutes.adopt`，成功后刷新 minutes/history、清除查看态并 Toast，失败保留当前视图并展示错误；`minutes.stale===true` 时在 active 顶部显示“来源有更新，建议重新生成”+“重新生成”（不自动重跑，历史/候选不显示）；候选生成完成提示“已生成候选版本，可在历史版本中查看并采用”；`minutes.edit`/`minutes.owner` 返回新 summaryId，刷新后旧版本自动进入历史，后续操作使用新 id/revision。JOB-06：纪要失败为 `NEEDS_CONFIRMATION` 时横幅显示可能已受理/计费、不自动重发、需重新确认外发同意，并保留后端详情；重试按钮显示“确认后重试”，点击先确认新的外发同意/可能重复计费，取消或拒绝同意均不调用 `minutes.generate`，失败态保留；同意后为远端纪要重新 `consent.issue`，带新 consentId 重新生成并刷新任务。
- **录音与 HUD**：开录前检查、试收音、录音中两轨电平、本场记录条、记一笔、重点/截图、停止保存；HUD 紧凑 / 展开、备注首有效输入锚定、Enter 提交（IME / Shift+Enter 不提交）、截图绿勾与柔光事件、拖动、本地隐藏兜底。
- **设置**：五页签（通用、转写与纪要、纪要 Skill、归档与集成、权限）、快捷键录入模态、模型下载、云端转写与纪要配置、Skill 六态与未保存确认、归档 / MCP、权限测试与检查；切页保留已访问页。归档与集成页提供：
  - **从 Mac 声迹导入**（SYS-04）：选择 Mac 导出文件夹 → `dialog.pick {purpose:'migration'}` → `migration.run {preview:true, includeGlossary, includeInbox, includeVoiceprints}` 预检。会议摘要展示「将导入 / 跳过 / 冲突」，库级摘要来自 `Migration.library`：术语 entries/importable/分类、Inbox 数量、声纹 profiles/samples/importable、模板 customSkills；没有任何库级文件时显示“未发现 Mac 库级文件”。选项默认术语库开、Inbox 关、声纹关；**切换前三项会用同一 grant 自动重新预检换取新 token**；勾选声纹后出现同意项（同意项不参与 token 绑定，切换同意项不重新预检）；未同意时禁用确认并提示。确认发送 `{folderGrant, preview:false, token, includeGlossary, includeInbox, includeVoiceprints, voiceConsent}`；后端 `NO_CONSENT` 时保留预检与令牌并提示可再次确认；`STALE_REVISION / NOT_FOUND / WRONG_SCOPE` 清预检并提示重新选择；预检失败可重试；取消不预检、不写库。成功后显示会议 created/skipped/conflicts 与库级结果（术语新增/更新/跳过/分类、Inbox 批次、声纹创建/验证/同意及 `compatible=false` 原因、`ownerProfiles`、`droppedSamples` 汇总、模板 `createdSkills`），刷新会议与任务，并列出新导入会议供打开（不自动打开）。`created=[]` 但库级 `created>0` 时显示“库级数据已导入”，不会显示“没有导入任何内容”。模板默认导入为未激活项，不自动切换当前模板；会议冲突独立显示，库级冲突与提示放在可展开的「冲突与提示」中。
  - **故障诊断**（SYS-06）：`dialog.pick {purpose:'diagnostics'}` → `diagnostics.export`；成功 Toast 并保留提示，失败展示错误，取消无副作用；仅导出只含版本、错误码、阶段与匿名计数的诊断包。
- **资料库**：声纹录制 15 秒与进度、朗读卡、已记住的声音与忘记；术语分类、搜索、新增/编辑/删除、待确认别名、导入批次审核、MCP 配置、空态与计数条。
- **系统通知**：宿主 `tauri-plugin-notification` 在任务完成/失败时发 Windows Toast（`hooks.rs` 文案白名单 + `extra.meetingId`）；本前端不监听 `app.notify`；点击由 Rust `on_action` 走 `open_route`。测试库/QA 不发系统通知；锁屏真实点击与 Action Center 点击限制见 `progress/STATUS.md`。
- **向导**：8 步、进度点、跳过/上一步/下一步/完成、左右键与 Esc、焦点锁定、步骤 1 的按钮洞与步骤 7/8 的侧栏锚点。
- **其他**：灯箱（缩放/平移/键盘/胶片条/删除相邻切换/回听/系统查看与资源管理器显示）、截图快门柔光、启动失败重试、无 Tauri runtime 明确报错。

## 测试

`vitest` 共 18 个测试文件、127 个用例：

- `lib/transcript.test.ts`：布局阈值、段合并/打断、边注归属、筛选、隐藏回声、重点窗口、runLength。
- `lib/evidence.test.ts`：T/I/N/H 引用参数、时间容差与引文校验、隐藏回声、轨不可用、meetingtime 解析。
- `lib/markdown.test.tsx`：引擎/Mac 纯文本 `[mm:ss Tn]`/`[hh:mm:ss Tn]` 引用转可点击证据、缺依据需复核、既有 meetingtime 链接不重复处理。
- `lib/pointer.test.ts`、`components/meeting/Sentence.test.tsx`：拖选不播放、双击/右键/修饰键/Enter。
- `lib/speaker.test.ts`、`components/meeting/SpeakerMenu.test.tsx`：目标范围、数字键、焦点、只改一段 / 全部 / 合并、连同后面 N 段。
- `components/meeting/ReplaceDialog.test.tsx`：预览、本段为空禁用、过期与冲突保留输入。
- `lib/skillState.test.ts`：六态、脏状态、校验、切换确认、导入解析。
- `components/Hud.test.tsx`：展开、备注锚点、IME Enter、保存反馈、收起保留草稿、`hud.state` 聚焦。
- `components/Guide.test.tsx`：步进、跳过、键盘、末步、锚点与资料库/设置打开。
- `components/Settings.archive.test.tsx`：Mac 迁移取消/预检/冲突/确认、默认选项与切换选项自动重预检、Inbox/声纹计数、声纹同意门控与切换同意不重预检、确认 payload 四项选项、库级 only 摘要、声纹不兼容警告、库级冲突可展开、丢弃/本人档案提示（含本人档案被跳过时不宣称“已作为普通档案导入”）、STALE_REVISION/NO_CONSENT、预检失败重试、防重复点击与无库级文件；诊断包取消/成功/失败/防重复点击。
- `api/fixture.migration.test.ts`：fixture 的预检不写库、确认写入与令牌一次性、重复导入跳过、可打开新会议、库级摘要/写入与模板不激活、选项绑定 token、NO_CONSENT/STALE、声纹导入与 owner/dropped、`demo=voice-owner-skip`（本人档案被跳过）、库级 only、`demo=voice-incompat`、`demo=nolibrary`、事件只发 `migration.changed`（及既有 `meeting.changed`）、`WRONG_SCOPE`/`fail=` 注入、`pick=cancel` 与诊断导出不改会议数据。
- `components/meeting/MinutesPage.test.tsx`：stale 提示与不自动重跑、manualText 重生成候选及完成 Toast、当前/候选/历史标签、候选与历史查看、历史 manualText 显示与 AI 原文切换、采用确认取消/成功/失败（BUSY）与刷新清查看态、手动编辑后新 id 与旧版历史出现；JOB-06 纪要失败横幅映射、确认取消/拒绝新同意不发请求、同意后带新 consentId 重新生成。
- `api/fixture.minutes.test.ts`：fixture 的 active/stale 与历史、manualText → 候选（不继承人工补充）、采用候选/旧版保留、adopt 的 INVALID_REQUEST/NOT_FOUND、edit/owner 返回新 id 并保留旧版、标题/显示名/人工补充/负责人不 stale、来源变化与 Skill 切换 stale、无 manualText 直接新 active。
- `lib/fault.test.ts`：`NEEDS_CONFIRMATION` 与 `NO_CONSENT`/普通网络错误映射区分、后端详情保留、重试确认弹窗文案。
- `components/meeting/NoTranscriptState.test.tsx`：转写失败横幅映射、确认取消 0 请求、拒绝新外发同意不发 retry、同意后 `jobs.retry` 带新 consentId 并刷新、重新转写同样先确认、普通失败保留原流程、非 qwen 的 `transcriptAndSummary` 云端纪要场景补云端纪要同意。
- `api/fixture.job06.test.ts`：fixture 转写/纪要 `NEEDS_CONFIRMATION` 失败；无同意/失败前旧同意重试被拒；失败后新同意重试完成（转写 attempt 2；纪要走 `minutes.generate` 重新生成）。

## 截图

fixture 截图（43 张）在 `progress/evidence/ui/`，说明见 `progress/evidence/ui/README.md`。

## 窗口关闭与 HUD 语义（与宿主约定）

- **设置 / 资料库 / 主窗 / HUD**：前端不调用 `app.exit`、`getCurrentWindow().close()` 或 `window.close()`；关闭、隐藏、销毁由宿主处理。设置窗的 Skill 未保存状态在切页、切模板、新建、导入时会三选一确认；切页保留已访问页。资料库术语编辑在模态内完成，关闭窗口不额外拦截。
- **独立灯箱窗口**：只有 `LightboxWindow` 在 Esc / 关闭 / 最后一张删除 / 回听时调用 `closeOwnWindow()`（生产为 `getCurrentWindow().close()`，fixture 为 `window.close()`）。主窗内灯箱是覆盖层，不调用它。若宿主不希望前端关闭窗口，请给灯箱提供关闭端口或由宿主接管；当前没有对应端口。
- **HUD 备注**：点输入框发 `hud.expand {expanded:true, focusNote:true}`；失焦发 `{expanded:true,focusNote:false}`；回车保存、取消、Esc 后发 `{expanded:true,focusNote:false}`，面板保持展开以显示“已记下 · mm:ss”。收起按钮与隐藏才发 `expanded:false`。
- **HUD 隐藏**：紧凑条悬停左上角的 × 目前是本地隐藏（缩成一个小胶囊，可点回），因为没有 `hud.hide` 端口，且不额外调用窗口 API。需要宿主提供“隐藏悬浮条”端口/托盘恢复，或允许 `window.hide()`。
- **HUD 自动收起**：前端不会在备注保存/取消/失焦/失焦自动化时收起；`expanded` 只由用户点收起、点隐藏、或 `hud.state.expanded=false` 改变。fixture 下用 CDP 点击展开反复验证均保持展开。若真实窗口出现反复展开/收起，请检查宿主是否在焦点变化时发出 `hud.state expanded:false`。
- **HUD 拖动**：超过 4 DIP 后生产调用 `startWindowDrag()`；拖动结束回写 `hud.move {displayId:'', xDip, yDip}`（由宿主按当前/主屏解析，返回 accepted 即可，不再二次定位）。fixture 用本地 translate 模拟。
- **HUD 紧凑窗口 Tooltip**：360×84 窗口下 Tooltip 可能被窗口底边裁切；按钮均有 `aria-label` / `data-tip`，展开后不受影响。
- **灯箱入口**：主窗点缩略图默认走主窗内覆盖层；宿主若开独立窗口，使用 `?win=lightbox&meetingId=...&entryId=...`，窗口内会自行 `meeting.open` 加载该会议。

## 未调用端口（前端侧）

`app.exit`、`hud.show`、`meeting.searchText`、`minutes.audit`、`minutes.multi`、`record.recover`、`record.watch`、`transcript.dedupe`、`vision.analyze` 没有前端调用。前端的搜索使用 `meeting.list { query }`；`record.watch / record.recover / vision.analyze / hud.show` 按契约属于宿主或后台事件驱动；`app.exit` 刻意不调用（关闭由宿主接管）；其余（纪要审计/多会议汇总、去重、会议文本搜索）当前 UI 未呈现。`migration.run` 与 `diagnostics.export` 现只由设置窗「归档与集成」调用。

## 已知限制 / 偏差

- 窄侧栏（52 轨）的历史浮层未做：窄轨上提供“展开录音列表”按钮，点击恢复宽栏，而不是悬停 290 浮层。
- 向导卡片没有绘制指向洞的三角箭头；洞、遮罩、卡片位置、焦点与键盘已实现。
- 设置 / 资料库原生窗口关闭前的未保存拦截由宿主决定；前端仅做应用内导航拦截（Skill）。`beforeunload` 对真实 Tauri 窗口不保证生效。
- 灯箱独立窗口关闭依赖 `closeOwnWindow()`；需要宿主确认 WebView 窗口关闭能力。
- HUD 隐藏需要宿主端口/托盘配合（见上）。
- `Migration.library` 只按后端返回的字段展示（无完整报告 items / plannedSkills 明细）；会议冲突项目前显示 ID，跳过项只显示数量；库级冲突显示后端返回的原因字符串；导入成功并刷新 `meeting.list` 后，新增会议按 ID 映射出标题。`confirmedStandard`、`options` 等字段已在类型内保留，但界面不逐条展示，只展示数量摘要。
- AI-04 的 `Minutes` 没有显式 `candidate` 字段：UI 按“非 active 且 revision 大于当前 active”判为“候选”，其余非 active 为“历史”；采用按钮对所有非 active 版本开放。若后端未来增加候选标记，可直接替换该判定。
- fixture 的 stale 用显式标记近似：标题/显示名/人工补充/负责人不标 stale，来源/时间轴/模板/提供商变化标 stale；尚未实现切换回原模板/原提供商后自动恢复 fresh（真实后端按快照计算）。fixture 的候选不继承 manualText，edit/owner 返回新 id 并保留旧版。
- JOB-06 目前只有转写失败（`post_meeting`/`import`）和纪要失败有重试 UI；标题、`vision.analyze`、`minutes.multi` 没有重试入口（`vision.analyze`/`minutes.multi` 仍未调用）。纪要失败的重试走 `minutes.generate`（新任务，带新 consentId），不调用 `jobs.retry`；旧失败任务仍保留在任务列表。转写重试一次只带一个 consentId：qwen 取转写同意；非 qwen 的 `transcriptAndSummary` 配置云端纪要时取云端纪要同意。纪要失败横幅即使被关闭，只要该会议仍有未确认的 `NEEDS_CONFIRMATION` 失败，点“重新生成”也会走“确认后重试”的二次确认；开始新任务后该失败状态被清除。
- 主窗快捷键（Ctrl+N/O/,/L/B/H/I）与 fixture 下的 `Ctrl+Shift+E/S/J/Alt+M` 已实现；生产全局热键由宿主注册，前端不重复监听。
- 真实录音 / 转写 / 截图 / 归档 / 云纪要等功能需要在 Tauri 宿主中验证；浏览器 fixture 只验证 UI 与交互。

## 关键约定与后端契约

- `Extra` 字段：`Preferences.transcription / libraryDir / hotkeyIssue`、`Segment.reviews / startsTurn`、`Minutes.createdAt / generatedAt / staleReason`、`Profile.recordingCount / isSelf`、`Document.editId`（`text.apply` 返回时优先使用，否则回退 preview token）、`Job` 阶段与 `canCancel`、`Provider` 的纪要预设。
- `provider.save`：纪要用途默认（不传 `purpose`）；云端转写传 `purpose:'transcription'` 与 `config.preset:'qwen'`（类型上用 `Provider` 做边界转换）。保存转写配置后切换默认模型前会先 `consent.issue {purpose:'transcription', target:'qwen', scope:'音轨发送至阿里云百炼'}`。
- 云纪要生成 / 自动会后生成：云端 `minutes.generate` 前申请 `consent.issue {purpose:'summary', target: host, scope:'云纪要外发'}`；本机离线不需要。
- 声纹：录制、记住、从声纹库选择、绑定都先 `consent.issue {purpose:'voice', target:'voiceprint'|profileId, scope:'本地声纹与本人采样'}`。
- `text.apply` → `text.undo` 用 `editId`；替换前若当前逐字稿已变化，保留输入并提示重新打开。
- `hud.expand / hud.move` 与 `app.activate` 目标格式见 `extensions.ts`；`app.route` 仅主窗处理 home/live/transcript/summary/guide，设置窗处理 settings tab，资料库窗处理 library tab。
- `clipboard.copyText`、`guide.dismiss` 是扩展端口；fixture 已实现，真实后端未实现时调用会失败并被 Toast 提示（首次向导已展示状态另有 localStorage 兜底）。
- **Mac 迁移**：`migration.run` 输入 `{folderGrant, preview, token?, includeGlossary?, includeInbox?, includeVoiceprints?, voiceConsent?}`，默认值为 `true / false / false / false`。预检把前三项绑定 token（确认时不一致 → `STALE_REVISION`）；`voiceConsent` 只影响确认，可从不 true 改为 true 而无需重新预检；`includeVoiceprints=true && voiceConsent!=true` 时后端返回 `NO_CONSENT`（不写库、不消费 token）。预检不写库；确认成功后 token 被消费。`Migration` 新增可选 `library`（顶层与 `glossary / voiceprints / summarySettings / issues / options` 同键；preview/confirm 的 section key 一致，`createdSkills` 预览为空数组、确认时填充，模板默认未激活）；确认 `created` 仍只含会议，库级结果看 `library`。`voiceprints.compatible=null` 表示未评估（未勾选且无模型信息），不得当作 false 警告；`compatible=false` 时会议/术语/模板仍导入，仅跳过声纹；`ownerProfiles` 提醒本机本人身份不沿用，`droppedSamples` 列出丢弃原因。`ownerProfiles` 文案按 `createdProfiles / skippedProfiles` 汇总分支：仅在 `createdProfiles>0` 且无跳过时写“已作为普通档案导入”；否则写“本次未导入该档案（无可用样本/不兼容等）”；既有导入又有跳过时用保守提示。`migration.changed` 是唯一迁移事件：主窗收到后刷新会议/任务/声纹/模板，资料库收到后刷新术语库/声纹，设置窗收到后刷新模板；设置页成功后刷新会议/任务，并在 store 已有 catalog/profiles 时刷新。`app.activate {target:{name:'transcript', meetingId}}` 用于打开新导入会议（由主窗处理 `app.route`）。`migration.run` 只在设置窗调用，未加入 HUD 的任何命令白名单/调用路径。
- **诊断包**：`diagnostics.export {folderGrant}` 返回 `Ack`；前端成功提示“诊断包已导出到所选文件夹”，不读取或展示诊断包内容；同样只在设置窗调用。
- **AI 纪要（AI-04）**：`Minutes` 增 `active?: boolean`、`stale?: boolean`，保留 `current` 兼容（fixture 中 `current=active`）。`minutes.generate` 在 active 有非空 `manualText` 时写入非 active 候选（不切 active、不继承 manualText；旧 active 保留人工层与负责人；候选出现在 `minutes.history`），无 manualText 仍新 active 并停用旧版。`minutes.adopt {summaryId}` 将非 active 候选/历史置为 active（旧 active 保留为历史；目标自身 manualText 保留；活动 minutes/post_meeting 任务返回 BUSY；已是 active 返回 INVALID_REQUEST；未知返回 NOT_FOUND）。`minutes.edit`/`minutes.owner` 返回新的 summaryId/revision，旧行保留历史，`minutes.changed` 携带 summaryId/previousSummaryId；UI 保存后调用 `refreshMeeting`，不假设同 id 覆盖。`stale` 仅 active 可为 true：来源（逐字稿/时间轴/模板/提供商等）变化为 true；标题、显示名、manualText、负责人、勾选不 stale；历史/候选恒为 false；stale 顶部提示与手动重做。所有非 active 版本可查看和采用；候选/历史标签按 revision 相对 active 推断。
- **JOB-06（`NEEDS_CONFIRMATION`）**：`lib/fault.ts` 集中映射：`NEEDS_CONFIRMATION` 文案说明外部请求可能已被受理、可能已产生费用、不会自动重发、重试前需重新确认外发同意，并附带后端 message（provider/model/耗时等）；`NO_CONSENT` 与普通网络错误保留各自 message，不套用该文案。转写失败横幅与主按钮映射；确认弹窗文案“上次外部请求可能已被受理，继续会再次发送并可能重复计费；需要重新确认外发同意后才会重试”。用户取消确认或拒绝新的 `consent.issue` 均不发 `jobs.retry`/`minutes.generate`，失败态保留。`jobs.retry` 必须携带失败后新签发的 `consentId`（旧的失败前同意不够）；`minutes` 重试通过 `minutes.generate` 带新 `consentId` 生成新任务。fixture 以 `fail=needs-confirm-transcribe|needs-confirm-minutes` 模拟首次 `NEEDS_CONFIRMATION`，并记录失败时间与所需 consent 目标：无同意/旧同意返回 `NEEDS_CONFIRMATION`，失败后新同意可重试完成；`jobs.retry` 携带 consent 时按目标校验（transcription/qwen 或 summary/host）。
