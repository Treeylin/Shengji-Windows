# Mac 资料导入规格

用户主动选择 Mac 导出副本后，Windows 只读扫描、预检确认、导入到当前库。导入不联网、不自动转写/命名/生成纪要、不写归档、不扫描其他目录，源目录一个字节都不改。字段名保持 Mac Swift 源码拼写；Windows DTO 用 camelCase，SQLite 用 `crates/store/migrations/001-initial.sql`、`002-windows.sql` 的现有结构；领域时间用整数毫秒，日期用 ISO 8601 UTC 文本。

依据：`Recordings.swift`、`RecordingLibraryLaunch.swift`、`OfflineTranscription.swift`、`MeetingTimeline.swift`、`MeetingAnalysis.swift`、`PostMeetingQueue.swift`、`MeetingGlossary.swift`、`MeetingSummaryConfiguration.swift`、`MeetingSummarySkill.swift`、`Voiceprints.swift`、`ObsidianSync.swift`、`09-data/README.md`、`15-fixtures/Mac-Example`、`11-qa/README.md`。接口入口沿用 `migration.run {folderGrant, preview, token?}` → `Migration {token, created, skipped, conflicts}`。

## 1. Mac 资料布局与字段 schema

Mac 录音库根（`RecordingStore.standard`）为 `~/Library/Application Support/MeetingRecorder/Recordings`。会议目录名就是 `Meeting.id` 的大写 UUID。

```text
<Mac 录音库根>/
├─ <MeetingUUID>/
│  ├─ meeting.json
│  ├─ microphone.pcm、meeting.pcm                 # 48 kHz / 单声道 / s16le / 无头
│  ├─ Timeline/<EntryUUID>/{entry.json, screenshot.png}
│  ├─ transcript-<model>.json、transcript-<model>-previous.json
│  ├─ speakers-<model>.json、glossary-<model>.json
│  ├─ text-edits-<model>-<revision>.json
│  ├─ analysis-<model>.json、SummaryHistory/<model>-<UUID>.json
│  ├─ post-meeting-job.json、archive-status.json
│  ├─ Qwen原始转写/<track>.json、<track>-task.json、本机分人.json
│  └─ 其它未知文件
├─ Glossary/{entries.json, categories.json, Inbox/<UUID>.json}
├─ Voiceprints/profiles.json
└─ summary-settings.json
```

### 1.1 通用解码规则

- 时间：Swift `Date` 默认编码为 **2001-01-01T00:00:00Z 起的秒数**，转 Unix 秒加 `978307200`。只有明确是 `Date` 的字段才转换：`meeting.startedAt`、`analysis.createdAt`、Glossary `Proposal.createdAt`。`segments.start/end`、`entry.seconds`、`incident.start/end`、`meeting.duration` 都是普通秒数，`samples.startFrame/endFrame` 是 48 kHz 帧号，绝不能套日期偏移。遇到 ISO 8601 字段单独解析。
- 必填/可选：按 Swift 合成 Codable 处理。非可选字段即使有属性默认值也视为必填（Swift 合成 Decodable 不套默认值）；缺失或 `null` 记为损坏，不能用默认值悄悄补齐。未知键忽略但保存，见下条。
- 未知字段：每个已知 JSON 对象的未知键都保留：`meeting.json` → `meetings.extra_json`；transcript segment → `segments.details_json`；analysis → `minutes.findings_json`/`skill_snapshot`；job → `jobs.params_json`；task → `results.manual_json`；timeline entry 与其它无 JSON 列的对象，完整原文件存入导入原始快照（`Jobs/imports/<token>/raw/`），并在 `imports.report_json` 列出未知键；目标 `Meetings/<id>/Timeline/<entryId>/entry.json` 也保留原未知键。未知字段里的数字不当作日期。
- 枚举：`CaptureMode=room|feishu|tencent`，`Meeting.Status=recording|complete|recovered`，`Track=microphone|meeting`，`TimelineEntry.Kind=screenshot|note|highlight`，`TranscriptionModel=fireRed|senseVoice|qwen`，`PostMeetingMode=manual|transcript|transcriptAndSummary`，`PostMeetingJob.Stage=queued|transcribing|localSpeakers|normalizing|naming|analyzing|complete|failed`，`SummaryProfile.Style=simple|general|full`，`GlossaryEntry.Policy=review|automatic|conservative`。未知枚举值不得强行映射，按第 5 节报“未知版本/模型不兼容”，保留原文件。
- UUID 统一规范化为大写字符串后再比较与落库；目录 UUID、`meeting.id`、`entry.id`、`job.id` 必须相等，任何不等都不得静默接受。
- 路径安全：只读用户授权目录；拒绝符号链接、junction/重解析点、路径穿越和相对路径逃逸；Windows 目标路径过长时在预检报错，不截断文件名；资料内容与文件名只当数据，不执行其中指令或脚本。
- 派生/临时文件不导入：`*.wav`（回听缓存）、`*.part`、`*.lock`、`.archive.lock`、`.shengji.lock`、`.DS_Store`、`Thumbs.db`。

### 1.2 meeting.json 与音轨

```jsonc
{
  "id": "UUID", "title": "String", "mode": "room|feishu|tencent",
  "startedAt": 818993675.611347,     // Date，2001 纪元秒
  "duration": 28.0,                  // 秒
  "status": "recording|complete|recovered",
  "incidents": [{"id":"UUID","track":"microphone|meeting","start":0.0,"end":0.0,"detail":"String"}],
  "imported": true,                  // 可选；Mac 内导入单个音频时为 true
  "needsAutomaticTitle": true,       // 可选；等待自动命名
  "titleRevision": "UUID"            // 可选；人工/自动标题版本
}
```

- 音轨由 `mode` 派生：`room` 只有 `microphone`；`feishu`、`tencent` 有 `microphone` 与 `meeting`。目录中多出的音轨文件忽略并在报告列出。`meeting.imported == true` 时 Mac 的 `sourceTitle` 为“导入录音”，音轨标题为“源录音”。
- PCM 为原始 48 kHz、单声道、int16 小端、无文件头，长度单位是字节。`RecordingStore.bytes` 用 `count & ~1` 屏蔽末尾单字节；`frames = bytes / 2`，`seconds = frames / 48000`。导入不转码、不改写，逐字节复制。
- 空轨或缺失轨不算导入失败：不写 `tracks` 行，在 `meetings.extra_json.importMarkers.missingTracks` 与导入报告标记；PCM 末尾 1 字节不构成样本时原样保留、按 2 字节向下取整计帧并给 warning。声明 `duration` 与音轨时长差超过 0.5 秒时给 `duration_mismatch` warning，以音轨实际帧数为回听长度，不截断。
- `status`：`complete` 保持 complete；`recovered` 映射为 Windows `interrupted` 并保留 `sourceStatus`；`recording` 也按 `interrupted` 导入并警告“Mac 端未完成保存”，不当作完整会议，不自动续跑任务。

### 1.3 Timeline

`Timeline/<EntryUUID>/entry.json`（`MeetingTimeline.swift`）：

```jsonc
{"id":"UUID","seconds":5.0,"kind":"screenshot|note|highlight","text":"String?"}
```

- `id` 必须等于目录名；`seconds` 有限且 ≥0；`screenshot` 必须有可读 `screenshot.png`；`note` 必须有非空 `text`；`highlight` 的 `text` 可缺省（Mac 默认“重点标记”）。非 UUID 目录被 Mac 忽略，导入同样忽略并列入报告；损坏的单个事件跳过并保留原目录到 raw，不拖垮整场。
- 排序与编号：按 `(seconds, id.uuidString)` 升序；`ord` 为排序后 0 基下标。证据编号 `I/N/H` 的下标是该升序全量列表的 `index+1`（不是按 kind 分别计数）；样例因此是 `I1=截图@5`、`N2=笔记@8`、`H3=重点@12`。
- 事件只有时间坐标 `seconds`，没有屏幕 x/y 坐标。`screenshot.png` 按原字节复制，校验 PNG 签名与 IHDR 尺寸；缺失/损坏则跳过该事件并报告。`seconds` 超出回放时长 0.5 秒以上视为越界事件，跳过并报告。

### 1.4 逐字稿、说话人与人工层文件

`transcript-<model>.json`（`OfflineTranscription.swift`）是 `TranscriptDocument`，也兼容顶层直接为 `[TranscriptSegment]` 的旧格式（此时按首次出现顺序合成 `speakers`，给 `legacy_array` warning）：

```jsonc
{
  "segments": [{
    "track":"microphone|meeting", "start":0.0, "end":2.25, "text":"String",
    "speakerID":"a",                         // 可选
    "possibleEcho": true, "echoDuplicate": true,
    "glossaryCorrection": {"correctedText":"String","replacements":1,"reviews":[{"original":"String","candidates":["String"]}]},
    "amountCorrection": {"correctedText":"String","replacements":1,"reviews":[{"original":"String","candidates":["String"]}]},
    "priorEditsNeedReview": true, "speakerOverride": true, "manualText":"String"
  }],
  "speakers": [{
    "id":"a", "name":"林晨", "confirmedByUser": true,
    "voiceMatch": {"profileID":"UUID","name":"String","confidence":"automatic|suggested"},
    "voiceMatchDeclined": true
  }]
}
```

- 显示优先级固定：`manualText ?? amountCorrection.correctedText ?? glossaryCorrection.correctedText ?? text`。回声隐藏条件：`echoDuplicate == true && manualText == nil && speakerOverride != true`。
- 说话人有效确认 `isConfirmedName`：`name` 不是 `说话人 N` 且不是“待确认”，且 `confirmedByUser ?? (voiceMatch == nil && voiceMatchDeclined != true)`。样例两位都是 `confirmedByUser:true`。
- `speakers-<model>.json`（人工改名/合并/确认/回声标记）：
  `{"revision":"sha256","speakers":[Speaker...],"assignments":[{"speakerID":"a?","override":true?,"possibleEcho":true?,"echoDuplicate":true?}]}`。`revision` 是 **transcript 原文件字节的 SHA-256**；只有 revision 相等且 `assignments.count == segments.count` 才生效。生效时整体替换 speakers；每段覆盖 `speakerID`、`speakerOverride`、`possibleEcho`，`echoDuplicate` 仅在值非 nil 时覆盖；不匹配时 Mac 直接忽略，导入也必须忽略并报 `unmatched_manual_layer`，原文件保留。
- `glossary-<model>.json`：`{"revision":"sha256","corrections":[GlossaryCorrection?],"amounts":[GlossaryCorrection?]?}`，同样按 transcript 原始字节 SHA-256 校验 revision 和数组长度；不匹配忽略并告警。
- `text-edits-<model>-<revision>.json`：`{"current":{"0":"改写文本"},"previous":{"0":"上次文本"}?,"confirmedTerms":{"别名":"标准写法"}?}`。`current` 的 index 是 0 基段号，优先级高于 transcript 体内 `manualText`；`confirmedTerms` 还要按 Mac `applyConfirmedTerms` 语义应用到 `glossaryCorrection`（已确认项不再出现在待确认里）。文件名 `revision` 是对 `segments.map{track,start,end,text}` 用 Swift `JSONEncoder`（`sortedKeys`、紧凑、`/` 转成 `\/`）编码后的 SHA-256。样例 JSON 是人工整理的演示副本，数值格式不代表 59 的真实编码；实现前须用 59 源码生成一条真实 text-edits 样本校准 Double 与转义规则，不能用 Python `json.dumps` 直接替代。能精确认出就应用；只有一个候选且结构合法（index 不越界、无重复）时按 `revision_unverified` 应用并报告；多个候选且都不匹配按 `unmatched_manual_layer` 冲突处理、不猜。
- `transcript-<model>-previous.json` 是重新转写前保存的上一版（写入时清掉 `manualText`）；导入为 history 中的非活动版本，不覆盖/替换当前稿，也不自动重新转写。
- 应用顺序必须与 Mac `saved()` 一致：raw transcript → speakers 注解 → glossary 注解 → text-edits（`current` + `confirmedTerms`）。任何被忽略的注解原文件都进 raw 快照并在报告说明，不能丢。

### 1.5 纪要、任务与历史

`analysis-<model>.json`（`MeetingAnalysis.swift`）：

```jsonc
{
  "markdown":"完整纪要 Markdown", "createdAt":818999625.733049, "transcriptSegments":8,
  "screenshots":1, "notes":1, "inputRevision":"sha256-like", "assignmentRevision":"sha256-like?",
  "taskBody":"String?", "ownerEdit":"UUID?", "summaryStyle":"simple|general|full?",
  "skillVersion":6, "profileRevision":"sha256-like?",
  "tasks":[{
    "id":0, "original":"- 寄出，负责人：许宁，截止：周五 [00:12 T5]", "task":"寄出",
    "refs":[5], "sourceOwner":"许宁", "speakerID":"a?", "role":"String?",
    "reason":"String", "support":[], "candidate":false,
    "aiRelation":"SELF|OTHER|GROUP|UNKNOWN?", "aiEvidence":5?,
    "human":["speakerID"]?, "explicitlyUnknown":false
  }]
}
```

- `refs`、`support`、`aiEvidence` 的 T 编号都是 **原始 segments 的 1 基下标**（含被隐藏的回声段，编号不重排）；`required` 字段是 `id/original/task/refs/sourceOwner/reason/support/candidate/explicitlyUnknown`，其余可选。`id` 是 `tasks` 数组 0 基下标；`human` 是人工确认的说话人 ID 列表；`ownerEdit` 在人工改负责人后更新。
- `transcriptSegments` 计全部段（含隐藏回声）；`screenshots`、`notes` 计 Timeline 对应 kind。`SummaryHistory/<model>-<UUID>.json` 是覆盖前保存的旧 `MeetingAnalysis`，文件名 UUID 非时间。
- `inputRevision`/`assignmentRevision`/`profileRevision` 不是文件哈希：分别是 macOS 对解析后 `TranscriptDocument + TimelineEntry`、去掉说话人姓名后的文档、当前 `summary-settings` revision 做的 SHA-256。导入只原样保留，不重算、不拿它们当“当前稿”证明；导入的纪要在 Windows 一律标为历史来源，不自动重生成。
- `skillVersion` 在 build 59/66 为 6；`summaryStyle` 仅当 profile 与内置 simple/general/full 完全一致时存在。未知更高版本原样保存 Markdown，按历史纪要处理并告警。
- `post-meeting-job.json`：`{"id":"UUID","model":TranscriptionModel,"mode":PostMeetingMode,"stage":Stage,"error":"String?","refreshCloudDraft":true?}`，`id` 必须等于会议 ID。Mac 启动时会把进行中的 stage 重置为 queued 并继续跑；**导入绝不续跑**，见第 3 节。
- `archive-status.json`：`{"folder":"/Mac/路径","model":"TranscriptionModel?","issue":"String?"}`，只是 Mac 本机归档绑定状态，导入忽略，不写 `archives`、不重用路径。
- `Qwen原始转写/` 下的 `<track>.json`（云端原始结果）、`<track>-task.json`（`{"origin":"https://...","taskID":"..."}` 回执）、`本机分人.json`（`TranscriptDocument`）是 Qwen 中间产物，只进 raw 快照与报告，不当作可用逐字稿，不自动续传；其中 `本机分人.json` 不是会议根目录文件。

### 1.6 库级文件

- `Glossary/entries.json` 为 `[GlossaryEntry]`：`{id,standard,variants,note,policy,category?,aliases?,confirmedAliases?,confirmedStandard?}`；`categories.json` 只存自定义分类（内置固定 `人名`、`行业专业术语`、`常见语`，总计最多 6 个，名称 ≤12 字）；`Inbox/<UUID>.json` 为 `{id,entries,createdAt}` 待审批次。`aliases` 是待确认别名，`confirmedAliases` 是已确认别名，必须分开保留。
- `Voiceprints/profiles.json`：`{version:1,profiles:[{id,name,samples:[{meetingID,track,startFrame,endFrame,vector:[Float],source?:{meetingID,model,speakerID,confirmedName}}],isOwner?,sources?:[Source]}]}`。`version != 1` 或向量维度与 Windows 声纹模型不一致按模型不兼容处理。
- `summary-settings.json`：`{connection:{remote,endpoint,model,sendsImages,preset?},active:"UUID",custom:[{id,name,instructions}],catalogVersion?}`。`custom` 是全部模板（含内置三套与任务化模板、用户自定义），`active` 是当前模板 ID；`connection` 是云端配置，连同钥匙串条目（`local.meetingrecorder.summary`、`local.meetingrecorder.transcription`）、`~/.bailian/config.json`、应用签名、模型资产一律不导入。
- UserDefaults 里的 `obsidianFolder`、`postMeetingMode`、`automaticTranscriptionModel`、`recordingShortcut`、`onboardingDone`、HUD 位置不在资料目录内，不迁移。Mac 文件里没有设备 ID；Windows 库 ID 与归档绑定只属于当前机器。

## 2. 导入流程设计（Windows）

### 2.1 状态机与入口

1. `dialog.pick(purpose:'migration')` 取得用户选定的目录授权（`folderGrant`）。
2. `migration.run {folderGrant, preview:true}`：只读预检，返回 `token`；完整预检报告写 `import_previews(token, source_dir, created_at, report_json)`，报告内含 `sourceFingerprint` 与逐项计划，通过 `migration.changed` 事件（或 `Migration` 增补 `report` 字段/新增只读端口）给前端。**确认前不写库、不建会议目录、不读钥匙串、不联网。**
3. 前端展示预检清单。当前 `migration.run` 确认输入只有 `token`，默认选中全部 `importable` 会议项、术语库与模板（可取消），`existing` 跳过，`conflict`/`blocked`、声纹与 Inbox 待审批次不选；若产品需要逐项勾选或“冲突作为副本”，需扩展输入（如 `selected`/`conflictPolicy`），或每次改变选择都重新预检换 token。确认时调用 `migration.run {folderGrant, preview:false, token}`。
4. 后端复核 token、源目录指纹与授权，进入暂存命名空间；逐项校验后原子提交；返回 `Migration {token, created, skipped, conflicts}` 并写报告。
5. 预检 token 建议 30 分钟过期；确认时源文件有任何变化（大小/哈希/路径）返回 `STALE_REVISION`，要求重新预检，不复用旧计划。

扫描范围：选中目录自身（若含 `meeting.json`）或它的**直接子目录**中名为 UUID 的会议目录；不递归。`Glossary/`、`Voiceprints/`、`summary-settings.json` 作为库级项单列。非 UUID 子目录、嵌套副本、未知目录只报告的忽略项，不自动认领。

### 2.2 预检分类与展示

每个会议项有 `state` 和 `issues[{code,severity,path,message}]`。`state`：`importable`（可导入，含仅有警告）、`existing`（同 UUID 同内容，跳过）、`conflict`（同 UUID 内容不同或目标身份冲突）、`blocked`（缺 `meeting.json`、损坏到无法建会议等）。问题分组对应 UI 的“可导入 / 已存在 / 缺失 / 冲突 / 模型不兼容”筛选。

- 缺失 `meeting.json`、JSON 损坏、目录名与 `meeting.id` 不符 → `blocked`，不新建空会议。只有 `Timeline/` 没有 `meeting.json` 的目录（任务里提到的“另一场未录音”情形）按 `missing_meeting_manifest` 处理。
- 缺音轨、空音轨、缺逐字稿、缺纪要、缺截图、注解与稿不匹配、未知 `model`、skillVersion 未知、任务未完成等，按 2.3 逐项校验转成 warning 或对应 issue；会议仍可导入，缺失/不兼容产物不写入或原样留在 raw 快照。
- 重复判定：先算 `source_hash = sha256(按相对路径排序的 "relpath\0size\0sha256\n")`（相对路径统一用 `/`），排除第 1.1 节派生/临时文件与 `archive-status.json`；`source_id = 会议 UUID`。命中 `imports(source_id, source_hash)` 且会议存在 → `existing`，不复制。若 UUID 已存在但无 imports 记录，按语义比较 tracks 哈希/帧数、entries、docs `input_hash`、minutes `source_hash`、会议关键字段：全同 → 视为已存在并补记 imports；有差异 → `conflict`。会议在回收站（`trashed`）显示 `existing_trashed`，只能恢复或清除后重导，不覆盖。
- 冲突默认不导入并写入 `Migration.conflicts`。若契约扩展了选择输入，可提供“作为副本导入”：新 UUID v4 建会议，原 UUID、来源目录与实际标题写入 `extra_json`，`imports.source_id` 用 `<原UUID>#copy`；原会议绝不覆盖。
- 模型不兼容项：不支持的 `transcript/analysis-<model>` 不建 doc/minutes；`post-meeting-job` 的未知 model 不建 job；声纹版本/维度不符跳过声纹导入；本地模型未安装只提示“仅静态可读，重跑需安装/下载”，不自动下载、不阻止导入。
- 库级幂等：术语按归一化 `standard` 匹配，已有条目只补缺失变体/别名与空说明，不降级策略、不覆盖用户编辑，同标准冲突列入报告；分类同名跳过；`Inbox` 批次按 Proposal.id 幂等且默认不选；模板同名/同正文跳过，不同正文新增，不覆盖现有 Skill，只有用户明确选择时才更新当前模板；声纹按档案 ID 与样本唯一键跳过已存在数据。
- 空间：估算 = 选中文件的字节总和 + 元数据/DB 余量（每场至少 64 KiB）+ 10% 余量；要求库所在卷剩余空间 ≥ 估算 + 64 MiB。暂存与目标必须同卷；空间不足不禁用已存在项，只禁用确认并报 `DISK_FULL`。

### 2.3 逐项校验（复制到暂存后、提交前，从副本重做一遍）

- JSON：UTF-8、完整可解析、必填键齐全、枚举合法、UUID 合法且相互一致；重复解析时报 `corrupt_json`/`unknown_version`。
- PCM：普通文件、偶数长度（奇数尾字节告警不裁剪）、字节数转帧与秒；与 `meeting.duration` 复核（>0.5 秒差报 `duration_mismatch`）；0 字节与缺失轨记 missingTracks，不建 `tracks` 行；逐字节哈希与预检一致。
- hash 复用：复制时即算 SHA-256；若目标路径已存在同哈希文件（断点续做/重复导入）复用不重写，否则写入；`tracks.sha256`、`attachments.sha256` 必填。哈希不符报 `HASH_MISMATCH`，不提交该会议。
- UUID 冲突：`Meetings/<uuid>` 已存在且不属本次暂存 → 不覆盖；同批次重复 UUID → 冲突；Timeline entry id≠目录名、`job.id≠meeting.id` 按各自规则跳过并报告。
- 人工层：speakers/glossary 注解按原始 transcript 字节 SHA-256 校验，text-edits 按 Swift 兼容规范校验；不匹配时不应用、不丢原件，标 `unmatched_manual_layer`。
- 纪要/任务：校验 `refs` 指向存在的段且不指向隐藏回声（与 Mac `TaskResponsibility` 一致）；解析不出的引用保留在 `findings_json`，不伪造证据。分析缺少对应逐字稿时，Markdown 不建 minutes，原文件进 raw 并告警。
- 任务：只做静态历史，不调用调度器、不写 live job、不排 outbox 云端请求、不轮询。`stage` 为 queued/transcribing/localSpeakers/normalizing/naming/analyzing 时映射为 `cancelled` 并置 `error_code='IMPORTED_INCOMPLETE'`，保留原 stage 于 `params_json`；complete 但缺少对应输出稿时映射 `failed` + `IMPORT_OUTPUT_MISSING`；failed 保留 `error` 原文（`error_code='MAC_JOB_FAILED'`）。
- 声纹：版本 1、维度一致、来源会议在本次导入且该段仍为已确认说话人、非回声、帧区间在音轨内，才保留样本；否则丢弃该样本并报告。`isOwner` 是 Mac 本机用户身份，不沿用；需用户重新登记本机声纹。导入声纹必须单独勾选并记 `consents`。

### 2.4 暂存、原子提交、恢复与回滚

- 暂存：`<库根>/Temp/import-<token>/`；按目标布局复制 PCM、`screenshot.png`、JSON；JSON 原件与未知文件写 `raw/`；全部 fsync。源目录以只读方式打开，复制前后校验哈希。
- 提交顺序：取得库级迁移锁（录音/会后任务正在进行时拒绝 `BUSY`）→ 写 `journal(op='import', state='prepared', metadata_json={token, source_dir, source_hash, meetings, files})` → 同卷原子改名为 `Meetings/<uuid>`（目标已存在则中止）→ 单次 `BEGIN IMMEDIATE` 事务写全部表 + `imports` + journal `committed` + outbox → 写 `Jobs/imports/<token>/raw/` 与 `report.json` → journal `done` → 发 `migration.changed`。
- 崩溃恢复：启动时读 journal，`prepared/files_placed` 只清理由该 journal 记录且数据库未引用的目标目录；`committed` 补记 done；不删源文件，不删其它会议。
- 回滚（导入报告上的“撤销本次导入”）：仅当导入的会议自导入后未被编辑/追加版本/归档/生成任务时才允许；逐场走软删/回收站语义（`meeting.trash` 或内部回滚端口），再从库中撤销本次新增且未被引用的术语、分类、Skill、声纹档案与样本；`imports.report_json` 记 `rolledBackAt`，raw 快照保留供审计/重导；被修改的会议拒绝整体回滚，改为逐场处理。不得永久删除源资料或其它会议的数据。
- 空轨/缺稿标记：`meetings.extra_json.importMarkers` 至少含 `missingTracks`、`missingDocs`、`missingMinutes`、`skippedEntries`、`unmatchedManualLayer`、`sourceStatus`；导入报告与 UI 读取它，会议详情需把该标记透传给前端（当前 `Meeting` DTO 未含 `extra`，可在 `Detail` 增加 `importMarkers` 或从报告带入）。

```text
runMigration(folderGrant, preview, token?):
  src = resolveGrant(folderGrant)
  if preview:
    cand = directChildrenWithUUID(src) + selfIfMeetingDir(src)
    for c in cand: c.hash = contentHash(c.dir); c.plan = classify(c)   # 只读、流式哈希
    report = buildPreflight(cand, freeSpace, sizeEstimate, libraryState)
    token = insertImportPreview(src, report + {sourceFingerprint: fingerprint(src)}, ttl=30min)
    emit('migration.changed', {phase:'preview', token, report})
    return {token, created:[], skipped:[], conflicts:report.conflicts}
  saved = takeImportPreview(token); require saved != nil && saved.report.sourceFingerprint == fingerprint(src)
  selected = saved.report.items.selectable(); stage = root/Temp/import-<token>
  copyAndHash(selected -> stage); validateStaged(stage)        # 2.3 全部规则
  journal.open(token, 'prepared', plan)
  moveMeetingDirs(stage -> Meetings/<uuid>)                     # 已存在则 abort
  journal.set('files_placed')
  tx:
    recheck uuid/imports; insert meetings/tracks/incidents/entries/attachments/docs/speakers/
    segments/text_reviews/minutes/results/evidence/jobs/imports; optional terms/skills/profiles/samples
    journal.set('committed'); outbox('migration.changed', {phase:'done', token, created, skipped, conflicts})
  finalize raw+report -> Jobs/imports/<token>; journal.set('done'); emit done
  on error: rollbackTx(); removeOnlyJournaledDirs(stage, placed); journal.set('failed'); report; 源不动
```

## 3. 源数据到 Windows SQLite/DTO 的映射

目标目录与 Mac 同构：`Meetings/<uuid>/{meeting.json,<track>.pcm,Timeline/<entryId>/{entry.json,screenshot.png}}`；`meeting.json`/`entry.json` 由宿主写入并保留未知键，PCM/PNG 逐字节复制。源 JSON 原件与未知文件放 `Jobs/imports/<token>/raw/`。

| Mac 源 | Windows 目标 | 规则 |
|---|---|---|
| `meeting.json` | `meetings`、`incidents` | `id`；`title` 原样（空标题回退“未命名会议”并告警）；`manual_title = (needsAutomaticTitle != true && title 不匹配 ^\d{6}-)`；`source = imported==true ? 'imported' : mode`（原 mode/imported 进 extra；`tencent` 兼容保留不代表新捕获）；`started_at`=UTC ISO；`duration_ms=round(duration*1000)`（异常时取音轨最大时长）；`status` 见 1.2；`revision=1`；`extra_json` 存未知键、`importMarkers`、`needsAutomaticTitle`、`titleRevision`、`imported` 与来源哈希。不触发自动命名。 |
| `*.pcm` | `tracks` | 仅 `mode` 期望且有字节的轨：`path` 相对库根（`Meetings/<uuid>/<track>.pcm`）、`sample_rate=48000`、`channels=1`、`frames=floor(bytes/2)`、`sha256`、`origin_offset=0`。不转码；缺失/空轨不建行。 |
| `incidents` | `incidents` | `id`、`track`、`start_ms`、`end_ms?`、`reason=detail`；起止必须有限、≥0、end≥start，越界告警。 |
| `Timeline/<id>` | `entries`、`attachments` | `id`、`meeting_id`、`time_ms`、`kind`、`body=text`、`revision=1`、`removed_at=NULL`、`ord=排序下标`；截图 `attachment_id=entry.id`，附件 `path=Meetings/<uuid>/Timeline/<entryId>/screenshot.png`、`sha256`、`bytes`、`mime='image/png'`、`ocr/description/engine=NULL`。note 必须有非空 body；screenshot 必须有附件；未知 entry 键随目标 entry.json/raw 保存。 |
| `transcript-<model>.json` | `docs`、`speakers`、`segments` | 当前稿建 active doc：`id=新 UUID`、`model`、`revision=previous存在?2:1`、`input_hash=raw文件sha256`、`active=1`、`created_at=文件mtime(UTC，缺失用导入时刻)`；`previous` 建 `revision-1`、`active=0`、`parent_id` 指向它，当前 doc `parent_id=previous.id`。`speakers`：`id`、`name`、`confirmed=isConfirmedName`、`match`（只表达来源：`confirmedByUser=true→manual`；`voiceMatchDeclined→rejected`；`voiceMatch.automatic→automatic`；`suggested→candidate`；否则可空；是否确认以 `confirmed` 为准）、`profile_id=voiceMatch.profileID`。`segments`：`id` 用 doc 内稳定 ID（如 `seg-<ordinal>`）、`ordinal=i+1`、`start_ms/end_ms` 四舍五入、`raw=text`、`speaker_id` 仅指向已存在 speaker（否则 NULL+告警）、`manual_text`、`glossary_text`、`amount_text`、`speaker_override`、`possible_echo`、`duplicate=echoDuplicate`、`restored=0`、`needs_review`、`details_json` 存 `priorEditsNeedReview`、原始注解与 unknown 键。 |
| `speakers-*.json`/`glossary-*.json`/`text-edits-*` | 同 `speakers`/`segments`/`text_reviews` | 按 1.4 先合成有效稿，再写库：`manualText`（text-edits 优先）→ `manual_text`；`glossaryCorrection.correctedText` → `glossary_text`；`amountCorrection` → `amount_text`；未解决的 `reviews` → `text_reviews(kind='term'/'amount', original, candidate, choice='pending', payload_json={candidates})`；`confirmedTerms` 应用后不再生成待审行。`needs_review` 仅在非回声段取 `priorEditsNeedReview==true`，回声段把该标记留在 `details_json` 以保持 Mac 的隐藏语义。 |
| `analysis-<model>.json`、`SummaryHistory/*` | `minutes`、`results`、`evidence` | 同场跨模型统一递增 `revision`（`UNIQUE(meeting_id,revision)`）；每模型最新 analysis 建 active minutes（`active=1`，DTO `current` 由 active 派生；`legacy` 标记不代表已按当前输入重算），SummaryHistory 建非活动历史 revision。`id=新 UUID`；`doc_id`=对应 active doc；`generated_at=createdAt` 转 UTC；`provider='mac-import'`；`body=markdown` 逐字保留；`manual_text=NULL`；`input_hash=analysis.inputRevision`；`source_hash=raw analysis sha256`；`skill_snapshot` 存 `{skillVersion,summaryStyle,profileRevision,skill_id,taskBody,source:'mac'}`；`findings_json` 存 `{inputRevision,assignmentRevision,ownerEdit,transcriptSegments,screenshots,notes,taskBody,legacy:true}`；`owner_review_json` 存每个 task 的复核字段。`results`：每个 `tasks[i]` → `kind='task'`、`id='task-'+id`、`body=task`、`owners_json`（按 Mac `owner(doc)` 解析：`human` 非空→speaker 姓名；否则 `speakerID` 对应姓名，候选/未确认按 Mac 规则加前缀；否则 `[sourceOwner]`；显式未知→`[]`）、`owner_state`（`human`非空→manual，`explicitlyUnknown`→unknown，`candidate`→candidate，否则 explicit）、`due_text`（从 `original` 的“，截止：”到引用前，保留“周五/待确认”等原话；`due_date` 不做跨机日期推断、留空）、`checked=0`、`manual_json` 存 `{original,sourceOwner,speakerID,role,reason,support,candidate,aiRelation,aiEvidence,explicitlyUnknown,human}`。`evidence`：每个 `refs` 的 T 编号 → `ref='T'+n`、`kind='T'`、`ordinal=n`、`target_id=段ID`、`time_ms=段start_ms`、`track`、`quote=displayText`、`status='valid'`。Markdown 中带引用的事项（已确认结论/待确认/摘要）可按同一正则解析为 `decision/pending/point` 装进 `results` 与 `evidence`；解析有歧义或引用无效时只留在正文与 `findings_json`，不编造。 |
| `post-meeting-job.json` | `jobs` | `id`、`meeting_id`、`kind='post_meeting'`、`mode`、`model`、`stage`（静态映射见 2.3）、`attempt=1`、`base_rev=doc revision`、`base_doc_id`、`params_json={imported:true,sourceStage,error,refreshCloudDraft,sourceFile}`、`error_code`、`error_json=Fault`、`can_cancel=0`、`progress`、`created_at/updated_at`=文件 mtime（缺失用导入时刻）。终态不在 `job_live` 索引内，调度器不会拣起。 |
| `Glossary/*` | `categories`、`terms`、`term_batches` | 预检选中术语库时（默认选中、可取消）。内置分类映射 `builtin-人名/行业专业术语/常见语`；自定义分类建新 ID、`builtin=0`（超 6 个/重名告警并跳过）。术语：`id`、`category_id`、`standard`、`policy`、`variants_json`、`aliases_json`、`confirmed_json`（只放 confirmedAliases，保持数组语义）、`note`；`confirmedStandard` 无独立列，保留在 raw 与报告。`Inbox/*.json` → `term_batches(state='pending', created_at, payload_json={entries,source:'mac-inbox'})`，未批准不应用（默认不选）。 |
| `Voiceprints/profiles.json` | `profiles`、`samples`、`consents` | 另需用户显式勾选。`profiles.id=profile.id`、`name`、`model_version` 写 Windows 当前兼容声纹模型版本（Mac 文件未记录模型名，用向量维度与兼容性检查判定；不兼容则不导入该库项）、`verified` 按 Mac `verifiedSamples` 跨会规则重算（算不了先 0）、`consent_at`=导入确认时间 + `consents` 记录。`samples`：`origin_id=meetingID`、`track`、`start_frame/end_frame`、向量重新用 Windows 保护存储加密进 `protected_vector`、`quality=NULL`；来源会议不在本次导入或来源校验失效的样本丢弃。`isOwner` 不导入。 |
| `summary-settings.json` | `skills`（可选）、`settings` | 预检选中“模板与 Skill”时（默认选中、可取消）：`custom` 中与 Windows 内置三套完全相同的跳过；其它（含改过的内置、任务化模板、自定义）建 `skills(id, name, body=instructions, revision=1, origin='mac-import')`；ID/同名冲突且正文不同则换新 UUID 或跳过，报告记录映射，不覆盖现有 Skill。`active` 映射后在用户同意时更新 `settings.preferences.activeSkillId`。`connection`、API Key、`archiveDir` 绝不写入；`profileRevision` 只保留在原纪要元数据。 |
| `archive-status.json`、`Qwen原始转写/`（含 `本机分人.json`）、其它文件 | 无 / raw 快照 | 不建业务行；`archives` 保持为空，`archive-status` 不继承；Qwen 中间层不当作逐字稿；未知文件只保存到 `Jobs/imports/<token>/raw/` 并在报告列出。 |
| 导入过程本身 | `imports`、`import_previews`、`journal`、`outbox` | `imports(source_id, source_hash, meeting_id, report_json)` 记身份与报告；`import_previews` 存预检报告与 `sourceFingerprint`；`journal` 记 prepared/files_placed/committed/done/failed；`outbox` 只发 `migration.changed`，不排任何云端请求。 |

人工层与特殊语义的落点：

- **原稿**：`segments.raw` 永不被手工文本覆盖；`docs` 的旧版本（previous）与 raw 文件保留，可切换/恢复；导入不触发重新转写。
- **基线版本**：导入把 Mac 人工层合成为单一基线版（等价于 Mac `saved()` 的结果），不逐条重放历史 `edits`；导入后的编辑按 speech/数据规格继续产生版本与 `edits`，可回退，但不覆盖导入前的 raw 原件与 raw 快照。
- **手动文本与校对**：`manual_text` 优先于 `amount_text`/`glossary_text`/`raw`，显示规则与 Mac 一致；数量金额、术语待确认行写入 `text_reviews`，不自动确认。
- **说话人改名与确认**：`speakers.name/confirmed/match/profile_id` 体现 Mac 的有效确认与候选/拒绝状态；逐段的人工改派/合并已固化为 `speaker_override=1` 与 `speaker_id`，导入后不得被重新分人覆盖。
- **回声恢复**：`duplicate`、`possible_echo` 原样落库；导入时 `restored`（09-data 也称 `echoRestored`）为 0，Mac 中因 `manualText` 或 `speakerOverride` 已可见的回声在 Windows 同样不隐藏（`manual_text`/`speaker_override` 参与隐藏判断）。用户之后执行“恢复回声”写 `restored=1`（对应 Windows `transcript.echo {restore:true}`）；后续重转写必须保留已有人工层（Mac 的 `preserveSpeakerEdits`、`carryPriorEdits` 语义），不得把导入稿降级成新转写。
- **纪要人工层**：`tasks[].human`、`ownerEdit`、`taskBody` 全部保留；`results.checked=0`，归档笔记里的旧勾选不进入应用状态。导入后人工改负责人只更新负责人字段；若原模板/Skill 不在当前库，不强行按别的模板重写全文，提示重新生成或按原 `taskBody` 渲染。
- **归档**：导入不写归档、不继承 `obsidianFolder`/`archive-status`。用户重新绑定目录后，遵循 09-data 的托管区协议；若选中旧 Mac 归档目录，按托管区内嵌会议 ID、旧文件名与数据库映射联合认领原笔记（不单靠文件名），保留用户手写区、任务勾选和附件；新文件名、标题冲突由归档实现处理，非本规格范围。
- **设备与密钥**：声纹 `isOwner`、`summary-settings.connection`、钥匙串、Qwen 配置与应用签名均不跨机；Mac 资料里没有设备 ID 字段，Windows 的库 ID/device 绑定保持本机生成。

## 4. 读取样例得到的精确结果

样例：`15-fixtures/Mac-Example/05F3AD37-55B5-483B-ABD9-233DEE026541`。除注明外均为文件实测值。

**会议与音轨**

- `id = 05F3AD37-55B5-483B-ABD9-233DEE026541`；`title = 新品设计评审`；`mode = feishu`；`imported` 缺省；`status = complete`；`duration = 28.0`（`duration_ms = 28000`）。
- `startedAt = 818993675.611347` → Unix `1797300875.611347` → **UTC `2026-12-15T02:14:35.611347Z`** → Asia/Shanghai `2026-12-15 10:14:35.611`。`manual_title` 判定为 1。
- 两轨均为 2,688,000 字节 → **1,344,000 帧 = 28.000 秒**，48 kHz/mono/s16le，`origin_offset=0`：
  - `microphone.pcm` SHA-256 `bfd3d0ff23f57125cb46622f803a18fad6b60ff599e42cba36de11722895687b`
  - `meeting.pcm` SHA-256 `8c1c89e5f4a7031ca1870be881a979b907c1a194703f3a3777cebbd00c7fd5a6`
- `incidents = []`。

**说话人与 8 段**（`transcriptSegments = 8`，无 manual/echo 标注；`speakers`：`a=林晨`、`b=许宁`，均 `confirmedByUser: true`）

| T | track | start–end(s) | start–end(ms) | speakerID / 名称 | 原文 |
|---|---|---|---|---|---|
| T1 | meeting | 0–2.25 | 0–2250 | a / 林晨 | 先看一下音箱的三款配色。 |
| T2 | microphone | 2.45–4.4 | 2450–4400 | b / 许宁 | 中间这款，看着更柔和。 |
| T3 | meeting | 5–7.36 | 5000–7360 | a / 林晨 | 外壳就用这款暖白色。 |
| T4 | meeting | 8–11.34 | 8000–11340 | a / 林晨 | 夜间模式下，指示灯亮度降低一半。 |
| T5 | meeting | 12–14.9 | 12000–14900 | a / 林晨 | 这批样机，许宁负责，周五寄出。 |
| T6 | microphone | 15.4–17.4 | 15400–17400 | b / 许宁 | 好，我先确认一下地址。 |
| T7 | meeting | 18.4–20.4 | 18400–20400 | a / 林晨 | 好，外壳就定暖白色。 |
| T8 | meeting | 21–23.92 | 21000–23920 | a / 林晨 | 大家一致同意，夜间亮度降低一半。 |

**时间轴 3 个事件**（按 `(seconds,id)` 排序；只有时间坐标）

| 序号/标签 | kind | seconds / time_ms | text | id | 文件 |
|---|---|---|---|---|---|
| 1 / I1 | screenshot | 5 / 5000 | 无 | 2FADA4FD-CBF8-439C-9303-C9EA856215A1 | `screenshot.png` 2,966,695 字节，2304×1296，SHA-256 `35428b24ba3974ff82c6a1aef8dde4d7fe503b11e60fcd846771c78cee8eaccf` |
| 2 / N2 | note | 8 / 8000 | 夜间亮度降低 50% | CEBFEE78-B145-4BFD-803D-F855388FC3ED | — |
| 3 / H3 | highlight | 12 / 12000 | 重点标记 | CD3F6962-B2FC-4BC0-A87C-BC6A41B816E2 | — |

**analysis-senseVoice.json**（`createdAt=818999625.733049` → UTC `2026-12-15T03:53:45.733049Z`，Asia/Shanghai `11:53:45.733`）

- `screenshots=1`、`notes=1`、`transcriptSegments=8`、`summaryStyle="general"`、`skillVersion=6`。
- `inputRevision=f1a62a5d152f4614539d775f9265a44694a48166f93eadb7ed8d77836ef33595`（**不是** transcript 文件哈希；该文件哈希为 `b3fec0773e6239618f6b9031613ce79b5a92390cbd4030710c1cb8c03b482c5f`）；`assignmentRevision=41b4f495e2252e74f08eb73ebe37e9a19f0461cc804344b0ca926562aadd5775`；`profileRevision=f4d225fd2bb47bb9108d9874b72032070d349a7812fc73750ed38a92bf690f5a`；`ownerEdit` 缺省。
- `tasks` 1 条：`{id:0, task:"寄出", sourceOwner:"许宁", refs:[5], original:"- 寄出，负责人：许宁，截止：周五 [00:12 T5]", reason:"发言中明确指派或由已确认的说话人承诺", candidate:false, support:[], aiRelation:"SELF", aiEvidence:5, explicitlyUnknown:false}`，`speakerID/role/human` 缺省。映射到 `results.id='task-0'`、`owner_state='explicit'`、`owners=['许宁']`（`speakerID` 缺省，按 Mac `owner(doc)` 回退到 `sourceOwner`）、`due_text='周五'`；证据为 `T5 @ 12000ms`。
- `taskBody` 为以“## 会议目标”开头的正文；`markdown` 为“**会议时间**　2026年12月15日 10:14 · 00:28 / **参会人**　林晨、许宁”加正文，含 `## 纪要复核`、`## 手记补充`、`## 截图内容`、`## 时间轴资料`；逐字保留，不重写。
- `post-meeting-job.json`：`{id:同会议ID, model:"senseVoice", mode:"transcriptAndSummary", stage:"complete"}` → 静态 `jobs(kind='post_meeting', stage='complete')`，不重新调度。

**样例缺项与差异**

- 样例无 `speakers-*.json`、`glossary-*.json`、`text-edits-*`、`transcript-*-previous.json`、`SummaryHistory/`、`Qwen原始转写/`（含 `本机分人.json`）、`archive-status.json`；根目录也无 `Glossary/`、`Voiceprints/`、`summary-settings.json`。因此有效稿 = 原始 transcript，`manual_text`、`hiddenEcho`、`restored` 全为空/0。
- 本次实读的各份 `Mac-Example` 副本都只有这一场；**未发现第二场“未录音的 Timeline 目录”**。若测试另备此类目录，按 2.2 的 `missing_meeting_manifest` 阻断，不建空会议。
- 工作副本若出现 `Mac-Example/Mac-Example/<UUID>` 嵌套复制（整目录复制产物），预检只取直接 UUID 子目录，不递归，避免把同一场导入两次。

**验证脚本思路**（Python 标准库，只读样例 + 只读测试库；见 11-qa/verify.py 的 fixture 检查）：

```python
import json, hashlib, math, sqlite3, pathlib, datetime
FIX = pathlib.Path(r"C:\...\15-fixtures\Mac-Example")
MID = "05F3AD37-55B5-483B-ABD9-233DEE026541"
m = json.loads((FIX / MID / "meeting.json").read_text("utf-8"))
assert m["id"] == MID and m["title"] == "新品设计评审" and m["duration"] == 28.0
unix = m["startedAt"] + 978307200
assert math.isclose(unix, 1797300875.611347, abs_tol=1e-6)
assert datetime.datetime.fromtimestamp(unix, datetime.timezone.utc).isoformat().startswith("2026-12-15T02:14:35.611")
for t in ("microphone", "meeting"):
    v = (FIX / MID / f"{t}.pcm").read_bytes()
    assert len(v) == 28 * 48000 * 2 and 2688000 // 2 == 1344000
tre = FIX / MID / "Timeline"
entries = sorted((json.loads((d / "entry.json").read_text("utf-8")) for d in tre.iterdir()),
                 key=lambda e: (e["seconds"], e["id"]))
assert [(e["seconds"], e["kind"]) for e in entries] == [(5, "screenshot"), (8, "note"), (12, "highlight")]
tr = json.loads((FIX / MID / "transcript-senseVoice.json").read_text("utf-8"))
assert len(tr["segments"]) == 8 and tr["segments"][4]["start"] == 12 and tr["segments"][4]["speakerID"] == "a"
# 导入后另连只读 DB（或经 IPC meeting.open / MCP）：校验 meetings/tracks/entries/docs/segments/
# minutes/results/evidence/jobs/imports 行数、哈希、started_at、duration_ms、T5@12000、source=feishu、
# 8 段、3 事件、任务 complete、手动层为 0；并断言源目录所有文件哈希与导入前一致。
```

## 5. 错误与冲突处理清单

| 码/情形 | 检测 | 处理 |
|---|---|---|
| 损坏 JSON / 非法 UTF-8 / 必填键缺失 | 预检与暂存后各解析一次 | 会议级 → `blocked`；单个可选产物（注解/任务）→ 跳过并告警，raw 保留 |
| 目录名≠`meeting.id`；`entry.id`≠目录；`job.id`≠会议；speaker/entry 引用悬空 | UUID 一致性校验 | 会议级不符阻断；entry/job 不符跳过该项并报告；悬空引用不写 |
| 截断 PCM / 0 字节轨 / 缺轨 | 大小、帧数、期望音轨表 | 缺轨/空轨不建 tracks 行并标记 `missingTracks`；奇数尾字节保留并告警；时长差 >0.5 秒报 `duration_mismatch`，不裁剪 |
| 截图缺失/损坏/非 PNG；note 空文本；事件时间越界 | PNG 签名/IHDR、字段校验、时长复核 | 跳过该事件、保留 raw、报告 `skippedEntries`；不拖垮会议 |
| 缺逐字稿/缺纪要/缺对应输出 | 文件存在性、`post-meeting-job` 对照 | 会议照常导入，标记 `missingDocs`/`missingMinutes`；complete 但缺稿的 job 映射 failed+`IMPORT_OUTPUT_MISSING` |
| 未知 `mode/status/kind/model/stage/policy`、`skillVersion>6`、声纹 `version!=1` | 枚举/版本白名单 | `meeting.mode/status` 未知 → 会议级阻断；`entry.kind`/`job.stage` 未知 → 跳过该项；未知 `model` → 不建对应 doc/minutes/job；`skillVersion>6` → Markdown 作为历史原样保存；`policy` 未知 → 跳过该术语；报 `unknown_version`/`model_incompatible`；绝不猜值 |
| 模型不兼容（未知 model、声纹维度/版本不符、未来 Skill） | 模型与向量维度检查 | 不建该 doc/minutes/job；声纹跳过；原 Markdown/文件保留；本地模型未装只提示，不自动下载 |
| 人工层 revision 不匹配 | speakers/glossary 字节哈希、text-edits Swift 兼容 revision | 不应用、原件保留、`unmatched_manual_layer` 告警；不降级、不覆盖 |
| 同 UUID 同内容重复导入 | `imports` 快查 + 语义比较 | 列入 `existing`/`skipped`，不复制文件、不新增行；重复导入后库内容与文件数不变 |
| 同 UUID 内容不同 / 同批次重复 UUID / 目标目录已存在 | 内容指纹、UUID 唯一性 | 列入 `conflict`，默认不选；可选“作为副本”新 UUID 导入；原会议不覆盖；目标已存在则不写、报 `BUSY`/`conflict` |
| 会议标题相同（UUID 不同） | 身份只认 UUID，标题不参与去重 | 允许并存、不合并；归档阶段同名冲突由归档协议处理，导入不按标题去重 |
| 会议在回收站 | 查 `meetings.status='trashed'` | 报 `existing_trashed`；恢复或清除后重导，不自动覆盖 |
| 磁盘不足 / 路径过长 / 不可读 / 源被改动中间态 | 预检空间、路径长度、哈希复核 | 确认前禁用并报 `DISK_FULL`/`SOURCE_UNAVAILABLE`；源变化报 `STALE_REVISION` 重预检 |
| 录音中并发 / 库忙 / 已有迁移 | 库级迁移锁与状态检查 | 拒绝 `BUSY`；确认前快速失败，不半写；异常由 journal 恢复 |
| 取消 / 崩溃 / 提交后失败 | journal、提交门 | 提交前取消无残留（清暂存）；提交后按 `COMMITTING` 等真实结果；崩溃按 journal 清理/补记，源不动 |
| 回滚时会议已修改 | 版本/引用检查 | 拒绝整体回滚并说明；不删用户新数据；raw 保留 |

前端预检 UI 必须展示：源目录与只读声明；每个会议的标题、UUID、开始时间（本地+UTC）、时长、来源、音轨与时长/大小/哈希、段数与说话人、事件数、稿件模型、纪要模型/Skill/风格、任务模型/模式/阶段、人工层统计（manualText、改派、回声、待确认术语、任务人工确认、ownerEdit）、估算空间与状态；问题码、路径、严重级别和修复建议；库级项（术语条数/分类/待审批次，模板列表与当前项，声纹数量/兼容性/isOwner 提醒）及各自默认选中状态；汇总计数与选中空间；冲突项及默认跳过说明（若扩展选择输入再提供跳过/副本切换）；确认/取消按钮（无可导入项、空间不足、忙碌时禁用）；预览不写库提示；导入中的阶段进度；最终报告（created/skipped/conflicts、缺失与不兼容项、耗时/占用、回滚入口与“重新绑定归档”提示）。

## 6. Windows 测试建议

- 全部测试用样例副本：把 `15-fixtures/Mac-Example` 复制到 `%TEMP%\Shengji-QA-<run>\Mac-Example`，源目录设只读或记录全量 SHA-256 清单，测试后逐文件比对；测试库用独立的 `Shengji-QA-*` 目录，禁止指向正式录音库；不运行真实转写/录音自动化、不配置 API Key、阻断网络；不再递归复制出嵌套副本。
- 执行 `python 11-qa/verify.py` 确认资料与 SQL 自洽；导入后用 `python 11-qa/mcp_smoke.py <验收exe> --prepared-lab <可丢弃的 Shengji-QA 库>` 核对发现表、统计（1 场/28 秒/with_summary=1/by_source=feishu/by_date=2026-12-15）、T5 在 12 秒且说话人林晨/许宁、3 个事件和只读拒绝写。

| 用例 | 操作 | 通过标志 |
|---|---|---|
| T01 干净导入 | 选副本目录，预览后确认 | 精确得到第 4 节全部值；两轨帧数 1,344,000；8 段/3 事件/T5@12s；任务 complete；源哈希不变 |
| T02 重复导入 | 同一源再跑一次（含不同副本路径） | `existing`/`skipped`，会议、文件、统计均不增加，不复制 PCM/截图 |
| T03 身份冲突 | 改副本中一段文本后导入；另造同 UUID 已存在库 | 进入 `conflict`，默认不写；选“副本”才以新 UUID 导入且原会议不变；回收站中的同 UUID 提示恢复/清除 |
| T04 缺失/截断/损坏 | 分别删 `meeting.json`、`meeting.pcm`、`screenshot.png`；截断 PCM、改奇数长度、破坏 PNG/JSON、清空 note | 仅 Timeline 无清单 → blocked；空/缺轨 → `missingTracks` 且可导入；坏事件跳过并保留 raw；无数据丢失、不自动转写/补零 |
| T05 模型/版本 | 改 `transcript-unknown.json`、`skillVersion=99`、声纹 version/维度不符；另测未知 `mode` | 未知 model/未来 Skill 的产物跳过或标历史，会议仍可导入；未知 mode 会议阻断；确认无新 job、无云请求 |
| T06 人工层 | 添加匹配/不匹配的 `speakers-*`、`glossary-*`、`text-edits-*`、`-previous`、`SummaryHistory`、带 human/ownerEdit 的 analysis | 匹配时 manualText/改名/确认/回声/待审/旧稿/任务人工层全部保留；不匹配不应用且报告；原始文件仍在 raw；重转写不覆盖人工层 |
| T07 静态任务 | 分别以 queued/transcribing/analyzing/complete/failed 的 job 导入 | 未完成映射 cancelled+`IMPORTED_INCOMPLETE`，不进入 live 队列、不联网、不自动发云；complete 保持静态；断网/重启后仍无自动任务 |
| T08 归档复现 | 导入后重新选归档目录（含复制 `fixtures/archive` 到临时目录）；再绑定旧 Mac 归档副本测试认领 | 不自动写归档；重绑后按托管区 ID 识别旧笔记，保留手写区/勾选/附件；截图和事件顺序与样例一致；手改托管区停写不覆盖；不把 `archive-status` 的旧路径当绑定 |
| T09 回滚/崩溃 | 导入后点撤销；在复制中、提交前、提交后注入崩溃/断电 | 提交前无残留；提交后回滚只软删本次会议与本次新增未引用库项，raw 可审计；崩溃启动按 journal 自愈，其它会议不受影响；已修改会议拒绝整体回滚 |
| T10 环境 | 中文/长路径、只读源、低磁盘、取消预检、预检后改源文件、库中有监听/忙碌 | 路径不截断；空间不足禁用确认；源变化报 `STALE_REVISION`；取消无写入；忙碌快速失败；错误均有可读消息与下一步 |
| T11 回放/归档回归 | 导入后回听两轨；点 00:05 截图、00:08 笔记、00:12 星标；播放 T5 会议轨；重看纪要/归档 | 00:05 原话与截图相邻；T5 跳 12 秒且不落到 T6 许宁；两轨独立回放；原 Markdown 和人工层未变；`AT-SYS-04`、`E05`、`E18` 记录证据到 `evidence/<build>/<case>/<run>/`，不写密钥与私人原话 |
