# 声迹 Windows · MCP 接入规格

> 适用对象：Windows 版 `Shengji.exe` 的 `--meeting-mcp`、`--glossary-mcp` 两个 stdio 入口，以及需要桌面主进程参与的本地转发。
> 事实来源：Mac 构建 59 `MeetingMCP.swift`、`MeetingMCPActions.swift`、`MeetingMCPBridge.swift`、`GlossaryMCP.swift`、`RecorderApp.swift`、`OfflineTranscription.swift`、`MeetingTimeline.swift`、`MeetingAnalysis.swift`、`MeetingSummaryConfiguration.swift`、`CrossMeetingSummary.swift`、`RecordingShortcut.swift` 等；`Shengji-Windows/09-data` 的 3 份工具 schema、`tools.md`、`README.md`；`11-qa/mcp_smoke.py`；`15-fixtures`；`13-reference/changed-66` 的 66 差异；以及 Windows 设计基线 `06-backend`、`09-data/001-initial.sql`、`crates/store/migrations`、`docs/specs/import.md`、`docs/specs/speech.md`。
> 构建差异：MCP 四个实现文件在 `13-reference/files.csv` 中均为 read_version=59；`RecorderApp`、`OfflineTranscription`、`MeetingTimeline`、`RecordingShortcut`、`PostMeetingQueue` 等在 66 有变化。凡 66 改变 MCP 可观察行为的地方，本文在对应小节单独标注【66】。`MeetingTimeline`、`ObsidianSync` 的 66 改动用于归档/截图实现的参照。
> 标记：`*` 为 JSON schema 必填；工具名、字段名、枚举值、错误码保持英文；时间单位除特别说明外为秒；运行分类 R/L/M/F/O 见 1.5。

## 0. 速查

- 读写入口暴露全部 **68** 个工具（只读 21 + 写 47）；只读入口 `--read-only` 只暴露这 **21** 个（两层过滤：发现和调用）；术语入口 `--glossary-mcp` 只暴露 1 个独立工具 `import_meeting_glossary`，看不到、也调不了会议工具。
- stdio 协议为 UTF-8 逐行 JSON-RPC 2.0，单行输入上限 2,000,000 UTF-8 字节，stdout 只写协议，stderr 写诊断；`initialize` 支持 `2025-11-25 / 2025-06-18 / 2025-03-26 / 2024-11-05`，未列出的版本回 `2025-11-25`；`notifications/initialized` 之前拒绝 `tools/list`、`tools/call`（-32002）。
- 主实例依赖分五类：R 只读离线 18 个；L 只读但需主实例 3 个（`get_live_recording`、`get_recording_preflight`、`get_self_voice_enrollment`）；M 写且必须主实例 18 个；F 写、租约冲突时转发、无主实例可离线 23 个；O 写、不占租约、不要求主实例 6 个。无主实例且必须转发时返回 `APP_REQUIRED: 没有可用的声迹窗口。请打开使用这个录音库的声迹。`。
- 写工具在只读入口下既不出现在 `tools/list`，直接 `tools/call` 也返回 `isError` 的“未知的声迹工具。”；不是靠参数校验，也不存在 `confirm=true` 绕过。
- 源码不校验未知参数而直接忽略；`mcp_smoke.py` 会把 `model` 传给 `get_meeting_timeline` 并要求成功。因此 Windows **必须忽略未知键**（`additionalProperties:false` 仅用于客户端 schema），对已声明字段做类型/范围校验。
- 分页 `offset` 默认 0、`limit` 默认 25、钳制到 1–100；数组响应带 `total` 与 `next_offset`（末页为 `null`）。转写 `index` 是原始 0 基段号，`reference` 为 `[MM:SS T(index+1)]`，包含被隐藏的回声段计数。`model` 省略时优先已安装 `fireRed`，否则 `senseVoice`。
- 日期筛选 `from` 含、`until` 不含；仅日期按本机时区解释，ISO 8601 按显式偏移；统计的 `by_date` 按本机日期，`timezone` 返回 IANA 标识（`Asia/Shanghai` 等）。Mac 导入的纪要在 Windows 按历史来源处理，`current=false`（见 3.11、`import.md`）。
- Windows 用同用户、同库的本地 IPC（推荐命名管道）把 21 个 L 工具与 M 类写工具、以及租约冲突的 F 类写工具转发给主进程；不监听网络端口。MCP 布尔确认沿用源契约；语音/外发类如启用本地 consent 表，还须校验已有同意，`true` 不能替代同意（见 3.10）。

## 1. 可执行协议

### 1.1 入口、参数与库解析

| 入口 | 命令行 | 行为 |
|---|---|---|
| 会议读写 | `Shengji.exe --meeting-mcp [--read-only] [--test-library <abs-dir>]` | 暴露 68 或 21 个工具；工具调用可离线或转发主实例。 |
| 术语专用 | `Shengji.exe --glossary-mcp [--test-library <abs-dir>]` | 只暴露 `import_meeting_glossary`；只写入待审核导入队列。 |
| 桌面主实例 | 无上述 flag 的正常启动，或 `--test-library <abs-dir>` | 打开窗口，持有录音库租约，启动 MCP 转发服务与 MCP 配置生成入口。 |

解析规则（源码 `MeetingMCP.swift:120-133`、`GlossaryMCP.swift:7-17`、`RecordingLibraryLaunch.swift:30-46`）：

1. `--meeting-mcp` 必须在程序参数第一位；`--read-only` 必须紧跟在它后面（源码只检查 `options.first == "--read-only"`）。之后是 `--test-library <path>`。Windows 建议保持同一顺序，但若在任意位置看到 `--read-only` 必须按只读处理（fail-closed），不得因顺序把它降级成写模式。
2. `--test-library` 要求绝对路径、规范化后不得与正式录音库相同、互为父子目录；源码对正式版/验收版另有包身份检查。Windows 对应用 QA 渠道/验收构建校验；正式版拒绝 `--test-library`，验收构建必须带隔离库。测试库同时隔离设置、模型缓存、凭据命名空间，见 `import.md`。
3. 不认识的 `--xxx` 启动参数写到 stderr 并 `exit(2)`；测试库路径错误同样 `exit(2)`。`--glossary-mcp` 只接受 2 个参数或 `--glossary-mcp --test-library <path>` 共 4 个参数，其他参数个数 `exit(2)`。Windows 应给等价清晰 stderr（源码术语入口静默退出 2，可改进为有提示）。
4. MCP 入口在创建窗口、初始化 Tauri/WebView、启动录音之前分派；进程不弹终端窗口，不产生任何非协议 stdout；`--meeting-mcp`/`--glossary-mcp` 读到 stdin EOF 后正常 `exit(0)`。启动参数错误才是 `exit(2)`。
5. 主实例转发服务只在“正常启动”或 `--test-library <path>` 启动时开启；模型检查/其他命令行模式不开启。主实例持有 `RecordingLibraryLease`（源实现为录音库根下 `.shengji.lock` 的独占 `flock`），MCP 写进程拿不到租约（`EBUSY`）时改为转发；无主实例且无租约冲突时 F 类写工具可在 MCP 进程内直接执行。Windows 用等价库级互斥（文件锁/命名互斥量）+ SQLite 单写者事务，见 4.2。
6. 设置与缓存：正式库、测试库设置必须完全隔离；`--test-library` 不得读写正式库的设置、模型、声纹、密钥、MCP 配置或历史。源码按库根名建独立 `UserDefaults` suite；Windows 用库 ID/路径哈希隔离 `settings`/凭据目标。MCP 配置生成的 `--test-library` 也只能指向验收库。

### 1.2 stdio 传输与进程约束

- 逐行 JSON-RPC 2.0：每行一个完整 JSON 对象，UTF-8，`\n` 结尾；不发送 `Content-Length` 头，不支持 JSON-RPC 批量数组（源码把顶层数组当非法 JSON，回 -32700；Windows 可回 -32700 或标准 -32600，需在测试中固定）。
- 输入单行硬上限 **2,000,000 UTF-8 字节**（`line.utf8.count <= 2_000_000`）；超限或 JSON 解析失败回 `{"id":null,"error":{"code":-32700,"message":"Invalid JSON-RPC message"}}`，继续读下一行。行内可容忍 CRLF（JSON 允许尾部空白），输出一律 LF。
- stdout 只允许写协议响应；日志、警告、panic 栈、调试信息全部写 stderr。响应逐行立即 flush；出错也要保持一行一响应。读到 EOF 后处理完已读请求并 `exit(0)`；写 stdout 失败（管道关闭）应安静退出。
- 请求按到达顺序串行处理；同步工具（转写、纪要、跨会总结、归档）会阻塞该连接后续请求，这与源码一致。不要让长任务和其 stdout 输出脱离顺序，除非严格保证每请求恰好一响应。
- 成功响应：`{"jsonrpc":"2.0","id":<原样>,"result":{...}}`；失败响应：`{"jsonrpc":"2.0","id":<原样>,"error":{...}}`；通知不回包；`id` 只能是 string 或 number，原样回显，`id:null`/缺失不响应（源码 `id is String || id is NSNumber`）。源码对 `id:null` 也不回包，客户端不要依赖。
- 术语入口与会议入口使用同一传输规则；术语入口 `serverInfo.name` 为 `shengji-glossary`，会议入口为 `shengji`，版本字符串均为 `"1.0.0"`（与产品版本号无关，为保持现有客户端/脚本兼容建议沿用）。

### 1.3 JSON-RPC 生命周期与结果结构

时序：`initialize` → `notifications/initialized`（无 id 通知）→ `tools/list` → `tools/call`；`ping` 任意时刻可用。`initialize` 本身不置 `initialized`；缺 `notifications/initialized` 时 `tools/list`/`tools/call` 回 -32002。重复 `initialize` 不重置已初始化状态。

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"client","version":"1"}}}
{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","serverInfo":{"name":"shengji","version":"1.0.0"},"capabilities":{"tools":{}}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_meeting","arguments":{"meeting_id":"..."}}}
```

- `initialize`：`params.protocolVersion` 在 `["2025-11-25","2025-06-18","2025-03-26","2024-11-05"]` 中原样返回，否则回 `2025-11-25`；`serverInfo` 如上行；`capabilities` 仅 `{"tools":{}}`；没有 `instructions`、resources、prompts、logging、experimental。
- `ping`：`result` 为 `{}`；未初始化也可用。
- `tools/list`：`result` 为 `{"tools":[...]}`。工具对象字段：`name`、`description`、`annotations`（`readOnlyHint`、`destructiveHint`、`openWorldHint`）、`inputSchema`（`type:"object"`、`properties`、`required`、`additionalProperties:false`）。顺序与 `09-data/meeting.tools.json` 一致；只读入口按 `readOnlyHint==true` 过滤后的顺序与 `readonly.tools.json` 一致。
- `tools/call` 成功：
  - `result.structuredContent` = 工具返回值对象（见第 2 节）；
  - `result.content` = `[{"type":"text","text":"<与 structuredContent 相同的 JSON 字符串>"}]`，源码排序键并禁用斜杠转义；Windows 可用紧凑 JSON，建议同样 `sorted_keys` + 不转义 `/`。
  - 不含 `isError`。
- `tools/call` 业务失败/未知工具：`result` 为 `{"isError":true,"content":[{"type":"text","text":"<错误文案>"}]}`，没有 `structuredContent`。**未知工具与未暴露的写工具都走这里**，文案为 `未知的声迹工具。`。
- 术语入口成功：`result` 只有 `content` 文本 `已提交 N 条术语，待在声迹确认。批次 <UUID>`，**没有 structuredContent**（保持 59 的 text 契约，见 1.6）；失败同样是 `isError:true` + text。
- 错误码与条件：

| 条件 | 响应 | 文本 |
|---|---|---|
| 行超过 2,000,000 字节，或顶层不是 JSON 对象/解析失败（含顶层数组） | `error`，`id:null`，`-32700` | `Invalid JSON-RPC message` |
| 顶层对象缺 `jsonrpc:"2.0"` 或缺字符串 `method` | `error`，`id:null`，`-32600` | `Invalid request` |
| 未初始化时调用 `tools/list`、`tools/call` 或其他未知方法 | `error`，`id:<id>`，`-32002` | `Server not initialized` |
| 已初始化后调用未知方法（含带 id 的 `notifications/initialized`） | `error`，`id:<id>`，`-32601` | `Method not found` |
| `tools/call` 的 `name` 缺失、未知、或在只读入口下为写工具 | `result.isError:true` | `未知的声迹工具。`（Windows 可加 `UNKNOWN_TOOL: ` 前缀，见 4.3） |
| 工具参数/业务校验或执行失败 | `result.isError:true` | 第 2 节对应错误文案（保留原文；Windows 可加错误码前缀） |

- 通知：`notifications/initialized`（无 id）置 `initialized=true` 且不回复；其他带合法 `jsonrpc`/`method` 但无 id 的消息静默忽略；带 id 的非初始化通知会落入方法分派并通常得到 -32002/-32601。先 `initialize` 后不发 `notifications/initialized` 是客户端常见错误，服务端必须拒绝，不能自动初始化。
- 无取消、进度、服务端发起请求/通知、采样、资源订阅；`tools/list` 无 `nextCursor`，分页是工具级 `offset/limit` 与响应字段。

### 1.4 工具可见集合、注解与 schema 约束

- 写模式 `--meeting-mcp`：全部 **68** 个工具（21 只读 + 47 写）。
- 只读模式 `--meeting-mcp --read-only`：**21** 个；源码由 `readOnlyHint == true` 过滤（实际上等于名字以 `get_`/`list_` 开头）。两层授权：`tools/list` 不返回写工具，`tools/call` 用暴露集合二次校验；写工具名在只读入口下返回“未知的声迹工具。”，没有额外“只读禁止”文案，也不泄漏工具存在性。
- 术语模式 `--glossary-mcp`：只 1 个 `import_meeting_glossary`（嵌套 schema 比主入口更详细，见 1.6）。
- 注解（三份 JSON 为准，全部工具保留三个键）：`readOnlyHint` 21 个为 true；`destructiveHint` 为 true 的 7 个是 `replace_meeting_transcript_text`、`undo_meeting_transcript_replacement`、`delete_summary_skill`、`delete_meeting`、`forget_voice_profile`、`remove_glossary_entry`、`delete_glossary_category`；`openWorldHint` 为 true 的只有 `generate_meeting_summary`、`generate_multi_meeting_summary`。无 `idempotentHint`、`title`、`outputSchema`。
- **schema 必须逐字段对照 JSON 文件复制**：工具顺序、`required` 数组顺序、`enum` 顺序、`minItems/maxItems`、`minLength/maxLength`、`type:["string","null"]`、`additionalProperties:false` 都影响 `mcp_smoke.py` 的 `mapped(tools)==mapped(ref)` 比较（它比较 `name` 与整个 `inputSchema`，不比较 description/annotations）。`readonly.tools.json` 是 21 项的权威过滤结果；`meeting.tools.json` 是 68 项权威全表。`get_meeting_timeline` 的 schema 不含 `model`，但 smoke 会多传 `model`，见 2.1。
- 两个入口的 `import_meeting_glossary` **schema 不同**：主入口 `entries.items` 是 `{"type":"object"}`；术语入口给出 `standard` 必填、`variants`、`note`、`category`（`maxLength:12`）、`policy`（`review/automatic/conservative`），且根/条目都没有 `additionalProperties:false`。两份都要保留。
- 工具描述可按 Windows 本地化，但不得改工具名、参数、枚举、返回字段：需要本地化的点包括 `capture_live_screenshot`（macOS 授权 → Windows 屏幕捕获权限）、`delete_meeting`（废纸篓 → 回收站）、`get_recording_shortcut`/`set_recording_shortcut`（Carbon 键码说明）、`get_recording_preflight`（飞书音源 → 会议音源/Feishu/Tencent/系统回环）、`get_meeting_audio`（本地 PCM 路径为 Windows 绝对路径），以及 `model_presets[].description` 中“在 Mac 上”的表述。字段语义和值保持 59/66。

### 1.5 调用路径、租约与主实例转发（R/L/M/F/O）

| 分类 | 数量 | 工具 | 无主实例时 | 主实例运行时 |
|---|---|---|---|---|
| R 只读离线 | 18 | 见附录 R 行 | 直接读库/文件，不取租约，不转发 | 仍直接读；不写库，不依赖主实例 |
| L 只读需主实例 | 3 | `get_live_recording`、`get_recording_preflight`、`get_self_voice_enrollment` | `APP_REQUIRED` | 转发主实例读内存/设备状态 |
| M 写、必须主实例 | 18 | 见附录 M 行 | `APP_REQUIRED` | 转发主实例执行；使用同一领域服务，UI 同步更新 |
| F 写、租约/转发 | 23 | 见附录 F 行 | 尝试取库租约；成功则直接执行；失败且无转发服务 → `APP_REQUIRED` | 主实例持租约，MCP 取租约得 `EBUSY` → 转发主实例 |
| O 写、不占租约 | 6 | `generate_multi_meeting_summary`、`set_summary_settings`、`save_summary_skill`、`activate_summary_skill`、`delete_summary_skill`、`import_meeting_glossary` | 直接执行（文件锁/事务保护） | 源实现仍由 MCP 进程直接执行；Windows 可保持，并在主实例运行时发变更事件让 UI 刷新 |

补充规则：

- F 类在源码 `writeMeeting`/`standaloneWrite` 开头执行 `RecordingLibraryLease(store:)`；若 `desktop == nil` 且租约成功，就在 MCP 进程内完成；若抛 `EBUSY` 则调用 `MeetingMCPBridge.forward`。M 类与 L 类在 `MeetingMCPActions.call` 顶层直接 `forward`（`MeetingMCPActions.swift:15-22`、`:135-142`、`:412-418`）。主实例内的 `actions` 带 `desktop`，不重新取租约，改为检查 `phase`、正在转写/导入/改名/纪要/会后任务等状态。
- 源码转发目录在录音库根下 `.meeting-mcp/`：`current.json` 存 `{pid, session}`；`<session>/<UUID>.request` 与 `.response` 文件承载 `{name, arguments, expires}` 和 `{content: <结果对象>}` 或 `{error: <文案>}`；目录要求 0700、属主为当前 uid；请求/响应文件必须是普通文件且 ≤2,000,000 字节；轮询间隔 50ms，主实例每 250ms 扫描，最多取 80 个，先删请求再判断 `expires`；过期请求被静默丢弃，调用方 10 秒后超时。无 `current.json`、pid 不存在或目录不安全时错误为 `没有可用的声迹窗口。请打开使用这个录音库的声迹。`；无响应为 `声迹窗口超时。请在声迹确认当前状态，再重试。`；响应无效为 `声迹窗口返回了无效的 MCP 响应。`。Windows 用本地 IPC 实现同一语义，见 4.2。
- 转发内容只有工具结果对象或错误文案，不再次包 MCP 信封；主实例转发时调用同一 `MeetingMCPActions` 领域动作，因此状态检查、确认、revision、事务、事件必须与 UI 共用，禁止另写一套绕过 busy/revision 的 SQL。Windows 转发请求必须包含模式与库身份，主实例再次校验只读白名单，防跨权限/跨库混接。
- 无主实例时的错误分类：L/M 一定 `APP_REQUIRED`；F 若拿不到租约且转发不可用 `APP_REQUIRED`，若拿到租约则可离线完成；O 不要求主实例；R 不要求主实例。只读入口仍可能调用 L 类，因此“只读”不等于“完全离线”。
- 源码只读的 `list_meetings` 调 `store.history()` 时会顺带 `createDirectory` 建库根；Windows 只读入口不应创建或迁移数据库，见 4.3。
- 主实例内长动作：`transcribe_meeting`、`reidentify_meeting_speakers`、`generate_meeting_summary`、`rename_meeting_with_ai` 在桌面分支返回 `accepted`（异步执行）；`archive_meeting`、`proofread_meeting_transcript`、`replace_meeting_transcript_text`、`delete_meeting` 等在桌面分支同步执行。源码转发固定 10 秒超时，因此 Windows 主实例必须保证同步转发在 10 秒内返回（归档/长稿校对尤其注意），否则调用方会收到超时但主实例可能已完成，见 4.2。

### 1.6 术语专用入口（`--glossary-mcp`）

- 参数：仅 `--glossary-mcp` 或 `--glossary-mcp --test-library <path>`；不支持 `--read-only`。`tools/list` 永远是单独一个 `import_meeting_glossary`，schema 以 `09-data/glossary.tools.json` 为准；`serverInfo.name` 为 `shengji-glossary`、版本 `1.0.0`；版本协商列表与会议入口相同。
- 工具行为：只把 `entries` 经 `GlossaryImportItem` 解码、`GlossaryEntry.validated()` 逐条校验后 `stage` 到待审核队列；不直接修改正式术语库，不能查询/删除/修改既有术语，也不能调用任何会议工具。桌面 UI 的“确认 MCP 导入”才把批次 `merge` 入词库；未批准条目不得参与校对、导出或自动应用。Windows 已有 `term_batches`/待审 UI，按 `speech.md` 3.5 落库。
- 入参：`entries` 数组 1–1000 条；每条 `standard*`（trim 后 1–100 字、单行）、`variants?`（≤100 项，每项 1–100 字、单行）、`note?`（≤2000 字）、`category?`（1–12 字、单行；schema `maxLength:12`）、`policy?`（`review/automatic/conservative`，默认 `review`）。运行时还接受主入口 schema 之外的 `aliases`、`confirmed_aliases`（`GlossaryImportItem` 字段）；未知键忽略。`category` 只校验格式，不校验是否存在；批准合并时才要求分类存在（否则 `请先新增「X」分类，再导入其中的术语。`）。批内不自动去重。
- 成功：`{"content":[{"type":"text","text":"已提交 N 条术语，待在声迹确认。批次 <UUID>"}]}`，**无 structuredContent**（59 术语入口契约）。失败：`isError:true` 且 `content` 文案。缺 `entries`/参数形状不对为 `请用 import_meeting_glossary 提交 entries 数组。`；空批/超 1000 为 `每批请导入 1–1000 条术语。`（术语入口）或主入口的 `请提供 1–1000 个术语。`；校验失败整批不落盘；坏批次文件在读列表时跳过。
- 主入口同名工具 `import_meeting_glossary`：参数 `entries*` 1–1000（schema 条目为通用 object），行为/校验同 `stage`，成功返回 `structuredContent: {"batch_id":"<UUID>","pending_review":N}` 以及同内容的 text；空批错误文案为 `请提供 1–1000 个术语。`；`list_glossary_imports` 只读返回 `{"imports":[...]}`（按 `createdAt` 升序，含完整 entries 与 ISO8601 `createdAt`）。
- 安全：术语入口仅能提交待审批次，不能绕过审批直接改正式词库；`--glossary-mcp` 若带 `--test-library`，Windows 应套用与会议入口相同的绝对路径、与正式库隔离、验收构建限制（源码术语入口未做这些校验，允许任意路径，属需修正的缺口）；跨库/跨用户请求拒绝。

### 1.7 MCP 配置生成

- 会议入口（`MeetingMCP.connectionSettings`）：`{"mcpServers":{"shengji":{"command":"<exe 绝对路径>","args":["--meeting-mcp"] + (只读 ? ["--read-only"] : []) + (验收库 ? ["--test-library","<abs>"] : [])}}}`，pretty print + 排序键 + 不转义 `/`。
- 术语入口：`{"mcpServers":{"shengji-glossary":{"command":"<exe>","args":["--glossary-mcp"] + (验收库 ? ["--test-library","<abs>"] : [])}}}`。
- Windows 使用当前 `Shengji.exe` 绝对路径；路径含反斜杠/空格/中文必须由 JSON 库正确转义，不能拼 shell 字符串；配置不得包含 API Key、凭据、token。桌面 UI 通过内部 `mcp.config {mode:'readonly'|'write'|'glossary'}` 返回该 JSON 文本，供复制；只读建议先于读写展示。示例：

```json
{"mcpServers":{"shengji":{"args":["--meeting-mcp","--read-only"],"command":"C:\\Program Files\\Shengji\\Shengji.exe"}}}
```

## 2. 工具实现语义

### 2.1 通用约定

- **参数契约**：`09-data/*.tools.json` 是客户端契约；本文件用 `*` 标必填。源码运行时不按 schema 全局拒绝（没有 JSON Schema 校验器），而是逐个字段读取。Windows 必须保留的行为是：**未知键忽略且不得产生副作用**；对已声明字段建议做严格类型/范围/枚举校验并返回 `isError`（比源码的 `as?` 回退更严，能覆盖 QA 的“错型”负例）。`mcp_smoke.py` 会把 `model` 传给 `get_meeting_timeline` 并要求成功，因此不能启用“未知键即拒绝”。`additionalProperties:false` 只是对客户端的声明。
- **必填读取与错误**：`required(field)` 要求非空字符串，否则 `缺少有效的 <field>。`；UUID 字段缺失走同一错误，格式错为 `<field> 必须是有效的 UUID。`；会议不存在在源码中是底层文件错误，Windows 统一为 `NOT_FOUND`（例如“找不到这场会议。”）并保留字段名。`model` 显式传入非法值 → `转写模型无效。`；省略 → 见下。
- **默认值**：`offset=0`、`limit=25`（钳制 1–100）；`raw=false`；`case_sensitive=true`、`whole_words=true`；`content="auto"`；`characters_per_meeting=4000`（实际再按 §3.5 钳制）；`model` 省略时 `ModelAsset.fireRed.installed ? "fireRed" : "senseVoice"`；`policy` 缺省 `review`；`save_glossary_entry` 的 `category` 缺省/空串落为 `行业专业术语`；`confirm`/`confirm_external` 无默认值，只有 JSON 布尔 `true` 算通过（字符串 `"true"` 不算）；`preset` 缺省不改动；`sends_images` 缺省不改动。源码对可选字段错型多回退默认（如 `offset:"4"` 当 0、`model:123` 当省略、`raw:null` 当 false）；Windows 若按严格策略报错，需在测试中记录这一偏差，且不得写入。
- **字段拼写**：手写字典返回 snake_case；Swift `Codable` 直接编码的对象为 camelCase。必须保留的 camelCase 输出包括 `connection.sendsImages`、`connection.preset`、`active_skill.instructions`、`speakers[].voiceMatch.profileID`、`speakers[].voiceMatchDeclined`、`job.refreshCloudDraft`、`imports[].createdAt`、`speakers[].confirmedByUser`。不要统一转成 snake_case。
- **空值与省略**：`speaker_id`、`next_offset`、`meeting_id`、`directory`、`job`、`message`、`feedback`、`selected_id` 可为 JSON `null`；可选字段在 Codable 编码中通常**省略键**而不是 `null`：`TimelineEntry.text`（截图条目无此键）、`get_meeting_timeline` 的 `image_path` 仅截图有；`text` 在 highlight 上为 `重点标记`；`speakers[].confirmedByUser`/`voiceMatch`/`voiceMatchDeclined` 为空时省略；`job.error` 为空省略；`entry.category`/`aliases`/`confirmedAliases`/`confirmedStandard` 为空省略；上下文行 `current` 只在 summary 分支出现，`model` 只在有内容分支出现。Windows 不要无故补 `null`。
- **ID 与时间**：UUID 统一输出大写字符串（`.uuidString`）；输入接受任意大小写/带连字符 UUID，比较前规范化；`speaker_id` 是不透明字符串（fixture 用 `a`/`b`），新建说话人可用大写 UUID。时间对外统一秒（Double）；SQLite/领域毫秒除以 1000.0（禁止整数截断）；`duration_seconds` 为 Double。`reference` 用 `displayTime(floor(seconds))`，格式 `MM:SS`（分钟可超过 99，最少两位），例：12.0→`00:12`。`started_at`/`generated_at`/`createdAt` 输出 `YYYY-MM-DDTHH:MM:SSZ`（UTC、无小数）；`by_date` 用本机日期；时区见 §3.1。
- **分页**：仅 `list_meetings`、`get_meeting_transcript`、`get_meeting_timeline`、`get_meeting_glossary`。算法：`offset=min(total,max(0,offset??0))`，`limit=min(100,max(1,limit??25))`，`end=min(total,offset+limit)`；`total` 是过滤后的总数（转写按是否隐藏回声过滤后；术语按 query/category 过滤后；时间轴/会议按条件过滤后）；`next_offset = end<total ? end : null`。`get_meeting_glossary.categories` 不分页；统计、多会上下文、跨会总结没有分页参数。`offset` 超出总数时钳到总数并返回空数组、`next_offset:null`；`limit<=0` 当 1、`>100` 当 100。
- **引用规则**：转写 `index` 为原始文档 0 基段号（隐藏回声也占号）；`reference="[MM:SS T(index+1)]"`。多会上下文逐行 `[MM:SS T(index+1)] 说话人：文本`，T 号仍按原文档段号，包含隐藏回声段（源码该循环不筛 `isHiddenEcho`）。跨会总结生成时把证据编号为 `[S1]…`，响应里的 `references` 不返回 `S` 编号，而是 `{meeting_id,model,segment_index,seconds,track,reference}` 数组（按最终使用的证据顺序）；详见 §3.5。纪要正文的内部证据引用使用 `[MM:SS Tn]`、`[MM:SS In]`、`[MM:SS Nn]`（`I`/`N`/`H` 的 `n` 都是全部时间轴条目的 1 基序号，不是按类型分别计数）——这些由纪要模型产生，不是 MCP 工具返回字段。`displayTime` 向下取整，15.4 秒显示 `00:15`，与 fixture `[00:15 T6]` 一致。
- **确认校验顺序**：源码先取租约/转发、检查桌面忙碌、检查录音状态，再在具体分支检查 `confirm`；因此“应用正在录音/整理”或租约错误可能先于“请确认”出现。`confirm_external` 多在分支开头（如 `transcribe_meeting`、`generate_meeting_summary`）检查。Windows 保持同一顺序，测试时用空闲主实例/一次性库复现确认错误。
- **工具错误格式**：源码只有 `result.isError + text`，无独立错误码字段。Windows 建议保留原错误文案，并在 text 前加机器码前缀（如 `APP_REQUIRED: ...`），以便 IPC 和测试断言；`mcp_smoke.py` 只判断 `isError` 或 JSON-RPC error，不受前缀影响。错误码映射见 §4.3。错误文案不得包含 API Key、凭据、原始堆栈或私有日志。

### 2.2 只读工具（21 个，读写入口与只读入口均可见）

以下“运行”列：R=离线只读；L=只读但必须主实例。返回字段均为 `structuredContent`。

| 工具 | 参数（* 必填） | 返回 | 语义、条件与错误 | 运行 |
|---|---|---|---|---|
| `list_meetings` | `from?`、`until?`、`query?`、`source?`、`offset?`、`limit?` | `{meetings:[Metadata], total, next_offset}` | `Metadata`=`{id,title,started_at,duration_seconds,source,status,tracks}`。按 `(started_at,id)` 倒序（源码 `newestFirst`）；`from <= started_at < until`；`from>=until` → `from 必须早于 until。`；日期解析见 §3.1；`query` 仅标题、大小写不敏感子串；`source` 严格等于 `room/feishu/tencent/imported`；`tracks` 按源语义派生（`room`/`imported` 为 `[microphone]`，`feishu`/`tencent` 为 `[microphone,meeting]`），不按文件是否存在裁掉。列表可含录制中/恢复的会议，status 见 §4.5 映射。只读不写库。 | R |
| `get_meeting` | `meeting_id*` | `Metadata` | 读取单场会议与音轨元数据（`id,title,started_at,duration_seconds,source,status,tracks`）；不存在 → `NOT_FOUND`。 | R |
| `get_meeting_transcript` | `meeting_id*`、`model?`、`raw?`、`offset?`、`limit?` | `{meeting_id, model, segments:[...], total, next_offset}` | 需要该模型已保存逐字稿，否则 `这场会议还没有该模型的逐字稿。`。`raw=false` 时按 §3.3 隐藏回声段后分页；`raw=true` 返回全部段。每行 `{index, seconds, end_seconds, track, speaker_id, speaker, text, possible_echo, reference}`；`index` 为原始段号；`speaker_id` 可 null；`speaker` 找不到为 `待确认`；`text` 在 raw=true 时为原始 `text`，否则为含待确认后缀的 `textForOutput`；`reference` 始终按原始段号。 | R |
| `get_transcript_replacement_preview` | `meeting_id*`、`search*`、`replacement*`、`model?`、`case_sensitive?`、`whole_words?`、`segment_index?` | `{revision, count, segments, preview}` | `revision` 为替换令牌；`count` 为命中处数；`segments` 为命中段数；`preview` 最多 30 个 `Match {index,seconds,before,after,count}`。`search` 必须非空，`replacement` 可为空串；`segment_index` 存在时必须为合法原始段号（`null` 也视为存在但非法）；默认在 `displayText` 上匹配、`case_sensitive=true`、`whole_words=true`；匹配算法与 revision 见 §3.4。隐藏回声段也参与匹配（不筛）。无命中返回 `count=0,segments=0,preview=[]` 与对应 revision。不写文件。 | R |
| `get_meeting_summary` | `meeting_id*`、`model?` | `{meeting_id, markdown, generated_at, current}` | 读取该模型已保存纪要；无 → `这场会议还没有纪要。`。`markdown` 原样；`generated_at` 为 `createdAt` 的 UTC ISO8601（无小数）；`current` 计算条件见 §3.11：Windows 将 Mac 导入的纪要标为历史来源 → `false`；Windows 新生成的按 `skillVersion=6` + 当前输入 revision + 当前设置 revision 判断。 | R |
| `get_meeting_timeline` | `meeting_id*`、`offset?`、`limit?` | `{entries:[TimelineEntry], total, next_offset}` | `TimelineEntry`=`{id, seconds, kind, text?, image_path?}`；`kind` 为 `screenshot/note/highlight`；截图无 `text`、有 `image_path`（本地绝对路径），手记/重点有 `text`、无 `image_path`；按 `(seconds, id 大写)` 排序（源码口径；若内部用 `ord` 排序，同秒并列时必须回退 id 以保持契约）。读取全部条目并校验后才分页：条目损坏 `时间轴记录损坏`，截图不可读 `找不到时间轴中的截图`，手记缺文 `找不到时间轴中的文字笔记`。忽略多余 `model` 参数。 | R |
| `get_meeting_audio` | `meeting_id*` | `{meeting_id, tracks:[{track,path,seconds,format,sample_rate,channels}]}` | 仅列出实际字节数 >0 的音轨；`status==recording` → `请在录音保存后读取音轨。`；`path` 为库内原始 PCM 绝对路径（`microphone.pcm`/`meeting.pcm`），Windows 返回绝对 Windows 路径并校验不越出库根/不随重解析点逃逸；`seconds` 按 `frames/48000` 或 `(bytes & ~1)/(48000*2)`；`format="s16le"`、`sample_rate=48000`、`channels=1`。`tracks` 可为空数组。 | R |
| `get_meeting_statistics` | `from?`、`until?`、`query?`、`source?` | `{timezone, totals:{meetings,duration_seconds,with_transcript,with_summary}, by_source:{<source>:{meetings,duration_seconds}}, by_date:{<local-date>:{meetings,duration_seconds}}}` | 过滤与 `list_meetings` 相同；统计全量（不分页）。字段名与 fixture `mcp-statistics.json` 完全一致；`with_transcript` 任一模型有非空段稿计数、`with_summary` 任一模型有已保存纪要计数（两者可来自不同模型）；`duration_seconds` 为 `duration_ms/1000` 求和；`by_source` 键为 `room/feishu/tencent/imported`；`by_date` 按本机日期 `yyyy-MM-dd`；`timezone` 为 IANA 标识；只返回有值的分组。详见 §3.6。 | R |
| `get_multi_meeting_context` | `meeting_ids*`（数组 1–30，去重比较忽略大小写）、`content?`、`characters_per_meeting?` | `{meetings:[Row], guidance}` | `Row`=`Metadata + {content_type:"transcript"/"summary"/"unavailable", model?, current?, content, truncated}`；`guidance` 固定中文提示（见 §3.5）。id 重复或数量不符 → `请选择 1–30 场不同的会议。`；非法 UUID → `无效的会议 ID。`；`content` 非法 → `纪要来源无效。`；每会预算/选稿/截断见 §3.5。按传入 id 顺序返回。 | R |
| `get_summary_settings` | 无 | `{connection, active_skill, selected_preset, model_presets}` | `connection` 编码为 `{remote,endpoint,model,sendsImages,preset?}`（camelCase；`preset` 空时省略）；`active_skill`=`{id,name,instructions}`；`selected_preset` 由 `displayedPreset` 计算；`model_presets` 为 6 个 `{id,title,description}`。默认 `connection={remote:false,endpoint:"https://api.deepseek.com",model:"deepseek-flash",sendsImages:false}`，`selected_preset="local"`，默认启用内置“通用”（ID `00000000-0000-0000-0000-000000000003`）。**永不返回 API Key**；不写配置。 | R |
| `list_summary_skills` | 无 | `{active, skills:[{id,name,instructions}]}` | `active` 为当前记录的 UUID 字符串，`skills` 为全部 Skill（含内置与自定义、含 Markdown 正文）。若 active 指向缺失项，`active` 仍回原值，但 `get_summary_settings.active_skill` 回退“通用”。不写配置。 | R |
| `get_meeting_glossary` | `query?`、`category?`、`offset?`、`limit?` | `{entries:[GlossaryEntry], total, next_offset, categories}` | `category` 精确相等过滤（不存在则空）；`query` 为空匹配全部，否则在 `standard`、`note`、`variants`、`aliases`、`confirmed_aliases`（去重后的全部别名）上做不区分大小写子串匹配；不查分类名/id/policy。`GlossaryEntry`=`{id,standard,variants,note,policy,category?,aliases?,confirmedAliases?,confirmedStandard?}`。`categories`=`["人名","行业专业术语","常见语"] + 自定义分类`，不分页；先过滤后分页。不写库。 | R |
| `get_live_recording` | 无 | `{phase, seconds, meeting_id, annotations:[TimelineEntry], feedback, selected_id, is_playing, playback_position, playing_track}` | 读主实例窗口内存状态：`phase` 为 `idle/starting/recording/saving`（内部 recovering 不暴露，可映射 idle/saving 并在主窗显示）；`seconds` 为本次录音已录秒数；`meeting_id`/`selected_id` 可 null；`annotations` 为本次录音窗口内已产生的标注；`feedback` 为瞬时 UI 提示（可 null）；`playing_track` 始终为 `microphone/meeting`；`playback_position` 为当前播放位置秒。无主实例 → `APP_REQUIRED`。 | L |
| `list_voice_profiles` | 无 | `{profiles:[{id,name,is_owner}]}` | 读本机声纹档案元数据；不返回向量/样本/来源会议；`is_owner` 为布尔（Windows 的 `isOwner` 不随 Mac 导入，需本机重新登记，见 `speech.md`）；读取时可按当前逐字稿撤销失效证据。档案版本不支持 → `此版本无法读取声纹档案`。无主实例可读。 | R |
| `get_archive_settings` | 无 | `{directory, post_meeting_mode, automatic_transcription_model}` | `directory` 为归档目录路径或 null；`post_meeting_mode` 默认 `transcript`；`automatic_transcription_model` 默认 `senseVoice`（读保存值，不在读取时因模型未安装降级）。不写配置。 | R |
| `get_post_meeting_job` | `meeting_id*` | `{job: PostMeetingJob 或 null}` | 读会后任务 `{id,model,mode,stage,error?,refreshCloudDraft?}`；无任务文件 → `job:null`。`stage` 源 59 为 `queued/transcribing/localSpeakers/normalizing/naming/analyzing/complete/failed`；【66】新增 `cancelled`；Windows 后端另有 `committing`，对外可原样扩展并让客户端按未知值处理。只读，可与主实例并发读；任务进行中可能读到旧状态。 | R |
| `get_recording_preflight` | 无 | `{microphone, meeting_audio, checking}` | 读缓存预检或即时检查；只返回消息文本与 `checking`，不返回 state 枚举。文案需本地化：`microphone` 为 Windows 麦克风权限/设备提示，`meeting_audio` 为飞书/腾讯会议/系统会议音源提示；`checking` 在试收音期间为 true。无主实例 → `APP_REQUIRED`。 | L |
| `get_self_voice_enrollment` | 无 | `{active, seconds, message}` | 读本人声纹采样状态：`active` 是否采样中，`seconds` 当前进度秒（目标 15 秒），`message` 为结束/失败/取消提示或 null。无主实例 → `APP_REQUIRED`。 | L |
| `get_meeting_speakers` | `meeting_id*`、`model?` | `{meeting_id, speakers:[{id,name,confirmedByUser?,voiceMatch?,voiceMatchDeclined?,segments}]}` | 需要逐字稿；每位 speaker 的 `segments` 为按 `speakerID` 统计的段数（含隐藏回声段）；`voiceMatch` 为 `{profileID,name,confidence}`（`confidence=automatic/suggested`）；不返回 `isConfirmedName` 派生字段。无稿错误同 `get_meeting_transcript`。 | R |
| `get_recording_shortcut` | 无 | `{key_code, modifiers, label}` | 读录音快捷键的**兼容 Carbon 编码**与标签；无保存值或解码失败回默认（Windows 首次默认见 §3.8）；`label` 用源码符号顺序；不返回有效标志。可离线读取。 | R |
| `list_glossary_imports` | 无 | `{imports:[{id, entries:[GlossaryEntry], createdAt}]}` | 列出待审核批次（`Glossary/Inbox/<UUID>.json`，或 Windows `term_batches` pending）；按 `createdAt` 升序；忽略坏文件/文件名与 id 不符的批次；`entries` 为完整校验后条目；`createdAt` 为 ISO8601 UTC。无批次返回 `imports:[]`。不写库。 | R |

### 2.3 写工具（47 个；读写入口可见，只读入口不可见）

确认标记：`confirm` 为 47 个写工具中 8 个的参数（`replace_meeting_transcript_text`、`undo_meeting_transcript_replacement`、`delete_meeting`、`forget_voice_profile`、`remove_glossary_entry`、`delete_glossary_category`、`remember_speaker_voice`、`start_self_voice_enrollment`）；`confirm_external` 出现在 5 个工具（`transcribe_meeting`、`generate_meeting_summary`、`generate_multi_meeting_summary`、`set_post_meeting_mode`、`set_summary_settings`），语义见 §3.10。`delete_summary_skill` 的 `destructiveHint=true` 但源码**没有** `confirm` 参数。

| 工具 | 参数（* 必填） | 返回 | 行为、确认与错误 | 运行/写入 |
|---|---|---|---|---|
| `replace_meeting_transcript_text` | `meeting_id*`、`search*`、`replacement*`、`revision*`、`confirm*`、`model?`、`case_sensitive?`、`whole_words?`、`segment_index?` | `{meeting_id, count, segments}` | 必须 `confirm===true`，否则 `请明确确认批量替换。`。按同一匹配算法重算计划；`revision` 必须等于预览返回的令牌且命中非空，否则 `逐字稿或替换条件已变化，请重新预览。`；写入前再校验一次，变化则 `逐字稿已经变化，请重新预览后替换。`。把命中段改写为用户文本（保存 `manual_text`/文本编辑层），保留原始 `text`、旧版本与人工层；一次调用是一个批次；更新归档与主窗视图。无稿、预览参数错误同 2.2。Windows 建议用 `text_previews` 存令牌并绑定文档 revision；不要求跨端复现 Mac 哈希。 | F；与预览同一 revision 才可提交；写文档/编辑层 |
| `undo_meeting_transcript_replacement` | `meeting_id*`、`confirm*`、`model?` | `{meeting_id, updated:true}` | 必须 `confirm===true`，否则 `请明确确认撤销。`；无稿 `没有可编辑的逐字稿。`；无上一版 `没有可撤销的批量替换。`。把当前文本层恢复为 `previous`，清空 `previous`（只保留一级撤销），保留 `confirmedTerms`，不改原始 `text`、说话人、ordinal；刷新归档与 UI。源码会直接覆盖替换后的人工修改；Windows 按 `speech.md` TXT-15 应检测后续手改冲突并拒绝/跳过而非静默覆盖（如偏离需登记）。 | F；写文本编辑层 |
| `generate_multi_meeting_summary` | `meeting_ids*`（2–30）、`confirm_external?` | `{markdown, meeting_ids, partial_meeting_ids, references}` | 选中会议不足 2 或多于 30 → `跨会议纪要需要选择 2–30 场会议。`；重复/非法 id 由 context 校验报错；调用 context（`preferCompleteTranscript=true`，预算见 §3.5）后要求至少 2 场有非空材料，否则 `至少要有两场会议已经转写或生成纪要。`。当前连接为远端且 `confirm_external!==true` → `跨会议外部纪要请求须显式传 confirm_external=true。`。生成中文 Markdown；`meeting_ids` 为有材料场次；`partial_meeting_ids` 为材料不可用或被截断的场次；`references` 为最终采用证据的来源范围（含 `meeting_id/model/segment_index/seconds/track/reference`，可直接把 `track+seconds+meeting_id` 传给 `play_meeting_audio`）。**不落库**；无主实例也可运行；客户端超时自担。 | O；只读/生成，不写库；可能外发文本 |
| `set_summary_settings` | `remote?`、`endpoint?`、`model?`、`sends_images?`、`preset?`、`confirm_external?` | `{connection, active_skill, selected_preset, model_presets}` | 只改纪要引擎/接口设置，**不接受 API Key**。`remote===true` 且无 `confirm_external===true` → `启用外部纪要 API 须显式传 confirm_external=true。`；`preset` 仅 `local/bailianFlash/bailianPlus/deepSeekFlash/deepSeekPro/other`；非 `other` 且同时传 `endpoint`/`model` → `手动填写接口或模型，请选择「其他」。`；`preset` 与 `remote` 冲突 → `纪要模型预设与 remote 设置冲突。`；手填 endpoint/model 会置 `preset=other`；`sends_images=true` 且预设不支持原图 → `这个纪要模型预设使用本机提取的截图文字。`；远端连接发生变化且缺少 `confirm_external===true` → `更改正在使用的外部 API 须显式传 confirm_external=true。`；最后 `validated()` 校验 HTTPS（或 localhost HTTP）地址与模型名 1–150 字。详见 §3.9。写入 `summary-settings`/`settings+providers`，并发用锁或事务；不发送任何数据；不写密钥。 | O；写设置；无主实例也可用 |
| `save_summary_skill` | `name*`、`instructions*`、`id?` | `{connection, active_skill, selected_preset, model_presets}` | **保存后立即设为当前**（59 旧契约，与桌面 UI“保存/设当前”分离不同）。`name` trim 后 1–60 字、单行；`instructions` trim 后非空、≤18,000 UTF-8 字节，否则 `请输入 1–60 字的 Skill 名称和不超过 18 KB 的 Markdown 正文。`；`id` 必须为已存在 Skill 的 UUID（否则 `找不到要编辑的 Skill。`/UUID 错误）；新建受总数 34 限制（含内置），超限 `最多保存 34 个 Skill。`；可覆盖内置模板。返回的 `active_skill` 为新保存项。不修改 `connection`。 | O；写 Skill/活动项；无主实例也可用 |
| `activate_summary_skill` | `id*` | 同上 | `id` 必须存在，否则 `找不到这个 Skill。`；只改活动项，不校验正文；返回活动项已更新。 | O；写活动项 |
| `delete_summary_skill` | `id*` | 同上 | 删除非当前 Skill；找不到 → `找不到这个 Skill。`；当前项 → `请先把其他 Skill 设为当前，再删除此项。`；**无 `confirm` 参数**，`destructiveHint=true` 只作客户端提示；可删除内置非当前模板。删除后更新活动项/列表；不做归档或纪要改写。 | O；删 Skill |
| `import_meeting_glossary` | `entries*`（1–1000 条） | `{batch_id, pending_review}` | 主入口：先校验 1–1000 条，否则 `请提供 1–1000 个术语。`；逐条解码/校验（错误同 1.6）；写入待审批次（不直接改词库）；返回批次 UUID 与条数。`category` 仅格式校验；`aliases/confirmed_aliases` 运行时可传；未知字段忽略。用户需在桌面“确认 MCP 导入”后生效；未批准不影响校对。 | O；写 pending 批次/Inbox |
| `rename_meeting` | `meeting_id*`、`title*` | `Metadata` | `title` trim 后 1–80 字符、单行、不含控制字符；错误：`会议名称不能为空。`、`会议名称最多 80 个字。`、`会议名称只能使用一行文字。`；录制中拒绝。置手动标题（清除 `needsAutomaticTitle`/更新 `titleRevision`，见 `MeetingTitle.swift`），刷新归档与 UI。桌面分支错误前缀为 `会议名称保存失败：...`；离线直接返回源错误。返回更新后的 Metadata。 | F；写 meetings 标题/修订/归档 |
| `add_meeting_note` | `meeting_id*`、`seconds*`、`text*` | `TimelineEntry` | `seconds` 必须为有限数且 `0 <= seconds <= meeting.duration`，否则 `时间点必须在会议录音范围内。`；`text` 必填非空且 trim 后非空（空/空白 `请输入笔记内容`）；写入 `kind:"note"`、生成新 UUID、`text` trim 后值；录制中拒绝；刷新归档/UI。额外要求主实例空闲/无该会任务（`writeMeeting` 前置检查）。 | F；写 entries/附件目录；刷新归档 |
| `add_meeting_highlight` | `meeting_id*`、`seconds*` | `TimelineEntry` | 同上时间校验；写入 `kind:"highlight"`、`text:"重点标记"`；返回条目。 | F；写 entries；刷新归档 |
| `rename_meeting_speaker` | `meeting_id*`、`speaker_id*`、`name*`、`model?` | `{meeting_id, updated:true}` | 需要该模型逐字稿；`speaker_id` 必须存在；`name` trim 后 1–80 字符且不含换行；与别的 speaker 同名（精确）→ `这个名字已存在，请在声迹里确认是否合并。`；无效 `说话人或新名称无效。`。置 `confirmedByUser=true`、`voiceMatch=null`（源码 MCP 路径不清 `voiceMatchDeclined`；UI 的 `renameSpeaker` 会清，Windows 需固定并记录差异）；写说话人标注层（revision 校验见 §3.11）、同步纪要负责人（尽力）、刷新归档/UI。不采样声纹。 | F；写 speakers/标注层；刷新归档 |
| `assign_meeting_speaker` | `meeting_id*`、`segment_index*`、`speaker_id*`（string 或 null）、`model?` | `{meeting_id, updated:true}` | `segment_index` 为合法 0 基原始段号；`speaker_id` 为 `null` 或已存在 speaker id，否则 `逐字稿段落索引或说话人 ID 无效。`；置该段 `speakerID`、`speakerOverride=true`（因此不再被当作隐藏回声）；写标注层/同步负责人/归档。 | F；写段归属；刷新归档 |
| `transcribe_meeting` | `meeting_id*`、`model?`、`confirm_external?` | 桌面 `{meeting_id, accepted}`；离线 `{meeting_id, segments, model}` | `model=qwen` 且 `confirm_external!==true` → `Qwen 云端转写将发送录音音轨至阿里云百炼，请明确传 confirm_external=true。`。桌面：另一场转写中 → `另一场会议正在转写。`；选择该会并启动转写，`accepted` 取决于 `desktop.transcribing==id` 或会后任务进行中；错误异步进 UI。离线：同步执行，qwen 走 `QwenTranscription.prepare` + 本机分人 + `finishQwen(refresh:true)`，需百炼工作空间与密钥配置；本机模型需安装（缺 FireRed 时 `请先下载 FireRedASR2，或选择内置的 SenseVoice。`）。不自动重转无稿的 qwen，调用方须显式传 `model=qwen`。需确认外部发送（及 Windows consent，如启用）。 | F；启动/写会后任务或逐字稿；可能需要外发 |
| `reidentify_meeting_speakers` | `meeting_id*`、`model?` | 桌面 `{meeting_id, accepted}`；离线 `{meeting_id, speakers, unassigned}` | 需要非空逐字稿，否则 `请先转写这场录音。`；桌面：`transcribing!==nil` → `另一场会议正在转写或识别说话人。`；启动后 `accepted:true`；离线：同步重分人，全部 turns 为空 → `没有找到可区分的发言，已保留现有说话人。`；返回 speaker 数与无归属段数。保留旧稿人工层，只改归属；【66】`reidentifySpeakers` 总是执行回声去重，不再仅 qwen。 | F；写说话人标注层/重分人 |
| `generate_meeting_summary` | `meeting_id*`、`model?`、`confirm_external?` | 桌面 `{meeting_id, accepted}`；离线 `{meeting_id, markdown}` | 加载当前配置；远端且 `confirm_external!==true` → `外部纪要请求须显式传 confirm_external=true；将发送所需的会议资料。`。桌面：另一纪要任务运行中 → `另一个 AI 纪要任务正在运行。`；要求该模型逐字稿存在（`请先生成该录音的逐字稿`），`AnalysisCenter.start` 后返回 `accepted:true`，失败在 UI/任务状态中；离线：同步生成并保存，返回 Markdown（无稿同上；模型/密钥缺失按内部错误）。远程外发需许可；成功后写 analysis/minutes 并刷新归档。 | F；启动/写纪要；可能外发 |
| `archive_meeting` | `meeting_id*`、`model?` | `{archive_path}` | 必须已设置归档目录，否则 `请先选择归档文件夹。`；`model` 省略用默认模型，**要求该模型有非空逐字稿**，否则 `没有可归档的逐字稿。`（不会自动回退其他模型；需归档 qwen 等请显式传 model）。按 `GeneratedMeetingArchive.sync` 合并写入托管区，附纪要（匹配模型或最近备份）、时间轴/截图/逐字稿与附件；冲突错误见 `ObsidianSync.swift`（如 `归档笔记的自动更新区域已被手动修改，原文件已保留。`、`找到多篇同一会议的归档笔记，请先确认要保留哪一篇。`、`归档位置已有同名的非普通文件。`、`归档笔记刚刚被修改，原文件已保留。请重新同步。`、`Obsidian 中已有同名笔记且同步标记缺失，原文件已保留` 等）。返回归档文件绝对路径。 | F；写归档文件/archives 状态；冲突校验 |
| `delete_meeting` | `meeting_id*`、`confirm*` | `{meeting_id, trashed:true}` | 必须 `confirm===true`，否则 `请确认要移到废纸篓的会议。`；录制中/忙碌/有进行中会后任务/改名/转写/纪要任务时先被前置检查或 `canDeleteRecording` 拒绝（`请在这场会议整理完成后删除。`）；桌面调用主窗删除，离线移到系统回收站（保留还原句柄/备份）；不删其他会议或用户文件；【66】`canDeleteRecording` 还阻止正在停止转写的会议。成功后会后任务移除。 | F；移入回收站/删索引（可恢复） |
| `start_recording` | `title?` | `{accepted:true}` | 仅主实例；`canStartRecording`（phase idle、非导入、非转写/试音/声纹采样）否则 `声迹当前不能开始录音。`；`title` 提供则写窗口标题（不在此校验长度；空白/省略时录音保存为 `会议录音` 且 `needsAutomaticTitle=true`，之后可自动命名）；以默认“内置音轨自动接入”会话启动（源为 `.room` + `automaticallyConnectFeishu:true`，Windows 对应默认自动接入会议音源）；**仅表示已受理**，权限/设备/启动失败在 UI；用 `get_live_recording` 轮询。 | M；启动采集/后台写入库 |
| `stop_recording` | 无 | `{accepted:true}` | 仅主实例；必须 `phase==recording`，否则 `当前没有正在录制的会议。`；异步保存并结束；保存后按会后模式排队；**仅表示已受理**，用 `get_live_recording`/`get_post_meeting_job`/`list_meetings` 确认结果。 | M；结束保存/任务 |
| `reconnect_recording` | 无 | `{accepted:true}` | 仅主实例；必须正在录音，否则 `当前没有正在录制的会议。`；请求当前录音重连会议声音；成功/失败在 UI。 | M；录音会话操作 |
| `mark_live_highlight` | 无 | `{accepted:true}` | 仅主实例；必须当前有可录音会话且 `phase==recording`，否则 `请先开始录音。`；异步在窗口当前时间点添加重点；失败只写 `feedback`，不在本次 MCP 结果返回。 | M；添加当前录音时间点 |
| `capture_live_screenshot` | 无 | `{accepted:true}` | 仅主实例；同录音前置条件；上一张保存中 → `上一张截图正在保存。`；异步截图（Windows：WGC/DXGI 等，不包含声迹 HUD/悬浮层，遵循系统屏幕捕获权限），失败只写 `feedback`；接受后轮询 `get_live_recording`/`get_meeting_timeline`。 | M；异步写截图附件 |
| `add_live_note` | `text*` | `{accepted:true}` | 仅主实例；录音前置条件；`text` 必填非空（`缺少有效的 text。`）；异步按**执行时**的时间锚点写笔记，失败只写 `feedback`。 | M；异步写 note |
| `play_meeting_audio` | `meeting_id*`、`track*`、`seconds?` | `{accepted:true}` | 仅主实例；`track` 必须是 `microphone/meeting`；该会该轨必须有音频、会议非 recording、主窗 `phase==idle`，否则 `当前音轨不可播放。`（例如导入会议只有 microphone）。会先选中该会；`seconds` 省略时从当前位置/0 播放；**同一轨且已加载播放器时，省略 seconds 的重复调用会切换播放/暂停**（源码 `play` 行为，需保持或明确记录差异）；带 `seconds` 则 `min(seconds,duration)` 后播放。源码不校验 seconds 有限/非负，Windows 建议拒绝非有限/负值并钳到 `[0,duration]`。会发声。 | M；播放状态/窗口 |
| `pause_meeting_audio` | 无 | `{accepted:true}` | 仅主实例；暂停当前播放，清空播放终点、置 `is_playing=false`；不重置播放位置；无播放器也返回成功。 | M；播放状态 |
| `import_meeting_audio` | `path*` | 桌面 `{accepted:true}`；离线 `Metadata` | 仅绝对本机音频路径（Windows 用盘符/UNC 本地路径策略；拒绝相对、设备、重解析逃逸）；桌面：`phase` 必须 idle、非导入、非转写，否则 `声迹正在处理其他录音。`，异步导入后返回 accepted，失败在 UI；离线：同步转码导入为 48 kHz/单声道/16-bit PCM、`imported=true`、`mode=room`、`title=文件名去扩展名`、`status=complete`，返回新会议 Metadata；空音频/打不开报错；不自动转写。 | F；桌面异步/离线同步写入库与音频 |
| `restore_meeting_transcript` | `meeting_id*`、`model?` | `{meeting_id, updated:true}` | 用 `previous` 逐字稿覆盖当前稿（`restorePrevious`）；无 `previous` 为底层文件错误，Windows 映射 `NOT_FOUND` 并给清晰文案；不要求 `confirm`；不改原始旧版本与人工标注层；刷新归档/UI。这是“恢复上一版逐字稿”，不同于文本替换的 `undo`。 | F；切换/覆盖当前稿 |
| `forget_voice_profile` | `id*`、`confirm*` | `{deleted:"<uuid>"}` | 必须 `confirm===true`，否则 `请确认删除指定声纹档案。`；`id` 为 UUID；删除档案/样本并撤销相关同意（`speech.md`）；不清历史手动命名、不删录音/逐字稿。源码桌面分支 `forgetVoice` 吞掉错误仍返回 deleted（已知缺口），Windows 主实例应抛错并返回 `isError`；离线同步抛错。 | F；删声纹档案/撤销同意 |
| `set_post_meeting_mode` | `mode*`、`transcription_model?`、`confirm_external?` | `{mode, transcription_model}` | `mode` 必须 `manual/transcript/transcriptAndSummary`，否则 `会后整理方式无效。`；模型省略取当前 `automaticTranscriptionModel`（再缺省 `senseVoice`）；非法模型 `转写模型无效。`；模型为 qwen 且 mode≠manual 且无 `confirm_external===true` → `Qwen 自动转写将发送录音至阿里云百炼，请明确传 confirm_external=true。`；桌面：同步主窗设置（源码在非 manual 且正式库时可能请求系统通知授权），离线：写设置；Windows 按本机通知策略另行处理。该设置会让后续录音自动外发，Windows 如启用 consent 须先校验 Qwen 音频同意。 | F；写设置/主窗状态 |
| `set_archive_directory` | `path*` | `{directory}` | 必须是已存在的本机目录（源码还会要求绝对路径；Windows 改为绝对盘符/本地路径并校验存在、目录、可写/非设备、无重解析逃逸；Windows 不使用 Mac `/` 规则，不要直接做 `hasPrefix("/")`）；桌面同步主窗绑定并持久化，离线写设置；不立即归档，不要求 `.obsidian` 存在。 | F；写设置/主窗绑定 |
| `retry_post_meeting` | `meeting_id*` | `{accepted:true}` | 仅主实例；该会任务阶段必须 `failed`（源码 59；【66】`PostMeetingQueue.retry` 也接受 `cancelled`，Windows 如暴露取消应同步接受并说明），否则 `该会议没有可重试的会后任务。`；重置为 queued、清错误并异步执行；失败原因在任务/UI。 | M；重排会后任务 |
| `test_recording_inputs` | 无 | `{accepted:true}` | 仅主实例；`canStartRecording` 否则 `当前无法试收音。`；启动约 3 秒试收音，不保存会议；期间 `get_recording_preflight.checking=true`，结果显示在预检缓存；错误在 UI。 | M；试收音 |
| `save_glossary_entry` | `standard*`、`id?`、`variants?`、`aliases?`、`confirmed_aliases?`、`note?`、`category?`、`policy?` | `{id, saved:true}` | 传 `id` 表示编辑已存在术语（不存在 → `找不到指定术语。`），否则新建；省略字段保留旧值/默认：`variants=[]`、`note=""`、`policy=review`、`aliases/confirmedAliases` 保留旧值；`category` 空/缺省时旧值为空则落 `行业专业术语`，分类必须存在（否则 `请先新增「X」分类，再导入其中的术语。`）；`policy` 若传且非法 → `术语校对策略无效。`。校验（`GlossaryEntry.validated()`）：`standard` trim 后 1–100 字、单行；`note` ≤2000；`variants` ≤100 且每项 ≤100 字单行；`aliases+confirmed_aliases` 合计 ≤100、每项 ≤100 字单行，自动 trim、去重、去掉与标准词规范化相同的项、候选别称去掉已确认项；规范化重名（trim+大小写/全半角折叠）与其它条目冲突 → `术语库里已有同名术语，请编辑已有条目。`；错误总文案还有 `请填写 1–100 字的标准术语；误写每项最多 100 字，说明最多 2000 字。`。不要求确认；写词库并通知 UI。 | F；写 terms；通知主窗 |
| `remove_glossary_entry` | `id*`、`confirm*` | `{deleted:true}` | 先校验 `confirm===true`，否则 `请明确确认删除。`；再要求 `id` 为 UUID；删除该条目（不存在也返回成功，源码 `filter` 语义）；不删批次、不改其他条目。 | F；删 terms |
| `create_glossary_category` | `name*` | `{category}` | `name` trim 后 1–12 字、单行，否则 `分类名称请输入 1–12 个字，使用一行。`；与现有分类规范化重名 → `已有同名分类。`；总数（含 3 个内置）不得超过 6，否则 `最多可显示 6 个分类。`；返回 trim 后名称；写 categories；通知 UI。 | F；写 categories |
| `delete_glossary_category` | `name*`、`confirm*` | `{deleted:true}` | 先校验 `confirm===true`，否则 `请明确确认删除。`；内置分类 → `默认分类可以继续使用。`；分类下仍有术语 → `请先把此分类下的术语移到其他分类。`；移除自定义分类（不存在也返回成功）；不删术语；通知 UI。 | F；删 categories |
| `rename_meeting_with_ai` | `meeting_id*`、`model?` | 桌面 `{accepted:true}`；离线 `Metadata` | 需要该模型非空逐字稿；桌面：主窗 `phase==idle` 且 `canRenameMeeting`（无进行中转写/会后命名分析/纪要/改名）否则 `暂时无法生成标题。`或`请在录音结束后操作。`；选中会议并异步生成（`accepted:true`）；离线：用本机 AI 生成主题并提交；若期间标题被改/快照失效 → `会议信息已更新，请重新生成标题。`；无可用发言 `没有可用于命名的发言`；标题格式 `yyMMdd-主题`，主题≤24 字，重名则加 `HHmmss-` 前缀或后缀（见 `MeetingTitle.swift`）；成功后更新 `titleRevision`/清 `needsAutomaticTitle`，刷新归档；不联网。 | F；桌面异步/离线同步写标题 |
| `remember_speaker_voice` | `meeting_id*`、`speaker_id*`、`confirm*`、`model?` | `{accepted:boolean}` | 仅主实例；`confirm===true` 否则 `请确认允许声迹记住这位说话人的声音。`；需要该模型逐字稿，`speaker_id` 必须存在且 `isConfirmedName`（非“说话人 N”/“待确认”，且已确认或自动无候选未拒绝），否则 `请先确认说话人的名字。`；主窗 `phase==idle`，否则 `请在录音结束后操作。`；选会并启动异步学习；返回 `accepted = rememberingSpeakerID == speaker_id`（同一 speaker 已在队列时也可能为 true）。学习失败/样本不足等按 `speech.md` 在 UI/反馈，不在此返回；实际可能写声纹档案。Windows 如启用 consent，需已有 voice learn 同意，缺失 `NO_CONSENT`。 | M；异步声纹学习 |
| `start_self_voice_enrollment` | `name*`、`confirm*` | `{accepted:boolean}` | 仅主实例；`confirm===true` 否则 `请明确确认本人声纹采样。`；`name` trim 后 1–50 字、非空；且 `canStartRecording`、当前无 speaker 声纹学习任务；源码对不满足条件**不报错**而返回 `accepted:false`；成功启动 15 秒采样（三段样本、一致性门），返回 `accepted = enrollingMyVoice`；进度/结果用 `get_self_voice_enrollment`；失败文案如 `没有录到完整的声纹样本，请重试。`；Windows 如启用 consent 需已有 enroll 同意，缺失 `NO_CONSENT`（可在返回 false 前报错）。 | M；异步本人声纹采样 |
| `cancel_self_voice_enrollment` | 无 | `{accepted:true}` | 仅主实例；取消当前采样任务；无进行中采样也返回成功；提示由 `get_self_voice_enrollment.message` 体现（取消文案“已取消声纹录制。”）。 | M；取消采样 |
| `add_meeting_speaker` | `meeting_id*`、`model?` | `{meeting_id, updated:true}` | 仅主实例；需要逐字稿；主窗 `phase==idle`、该会未转写、该会会后任务未进行中，否则 `请等会后整理结束。`；在所选模型文档新增 speaker，id 用新 UUID 字符串、名称为下一个未占用的 `说话人 N`；不置确认；写标注层并刷新 UI。若写入失败取 `model.message` 抛出。 | M；新增说话人 |
| `merge_meeting_speakers` | `meeting_id*`、`speaker_id*`、`target_id*`、`model?` | `{meeting_id, updated:true}` | 仅主实例；同上的会前检查；`speaker_id` 与 `target_id` 必须不同且都在当前文档 speakers 中，否则 `请提供两个不同的现有说话人。`；来源说话人所有段的 `speakerID` 改为目标并置 `speakerOverride=true`，移除来源 speaker；写标注层、同步负责人/归档/UI。 | M；合并说话人 |
| `review_speaker_voice_match` | `meeting_id*`、`speaker_id*`、`accept*`、`model?` | `{meeting_id, updated:true}` | 仅主实例；会前检查同上；该 speaker 必须有 `voiceMatch`，否则 `这个说话人没有可审核的声纹匹配。`；`accept=true`：将 speaker 改名为匹配名并确认、清 `voiceMatch`/`voiceMatchDeclined`、触发以匹配 `profileID` 的异步声纹学习；`accept=false`：清 `voiceMatch`、置 `voiceMatchDeclined=true`、`confirmedByUser=false`，若为 automatic 匹配则名字还原为下一个空闲 `说话人 N`；失败取 `model.message` 抛出。接受会写声纹档案；Windows 如启用 consent 需 voice bind/learn 同意。 | M；接受/拒绝声纹匹配 |
| `proofread_meeting_transcript` | `meeting_id*`、`model?` | `{meeting_id, updated:true}` | 用当前本机术语库重新校对当前稿，写入术语标注层；原始 `text`/人工层/说话人/ordinal 不变；不要求确认；不跑金额校正（`MonetaryNormalization` 只在 qwen/UI 路径；MCP 仅术语，与 `speech.md` 一致）；无稿报错；写标注层、刷新归档/UI。Windows 内部为 `text.proof` Job 时，MCP 需等待终态再返回或按契约返回 updated（不得提前假报）；主实例同步转发受 10 秒限制（长稿注意）。 | F；写术语标注层 |
| `seek_meeting_playback` | `seconds*` | `{accepted:true}` | 仅主实例；`seconds` 必须为有限数且 ≥0，否则 `回听时间无效。`；移动当前回听位置/窗口位置，**不启动已暂停的播放器**；源码不钳上限，Windows 建议钳到 `[0,duration]`；无播放器也可设置位置。 | M；播放位置 |
| `set_recording_shortcut` | `key_code*`、`modifiers*` | `{label}` | 仅主实例；两参数必须为整数且能精确转 `UInt32`，否则 `请提供有效的快捷键键码。`；按 §3.8 检查 `key_code` 在 36 个键内、`modifiers` 仅允许 Carbon 的 control/option/shift/command 位且至少含 control/option/command，否则 `录音快捷键无效。`；尝试注册（按键占用/系统冲突）失败 → `<label> 无法注册，可能已被系统或其他应用占用。请换一个组合键。`，旧键保留；成功持久化并更新全部 UI；返回新的 `label`（符号格式见 §3.8）。 | M；全局热键/设置 |

### 2.4 术语专用入口的工具

| 工具 | 参数（* 必填） | 返回 | 行为、条件与错误 | 运行 |
|---|---|---|---|---|
| `import_meeting_glossary`（`--glossary-mcp`） | `entries*`（数组 1–1000；每条 `standard*`、`variants?`、`note?`、`category?`≤12、`policy?` 枚举） | 仅 `content:[{type:"text",text:"已提交 N 条术语，待在声迹确认。批次 <UUID>"}]` | 只做解码/校验/`stage`；不直接改词库；不接受会议工具名；空批错误 `每批请导入 1–1000 条术语。`；非 `entries`/参数形状错误 `请用 import_meeting_glossary 提交 entries 数组。`；校验失败整批 `isError` 不落盘；`category` 存在性、策略/变体校验同 §1.6；成功无 `structuredContent`。 | 直写 pending 批次；不需要主实例、不占录音租约 |

## 3. 关键业务规则

### 3.1 日期、时区与时间

- `from`/`until` 只接受字符串；源码解析顺序：先 `ISO8601DateFormatter` 无小数秒，再带小数秒；最后 `yyyy-MM-dd`，且要求解析后格式化结果与原串完全相等（故 `2026-02-30`、`2026-2-3` 被拒）。全部失败或值为非字符串 → `<field> 必须是 YYYY-MM-DD 或 ISO 8601 日期。`（源码 `date()` 对非字符串抛此错，不吞掉；Windows 直接报错）。空串不合法；缺省为无穷边界。
- **时区**：只有日期时按“本机当前时区”的本地零点解释；`from` 为当天零点，`until` 为不含端点（例如 `from=2026-12-15&until=2026-12-16` 选中本地 12 月 15 日整天的会议）；带偏移的 ISO 8601 按显式时刻比较。比较对象是 `meeting.startedAt`，条件为 `from <= startedAt < until`；`from >= until` → `from 必须早于 until。`。Windows 不接受“无偏移的本地日期时间”作为 ISO，避免二义；源码对这类串解析失败。
- 日期分组 `by_date` 用同一本机时区格式化为 `yyyy-MM-dd`；`timezone` 输出该时区的 IANA 标识。Windows 需把 Windows 时区 ID 映射为 IANA（如 `China Standard Time` → `Asia/Shanghai`；可用 ICU/`windows-iana` 或等价映射），不得输出 `UTC+8` 或 Windows ID 代替。fixture 的 `mcp-statistics.json` 明确要求 `"timezone":"Asia/Shanghai"`、`by_date` 键 `"2026-12-15"`，验收机请设为该时区或按本机时区推导期望值。
- 会议 `startedAt` 源为 2001-01-01 起的秒数，导入时换算 Unix 秒（+978307200），再以 UTC 存储；对外 `started_at` 用 `yyyy-MM-ddTHH:mm:ssZ`（无小数）。fixture 的 `818993675.611347` 对应 `2026-12-15T02:14:35Z`（上海本地 10:14:35）。`generated_at` 同理，fixture 的 analysis `createdAt` 对应 `2026-12-15T03:53:45Z`。公历日期本地显示见 UI，不在 MCP 输出中。Windows 领域毫秒/UTC 文本与 MCP 秒的转换只在适配层做一次。
- 时间单位：所有 `seconds`/`duration_seconds`/`playback_position`/`voiceEnrollment seconds` 为秒（可能带小数）；`seconds` 业务段来自段 `start`，`end_seconds` 来自 `end`；DB 的 `start_ms/end_ms/time_ms/duration_ms` 除以 1000.0。`index`、`segment_index`、`offset`、`next_offset`、`limit` 为 0 基/整数计数，不是秒。`displayTime` 向下取整到整秒后 `MM:SS`；`reference` 用 `start`，不用 `end`。
- 统计与筛选均按 `started_at`，不是创建/更新时间；`until` 不包含；`from` 包含。

### 3.2 分页、排序与默认模型

- 四个分页工具在各自的过滤/隐藏规则之后计数（见 2.1、2.2）。实现时先算 `total`，再以钳制后的 `offset/limit` 取页；`next_offset` 用“结束位置 < total”判断，末页为 JSON `null`。不要在 SQL 里只 `LIMIT/OFFSET` 而不把 `offset>total` 钳到 `total`，否则 `next_offset` 或空页语义会偏。
- 排序口径：`list_meetings` 按 `(started_at, id)` 降序（新会在前；同刻按 id 字符串降序）；`get_meeting_transcript` 按原文 `ordinal` 升序（即原段号）；`get_meeting_timeline` 按 `(seconds, id 字符串)` 升序（源码；若以 `ord` 为主排序，同秒必须回退到 id）；`get_meeting_glossary` 保持词库存储顺序（文件/导入顺序；Windows 需固定稳定顺序，例如创建/插入序，避免同一数据两次调用顺序漂移）；`list_glossary_imports` 按 `createdAt` 升序。
- 省略 `model`：`ModelAsset.fireRed.installed ? .fireRed : .senseVoice`（按当前本机模型安装状态；不是固定 senseVoice）。显式传值只能是 `fireRed/senseVoice/qwen`；非法 → `转写模型无效。`。**不自动回退到另一个模型**：指定/默认模型没有逐字稿时报 `这场会议还没有该模型的逐字稿。`。
- 没有“列出有哪些模型稿”的工具；客户端在 `get_meeting_transcript` 无稿时不能假定无稿，必须检查可用稿并显式传 `qwen` 等，不能自动触发重转。可用 `get_multi_meeting_context` 的 `content:"auto"` 观察该会实际选中的 `model`/`content_type`，或用 `get_meeting_summary`/`get_meeting_speakers` 逐个模型探测；重转只能由写工具显式发起。

### 3.3 逐字稿：隐藏回声、index、reference 与 raw

- 隐藏回声定义：构建 59 为 `echoDuplicate == true && manualText == nil && speakerOverride != true`；【66】`changed-66/OfflineTranscription.swift:35` 追加 `echoRestored != true && priorEditsNeedReview != true`。Windows 数据模型与 `09-data` SQL 的 `display_segments.hidden`、`speech.md` 均按 66 口径：`echoDuplicate && !echoRestored && !priorEditsNeedReview && manualText == nil && speakerOverride != true`。导入/迁移必须把 `echoRestored`、`priorEditsNeedReview` 落到可判定字段，不能直接用旧的 59 条件把已恢复/待核对的段隐藏掉。
- `get_meeting_transcript`：`raw=false`（默认）输出可见段（隐藏回声被过滤），`total` 是可见段数；`raw=true` 输出全部段，`total` 是原始段数。两种模式的 `segments[].index` 都是原始段号（0 基，隐藏段也占号），`reference` 仍按原始段号 `T(index+1)`；因此过滤后 `index` 可能跳号。`raw=true` 时 `text` 取原始 `text`；`raw=false` 时 `text` 取 `textForOutput`（`manualText > amountCorrection > glossaryCorrection > 原始 text`，再按需追加 `【术语待确认：…】`、`【金额待确认：…】`、`【旧稿人工修改待核对】`）。`possible_echo` 来自 `possibleEcho == true`。
- `speaker` 为 speaker 表/文档中该 `speakerID` 的显示名；找不到或 `speaker_id` 为 null 时为 `待确认`；`speaker_id` 保持 null/原字符串。`track` 为 `microphone` 或 `meeting`；`seconds`/`end_seconds` 来自段起止。fixture：`offset=4&limit=1` 得 `total=8`、`index=4`、`seconds=12`、`reference="[00:12 T5]"`、`speaker="林晨"`、文本含 `许宁`。
- `get_multi_meeting_context` 的 transcript 材料**不筛隐藏回声**：`document.segments.enumerated()` 全部进文本行，T 号按原始段号；只有跨会证据抽取（`CrossMeetingSummary`）时才排除隐藏回声。`get_meeting_transcript` 与 `get_meeting_summary` 等则以各自可见/全量规则为准。
- 替换预览/提交也基于整份文档的所有段（包含隐藏回声）；`segment_index` 是原始段号；不会因隐藏过滤而重排。
- Windows 从 SQL 组装 `speaker`/`possible_echo`/`textForOutput` 时，必须保留 66 的待确认后缀与隐藏判定所需的 `echoRestored`/`priorEditsNeedReview`/`speakerOverride`/`manualText`。

### 3.4 替换、撤销、恢复与令牌

- 预览算法（`TranscriptReplacement`）：`search` 必须非空；`replacement` 可为空串（删除）；若 `case_sensitive && search == replacement`，无命中。按字面量把 `search` 转义成正则；仅当 `whole_words=true` 且 `search` 首/尾字符是 ASCII 字母数字或 `_` 时，分别加 `(?<![A-Za-z0-9_])`/`(?![A-Za-z0-9_])`（中文不加边界）；`case_sensitive=false` 时忽略大小写。逐段在 `displayText` 上替换全部匹配；`after` 为该段替换后的显示文本，`before` 为替换前；`before==after` 的段不产出。`count` 统计“匹配到的原文字符串 ≠ replacement”的处数（用于避免大小写不敏感下“替换成相同文本”的假命中）；`segments` 是命中段数；`preview` 取前 30 条。`Match` 字段固定为 `{index,seconds,before,after,count}`，其中 `seconds` 是段 `start`。
- `revision`：Mac 源码为 `SHA256(sortedKeys JSON(matches))`。Windows 不要求跨端一致；可继续用哈希，也可用 `text_previews` 中的不透明 token，但必须满足：绑定当前文档版本/内容与参数；文档、选项或命中集合变化后旧令牌不能继续提交；预览响应字段仍叫 `revision`。`replace` 重新计算计划并要求 `revision` 相等且命中非空（否则 `逐字稿或替换条件已变化，请重新预览。`）；写入前再核对一次（`逐字稿已经变化，请重新预览后替换。`）。不部分写入。
- 提交：把每段 `after` 写入该段的人工/文本层（源实现写 `text-edits` 的 `current`，`previous` 保存上一版 `current`），原始 `text` 与原始稿永远保留；`previous` 只保留一级；替换批次作为一个事务/编辑记录；刷新归档并让主窗重载。`raw=true` 仍能读原始文本。
- 撤销：需 `confirm=true`；把 `current` 恢复为 `previous`，清空 `previous`（再次撤销报 `没有可撤销的批量替换。`），保留 `confirmedTerms`；不影响其他人工层与原始文本。源码直接覆盖“替换后又手改”的段；Windows 按 `speech.md` TXT-15 应在撤销前检测同一段后续手改并返回冲突/跳过策略，或在验收记录偏差。
- `restore_meeting_transcript` 是另一条路径：把 `transcript-<model>-previous.json`（上一版整稿，来自重转写前的备份）覆盖为当前稿；无该文件是底层错误，Windows 给 `NOT_FOUND`（无上一版）。无 `confirm`、无 revision 参数；与“撤销文本替换”互不影响；恢复后旧标注按 revision 不匹配被忽略。
- 说话人/术语标注层（源文件 `speakers-<model>.json`、`glossary-<model>.json`）要求 `revision == SHA256(当前原始 transcript 文件)` 且条目数等于段数，否则整层忽略；写入时若逐字稿原文已变，报 `逐字稿已经更新，请重新执行此操作。`。Windows 用 `docs` 活动版本/`input_hash` 或等价 revision 做同样保护；`manualText`、`speakerOverride`、`echoRestored`、`glossaryCorrection`、`amountCorrection` 必须与原始 `raw` 分离，重转写/恢复不得把它们误套到新稿。
- 跨会总结响应的 `references` 与替换 `revision` 无关，不要混用。

### 3.5 多会上下文、跨会总结与预算

**输入与预算**

- `get_multi_meeting_context`：`meeting_ids` 1–30 个，去重比较用大写字符串；数量/重复错误 `请选择 1–30 场不同的会议。`；逐个 UUID 解析，非法 `无效的会议 ID。`；不存在按 `NOT_FOUND`。`content` 默认 `auto`，可选 `summary/transcript/auto`，其他 `纪要来源无效。`。`characters_per_meeting` 缺省 4000；实际预算 `budget = max(200, min(12000, characters_per_meeting, floor(80000 / n)))`（`n` 为会议数；`characters_per_meeting` 为整数，源码按 `Int` 读取；越界向下/向上钳制；源码对非整数回退 4000，Windows 建议报错）。例：n=1 默认 4000（上限 12000）；n=20 默认 4000；n=21 默认 3809；n=30 默认 2666。预算单位为 Swift `Character`（扩展字素簇）数，不是 UTF-8 字节；Windows 建议用字素簇计数以贴近中文/emoji 行为。
- `generate_multi_meeting_summary`：`meeting_ids` 2–30，否则 `跨会议纪要需要选择 2–30 场会议。`；其余去重/存在性由 context 校验。构造上下文时固定传 `characters_per_meeting = floor(6000 / n)` 且 `preferCompleteTranscript=true`；由于 `floor(6000/n) <= floor(80000/n)` 且 n≥2 时 ≤12000，实际预算 = `max(200, floor(6000/n))`。例：n=2→3000，n=4→1500，n=10→600，n=20→300，n=30→200；即总计约 6000 字符供所有会议分享。

**选稿算法（每场会议）**

1. 取 `summary`：当 `content != "transcript"` 时，在该会所有模型的已保存纪要中取 `createdAt` 最大者（`summaryModel`、`summary`）；`content == "summary"` 时不取逐字稿，`content == "transcript"` 时不取纪要。
2. 取 `transcript`：当 `content != "summary"` 时，按 `TranscriptionModel.allCases` 顺序 `fireRed → senseVoice → qwen` 找第一个“已保存且段数非空”的文档，取整份文本；文本每行 `[MM:SS T(原始index+1)] 说话人：textForOutput`（含隐藏段，见 §3.3）。
3. `current` = `summaryModel` 的纪要是否 `isCurrent`；无纪要则 `false`（见 §3.11；Mac 导入纪要在 Windows 一律历史 → `false`）。
4. 选 `transcript` 的条件：`transcript` 存在且（`summary == nil`，或 `!current`，或 `preferCompleteTranscript && transcriptText.count <= budget`）；否则若 `summary` 存在选 `summary`；否则 `unavailable`。
5. 写出 `content_type`（`transcript/summary/unavailable`）、`model`（对应内容的模型；`unavailable` 无）、summary 分支另写 `current`；`content = text.prefix(budget)`；`truncated = text.count > budget`；`unavailable` 的 `content=""`、`truncated=false`。`content="summary"` 且无纪要、`content="transcript"` 且无稿都会得 `unavailable`。`characters_per_meeting` 截断按上述字素计数，可能截在句/词中间，不额外加省略号。
6. 行结构 = 会议 Metadata（`id,title,started_at,duration_seconds,source,status,tracks`）+ 上述内容字段。`guidance` 固定为：`分别依据每场会议的发言，归纳共识、分歧、承诺和未决问题。事实后引用会议 ID 及原时间。缺失或截断的材料应标明，必要时调用逐字稿分页工具。`

**跨会生成与证据**

- `generate_multi_meeting_summary` 先取上下文；`available` = `content` 非空的会议，至少 2 场，否则 `至少要有两场会议已经转写或生成纪要。`；`meeting_ids` 返回 `available` 的 id（按输入顺序）。“待补材料”的 `partial_meeting_ids` = 上下文中 `content_type=="unavailable"` 或 `truncated==true` 的 id（unavailable 会因空内容被排除出 `meeting_ids`，但仍可能出现在此列表）。
- 构造 `CrossMeetingSummary.Material`：`{id 来自行 id, title, content, transcript = 该行 model 的已保存逐字稿（若存在）, model = 该行 model}`。若所选内容是 summary，证据定位会尝试用 summary 中出现的 `[MM:SS Tn]` 到该 model 的逐字稿取段（必须 `T` 号合法、时间戳匹配、段非隐藏回声）；找不到任何合法引用时回退到第一段非隐藏非空段；若该 model 没有逐字稿，则无证据，prompt 写“暂无可定位发言”，渲染时该会输出无定位的标题行。
- 证据在 prompt 中编号 `[S1]…`，按会议顺序、引用段顺序编号；每条摘录最多 260 字（空白压成单空格，超出加 `…`）；prompt 以 `会议：<title>` 分组。模型被要求从 `## 各会议要点` 开始，事实行必须附 `[S#]`，只有两场确实讨论同一事项才写 `## 跨会对照`。服务端 `render` 会校验：事实文本与引用摘录至少共享 `min(2, max(1, 事实 bigram 数))` 个 bigram、不得包含旧式 `[mm:ss Tn]`、对照行必须跨至少两场且至少有一对来自不同会议的引用摘录共享 ≥2 个 bigram；不满足或引用不存在的行被丢弃；未覆盖的会议追加 `- 发言摘录：<摘录>（会议 ID：<uuid> <reference>）`，无证据则追加 `- <title>（会议 ID：<uuid>，暂无可定位的逐字稿）`。最终结果总是 `## 各会议要点` 开头，必要时追加 `## 跨会对照`。
- 返回 `markdown`、`meeting_ids`、`partial_meeting_ids`、`references`。`references` 是实际采用的证据（`Source.response`）：`{meeting_id, model, segment_index, seconds, track, reference}`；`segment_index` 为 0 基、`seconds` 为段起点、`reference` 为 `[MM:SS Tn]`；**没有 `[S#]` 字段**，顺序对应 prompt 中的证据顺序（最终使用子集）；客户端可把 `meeting_id`+`track`+`seconds` 传给 `play_meeting_audio`。没有用到任何证据时 `references=[]`，`markdown` 仍含各会标题/兜底行。
- 外发：仅当当前连接 `remote==true` 时需要 `confirm_external===true`，否则 `跨会议外部纪要请求须显式传 confirm_external=true。`；该检查位于“至少两场有材料”之后。外发内容只有文本证据（无截图原图）；若 Windows 启用 consent，还需既有外发同意（见 §3.10）。`generate_multi_meeting_summary` 不保存产物到库（与 `generate_meeting_summary` 不同）、不写归档、不刷新 UI；长调用在 stdio 进程同步等待。
- `get_multi_meeting_context` 是只读的；其行 `content` 中若摘要为历史（`current=false`），auto 会优先逐字稿；要强制取历史纪要需 `content:"summary"`。Windows 导入 fixture 后若按 `import.md` 把 Mac 纪要标为历史，`auto` 返回 transcript；测试应据此断言或对 `content:"summary"` 单独断言。

### 3.6 统计字段

- `get_meeting_statistics` 先按 `list_meetings` 同样条件（`from`、`until`、`query`、`source`）过滤，再统计全量：
  - `timezone`：本机 IANA 时区标识（fixture `Asia/Shanghai`）。
  - `totals`：`{meetings, duration_seconds, with_transcript, with_summary}`。`meetings` 为过滤后会议数；`duration_seconds` 为这些会议 `duration_seconds` 之和（Double，不取整）；`with_transcript` 为“任一模型有非空段稿”的会议数；`with_summary` 为“任一模型有已保存纪要”的会议数；两者可来自不同模型，可同时为真。
  - `by_source`：`{<source>: {meetings, duration_seconds}}`，键为 `room/feishu/tencent/imported`，只出现至少一场的组；无 `with_*`。
  - `by_date`：`{<本机 yyyy-MM-dd>: {meetings, duration_seconds}}`，按会议 `started_at` 的本地日期分组；只出现有会议的日期；无 `with_*`。
- 对照 fixture：一场 `新品设计评审`、`startedAt=818993675.611347`、`duration=28.0`、`feishu`、`senseVoice` 稿/纪要均存在；在 `Asia/Shanghai` 下应得：

```json
{"timezone":"Asia/Shanghai","totals":{"meetings":1,"duration_seconds":28,"with_transcript":1,"with_summary":1},"by_source":{"feishu":{"meetings":1,"duration_seconds":28}},"by_date":{"2026-12-15":{"meetings":1,"duration_seconds":28}}}
```

- 只读工具不写库；与 UI 统计共用同一查询/统计服务。`duration_seconds` 以 `meetings.duration_ms` 为准（与 `get_meeting_audio` 按音轨帧数算出的时长可能略有差异）；`with_transcript` 用 `saved` 后的段数，不以 `docs` 行是否存在判断；`with_summary` 用有效已保存纪要，不以 `minutes` 历史版本数量累加。录制中/恢复中的会议按当前 `duration_ms` 计入（源 `history()` 不过滤状态）；回收站会议不计入。

### 3.7 音频、回听、录音与截图

- **音轨与路径**：源库每轨 `microphone.pcm`/`meeting.pcm` 为 48 kHz、单声道、s16le、无头，`get_meeting_audio` 只返回字节数 >0 的轨；录制中禁止读取。Windows 返回库内绝对路径（如 `C:\Users\<user>\AppData\Local\Shengji\...\Meetings\<UUID>\microphone.pcm`），必须校验规范化后仍在库根下、不是重解析点、文件可读；不返回临时 WAV/转码缓存路径。`seconds` 由 `frames/48000` 或文件字节计算；同一场会议 `meeting.duration_ms` 与各轨时长可能不同，二者不要互相覆盖。
- **播放**：源码回听时按需把 PCM 包 WAV 头生成 `<track>.wav` 缓存再交给 AVAudioPlayer；Windows 可直接用 WASAPI/解码器读取 PCM 或生成临时缓存，但不得改写原始 PCM。`play_meeting_audio` 会切换所选会议、选择/加载该轨并真正发声；同一轨已加载且省略 `seconds` 时，重复调用是“播放/暂停切换”，带 `seconds` 时 seek 后播放；`seconds` 超过时长被钳到末尾（源码 `min`），源码不拒绝负值/非有限，Windows 建议校验并钳到 `[0,duration]`。`pause_meeting_audio` 不清位置；`seek_meeting_playback` 只移动位置，不启动已暂停的播放器；`get_live_recording` 回传 `playing_track`/`playback_position`/`is_playing`。声纹采样进行中 `play` 会被源码静默忽略但仍返回 accepted；Windows 可返回 `BUSY`/`isError` 或保持忽略，需在测试固定。播放是写工具（只读入口不可见），即使它不修改会议数据。
- **录音控制**：`start_recording` 无 `mode` 参数，源实现用默认“房间/自动接入会议音源”会话：`mode=.room` 且 `automaticallyConnectFeishu=true`，启动后自动发现并接入飞书音源；Windows 对应默认采集设置（麦克风 + 目标会议进程回环，飞书/腾讯会议），不暴露任意进程选择。`title` 传给窗口标题；省略时用窗口当前标题（可能被 UI 预填），保存时空白标题落为 `会议录音` 且 `needsAutomaticTitle=true`。`start/stop/reconnect/mark_live_highlight/capture_live_screenshot/add_live_note/pause/test` 成功只代表“已受理”：真正失败（权限、设备、截图、保存）在 UI/`feedback`，客户端须轮询 `get_live_recording`、`list_meetings`、`get_post_meeting_job`、`get_meeting_timeline` 确认。`stop_recording` 后按当前会后模式创建任务；`get_post_meeting_job` 可观察。
- **实时标注**：`mark_live_highlight`、`capture_live_screenshot`、`add_live_note` 在录音中按当前锚点写入；`get_live_recording.annotations` 反映录音窗口内存中的标注，`get_meeting_timeline` 读取已落盘条目。`capture_live_screenshot` 在源中通过 `withoutFloatingBar` 隐藏 HUD 并截取目标屏；Windows 必须用 WGC/DXGI 等等价能力，排除声迹 HUD/悬浮条/提示层，不抢焦点，遵循系统屏幕捕获权限，PNG 落入 `Timeline/<entryId>/screenshot.png`/附件表。`add_live_note` 的时间锚点是异步任务开始执行时的会话时间，而非 HTTP/RPC 接收时刻；文本 trim 后为空会在当前会话报“请输入笔记内容”（MCP 侧无法同步拿到，写入 `feedback`）。
- **预检与试收音**：`get_recording_preflight` 只给 `microphone`/`meeting_audio` 消息与 `checking`；Windows 消息改为“麦克风权限/设备”“会议音源（飞书/腾讯会议/系统回环）”语义，不抄 macOS 设置路径。`test_recording_inputs` 约 3 秒、不保存会议，期间 `checking=true`；`canStartRecording` 不满足 → `当前无法试收音。`。录音、试音、导入、转写、声纹采样互斥（`canStartRecording` 条件）。
- **导入音频**：源用 ExtAudioFile 转为 48 kHz 单声道 Int16 PCM，`mode=.room`、`imported=true`、标题为文件名（去扩展名）、状态 `complete`、只有 `microphone` 轨，不自动转写、不自动命名。Windows 用 FFmpeg/Media Foundation 做同样转换（48 kHz/mono/s16le），保留原始文件策略按 `import.md`/`07-audio`；桌面异步返回 `accepted`，离线同步返回 Metadata；不支持/空音频/转码失败报错，清理半成品。绝对路径与文件授权按 Windows 安全策略校验。

### 3.8 快捷键：Carbon 编码与 Windows VK 转换

- **变更历史**：构建 59 默认 `keyCode=kVK_ANSI_R(15)`、`modifiers=controlKey|optionKey(0x1800)`；构建 62 起（62–66）改为 `kVK_ANSI_E(14)`、`modifiers=shiftKey|cmdKey(0x0300)`，即 `⇧⌘E`。`13-reference/README.md` 明确 Windows 首次默认建议 **Ctrl+Shift+E**，并保留用户已自定义按键。因此 Windows 新建库默认建议取 `key_code=14`、`modifiers=controlKey|shiftKey=0x1200`、`label="⌃⇧E"`（按统一转换表对应 Ctrl+Shift+E；不是把 Carbon 14 当 VK 使用）。若产品验收要求与 66 的默认值逐字节一致，则默认存 `14/0x0300`，实际注册成 Win+Shift+E（不推荐）；两种选择都必须在测试里固定。
- **对外字段**始终是兼容 Carbon 编码：`key_code` 与 `modifiers` 是整数，不用 Windows VK / MOD_* 值；`get_recording_shortcut` 返回保存值/默认与 `label`；`set_recording_shortcut` 接收同一编码并返回 `label`。`label` 按源符号顺序：`⌃`(control)、`⌥`(option)、`⇧`(shift)、`⌘`(command) 后接大写键名；Windows UI/托盘可显示 `Ctrl+Shift+E` 等本地化文本，但 MCP 字段保持源码格式以兼容脚本。
- **键表与 VK 映射**（只允许以下 36 个键；`key_code` 为 Carbon，箭头后为 Windows VK）：

```text
A 0→0x41  S 1→0x53  D 2→0x44  F 3→0x46  H 4→0x48  G 5→0x47  Z 6→0x5A  X 7→0x58
C 8→0x43  V 9→0x56  B 11→0x42 Q 12→0x51 W 13→0x57 E 14→0x45 R 15→0x52 Y 16→0x59
T 17→0x54 O 31→0x4F U 32→0x55 I 34→0x49 P 35→0x50 L 37→0x4C J 38→0x4A K 40→0x4B
N 45→0x4E M 46→0x4D
1 18→0x31  2 19→0x32  3 20→0x33  4 21→0x34  6 22→0x36  5 23→0x35  9 25→0x39  7 26→0x37  8 28→0x38  0 29→0x30
```

- **修饰键映射**：Carbon `controlKey=0x1000` ↔ `MOD_CONTROL=0x0002`；`optionKey=0x0800` ↔ `MOD_ALT=0x0001`；`shiftKey=0x0200` ↔ `MOD_SHIFT=0x0004`；`cmdKey=0x0100` ↔ `MOD_WIN=0x0008`。允许的 Carbon 位掩码为 `0x1F00`；`isValid` 要求 `key_code` 在上表、`modifiers & ~0x1F00 == 0`，且至少含 `controlKey`、`optionKey`、`cmdKey` 之一（仅 Shift 不行；Shift 可与其他组合）。`set_recording_shortcut` 的整数必须能精确放进 `UInt32`，否则 `请提供有效的快捷键键码。`；不满足 `isValid` → `录音快捷键无效。`。
- **读取与写入**：源把 `{keyCode,modifiers}` 的 JSON 存在偏好 `recordingShortcut`；读取失败/缺失回默认；Windows 存设置表（如 `hotkey.recording`），格式仍为 Carbon 对。写入流程：校验 → 转换 → `RegisterHotKey` 等尝试注册（用 `MOD_NOREPEAT` 或自持按键状态抑制连发）→ 成功才持久化并同步主窗/托盘/快捷键文案；与旧键相同可短路成功；占用/系统冲突失败 → `<label> 无法注册，可能已被系统或其他应用占用。请换一个组合键。`，旧键保留且不得覆盖设置。`set_recording_shortcut` 只能在主实例执行；`get_recording_shortcut` 可离线读取。快捷键只在应用运行时全局生效；Windows 注册失败时 UI 显示 issue，不阻断启动。
- **自定义值**：用户已保存的自定义快捷键不因版本升级重置；Mac 偏好不随导入迁移（`import.md`）。`capture` 侧把 Windows 按键事件转为 Carbon 再存，必须覆盖上表 36 键；不支持的键（F 键、方向键、符号键等）拒绝并提示“请用修饰键加字母或数字”。

### 3.9 纪要设置、Skill 与外部发送

**连接与预设**

- 默认 `SummaryConnection`：`remote=false`、`endpoint="https://api.deepseek.com"`、`model="deepseek-flash"`、`sendsImages=false`、`preset=nil`。`displayedPreset`：`remote=false` → `local`；`preset == other` → `other`；否则按 `matches(connection)` 在 `allCases` 中找第一个匹配，找不到 → `other`。`selected_preset` 返回 `displayedPreset`。`connection.preset` 是保存值（可缺省），不要与 `selected_preset` 混同。
- 6 个预设（ID 为 rawValue，必须保留）：`local`（本机离线，非远端，不发送图片），`bailianFlash`（阿里云百炼，远端，模型 `qwen3.8-flash`，endpoint 取百炼工作空间 origin + `/compatible-mode/v1` 或默认 `https://dashscope.aliyuncs.com/compatible-mode/v1`，支持原图），`bailianPlus`（`qwen3.7-plus`，同上），`deepSeekFlash`（`https://api.deepseek.com` + `deepseek-flash`，支持原图），`deepSeekPro`（`https://api.deepseek.com` + `deepseek-v4-pro`，不支持原图，截图文字在本机提取），`other`（远端自定义，endpoint/model 手填；预设层面标记支持原图，实际模型需支持图片）。`applying(preset)` 会设置 `preset/remote`、覆盖 model/endpoint（local/other 不覆盖 model/endpoint），不支持的预设强制 `sendsImages=false`；预设切换且显示预设变化时也重置 `sendsImages=false`。
- `set_summary_settings` 精确条件（按源码顺序）：
  1. `remote===true` 且 `confirm_external!==true` → `启用外部纪要 API 须显式传 confirm_external=true。`
  2. 传 `preset`：非法 → `纪要模型预设无效。`；`preset != other` 且同时传 `endpoint`/`model` → `手动填写接口或模型，请选择「其他」。`；传了 `remote` 且 `remote != preset.isExternal` → `纪要模型预设与 remote 设置冲突。`；然后 `connection = preset.applying(connection)`。
  3. 未传 `preset` 但传 `remote`：只改 `connection.remote`。
  4. 传 `endpoint` 或 `model`：更新对应字段并置 `preset=other`（可先于/后于 preset 分支的检查，按上述顺序）。
  5. 传 `sends_images`：若为 true 且 `connection.displayedPreset.supportsImageUpload == false` → `这个纪要模型预设使用本机提取的截图文字。`；否则赋值。
  6. 更新后的 `connection.remote == true`、与旧连接不同且 `confirm_external!==true` → `更改正在使用的外部 API 须显式传 confirm_external=true。`（所以远端下改 endpoint/model/sends_images 等也需确认；只在完全相同配置上无确认也不算变化；关闭远端/切回 local 不需确认）。
  7. `connection.validated()`：远端时 endpoint 必须是 HTTPS，或 localhost/127.0.0.1/::1 的 HTTP；不得带 user/password/query/fragment；路径自动补 `/chat/completions`；model trim 后 1–150 字、无换行；错误 `请填写有效的 HTTPS API 地址，或本机 HTTP 地址。` / `请填写模型名称。`。
- **不写密钥**：`set_summary_settings` 没有 key 参数，未知的 `api_key`/`key` 字段必须忽略且不得落库；`get_summary_settings` 返回的 `connection` 只有 `remote/endpoint/model/sendsImages/preset`。API Key 只在桌面安全输入框设置，存 Windows 凭据保护存储（Credential Manager/DPAPI 或等价），`providers.secret_ref` 只存引用；Mac Keychain、Qwen 配置和应用签名不导入；日志/错误/配置 JSON/MCP 响应永不出现 key。Qwen 工作空间地址与密钥同理，只通过 UI 保存，`transcribe_meeting(qwen)` 内部读取。

**Skill**

- 默认内置 3 个模板（Active 默认“通用”）：简单 `00000000-0000-0000-0000-000000000002`、通用 `00000000-0000-0000-0000-000000000003`、完整 `00000000-0000-0000-0000-000000000004`；任务化模板 `...0001` 仅在旧迁移/启用时出现。Windows 建库应写入固定的内置 ID/名称与等价正文，`get_summary_settings.active_skill`、`list_summary_skills` 才兼容现有脚本/导入；`SummaryProfile.Style` 只在内置正文完全相等时识别。
- `save_summary_skill`：校验 `name`（trim 后 1–60 字、单行）、`instructions`（trim 后非空、UTF-8 ≤18,000 字节）；`id` 可选，必须是已存在 Skill；新建总数最多 34（含内置）；错误文案见 2.3；**保存后立即 `activate` 新/更新项**，这是 MCP 旧契约（UI 的“保存/设当前”分开，不要照搬 UI 行为）。可编辑/覆盖内置模板；保存后 `profileRevision` 变化。
- `activate_summary_skill`：仅切换 active，校验存在；`list_summary_skills.active` 直接回 `settings.active`（即使指向缺失项），而 `get_summary_settings.active_skill` 在缺失时回退“通用”。`delete_summary_skill`：删除非 active，无 confirm 参数，active 项报错；可删除内置非 active 模板；删除后 active 列表即时变化。Windows 用 `skills` 表唯一 active、事务更新；变更后通知主窗。
- `MeetingSummarySkill.version` 当前为 6；`isCurrent` 见 §3.11。`get_summary_settings.model_presets` 的 title/detail 可本地化（把“在 Mac 上”改为“在本机”等），但 `id` 与顺序必须保持 `local,bailianFlash,bailianPlus,deepSeekFlash,deepSeekPro,other`。

**后续外发**

- `set_post_meeting_mode`：`mode=manual/transcript/transcriptAndSummary`；缺省模型取已存 `automaticTranscriptionModel`，再缺省 `senseVoice`；`mode!=manual` 且模型 qwen 时需 `confirm_external===true`，同时 Windows 如启用 consent 需 Qwen 音频外发同意；该调用本身不发数据，但决定后续录音是否自动发云，不能绕过确认。`transcribe_meeting` 显式 qwen 每次需 `confirm_external===true`（及同意）；`generate_meeting_summary`/`generate_multi_meeting_summary` 在远端连接下每次需 `confirm_external===true`；`set_summary_settings` 开启远端/切换远端/开启发送图片按源码需 `confirm_external`，Windows 若在配置阶段校验发送图片/远端同意，应返回 `NO_CONSENT`。`confirm_external` 不是持久设置：每次外发调用都必须重新显式传，服务端不得缓存上次的 true 自动代填。
- 本地模式（`remote=false`）不要求 `confirm_external`；`sends_images` 在本地/无图片能力预设为 false。远端纪要仍可用本机读图（发送文字）而绝不自动升级为发送原图；是否发送图片只由 `connection.sendsImages` 与预设能力决定，MCP 没有“临时发送原图”参数。

### 3.10 确认、隐私、授权与只读

| 类别 | 工具 | 必需参数/条件 | 缺失文案 |
|---|---|---|---|
| 破坏性确认 | `replace_meeting_transcript_text` | `confirm===true` | `请明确确认批量替换。` |
| 破坏性确认 | `undo_meeting_transcript_replacement` | `confirm===true` | `请明确确认撤销。` |
| 破坏性确认 | `delete_meeting` | `confirm===true` | `请确认要移到废纸篓的会议。` |
| 破坏性确认 | `forget_voice_profile` | `confirm===true` | `请确认删除指定声纹档案。` |
| 破坏性确认 | `remove_glossary_entry` | `confirm===true` | `请明确确认删除。` |
| 破坏性确认 | `delete_glossary_category` | `confirm===true` | `请明确确认删除。` |
| 隐私确认 | `remember_speaker_voice` | `confirm===true` | `请确认允许声迹记住这位说话人的声音。` |
| 隐私确认 | `start_self_voice_enrollment` | `confirm===true` | `请明确确认本人声纹采样。` |
| 特例 | `delete_summary_skill` | 无 `confirm` 参数；只禁止删当前项 | `请先把其他 Skill 设为当前，再删除此项。` |
| 外发确认 | `transcribe_meeting` | 仅 qwen 时需 `confirm_external===true` | `Qwen 云端转写将发送录音音轨至阿里云百炼，请明确传 confirm_external=true。` |
| 外发确认 | `set_post_meeting_mode` | qwen 且 mode≠manual 时需 `confirm_external===true` | `Qwen 自动转写将发送录音至阿里云百炼，请明确传 confirm_external=true。` |
| 外发确认 | `generate_meeting_summary` | 当前连接 remote 时需 `confirm_external===true` | `外部纪要请求须显式传 confirm_external=true；将发送所需的会议资料。` |
| 外发确认 | `generate_multi_meeting_summary` | 当前连接 remote 时需 `confirm_external===true` | `跨会议外部纪要请求须显式传 confirm_external=true。` |
| 外发确认 | `set_summary_settings` | 启用/更改远端时的条件见 §3.9 | `启用外部纪要 API 须显式传 confirm_external=true。` / `更改正在使用的外部 API 须显式传 confirm_external=true。` |

- `confirm` 与 `confirm_external` 语义不同、互不替代：前者确认本机数据被改写/删除（替换、撤销、删除、声纹学习/采集）；后者确认音轨、会议资料或截图原图会离开本机。`confirm=true` 不代表可以外发；`confirm_external=true` 不代表可以删除/替换。二者都只接受 JSON 布尔 `true`；字符串、1、缺失均视为未确认。
- 确认参数是 MCP 层的用户许可声明，不是身份认证。只读入口在工具发现和调用两层都不可见写工具，连 `confirm=true` 也无法进入；源码对只读入口调用写工具只回“未知的声迹工具。”。Windows 在转发 IPC 上还必须按请求模式复核白名单，禁止只读连接借转发通道调用写工具；不同库/不同用户/不同权限级别的连接不得混接。
- **Windows consent**：`06-backend`/`speech.md` 要求声纹与部分外发落本机 consent（`consents` 表、`profiles.consent_at`），`consent.issue` 只能由用户在本机签发；`speech.md` 明确“不得以参数 true 代替授权”，`voice.learn/enroll/bind/review` 内部需要 `consentId`。建议映射如下：`start_self_voice_enrollment`、`remember_speaker_voice`、`review_speaker_voice_match(accept=true)` 需要有效 voice 同意；`transcribe_meeting(qwen)`、`set_post_meeting_mode(qwen非manual)`、`generate_meeting_summary(remote)`、`generate_multi_meeting_summary(remote)` 需要对应 provider/数据类型的既有外发同意；`forget_voice_profile` 按 `confirm` 执行并撤销相关同意。缺少同意时返回 `NO_CONSENT`（先做确认/参数校验再查同意），`confirm`/`confirm_external=true` 不得创建同意。`set_summary_settings` 只写配置，是否在配置阶段（切换远端/sends_images=true）即校验同意由 consent 设计决定；若配置阶段不校验，就必须在实际发送的下一层强制，不能两头都放行。验收需覆盖“有同意/无同意/只读”三条路径，具体签发范围以 `06-backend`、`speech.md` 为准。
- 只读入口仍会返回原话、说话人、本地 PCM/截图路径、归档路径、错误信息；不能向用户宣传“只读=资料绝不外发”。外部客户端可能把返回内容发给它使用的模型，配置页和 `README` 必须提示。只读模式本身不产生外发调用，但会暴露敏感文本与本地路径。
- 删除要可恢复：`delete_meeting` 移到 Windows 回收站/隔离区并保留还原句柄；`remove_glossary_entry`、`delete_glossary_category`、`delete_summary_skill`、`forget_voice_profile` 按各自事务与备份/隔离策略执行；确认后立即生效但不得静默越过锁/忙碌/revision。密钥、凭据、token 永不进 MCP 响应、配置、日志或错误文本；错误里不要拼接带密钥的 URL。

### 3.11 事务、revision 与幂等

- **写入所有权**：主实例持有库级租约并作为唯一写者（或通过单写队列串行）；MCP 离线写仅在无主实例且拿到租约时执行。SQLite 用 WAL、`busy_timeout`、每会议写队列；写事务短、`BEGIN IMMEDIATE`，不在事务中做模型推理、网络、对话框或长文件 IO；跨文件副作用按 `09-data` 用 journal/outbox，提交后发事件。只读连接只读，不迁移、不创建数据根、不写 settings/consents/outbox；数据库版本高于支持范围时只读退出/报错，不能自动降级（`09-data/README`）。
- **MCP 无 requestId**：源码工具调用是一次性请求，没有幂等键。重试语义因工具而异：`replace_meeting_transcript_text` 第二次因 revision/匹配不匹配被拒；`undo` 第二次无 previous；`delete_meeting` 第二次找不到会议；`add_meeting_note`/`add_meeting_highlight`/`import_meeting_glossary`/`start_recording` 等可能重复产生对象或批次（`start_recording` 在 phase 改变后会拒绝，但网络层超时不代表未执行）。客户端不要对未见明确失败的写调用盲目重试；先读列表/任务/版本确认。Windows IPC 可为每次转发生成内部 request_id 用于日志与匹配响应，但不得把它暴露成“重试去重”的承诺；需要幂等时应在上层用 revision/状态检查。`generate_multi_meeting_summary` 与本地/远端模型调用无幂等保护，重复调用可能重复计费/重复生成。
- **revision 对象**：

| 对象 | 源实现 | Windows 要求/建议 |
|---|---|---|
| 文本批量替换 | 预览 token=`SHA256(sortedKeys JSON(matches))`；提交时重算并比对；失败文案见 §3.4 | 可用 `text_previews` 不透明 token，必须绑定文档版本/内容+参数；提交前复核；不部分写；原始 `text` 保留。 |
| 说话人/术语标注层 | `revision` 为原始 transcript 文件 SHA-256；`assignments.count==segments.count` 才生效；不一致整层忽略 | 用 `docs.input_hash`/活动 version + 条目数校验；写入前校验，过期报 `逐字稿已经更新，请重新执行此操作。`；不得把旧标注套到重转写稿。 |
| 纪要 current | `isCurrent = skillVersion==6 && 当前输入 revision == inputRevision && 当前设置 revision == profileRevision`；输入 revision 为解析后 `TranscriptDocument` + `TimelineEntry` 的 SHA-256；设置 revision 为“活动 Skill + 远端 connection”的 SHA-256 | Windows 自生成纪要用 Windows 版本化的输入/设置 hash；`current` 必须随逐字稿、时间轴、活动 Skill、远端设置变化失效；`get_meeting_summary` 返回该布尔，跨会 auto 选稿依赖它。**Mac 导入纪要**：`import.md` 规定作为历史来源，保存原 `inputRevision/profileRevision/source_hash` 但不当作当前证明，`current` 默认 `false`，不自动重生成；重新用 Windows 生成后才按新 hash 计算。若后续实现 Swift 兼容哈希并验证与当前设置一致，可在导入报告升级为 current，但不得默认假设。 |
| 标题防覆盖 | `titleRevision`（UUID）与 `needsAutomaticTitle`；手动保存/生成成功时更新；“如果期间标题被改/快照失效”报 `会议信息已更新，请重新生成标题。`（离线）或 UI 报“AI 重命名未完成…”（桌面） | 写标题事务内 CAS `title_revision`；手动改名优先于在途 AI 命名；`rename_meeting` 清自动命名标志；`rename_meeting_with_ai` 只提交仍匹配快照的结果；`manual_title` 按 `import.md` 维护。 |
| 设置/Skill | 文件锁 `.summary-settings.lock` + 原子写；`settings.active` 唯一；skill 保存/激活分两步（MCP 合并） | `settings`/`providers`/`skills` 事务更新；active 唯一索引；密钥引用不导出；并发生效与主窗刷新；`get_summary_settings` 不返回 secret。 |
| 术语批次 | `stage` 写 `Glossary/Inbox/<UUID>.json`，批准后才 `merge`；批次条目校验失败整批拒绝；`merge` 处理重名/冲突策略 | `term_batches` pending 事务；确认/拒绝/合并与词库写入同事务；坏批次读取跳过；不把 pending 参与校对。 |
| 归档 | 托管区校验和+文件锁；冲突停写保留原文件；状态文件记录 issue | 按 `09-data`/`import.md`/`ObsidianSync` 66 实现；`archives` 映射、CAS 文件摘要；冲突返回明确文案，不覆盖用户手写区。 |
| 任务 | 阶段 queued→…→complete/failed（66 加 cancelled；Windows 加 committing）；重试 failed（66 也接受 cancelled）；attempt 递增、旧 attempt 结果拒绝 | `jobs`/`checkpoints` 事务；同一会议同模型唯一活动任务；取消/提交门；重启恢复；MCP 的 `get_post_meeting_job`/`retry_post_meeting` 映射。 |

- **主实例 10 秒限制**：源码桥接固定 10 秒。桌面路径下同步执行的动作（特别是 `archive_meeting`、`proofread_meeting_transcript`、`replace_meeting_transcript_text`）必须在 10 秒内响应，否则 MCP 回 `APP_TIMEOUT` 而主实例可能已完成，客户端重试有重复风险。Windows 可将长动作改为内部 Job，但必须保证对外返回时机/字段与源契约一致：`archive_meeting` 返回 `archive_path` 意味着要等完成；`proofread` 返回 `updated` 也意味着要等终态；无法满足时需延长该工具的 IPC deadline 并在测试中明确（不能悄悄改变成功字段）。`transcribe_meeting`、`reidentify_meeting_speakers`、`generate_meeting_summary`、`rename_meeting_with_ai` 在桌面分支已异步返回 accepted，应保持。
- **导入与 current**：Mac 导入文件中的 `analysis-*.json` 可能带 `inputRevision/profileRevision/skillVersion`；`import.md` 要求保留原值、标记历史。`get_meeting_summary` 对历史返回 `current:false`；`get_multi_meeting_context` 的 `auto` 因此优先逐字稿（若有），`content:"summary"` 才强制取历史纪要；`generate_meeting_summary` 不自动重生成历史纪要，需显式调用。`skillVersion` 未知（>6 或任务版本）按历史/不支持处理，不能误报 current。
- 导入/新建的 `started_at`、`duration_ms`、`source`、`status` 映射和 Mac Swift epoch 换算以 `import.md` 为权威；MCP 适配层不得二次偏移时间。Windows `meetings.status`（`active/saving/complete/interrupted/trashed`）到 MCP 的映射见 §4.5；回收站会议不出现在列表/读取中。

### 3.12 归档（显式与隐式）

- 显式 `archive_meeting` 必须成功或返回明确错误；隐式归档（重命名、加笔记/重点、改说话人、校对、替换、纪要保存等触发的 `GeneratedMeetingArchive.refresh`）是**尽力而为**：失败只记录 issue/日志，不回滚已提交的逐字稿/纪要，也不让原 MCP 写操作失败（源实现如此）。不要把隐式归档错误误报成主操作失败。
- 归档内容与托管区规则以 `09-data/README`、`import.md`、`ObsidianSync.swift`（66）为准：保留用户手写区、任务勾选、外部内容编码/CRLF；受管区校验和；附件相对路径 `声迹附件/<meetingId>/<entryId>.png`；改名/冲突/并发修改停止覆盖并保留原文件；不批量清理旧笔记；无 Obsidian 也可写入 Markdown。Windows 归档路径来自本机设置/用户选择，不继承 Mac `archive-status` 旧路径；旧 Mac 归档笔记靠托管区会议 ID 认领。
- 归档模型选择：`archive_meeting` 显式 `model`（或默认 fireRed/senseVoice）必须有非空稿，不会自动回退；内部 refresh 可在无指定模型时按 previous/queued/全部模型顺序找稿。纪要匹配优先当前模型，否则用最近一份跨模型纪要并加“旧纪要”说明；截图条目缺失会报错并保留原文件。

## 4. Windows 实现建议

### 4.1 进程、入口与线程模型

- 一个 `Shengji.exe` 承载 GUI、MCP CLI、worker。入口最前面分派 `--meeting-mcp`/`--glossary-mcp`：在解析 Tauri/WebView、创建窗口、注册录音/托盘、申请单实例之前执行；stdio 进程不创建窗口、不弹控制台（GUI 子系统 exe 在父进程重定向 stdio 时仍可读写管道；不得 `AllocConsole`）。stdout 只交给协议 writer，日志/panic hook 写 stderr；正常 EOF 返回 0，启动参数/库错误返回 2。
- 建议 Rust 结构：协议与注册表在 `crates/integration/src/mcp`（`protocol.rs`、`tools.rs`/schema 常量、`actions/*`、`bridge.rs`、`glossary.rs`），业务动作复用 `crates/domain` 与既有端口，不直接复制一份 SQL；`apps/desktop/src-tauri` 只负责启动主实例的 pipe 服务、把转发请求投递到主线程/领域命令、监听变更并刷新 UI。`tools` 注册表直接嵌入 `09-data` 三份 JSON 的 schema/description/annotations（或由同一构建脚本生成），并有测试与参考 JSON 做解析后深比较，避免手抄 `required`/`enum` 顺序漂移。
- 主实例在解析库、拿到库租约、初始化设置/日志后启动本地 IPC 服务；MCP 入口不启动该服务。库以 `canonical_root` 的 SHA-256 标识；库级锁/单实例按 `当前用户 SID + 库哈希 + 发行通道` 命名（`04-arch`），测试库与正式库、不同用户完全隔离。数据库打开、迁移、备份由主实例/写租约持有者负责；只读 MCP 进程不迁移。
- SQLite：只读工具用 `SQLITE_OPEN_READ_ONLY` 连接（`busy_timeout`、WAL 可读），不执行 DDL/迁移、不创建库根或空库；库不存在/未初始化时返回空集合与默认设置（`list_meetings []`、统计 0、内置术语分类、默认纪要设置等），而不是报错或落盘。写操作：无主实例时先获取库租约，必要时执行迁移（迁移失败恢复备份），再走短事务；主实例运行时由主实例唯一写入。数据库版本高于支持范围：只读入口报错退出/工具 `INVALID_ARGUMENT`，禁止自动降级。
- 依赖建议：`serde`/`serde_json`、`rusqlite`、`windows`（NamedPipe/`RegisterHotKey`/Token/时区）、`tokio` 或受控线程、`sha2`、`time`/`chrono`、`unicode-segmentation`（字素计数）、IANA 时区映射库；不要为 MCP 引入 shell 解释或网络监听。工具分发层只做参数校验、DTO 映射、权限/确认/consent 校验与错误码包装；状态机、revision、事务、归档、模型/任务队列复用领域服务。
- 配置：`mcp.config {mode:'readonly'|'write'|'glossary'}` 读取当前 exe 路径（安装后真实路径）生成 1.7 的 JSON；真实路径含空格、中文、反斜杠时由 JSON 序列化处理。只读/读写/术语三种模式各自生成；验收构建可带 `--test-library` 真实绝对路径，正式版绝不生成该参数。配置中不包含任何密钥。

### 4.2 与桌面主进程的本地 IPC（推荐命名管道）

- **选型**：优先 Windows 命名管道（`\\.\pipe\...`）；`04-arch`/`09-data` 允许按用户管道转发。不要监听 TCP/HTTP 端口，也不要跨用户/跨会话连接。若工程已统一用 AF_UNIX（Win10 1803+），可保持同样消息与安全约束；不要在未验证的系统上依赖它。源码的 `.meeting-mcp/current.json + 请求/响应文件` 是 Mac 实现细节，Windows 用管道可避免文件轮询/残留；若为了排查保留文件，仍须满足 1.5 的 0700/属主/普通文件/2MB/10 秒/过期清理规则。
- **命名与身份**：管道名至少包含用户 SID、库哈希、发行通道、权限级别，例如 `\\.\pipe\shengji-mcp-ro-<sid>-<libhash8>-<channel>` 与 `...-rw-...`（或同一管道在握手/请求中强制携带并校验 `mode`；推荐分离 + 服务端双重校验）。ACL 只允许当前用户；设置 `PIPE_REJECT_REMOTE_CLIENTS`，使用 `PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT`；服务端用 `GetNamedPipeClientProcessId` + 进程令牌校验客户端 SID 与用户一致。拒绝其他用户、其他库哈希、其他通道/权限级别的请求，不把库路径或密钥回给客户端。
- **消息**：长度前缀（如 4 字节 LE）+ UTF-8 JSON（或换行 JSON，需保证单行 ≤2MB）。请求建议 `{request_id, tool, arguments, mode:"readonly"|"write", library_hash, expires_at_ms, client_pid}`；响应建议 `{request_id, ok:true, content:<工具结果对象>}` 或 `{request_id, ok:false, error:{code,message}}`。等价于源码 `{content}`/`{error}` 语义；请求上限 2,000,000 字节，响应可放宽到 32MB 或流式分片（多会上下文/100 段逐字稿可超过 2MB；源码只限制请求）。每个请求 10 秒 deadline（可按长工具单独调整，见下）；超时、EOF、管道断开都要回收资源，不得重放有副作用请求。
- **服务端**：主实例创建管道实例并循环接收；请求投递到主线程/领域 actor 调用 `MeetingMCPActions`（带 `desktop` 状态），不创建第二个录音会话、不再取租约。主实例按模式白名单复核 `tool`：只读管道只允许 L 的 3 个工具（`get_live_recording`、`get_recording_preflight`、`get_self_voice_enrollment`）；写管道允许全部 68（其中 L 也可经写连接转发）；术语入口不接管道。任何写工具在只读管道都必须拒绝（`UNKNOWN_TOOL`/`READ_ONLY` 且不执行）。校验确认/consent、运行状态和 revision 的逻辑仍在领域动作中，转发不是绕过的后门。
- **客户端路由**：MCP 进程先确定模式：R/O 直接执行；L/M 直接连接 `ro`/`rw` 管道（只读 L 用 ro，写 M 用 rw）；F 先尝试取库租约——成功则本地执行并释放，失败（主实例持锁）再连接 rw 管道。管道不存在/连接拒绝/主进程已退出 → `APP_REQUIRED`；连接/写后 10 秒内无响应 → `APP_TIMEOUT`；响应解析失败/协议不匹配 → `APP_PROTOCOL`。不要因为管道忙自动降级为绕过租约直接写库。
- **并发与长动作**：允许每个权限级别多个管道实例（多客户端），但同一库的写操作必须由主实例串行/按会议排队；主实例 UI 线程不得被同步长动作卡死。`start_recording`/`transcribe_meeting`/`reidentify_meeting_speakers`/`generate_meeting_summary`/`rename_meeting_with_ai` 等桌面分支本身异步返回 accepted，应保持；`archive_meeting`、`proofread_meeting_transcript`、`replace_meeting_transcript_text` 等必须同步返回结果，源码桥 10 秒超时。若实现上超过 10 秒，建议把 `archive_meeting`/`proofread` 的该请求 deadline 显式放宽（例如 30–60 秒）并在 QA 记录，或保证主流规模 <10 秒；不能让主实例完成后客户端只看到超时却无法确认结果，更不能让客户端盲目重试。
- **生命周期**：主实例正常退出/崩溃时关闭管道并释放租约；CLI 下次连接失败回 `APP_REQUIRED`，不会误执行。F 类在 CLI 内执行时持有租约到动作完成（包括长转写/纪要/归档），防止主实例同时启动；O 类不占租约但用 DB 事务/文件锁保护。若客户端中途断开，已提交的写不回滚、异步任务继续；源码无取消 RPC，不要虚构取消成功。
- **安全**：管道同用户、同库、同通道；拒绝跨权限级别混接（`09-data`）；不记录 arguments 中的原话/路径/密钥，只记录工具名、耗时、匿名错误码/request_id；响应错误只给用户可读文案与内部 code，不带 provider 原始响应或堆栈。`--test-library` 的库哈希与正式库不同，使验收进程无法连正式管道；正式版不创建/接受 `--test-library`。

### 4.3 只读离线、写操作需求与错误码

| 运行需求 | 工具类别 | 无主实例 | 主实例运行 | 说明 |
|---|---|---|---|---|
| 纯离线读 | R（18） | 直接读库/文件，返回结果 | 直接读；不转发 | 不取租约、不写库、不迁移；库缺省给空数据；`get_recording_shortcut`、`get_archive_settings` 等读本机设置。 |
| 主实例读 | L（3） | `APP_REQUIRED` | 经 ro/rw 管道转发 | 窗口内存/设备/采集中状态只在主实例。 |
| 主实例写 | M（18） | `APP_REQUIRED` | 经 rw 管道转发 | 录音控制、播放、声纹登记/学习、说话人 UI 操作、快捷键设置等。 |
| 租约写 | F（23） | 取租约成功后直接执行 | 租约被占，转发 rw 管道 | 包括重命名、笔记/重点、说话人改名/改派、转写/重识别、单会纪要、归档、删除、导入音频、恢复稿、声纹/术语/会后模式/归档目录、AI 标题、校对、替换/撤销。 |
| 无租约写 | O（6） | 直接执行 | 源实现直接执行（可发变更事件） | 跨会总结、设置、Skill、待审术语导入；不要求主实例，不能因此缺失确认/consent/事务。 |

错误码映射（协议错误保持 1.3 的 JSON-RPC code；工具错误用 `result.isError:true`，建议 text 前缀 `CODE: ` + 源码/本地化文案；`mcp_smoke.py` 不要求前缀，但应保留可识别中文关键字）：

| 建议 code | 触发 | 保留的核心文案 |
|---|---|---|
| `APP_REQUIRED` | 无主实例而工具为 L/M，或 F 无法取租约且无可用转发 | `没有可用的声迹窗口。请打开使用这个录音库的声迹。` |
| `APP_TIMEOUT` | 10 秒（或该工具约定 deadline）内无响应 | `声迹窗口超时。请在声迹确认当前状态，再重试。` |
| `APP_PROTOCOL` | 主实例返回无效对象/版本或库身份不符 | `声迹窗口返回了无效的 MCP 响应。` |
| `CONFIRM_REQUIRED` | `confirm` 或 `confirm_external` 缺失/不为 true | 3.10 对应原文 |
| `CONSENT_REQUIRED` / `NO_CONSENT` | 启用本地 consent 后缺少对应同意 | 建议 `缺少本机授权：请在声迹中确认后再试。`（不得用 true 代替） |
| `INVALID_ARGUMENT` | 缺必填、类型/枚举/范围/UUID/日期错误、参数组合冲突 | 第 2/3 节原文（如 `缺少有效的 meeting_id。`、`转写模型无效。`） |
| `NOT_FOUND` | 会议、逐字稿、纪要、任务、Skill、术语、声纹、归档目录/文件不存在 | 例如 `找不到这场会议。`、`这场会议还没有该模型的逐字稿。`、`找不到这个 Skill。` |
| `STALE_REVISION` | 预览令牌/标注层/标题/概览快照失效 | `逐字稿或替换条件已变化，请重新预览。`、`会议信息已更新，请重新生成标题。` 等 |
| `BUSY` | 主实例/会议正在录制、转写、导入、改名、生成纪要、会后任务进行中，或租约不可用 | `这场会议正在录制或整理，请稍后重试。`、`请等会后整理结束。`、`这个录音库已在运行，请使用已打开的声迹。` 等 |
| `UNKNOWN_TOOL` | 未知工具或只读入口下的写工具 | `未知的声迹工具。`（不暴露“只读禁止”，不泄漏工具存在） |
| `ARCHIVE_CONFLICT` | 归档多篇同会笔记/托管区被改/文件被并发修改/同名非普通文件等 | `ObsidianSync` 原文，保留原文件 |
| `CANCELLED` / `INTERNAL` | 任务被取消；未预期异常 | 用户可读文案；不返回堆栈/密钥 |

- 只读模式额外要求：不得因为“读”而写库/写设置/写 outbox/建目录/迁移；`list_meetings` 在空库返回 `[]` 而非创建库；`get_summary_settings` 不触发旧配置迁移写回（源码只内存迁移）；`get_archive_settings`/`get_recording_shortcut` 不写默认值。`get_meeting_audio`/`get_meeting_timeline` 返回的本地路径仍属敏感信息，见 3.10。
- 写操作需求逐工具见附录 M/F/O 标记；补充：`forget_voice_profile`、`set_post_meeting_mode`、`set_archive_directory`、`save_glossary_entry`、`remove_glossary_entry`、`create_glossary_category`、`delete_glossary_category`、`import_meeting_audio` 走 F（桌面运行时经管道、无主实例可离线）；`set_summary_settings`/Skill/`generate_multi_meeting_summary`/`import_meeting_glossary` 走 O，Windows 保持无主实例可用，若在主实例运行时也选择转发，必须在转发失败时能安全回退且不重复执行。

### 4.4 MCP 握手版本差异

| 版本 | 客户端可能依赖 | 本服务行为（会议/术语相同） |
|---|---|---|
| `2024-11-05` | 最初版 stdio/MCP：initialize、tools/list、tools/call；可能只读 `content[].text` | 正常握手；返回 `structuredContent` 与同内容 `text`（旧客户端忽略前者）；不依赖版本分支。 |
| `2025-03-26` | 工具 annotations、audio content、progress 等 | 返回 21/68 工具及三元 annotations；不发送 progress/audio；无服务端请求。 |
| `2025-06-18` | structured tool output 等；可能关注 `structuredContent`/schema | 同左；tools 不声明 `outputSchema`，但 `structuredContent` 已是返回值对象。 |
| `2025-11-25` | 当前推荐版本；客户端可能做版本校验 | 原样回显；能力仅 `tools:{}`；无 instructions/resources/prompts。 |

- 协商规则：客户端传 `protocolVersion` 为上述任一值则原样回该值；缺失或不在列表则回 `2025-11-25`。没有按版本切换工具集、schema、错误码或 `notifications/initialized` 要求的行为；所有版本都必须先 initialize、再发无 id 的 `notifications/initialized`，才能 list/call；`ping` 始终可用。`serverInfo.version` 固定 `1.0.0`，`serverInfo.name` 分别为 `shengji`/`shengji-glossary`。
- 不支持的 MCP 能力：JSON-RPC 批量数组（源码按非法 JSON）、资源/提示/采样/根、日志、进度通知、取消通知、`nextCursor`、工具 `outputSchema`、elicitation、tasks；收到未知通知（无 id）静默忽略；收到未知请求方法回 -32601（未初始化则 -32002）。客户端若只支持旧版并只解析 `content`，仍能拿到与 `structuredContent` 相同的 JSON 文本（成功时 text 为 JSON 字符串；术语入口 text 为自然语言确认，无结构化对象，旧客户端与新客户端一致）。
- 测试要覆盖四个版本 + 一个未知版本（回 2025-11-25）+ 缺失 `protocolVersion`；同时覆盖 `initialize` 后不发 `notifications/initialized` 必须 -32002，避免实现“宽松自动初始化”导致与源码/测试不一致。

### 4.5 数据模型映射与 JSON 输出

以 `crates/store/migrations/001-initial.sql`、`002-windows.sql` 和 `import.md` 为存储基线；MCP 是适配层，不另建第二套状态。关键映射：

| MCP 对象/字段 | Windows 存储与转换 |
|---|---|
| 会议 `id,title,started_at,duration_seconds,source,status,tracks` | `meetings.id`（大写 UUID）、`title`、`started_at`（ISO UTC，输出同格式）、`duration_ms/1000.0`、`source` 直接输出、`status` 按下方映射、`tracks` 按源派生：`imported` 或 `room` → `[microphone]`，`feishu`/`tencent` → `[microphone,meeting]`（不要因缺文件隐藏轨；`get_meeting_audio` 另按实际非空轨过滤）。 |
| `status` | `active`/`saving` → `recording`；`complete` → `complete`；`interrupted` → `recovered`；`trashed` 不出现在列表/读取（按 id 读 → `NOT_FOUND`）。内部 UI 可显示“中断/恢复”，MCP 保持源三值。`get_meeting_audio`、写前置检查把 `active/saving` 当录制中；`delete_meeting` 可删除 `complete/interrupted`。 |
| 时间轴 `entries[]` | `entries` 表；`seconds=time_ms/1000.0`、`kind`、`text=body`（截图无 text 键）；`image_path` 仅 `screenshot`，由 `attachments.path` 解析为绝对路径（并校验存在/可读/普通文件，否则报 `找不到时间轴中的截图`）。排序按 `(time_ms, id 大写)` 与源码一致；`ord` 可用于 UI 事件顺序，但 MCP 同秒并列需回退 id。 |
| 转写 `segments[]` | 活动 `docs`（每会议每模型一个 active）；`segments.ordinal-1` → `index`；`start_ms/end_ms` `/1000.0`；`track`；`speaker_id`；`speaker` 由 `speakers` 表查名，缺失→`待确认`；`raw=false` 用 §3.3 的 66 隐藏条件过滤；`text` 原始/`textForOutput`；`possible_echo`；`reference` 按 `ordinal` 计。`textForOutput` 的术语/金额/旧稿待核对后缀按 `speech.md` 与 `segments.glossary_text/amount_text/manual_text/details_json` 重建。`docs.input_hash`/`revision` 用于标注层与替换令牌一致性，不直接输出。 |
| `get_meeting_speakers` | 活动 doc 的 `speakers`；`segments` 为该 speaker 的段数（含隐藏段）；`voiceMatch` 由 `speakers.match_state/profile_id` + `profiles`（名称、confidence）组装；`voiceMatchDeclined` 对应 rejected；`confirmedByUser` 对应 manual/confirmed；不要输出内部 `isConfirmedName` 或向量。 |
| 纪要 `markdown,generated_at,current` | 每模型活动 `minutes`（`body`、`generated_at`）；`provider='mac-import'` 的导入纪要按历史来源，`current=false`；Windows 生成的按 `input hash + 活动 Skill + 远端 connection` 计算，可用 `minutes.source_hash`/`findings_json`/`skill_snapshot` 记录。`get_multi_meeting_context` 用每模型活动 `minutes` 中 `generated_at` 最新者，不遍历历史 revision 列表。 |
| 音频 `tracks[]` | `tracks` 表：仅实际音频文件字节数 >0 的轨（`frames` 与文件长度一致）；`path`=库根下相对路径解析成绝对 Windows 路径（校验库根、重解析点、普通文件）；`seconds=frames/48000.0`（或与文件字节一致的值）；`format="s16le"`、`sample_rate`、`channels` 取行值并校验源口径（48000/1）。录制中（active/saving）拒绝。 |
| 统计 | 直接聚合 `meetings` + active `docs`/非空 `segments` + 活动 `minutes`；`with_transcript` 按“任一模型活动稿段数非空”，`with_summary` 按“任一模型有活动纪要”；`by_date` 用 `started_at` 转本机 IANA 日期；排除 trashed；`duration_seconds` 用 `SUM(duration_ms)/1000.0`。 |
| 纪要设置 | `settings`/`providers`/`skills`：`connection={remote,endpoint,model,sendsImages,preset?}`（`send_image`→`sendsImages`）；`active_skill` 为活动 Skill 的 `{id,name,instructions}`（`body`→`instructions`）；`selected_preset` 按 §3.9 计算；`model_presets` 为静态 6 项；默认无记录时用源默认值/内置模板。API Key 只存引用/凭据库，MCP 永不读取或输出明文。 |
| 术语 | `categories`（内置 3 个 + 自定义，保持顺序）、`terms`（`standard`、`policy`、`variants_json`、`aliases_json`、`confirmed_json`、`note`、`category_id`）、`term_batches`（pending + payload）。`get_meeting_glossary` 过滤后分页、附带全部 categories；`list_glossary_imports` 只读 pending 批次；`import_meeting_glossary` 只写批次；`save/remove/category` 事务写正式表。过滤大小写用 Rust Unicode fold（SQLite `NOCASE` 只处理 ASCII，不够）。 |
| 声纹 | `profiles`/`samples`/`consents`；`list_voice_profiles` 只输出 `{id,name,is_owner}`（`is_owner` 为 Windows 本机本人档案；Mac `isOwner` 不导入）；`forget` 删除档案/样本并撤销 consent；`remember/start enrollment` 按 `speech.md` 2.6/2.8，MCP 只返回受理状态/进度。 |
| 会后任务 | `jobs`（`kind='post_meeting'`，`id`=meeting id，`model`、`mode`、`stage`、`error_json`）；MCP `job` 只输出源字段 `{id,model,mode,stage,error?,refreshCloudDraft?}`；`stage` 可含 66 `cancelled`/Windows `committing` 扩展；`retry` 把 failed（可选 cancelled）置 queued；`delete` 前按 `canDeleteRecording` 与前置检查阻止进行中任务（66 还阻止正在停止转写）。 |
| 归档 | `settings` 的归档目录；`archives` 记录每次同步的路径/块哈希/状态；`archive_meeting` 同步写文件并提交 `archives`，错误保留原文件；`get_archive_settings` 只读设置，不读 Mac `archive-status.json`；`import.md` 规定归档不导入/不自动写。 |
| 路径与安全 | DB 存相对路径；输出转绝对路径时做库根规范化、拒绝 `..`/符号链接/junction/重解析点逃逸、拒绝非普通文件；截图/PCM/附件必须属于该会议；归档目录是用户选择的库外目录，按用户授权和归档协议校验。 |

- **输出构造**：为每个工具写独立 DTO/mapper，显式编排字段（不要直接把内部行或 `SELECT *` 序列化）；按 2.1 处理 camelCase/snake_case、可选键省略、null、UUID 大写、ISO UTC 秒、秒/毫秒转换。`structuredContent` 必须是 JSON 对象；`content[0].text` 为同一对象的 JSON 字符串（术语入口除外，按 1.6）。内部进度、attempt、原始 provider 响应、文件哈希、secret_ref、consent 详情等不进入 MCP 返回，除非工具 schema/字段明确要求。
- **只读实现**：用只读连接/只读文件打开；不要为了计算 `current` 或过滤而写缓存、迁移、补默认行、更新 `last_opened`；`get_summary_settings`/`get_meeting_glossary` 在文件/记录缺失时返回默认/空；`get_live_recording` 等从主实例内存读。读到并发写入中的 SQLite 时靠 WAL/`busy_timeout` 给一致快照；文件附件读取先校验存在，再打开。
- **Mac 导入衔接**：`startedAt` Swift epoch→Unix；`duration`→`duration_ms`；Mac `status` 按 `import.md` 落 `interrupted`；analysis 保留原 revision/来源并标历史（`current=false`）；Mac preferences（归档目录、会后模式、快捷键、自动模型等）不迁移，Windows 用本机默认/设置；`summary-settings` 的 connection/密钥不导入；导入后的 `list_meetings`/`get_meeting`/`get_meeting_transcript`/`get_meeting_timeline`/`get_meeting_audio` 应能通过 fixture 断言。
- **跨规格一致性**：`import.md` 管导入布局/哈希/历史标记；`speech.md` 管逐字稿/术语/声纹/consent/异步 Job；`06-backend` 管内部端口/错误；本文件管 MCP 对外字段、路由、确认与兼容。内部端口名（如 `mcp.serve`、`mcp.config`、`settings.*`、`voice.*`、`minutes.*`）可以不同，但对外 JSON 字段、工具名、错误语义必须按本文件。

### 4.6 测试计划（对照 `mcp_smoke.py` 与 `15-fixtures`）

**A. `mcp_smoke.py` 契约**

- 使用验收版 exe 与一次性库：`python 11-qa/mcp_smoke.py <验收版exe> --prepared-lab <Shengji-QA-开头的绝对目录>`。`--prepared-lab` 必须是已按 Windows 导入流程从 `15-fixtures/Mac-Example` 导入的 SQLite 库；无参数临时样例模式只适用于能直接读 Mac 目录布局的实现，Windows SQLite 验收走 `--prepared-lab`。禁止指向正式库。`--test-library` 路径由脚本追加在 mode 参数之后（`--meeting-mcp [--read-only] --test-library <dir>`、`--glossary-mcp --test-library <dir>`）。
- 脚本一次向 stdin 写入 initialize、`notifications/initialized`、tools/list 和 N 个 tools/call，随后关 stdin；要求：`len(records)==len(req)-1`、每个请求恰好一响应（通知无响应）、`id` 对应、进程退出码 0、总时长 <35 秒、stdout 每行都是 JSON 对象（不得混日志）。
- 断言：写入口 tools/list 68 个且 `name→inputSchema` 与 `meeting.tools.json` 完全相等；术语入口 1 个且与 `glossary.tools.json` 相等；只读入口 21 个且与 `readonly.tools.json` 相等。只读 `list_meetings({"query":"新品设计评审"})` 得 1 场；`get_meeting_statistics({})` 得 `totals.meetings==1`、`abs(duration_seconds-28)<0.05`；只读调用 `rename_meeting({})` 必须 `isError`/协议错误（源码为 `isError`）；`get_meeting_transcript(meeting_id, model="senseVoice", offset=4, limit=1)`：`total==8`、`row["reference"]=="[00:12 T5]"`、`"许宁" in row["text"]`、`row["speaker"]=="林晨"`；`get_meeting_timeline(meeting_id, model="senseVoice")`（多传 `model`）必须成功且 `len(entries)==3`。任何 schema 字段顺序/枚举/必填不一致都会失败。
- 额外确认：只读入口的 `tools/list` 不出现 47 个写工具；只读直接调用写工具（即使参数合法）都失败且库/文件哈希不变；`get_meeting_timeline` 的额外参数被忽略；`initialize` 后未发 `notifications/initialized` 时 tools/list 为 -32002（smoke 虽总会发送通知，但需单独测）；空库/缺库只读给空数据不落盘。

**B. fixture 与业务断言**

- `mcp-transcript.json`：8 段；`reference` 按 0 基段号+1，`[00:00 T1]`…`[00:21 T8]`；T5 `seconds=12`、speaker 林晨、文本含“许宁负责，周五寄出”；T6 `seconds=15.4`、speaker 许宁、`[00:15 T6]`；`possible_echo=false`；`speaker_id` 保留 `a`/`b`；`raw=false` 输出 `textForOutput`，`raw=true` 可读原始文本且不应出现校对后缀；隐藏/恢复/待核对段按 66 条件测（构造 `echoDuplicate/echoRestored/priorEditsNeedReview` 组合）。
- `mcp-statistics.json`：`timezone`、`totals`、`by_source`、`by_date` 字段名与值；测试机设为 `Asia/Shanghai` 时 `by_date` 为 `2026-12-15`；再测跨日/跨时区边界（23:30 UTC 属于次日本地）与 `from/until` 半开区间；`duration_seconds` 与 `mcp-statistics.json` 允许浮点容差。
- `expected.json`：3 个时间轴条目（5s screenshot、8s note、12s highlight）排序与字段；T5/T7/T8 引用；T6 额外承诺不应被错误归给林晨；`get_multi_meeting_context` 的 `content:"transcript"` 与 `content:"summary"`（导入历史 `current=false`）分别断言；单会 `generate_multi_meeting_summary` 应报 2–30 错误。
- `mcp-answer.json`：外部助手回答场景，不是服务端返回；用 T5 得到“许宁、周五”，不得引用 T6；对应 `11-qa` E19 的回放/问答演练。
- 参数边界：`from/until` 日期格式与 `from>=until`；`offset` 超总数/负数；`limit=0/101/非整数`；`model` 省略/fireRed 已装/未装/非法；`raw` 隐藏回声；`search` 空、`whole_words` 中英文边界、大小写、replacement 为空、`segment_index` 越界/显式 null；`undo` 无上一版；`restore` 无上一版；`add note` 时间越界/空文本；`rename speaker` 重名/空名；`assign` null/未知 speaker；`review` 无匹配；`delete`/`forget`/术语删除无 confirm；`transcribe(qwen)`/`generate_*`/`set_post_meeting_mode` 缺 confirm_external；`set_summary_settings` 预设冲突、手填 endpoint、sends_images 不支持、远端切换确认；`save_summary_skill` 保存后 active 变化、超限/超长；`delete_summary_skill` 当前项拒绝；`set_archive_directory` 不存在/非目录/重解析；`set_recording_shortcut` 无效键/仅 Shift/占用；`archive_meeting` 无目录/无稿/冲突/多篇笔记/托管区被改。

**C. 协议、转发与安全**

- 协议：4 个支持版本、未知版本回 `2025-11-25`、缺 `protocolVersion`；非法 JSON/顶层数组/超 2,000,000 字节回 -32700（`id:null`）；缺 `jsonrpc`/`method` 回 -32600；未初始化 -32002；未知方法 -32601；`ping`、通知、`id` 类型（string/number/0/null）；pipelined 输入按顺序处理；stdout 无日志、stderr 有诊断；EOF 退出 0；启动参数错误退出 2。
- 只读反测：按 `11-qa/README`，在一次性库中**用有效参数逐个调用 47 个写工具**（不能只传空参数），全部失败且库/文件/设置摘要不变；21 个只读工具全部可发现；确认 `get_live_recording/get_recording_preflight/get_self_voice_enrollment` 无主实例时 `APP_REQUIRED`，其余 18 个无主实例可读。
- 主实例转发：启动真实主实例后，L/M/F 经管道成功且 UI 状态同步（改名、笔记、会话列表、播放、录音）；只读管道调用写工具被拒；不同用户/不同库/不同通道/错误 mode/错误 library_hash 拒绝；无主实例时 M 与 L 返回 `APP_REQUIRED`；主实例崩溃/退出后立即返回 `APP_REQUIRED` 而非卡死；超时返回 `APP_TIMEOUT`；请求 >2MB 拒绝；响应大小上限；并发多个只读客户端与一个写客户端；同一会议写队列不交错。
- 安全/隐私：只读/写/术语配置、响应、stderr、日志中不出现 API Key/密钥/密钥 URL；`set_summary_settings` 传 `api_key`/`key` 不落库不返回；Mac Keychain/密钥不导入；只读可返回原话/本地路径的提示不误导；consent 开启时无同意返回 `NO_CONSENT`、有同意+confirm 才外发；`forget` 撤销同意；错误不泄露堆栈/provider 原文；管道 ACL/拒绝远程客户端；不启动监听端口。

**D. Windows 专项**

- `--test-library`：验收版必须带隔离库；正式版拒绝；相对路径、正式库本身/父子目录拒绝；路径含空格/中文/长路径；测试库设置、模型、声纹、密钥、管道、模型缓存与正式库隔离；干净库首次启动不扫描其他目录、不自动发云。
- 导入后验收：Mac `startedAt` 换算示例（`2026-12-15T02:14:35Z`）、`duration_ms=28000`、`source=feishu`、状态映射、8 段/T5、3 条时间轴、统计；归档复制旧 Mac 归档后能认领、改托管区停写；不继承 Mac 归档路径/快捷键/密钥。
- 快捷键：默认（建议 Ctrl+Shift+E → 14/0x1200/`⌃⇧E`）、自定义、读回；Carbon=14 不得直接当 VK；`Modifiers` 逐位转换；占用失败保留旧键；Shift-only 拒绝；UI/托盘/自动化文案同步；重启后保留。
- 录音/截图/播放：无主实例时控制类 APP_REQUIRED；有主实例时 start→poll→stop→保存、自动会后任务、播放/暂停/seek 语义、同轨重复 play 的切换、截图不含 HUD、试收音约 3 秒、预检消息本地化；删除进回收站可还原；导入音频转 48 kHz/mono/s16le。
- 时间/并发：重启/崩溃/断电后库一致性与任务恢复；主实例/CLI 同时写不双写；长动作 10 秒边界；MCP smoke 35 秒内；删除/回收/恢复；`mcp.csv` 每个 MCP-T 行至少覆盖正例+负例（空库、越界、错型、未知参数不写、只读写拒绝）。

### 4.7 Rust 落地顺序（建议）

1. 冻结 schema 注册表与错误码/文案表：从 `meeting.tools.json`/`readonly.tools.json`/`glossary.tools.json` 生成 Rust 常量，写深比较测试；实现协议循环、初始化门控、版本协商、stdout 纪律。
2. 实现只读 R/L 与存储映射：SQL 只读连接、DTO、分页/时区/隐藏回声/统计/上下文/设置/术语/声纹/任务；先让 `mcp_smoke.py` 的只读断言和 fixture 通过。
3. 实现主实例管道、只读白名单、转发 deadline、错误码映射与 L 类窗口状态；补齐 `APP_REQUIRED`/`APP_TIMEOUT`。
4. 按 M→F→O 实现写动作，复用领域服务/事务/revision；先完成高频：改名、笔记、说话人、替换/撤销、删除、术语、设置/Skill、播放/录音控制；再补转写/纪要/归档/声纹/快捷方式。
5. 完成 consent、归档、导入 current 历史、快捷键转换、测试库隔离与安全审计；最后跑全套负例/并发/崩溃/安装包环境验收。

## 5. 附录：工具清单与只读可见性

### 5.1 全部 68 个会议工具（`meeting.tools.json` 源顺序）

“只读入口可见”=该工具出现在 `--meeting-mcp --read-only` 的 `tools/list` 中（共 21 个“是”）。运行分类：R 只读离线、L 只读需主实例、M 写且必须主实例、F 写且租约/转发、O 写且不占租约（见 §1.5、§4.3）。读写入口（无 `--read-only`）可见全部 68 个。

| # | 工具 | 只读入口可见 | 运行 | 确认/外发 |
|---:|---|---|---|---|
| 1 | `list_meetings` | 是 | R | - |
| 2 | `get_meeting` | 是 | R | - |
| 3 | `get_meeting_transcript` | 是 | R | - |
| 4 | `get_transcript_replacement_preview` | 是 | R | - |
| 5 | `replace_meeting_transcript_text` | 否 | F | `confirm` |
| 6 | `undo_meeting_transcript_replacement` | 否 | F | `confirm` |
| 7 | `get_meeting_summary` | 是 | R | - |
| 8 | `get_meeting_timeline` | 是 | R | - |
| 9 | `get_meeting_audio` | 是 | R | - |
| 10 | `get_meeting_statistics` | 是 | R | - |
| 11 | `get_multi_meeting_context` | 是 | R | - |
| 12 | `generate_multi_meeting_summary` | 否 | O | `confirm_external`（remote） |
| 13 | `get_summary_settings` | 是 | R | - |
| 14 | `set_summary_settings` | 否 | O | `confirm_external`（条件见 3.9） |
| 15 | `list_summary_skills` | 是 | R | - |
| 16 | `save_summary_skill` | 否 | O | - |
| 17 | `activate_summary_skill` | 否 | O | - |
| 18 | `delete_summary_skill` | 否 | O | -（无 confirm 参数） |
| 19 | `get_meeting_glossary` | 是 | R | - |
| 20 | `import_meeting_glossary` | 否 | O | - |
| 21 | `rename_meeting` | 否 | F | - |
| 22 | `add_meeting_note` | 否 | F | - |
| 23 | `add_meeting_highlight` | 否 | F | - |
| 24 | `rename_meeting_speaker` | 否 | F | - |
| 25 | `assign_meeting_speaker` | 否 | F | - |
| 26 | `transcribe_meeting` | 否 | F | `confirm_external`（qwen） |
| 27 | `reidentify_meeting_speakers` | 否 | F | - |
| 28 | `generate_meeting_summary` | 否 | F | `confirm_external`（remote） |
| 29 | `archive_meeting` | 否 | F | - |
| 30 | `delete_meeting` | 否 | F | `confirm` |
| 31 | `get_live_recording` | 是 | L | - |
| 32 | `start_recording` | 否 | M | - |
| 33 | `stop_recording` | 否 | M | - |
| 34 | `reconnect_recording` | 否 | M | - |
| 35 | `mark_live_highlight` | 否 | M | - |
| 36 | `capture_live_screenshot` | 否 | M | - |
| 37 | `add_live_note` | 否 | M | - |
| 38 | `play_meeting_audio` | 否 | M | - |
| 39 | `pause_meeting_audio` | 否 | M | - |
| 40 | `import_meeting_audio` | 否 | F | - |
| 41 | `restore_meeting_transcript` | 否 | F | - |
| 42 | `list_voice_profiles` | 是 | R | - |
| 43 | `forget_voice_profile` | 否 | F | `confirm` |
| 44 | `set_post_meeting_mode` | 否 | F | `confirm_external`（qwen 非 manual） |
| 45 | `get_archive_settings` | 是 | R | - |
| 46 | `set_archive_directory` | 否 | F | - |
| 47 | `get_post_meeting_job` | 是 | R | - |
| 48 | `retry_post_meeting` | 否 | M | - |
| 49 | `get_recording_preflight` | 是 | L | - |
| 50 | `test_recording_inputs` | 否 | M | - |
| 51 | `save_glossary_entry` | 否 | F | - |
| 52 | `remove_glossary_entry` | 否 | F | `confirm` |
| 53 | `create_glossary_category` | 否 | F | - |
| 54 | `delete_glossary_category` | 否 | F | `confirm` |
| 55 | `rename_meeting_with_ai` | 否 | F | - |
| 56 | `remember_speaker_voice` | 否 | M | `confirm` |
| 57 | `start_self_voice_enrollment` | 否 | M | `confirm` |
| 58 | `cancel_self_voice_enrollment` | 否 | M | - |
| 59 | `get_self_voice_enrollment` | 是 | L | - |
| 60 | `get_meeting_speakers` | 是 | R | - |
| 61 | `add_meeting_speaker` | 否 | M | - |
| 62 | `merge_meeting_speakers` | 否 | M | - |
| 63 | `review_speaker_voice_match` | 否 | M | -（accept 可能触发 voice consent） |
| 64 | `proofread_meeting_transcript` | 否 | F | - |
| 65 | `seek_meeting_playback` | 否 | M | - |
| 66 | `get_recording_shortcut` | 是 | R | - |
| 67 | `set_recording_shortcut` | 否 | M | - |
| 68 | `list_glossary_imports` | 是 | R | - |

- 只读 21 项：`list_meetings`、`get_meeting`、`get_meeting_transcript`、`get_transcript_replacement_preview`、`get_meeting_summary`、`get_meeting_timeline`、`get_meeting_audio`、`get_meeting_statistics`、`get_multi_meeting_context`、`get_summary_settings`、`list_summary_skills`、`get_meeting_glossary`、`get_live_recording`、`list_voice_profiles`、`get_archive_settings`、`get_post_meeting_job`、`get_recording_preflight`、`get_self_voice_enrollment`、`get_meeting_speakers`、`get_recording_shortcut`、`list_glossary_imports`。
- 写 47 项：除上述 21 项以外的全部；其中 `confirm`（8）与 `confirm_external`（5，按表内条件）如上；`destructiveHint=true` 的 7 个是 `replace_meeting_transcript_text`、`undo_meeting_transcript_replacement`、`delete_summary_skill`、`delete_meeting`、`forget_voice_profile`、`remove_glossary_entry`、`delete_glossary_category`；`openWorldHint=true` 的 2 个是 `generate_meeting_summary`、`generate_multi_meeting_summary`。
- 术语专用入口另有 1 个工具 `import_meeting_glossary`（`glossary.tools.json`，不在上面的 68 个之内，也不能被会议入口的只读/读写集合混用）；主入口同名工具的行为/参数见 §1.6、§2.3。
- 运行分类计数：R=18、L=3、M=18、F=23、O=6；只读可见 21=18R+3L；合计 68。

### 5.2 源码与参考文件定位

- `MeetingMCP.swift`：版本列表 L5；工具定义 L18-109；`readOnlyHint` 规则 L111-117；参数/初始化/分发/错误 L120-177；配置生成 L179-185；输出写入 L187-192。
- `MeetingMCPActions.swift`：总分派 L13-78；会议/只读动作 L80-133；写动作与主实例检查 L135-289；实时动作 L291-410；独立写 L412-500；纪要设置/Skill L502-566；日期/统计/上下文/替换/分页/模型 L568-748；编码/工具映射 L690-756。
- `MeetingMCPBridge.swift`：MAIN 实例定位/租约/转发/10 秒/响应文件 L34-115；`RecordingLibraryLaunch.swift` 库解析与租约 L13-65。
- `GlossaryMCP.swift`：入口/握手/工具 schema/`stage`/仅 text 返回 L7-116；`GlossaryLibrary.swift` 校验/分类/合并/批次 L35-334。
- `Recordings.swift`：Meeting/Status/Track L52-96、存储/音轨/裁撤 L98-206；`OfflineTranscription.swift`：模型/段/文档 L5-165、saved/替换/撤销/标注/导入 L223-710；`MeetingTimeline.swift`：条目/排序/校验 L8-168。
- `MeetingAnalysis.swift`：saved/isCurrent/Inputs L23-92、L370-411；`CrossMeetingSummary.swift`：来源/证据/渲染 L3-139；`MeetingSummaryConfiguration.swift`：固定 ID/连接/预设应用/校验/Skill 限制 L7-154、锁 L156-193；`SummaryModelPreset.swift` L3-84。
- `RecorderApp.swift`：`displayTime` L925-928；start/stop L238-303；play/seek L879-922；快捷键 L223-229；`UITimeline.swift`：LiveAnnotations/AnalysisCenter L10-190；`RecordingShortcut.swift`：键表/校验/label L5-41。
- `GeneratedMeetingArchive.swift`：sync L44-102；`ObsidianSync.swift` 66 版本：文件校验/托管区/冲突文案。
- 66 差异：`13-reference/files.csv`（哪些文件 read_version=66）；`history.csv`（62 快捷键变更）；`changed-66/OfflineTranscription.swift`（隐藏回声新条件 L35、echoRestored 等）；`changed-66/PostMeetingQueue.swift`（cancelled L76-78、retry L172-176）；`changed-66/RecorderApp.swift`（speaker review/播放/录音同源逻辑）。
- 契约与样例：`09-data/meeting.tools.json`、`09-data/readonly.tools.json`、`09-data/glossary.tools.json`、`09-data/tools.md`、`09-data/README.md`、`09-data/001-initial.sql`、`11-qa/mcp_smoke.py`、`11-qa/README.md`、`15-fixtures/mcp-transcript.json`、`mcp-statistics.json`、`mcp-answer.json`、`expected.json`、`README.md`。
- Windows 设计基线：`04-arch/README.md`、`06-backend/README.md`/`contracts.ts`、`crates/store/migrations/001-initial.sql`、`002-windows.sql`、`docs/specs/import.md`、`docs/specs/speech.md`。
