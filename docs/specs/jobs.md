# 任务队列、会后作业与纪要提交规格（Windows）

> 状态：v1 实现规格。中文正文，字段、阶段、错误码和标识符保持英文。
> 分工：云转写协议、模型调用、证据审计与提示词细则见 [cloud.md](cloud.md)；归档字节格式与冲突处理见 [archive.md](archive.md)；人工层与文本编辑语义见 [speech.md](speech.md)。本篇只定任务状态、排队与取消、重试续传、提交门和纪要数据落库。
> 依据：59 源码 `D:\2.产品经理\12.07\声迹-会议软件\Shengji-1.0.0-build59-PRIVATE-源码-26.12.12\Shengji-1.0.0-build59-PRIVATE\Shengji\Source`（下文 `Source/`）、66 增量 `D:\2.产品经理\12.07\声迹-会议软件\Shengji-Windows\13-reference\changed-66`（`changed-66/`）、Windows 资料目录 `D:\2.产品经理\12.07\声迹-会议软件\Shengji-Windows` 下的 `06-backend`、`09-data`、`11-qa`、`12-coverage`、`15-fixtures`、已实现骨架 `D:\shengji-win\crates` 下的 `domain`、`store`。`[Mac]` 表示 59/66 已验证行为，`[Win]` 表示 Windows 必须补齐，`[新增]` 表示本规格要求但当前契约/schema 尚无。

## 0. 基线校准：66 的队列与提交边界

| 主题 | Mac 66 事实 | Windows v1 规则 |
|---|---|---|
| 作业粒度 | 每场一个 `PostMeetingJob`，`id == meeting.id`；`jobs[meeting.id]` 覆盖旧任务；没有独立 jobId、attempt、kind。 | 每次执行是独立 Job，`id` 为 jobId；`meetingId` 可为一场；终态行保留；attempt 从 1 起，重试/恢复 +1。 |
| 阶段 | 只有 `queued…complete/failed/cancelled`；取消仅允许 `queued/transcribing/localSpeakers/normalizing`；`naming/analyzing` 不可取消。 | 使用契约 11 个 stage；所有提交门前的活动阶段都可取消，新增 `cancelling`；`committing` 后取消返回 `COMMITTING`。 |
| 提交门 | `TranscriptionRun` 用 `NSLock` 串行 `cancel`、`beginCommit` 和启动 worker；`cancel` 先写 `post-meeting-job.json` 再杀 worker。没有持久化 `committing`，也没有 attempt 校验。 | 每 Job 一个持久化提交门：事务内检查取消与 attempt，置 `committing`；文件先落不可变目标；CAS 更新 active 指针；取消与旧 worker 结果都不能越过它。 |
| 启动恢复 | `load()` 把 `inProgress` 重置为 `queued`；`failed/cancelled/complete` 不动；没有旧 worker 隔离和云端提交不明状态。 | 取消请求优先；`committing` 按 journal 对账；活动作业先确认旧 worker 已死，再 attempt+1 重排；云端回执存在则续查，响应不明则 `NEEDS_CONFIRMATION`。 |
| 人工层 | 本地重转写直接覆盖 `transcript-<model>.json`，上一版写入时清空 `manualText`；Qwen 通过 `carryPriorEdits` 找回部分人工修改；纪要每次生成前把旧文件复制到 `SummaryHistory/`。 | 逐字稿、纪要、归档都按版本提交；旧稿不删；新稿按稳定键合并人工层，无法映射的修改只进复核；AI 不覆盖人工文本、负责人、勾选。 |
| 云端回执 | `prepare()` 在提交响应返回 `task_id` 后才写 `<track>-task.json`；提交请求已发出但响应丢失的窗口没有“可能已受理”状态；`flock` 仅限同场 Qwen。 | 提交前先写 `cloud_submit` intent；回执原子落库；响应不明进入 `NEEDS_CONFIRMATION`；旧 attempt 不重提；重试只查原 task。 |
| 纪要交互 | 没有 `minutes.edit`、人工勾选写入口；审计 findings 随 reconcile 进入正文/待确认，没有独立持久化产物；跨会总结仅 MCP 同步返回。 | 按契约持久化 findings/tasks/evidence；负责人变更集中提交；人工文本独立层；任务勾选以归档文件为准并只读回写；跨会作为 Job。 |

> 59/66 的一个关键事实：`PostMeetingQueue.process()` 在进入 `naming/analyzing` 前已经把逐字稿写入文件。Windows 保留“先封存逐字稿、再做可失败的纪要/归档”，并把这次封存显式化为一次 `committing` 门；因此 `post_meeting` 可出现两次 `committing`（见 §3）。`committing` 仍是契约里的同一个 stage，不是新枚举。

## 1. 作业模型与持久化

### 1.1 对外 DTO 与内部字段

对外严格保持 `contracts.ts::Job` 的字段：`id, meetingId, kind, stage, attempt, model, mode, progress?, error?, canCancel`。`Job` 语义如下：

| 字段 | 语义 |
|---|---|
| `id` | jobId，UUID；不等于 meetingId。导入的 Mac 静态历史保留 `id == 原 post-meeting-job.json 的 id`，新 Job 用新 UUID。 |
| `meetingId` | 单会作业归属；跨会作业见 §8 缺口，不能靠该字段表达多会范围。 |
| `kind` | `post_meeting \| import \| title \| dedupe \| proof \| reidentify \| vision \| minutes \| minutes_multi`。kind 只决定流水线、结果表与可写对象，不承载路径或命令。 |
| `mode` | `manual \| transcript \| transcriptAndSummary`。只有 `post_meeting` 具有跳过语义；其余 kind 复制入队上下文，供 UI 过滤。`jobs.enqueue` 不接受 `manual`。 |
| `model` | 来源或目标转写模型 `senseVoice \| fireRed \| qwen`。纪要提供商、endpoint、远程模型 ID 存 `params_json`/快照，不塞进 `Job.model`；`Job.model` 也不足以表达跨会混合模型，见 §8。 |
| `stage` | 契约 11 个值。非 `post_meeting` 使用子集：`title`→`queued,naming,committing,complete`；`proof`→`queued,normalizing,committing,complete`；`dedupe/reidentify`→`queued,localSpeakers,committing,complete`；`import`→`queued,committing,complete`；`minutes/minutes_multi/vision`→`queued,analyzing,committing,complete`。 |
| `attempt` | 新建为 1，初次执行沿用 1；每次 `jobs.retry` 成功受理，或崩溃恢复后要启动新 worker 时 +1。仅入队未启动的队列行恢复不 +1。所有 worker 消息、checkpoint、cancel、日志均带 attempt。 |
| `progress` | 可选 `0..1`；只在可确定时上报（轨道/窗口/条目完成比），否则省略；同 attempt 单调不降，换 attempt 重置；最多 2 Hz 落库。不得用假进度。 |
| `canCancel` | 派生字段：`queued` 且未取消，或 `transcribing/localSpeakers/normalizing/naming/analyzing` 且未取消时为 true；`cancelling/committing` 与三个终态为 false。 |
| `error` | 失败时的 `Fault{code,message,retryable,retained,action,traceId}`；带失败阶段与保留范围。`retryable` 只表示显式重试可能成功，不触发自动重试；`NEEDS_CONFIRMATION` 即使可重试也要新 consent。成功时为 `null`；功能降级不伪装成 error，留下复核项/归档 issue。 |

内部状态（不下发给前端）：`dedupe_key`、`priority`、`enqueue_seq`、`base_rev`、`base_doc_id`、`input_hash`、`params_json`、`request_id`、`cancel_requested`、`cancel_acked_at`、`commit_gate`、`commit_started_at`、`worker_pid`、`started_at`、`finished_at`、`error_json`。`params_json` 保存输入快照、目标版本、模板/provider/consent 引用和 `refresh`，不得写密钥、文件字节、自由文本明文。

### 1.2 持久队列与 schema 修正

SQLite 是唯一队列真相；内存只保存调度器游标。`jobs` 已有 `stage/attempt/base_rev/params_json/cancel_requested/error_code/updated_at`，`002-windows.sql` 补充了 `progress/error_json/created_at/can_cancel/base_doc_id`；还需迁移补齐：

- `jobs`：`dedupe_key TEXT`、`priority INTEGER NOT NULL DEFAULT 50`、`enqueue_seq INTEGER`、`started_at`、`finished_at`、`cancel_acked_at`、`commit_started_at`、`worker_pid`；建立活动单飞索引 `UNIQUE(dedupe_key) WHERE stage NOT IN ('complete','failed','cancelled')`，并**替换**原 `job_live(meeting_id,kind,model)`：原索引会让同会不同 entry 的 vision、跨 kind 任务或跨会 Job 被错误互斥。
- `checkpoints`：增加 `attempt`、`output_sha256`、`state('prepared'|'ready'|'verified'|'rejected')`；唯一键含 `(job_id, attempt, step, part)`，或保留 `input_hash` 作为独立复用依据。旧 attempt 的 checkpoint 只有在宿主重算输出哈希、输入哈希仍匹配且状态为 `verified` 时才可复用。
- `journal`：除导入/归档外，记录 `op=commit_transcript|commit_minutes`、`state=prepared|committing|committed|aborted`、目标不可变文件、哈希、base_rev、attempt；记录 `op=cloud_submit`、`state=prepared|accepted|unknown`。
- `requests`：沿用 `requestId+fingerprint` 幂等表；同 requestId、同指纹返回原结果/当前 Job，不同指纹 `INVALID_REQUEST`。指纹用带密钥的 HMAC，不存正文。
- 导入的静态 Mac Job 永不进入 live 索引：未完成 stage 映射为 `cancelled` + `IMPORTED_INCOMPLETE`，原 stage 保留在 `params_json`；不创建 worker、不发云请求（见 import.md）。
- `outbox` 在提交后写，事件含 `jobId, attempt, stage, revision, meetingId`；启动补发。UI 收到事件后按实体补读，不信任事件里的正文。
- `can_cancel` 与 `progress` 在每次状态事务内同步写入（`002` 已有列）；对前端仍以 `stage + cancel_requested` 重算 `canCancel`，读时不依赖可能过期的缓存。`error_code` 存稳定错误码，`error_json` 存完整 Fault；二者同事务更新，界面不直接显示内部堆栈或服务商原文。

### 1.3 单飞与合并

- 同 `dedupe_key` 的活动 Job 只允许一个。重复 `jobs.enqueue`/`meeting.title`/`transcript.dedupe`/`text.proof`/`speaker.reidentify`/`vision.analyze`/`minutes.generate`/`minutes.multi` 返回现有 Job，不新建、不重复计费、不新增 attempt。
- `post_meeting` 入队前置：`meeting.status == complete`、录音已保存、至少一轨字节数 > 0、录音/导入不在保存中；不满足返回 `SOURCE_UNAVAILABLE`/`BUSY`，不创建 Job。自动 `record.stop` 入队失败只提示，不撤销已保存录音。
- `dedupe_key`：`post_meeting` 为 `post_meeting:<meetingId>:<model>`；`minutes` 为 `minutes:<meetingId>:<model>`；`title` 为 `title:<meetingId>`；`proof`/`dedupe`/`reidentify` 为 `<kind>:<versionId>`；`vision` 为 `vision:<meetingId>:<entryId>`；`minutes_multi` 为 `minutes_multi:single`（同库只允许一个活动跨会 Job，不同问题返回 `BUSY`，相同请求合并）；`import` 为 `import:<sourceHash>`。
- `post_meeting` 的 `dedupe_key = post_meeting:<meetingId>:<model>`。同场同模型活动时，允许的合并：`mode` 从 `transcript` 升为 `transcriptAndSummary`（尚未进入 `analyzing`），以及 `qwen` 的 `refresh=false→true`（尚未进入 `normalizing`）；其余参数变更返回 `BUSY`，不静默降级。
- 同场不同转写模型、或不同模板/版本的作业是不同 Job；但**同一 `(meetingId, model)` 同一时刻只允许一个会修改文稿或纪要的 Job**（`post_meeting/proof/dedupe/reidentify/minutes`），跨 kind 冲突返回 `BUSY`。不同模型可以排队，由重任务通道串行执行；标题与截图分析不占这把锁。
- 所有入队端口统一终态策略：同键已有 `failed/cancelled` 且参数兼容时复用原 Job，按 `retry` 规则续做；已有 `complete` 或参数不兼容时新建 jobId（显式重做），旧 Job、旧版本都保留；同键仍活动时返回现有 Job（参数不兼容则 `BUSY`）。`meeting.import` 不隐式串联 `post_meeting`，更不得在无同意时自动走 Qwen。
- 终态保留供审计；`jobs.get(meetingId)` 默认返回该会议所有活动 Job 及每个 kind/model 最近一条终态；无过滤时再返回其他活动任务。`job.changed` 只增不减，客户端按快照对齐。

### 1.4 输入快照

- 每次 attempt 启动时锁定：各音轨字节数/SHA-256、模型包清单版本与哈希、当前活动文稿 id/revision/hash、时间轴 entries 的有序 id/revision/hash、模板 id/revision/正文哈希、`skillVersion`、算法/审计版本、provider+模型、consent 引用；标题与说话人显示名只随快照保存作展示元数据，不进入内容 freshness 哈希（见 §5.1）。`params_json` 存快照；`input_hash` 为规范化哈希。
- 纪要从生成到提交不重新读取“最新”资料：Mac `MeetingAnalysis.analyze` 在生成后、复核后两次重读输入并比较 revision，不一致即失败；Windows 沿用为 `STALE_REVISION`，不把半途新资料混入旧结果。会后作业的音频在整个 Job 固定；文稿/时间轴在每个阶段启动时重取，并把该阶段输入哈希写入 checkpoint，变化时按 `STALE_REVISION` 处理。
- `refresh=true` 只重做本地后处理和版本封装，复用云端原始结果与回执；绝不因此再次上传或提交付费任务。
- 默认不把 `Job.model`/provider 当权限；scope 由宿主签发，所有 ID 必须属于当前库与当前 session 授权会议。调用方必须显式给 `meetingId/versionId/summaryId`，后端不得用“当前窗口正在看的会议”补全；ID 与 parent/目标不符按 `WRONG_SCOPE`/`NOT_FOUND` 拒绝。

## 2. 调度、单飞与提交门

### 2.1 队列策略

- 每库一条重任务通道（一个本地模型 worker 同时工作），队列按 `priority DESC, enqueue_seq ASC, id ASC` 取出。隐式/自动 `post_meeting` 默认 `priority=50`；`jobs.retry` 与独立交互端口（`text.proof`、`speaker.reidentify`、`transcript.dedupe`、`minutes.generate`、`vision.analyze`、`minutes.multi`）为 `80`，优先于自动会后任务；同优先级 FIFO。运行中的作业不被抢占。
- 录音优先 `[Win]`：`phase != idle`（`starting/recording/saving/recovering`）、导入、输入检查或声纹登记进行时，调度器不出队、不启动新 worker；录音启动不等待队列。已在运行的重任务不强制杀掉以免丢结果，但必须降为低于录音的进程/IO 优先级，并在下一个可安全检查点让路（不开始下一阶段/下一轨）；确需硬停时只能走取消流程并保留已验证检查点，不能静默销毁结果。`record.stop` 先提交会议与音轨，再尝试入队；入队失败不得回滚录音。
- 单场失败不阻塞下一场：硬失败写终态后调度器继续；不自动无限重试。`cancelling` 在旧 worker 确认退出、Job Object 关闭、临时输出清理后才让出重任务通道；不得与旧 worker 并行启动第二个本地模型；queued 取消无 worker，可立即让出。
- 单实例/库租约保护一个宿主；worker 不持库写权限。MCP 写端口转发给宿主，宿主不在时返回 `APP_REQUIRED`，不得绕过调度器直接跑任务或写云端回执。
- 队列不持久化“运行中游标”：worker 状态由 `jobs + worker_pid + Job Object + journal` 恢复；进程退出、UI 关闭、MCP 断开都不改变队列。

### 2.2 锁顺序

| 锁 | 范围 | 规则 |
|---|---|---|
| 库租约/迁移锁 | 整个库 | 启动取得；导入/迁移与任务互斥；不在网络/推理期间持有。 |
| 会议级写锁 | `meetingId` 排序 | 多会任务按 ID 升序取；提交时短持有；不跨模型调用、HTTP、文件大拷贝。 |
| 资源门 | `jobId`、`(meetingId,model)`、Qwen 回执、归档路径 | 固定顺序：库 → 会议 ID 升序 → 资源 → 短 DB 事务。归档锁在会议级写锁之后；不得持 DB 事务等文件/网络/对话框。 |
| Job 提交门 | 每 Job | 见 §2.3；与取消共用同一持久化判断。 |
| Qwen/云端回执 | 每会议/每轨 | 由宿主唯一写；worker 不提交云端；重试/恢复先读回执再决定是否查询。 |
| 归档锁 | 每会议外部笔记 | 文件锁 + 读后哈希复核；归档失败独立，不占 Job 门。 |

### 2.3 提交门与取消判定（宿主唯一）

发布任何用户可见版本前调用同一提交门；checkpoint 是作业内部暂存，写 `checkpoints` 时校验 attempt 与输入哈希，不发布 active 指针，不进入 `committing`。

```text
try_cancel(job_id, attempt):
  gate(job_id):                         # 进程内互斥 + DB 条件更新
    tx:
      j = job(job_id); 校验 scope、meetingId、attempt
      if j.attempt != attempt: fail STALE_ATTEMPT
      if j.stage == committing: fail COMMITTING   # 状态不变，UI 等待真实结果
      if terminal: return j
      if j.stage == queued:
        stage = cancelled; cancel_requested = 1; outbox(job.changed); return j
      stage = cancelling; cancel_requested = 1; outbox(job.changed); return j
  # 锁外通知 worker / abort HTTP / 停轮询；取消请求已持久化才发信号
  # 宽限 2s 后仍在则只终止本 Job 的 Job Object；崩溃也不得让作业复活为 queued
```

```text
publish(job_id, attempt, staged_output):
  # 门外的纯校验：schema、哈希、非空、引用、目标路径仍在库内；失败直接 failed
  gate(job_id):
    tx:
      j = load; 校验 scope/attempt
      if j.attempt != attempt: fail STALE_ATTEMPT
      if j.cancel_requested or j.stage in (cancelling,cancelled): fail CANCELLED
      if j.stage != expected_active_stage: fail BUSY
      stage = committing; commit_gate = transcript|minutes; commit_started_at = now
      journal(op=commit_*, state=prepared, target_files, hashes, attempt)
      outbox(job.changed); commit tx
  # 文件已经/现在落到同卷不可变目标，fsync；不得覆盖同名目标
  tx:
    if journal.state == aborted: fail CANCELLED
    CAS active_rev / base_rev / input_hash 与人工层版本
    写新版本、evidence/tasks/findings、更新 active 指针
    stage = complete; progress = 1; journal committed; outbox(job.changed, entity.changed)
  on failure:
    tx: stage = failed; error = fault; journal aborted
    旧 active 指针和旧版本保持原样；孤儿文件只由后续 GC 处理
```

- 取消在门内先于提交则提交必须看到 `cancel_requested`/`cancelling` 并失败；提交先置 `committing` 则取消得到 `COMMITTING`，不得假报取消。文件不可能与 active 指针同时“半提交”：指针落库是唯一判定。
- `committing` 窗口只做短校验、文件落位和 DB 事务，不做模型/网络/等待用户。崩溃恢复见 §4.4。
- 归档、通知、应用内事件都在提交之后；归档失败不得回滚已提交版本。

## 3. 会后模式、阶段与可失败步骤

### 3.1 模式顺序

```text
manual             : 只保存录音/导入素材；不创建 post_meeting Job，不自动命名/分析；已有材料的归档仍按 §5.4 由版本提交触发。
transcript         : queued → transcribing → localSpeakers → normalizing → committing(T) → naming? → complete
transcriptAndSummary: queued → transcribing → localSpeakers → normalizing → committing(T) → naming? → analyzing → committing(M) → complete
```

- `committing(T)` 是逐字稿封存：先写新 Doc 版本并 active，再允许 `naming/analyzing`；`naming` 失败不会撤销逐字稿，`analyzing` 失败也不会。`committing(M)` 是纪要版本提交。若分析被跳过则没有第二次门。
- 跳过条件：`naming` 仅在 `needsAutomaticTitle == true` 且封存稿非空时执行；手动标题/尚不满足条件即跳过。`analyzing` 仅 `mode == transcriptAndSummary`、稿非空、且无 fresh 纪要及时执行；`transcript` 模式永不自动分析。`manual` 无 Job；`jobs.enqueue(mode=manual)` 返回 `INVALID_REQUEST`。
- Windows 把本地模型的 `localSpeakers` 也作为显式阶段（Mac 66 本地转写把分人/回声内嵌在 `transcribe` 里，Qwen 才有 `localSpeakers`）。阶段可见、可单独失败和续跑，符合契约与 JOB-03/JOB-09。
- `qwen` 的 `transcribing` 含上传、提交、轮询、下载；`localSpeakers` 含本机分人/声纹/回声，`normalizing` 含 Qwen 稿的术语/金额后处理。`refresh=true` 且已有云端原始结果时跳过 `transcribing`，不重新上传；`refresh=false` 且已有封存稿时视为已完成，不做重复付费调用。显式“重新转写”应换 job 并保留上版，不能覆盖当前稿。
- `localSpeakers/normalizing` 的功能性失败默认降级继续（见 §3.2），不把已得到的原始转写丢掉；取消、磁盘满、输入哈希变化、worker 死亡等基础设施失败是硬失败。
- 切换模型只改变本场查看/转写目标，不改全局默认，不自动建 Job；无稿显示“开始转写”，不伪造已有结果。重命名在 UI 的 `naming/analyzing` 期间禁用，但以 §3.4 的服务器 CAS 兜底。
- 设置里的 mode/model 变更只影响此后新入队的 Job，不静默改动已排队任务或历史稿；Qwen 自动入队没有有效外发 consent 时返回 `NO_CONSENT` 并提示授权，不自动改用本地模型、不改写原录音。

### 3.2 阶段输入、检查点与失败策略

| 阶段 | 输入/产出 | 检查点 | 失败策略与复核入口 |
|---|---|---|---|
| `transcribing` | 音频只读；本地解码/VAD/ASR 出 raw 段；Qwen 逐轨回执+原始结果。 | 每轨 `decode/vad/asr`；Qwen 每轨 receipt/raw；输入哈希含音频与模型。 | 无音频 `SOURCE_UNAVAILABLE`；模型缺失 `MODEL_MISSING`（不静默转云）；格式错 `UNSUPPORTED_MEDIA`；全空 `NO_SPEECH`；网络/429/401 按 §4.2；取消后丢弃未验证输出。 |
| `localSpeakers` | 分人、声纹候选、回声检查；只改归属/候选/隐藏标志，不改时间、原文、段序。 | 每轨/每遍；保留原始文本与人工覆盖的哈希。 | 功能性失败（模型缺失、分人失败、回声算法失败）：保留未分人/未隐藏状态并进入复核，不伪造身份、不删重叠发言；可由 `speaker.reidentify`、`transcript.dedupe` 单独重试。基础设施失败硬失败。 |
| `normalizing` | 术语、金额/数字校对（Qwen 金额；本地是否做金额按 speech.md 的显式规则）；生成待确认 reviews。 | 每文稿/每轨；术语库 revision + 输入哈希。 | 失败保留未校对文本和待确认项，不吞数字/否定；可 `text.proof` 重试。人工文本优先，不被自动改写。 |
| `committing(T)` | 写不可变 Doc 版本；active 指针；旧版本、人工层保留；触发归档与事件。 | 提交门 + journal；输出哈希。 | 抛错即硬失败，active 不动；重试从最近的封存检查点继续。空稿保护见 §3.3。 |
| `naming` | 用封存稿生成本地标题；仅 `needsAutomaticTitle && 非空稿 && text 模型已装`。 | 标题候选、base title/titleRevision；`title_jobs` 可辅助。 | 失败只记日志与 `needsAutomaticTitle` 保留，作业继续；可 `meeting.title` 或下次重试。手动改名已完成则不再覆盖。 |
| `analyzing` | 纪要输入快照；证据审计；任务/负责人/证据/引用的结构化结果与 Markdown。 | 分块抽取/合并、审计窗口、任务复核、合并结果；输入/模板/算法哈希。 | 硬失败：旧纪要、逐字稿、人工层保留；`jobs.retry` 只补失败窗口/阶段，不重新做已校验的 ASR；旧版不删。 |
| `committing(M)` | 写不可变 Minutes 版本、tasks/evidence/findings、active；触发归档。 | 提交门 + journal；引用/空结果校验。 | 硬失败，旧 minutes 不动；不因归档失败回滚；人工层保护见 §5。 |

### 3.3 空结果与人工层保护

- **空逐字稿** `[Win]`：所有可用轨道的转写结果合计为空时，任务失败 `NO_SPEECH`，不发布空 Doc；已有非空稿时同样失败并保留当前稿。Qwen 的终态空轨结果按 `ASR_RESPONSE_HAVE_NO_WORDS` 缓存，重试不重复上传；部分轨道为空、部分有内容时保存非空结果并暴露逐轨 warning（见 §8），不把空轨伪装成成功语音。空轨本地补检若启用，必须记录来源与复核项，不能静默混入 Qwen 稿。
- **与 Mac 的明确差异**：Mac 在“没有任何旧稿”时可能把空结果落成零段稿并 `complete`，只在重转写已有稿时抛“重新转写未检测到语音，已保留当前逐字稿”；Windows 统一失败为 `NO_SPEECH` 且不发布空 Doc，UI 用 `error.retained` 展示“未检测到可转写语音”，保留录音并允许换模型/重试。该差异必须写入验收说明，不能同时保留两套成功语义。
- **空标题**：`meeting.title` 返回 `EMPTY_RESULT` 并保留原名；自动命名失败不改名。
- **空纪要**：Markdown 为空、结构不可解析或没有任何结论/行动/摘要/待确认时返回 `EMPTY_RESULT`，不提交、不替换旧纪要；模型失败与资料不足要区分，不能把“生成失败”写成“无任务”。
- **旧稿与人工层**：新逐字稿只按稳定键 `(track,startMs,endMs,raw)` 承接旧 `manualText`（原文与边界一致）、`speakerOverride`、`echoRestored` 和已确认说话人；带冲突/无法映射的修改进入 `priorEditsNeedsReview`/review findings，旧版本保留。不得因重跑 ASR 清空旧稿的人工层。
- **文稿版本**：任何改变用户可见逐字稿的提交（`post_meeting` 封存、`proof`、`dedupe`、`reidentify`、`restore`、`echo`、`text.review/apply` 或同步编辑）都生成新 Doc revision，旧 revision 及其中的旧人工层保留；raw 段文本、时间、ordinal 不因后处理改变（人工文本、标注、说话人另层）。旧纪要引用其 versionId 仍可校验，新 revision 会使旧纪要按 §5.1 显示“来源有更新”。
- 人工负责人、`manualText`、勾选和旧归档区不被任何 Job 删除或覆盖；归档与纪要的版本保护见 §5。

### 3.4 重命名、删除与后台竞态

- 手动 `meeting.rename` 与自动命名都通过标题 CAS：手动保存写入新 `titleRevision` 并清除 `needsAutomaticTitle`；自动命名提交前读当前行，只有 `title/titleRevision` 与快照一致且仍 `needsAutomaticTitle` 才落盘，否则不覆盖。自动命名失败是软失败。
- 显式 `meeting.title` Job 若发现手动改名已抢先，返回 `STALE_REVISION`（不覆盖手动标题）；`post_meeting` 内的自动命名则记日志并继续后续阶段。UI 可在命名/分析时禁用改名，但服务器必须 CAS 兜底；录音中改名拒绝。
- 归档改名靠内嵌会议 ID 找原笔记并重命名，保留用户区；若外部同时编辑则 `conflict` 停写，不另写一篇。手动改名不改目录，不改会议 ID。
- 删除/移入废纸篓前先处理 live Job：活动 Job 进入取消并等其停机（`committing` 时拒绝或等结果）；删除后不得有旧 worker 回写，队列行不再调度。归档和旧版本保留（见 archive.md/09-data）。

## 4. 取消、重试、续传与崩溃恢复

### 4.1 状态机

```text
queued ──start──▶ transcribing ─▶ localSpeakers ─▶ normalizing ─▶ [committing(T)] ─▶ naming? ─▶ analyzing ─▶ [committing(M)] ─▶ complete
  │                   │                 │               │                  │             │            │              │
  │                   └──────────── cancel ────────────┴──────────────────┴─────────────┴────────────┴──────────────┘
  │                                       ▼
  │                                  cancelling ──(worker 停止/被杀，清理完成)──▶ cancelled
  ├─cancel(queued) ──────────────────────────────────────────────────────────────▶ cancelled
  └─hard fail(任意活动阶段) ──────────────────────────────────────────────────────▶ failed

[committing] ──cancel──▶ Err(COMMITTING)，状态不变；──commit ok──▶ 下一阶段或 complete；──commit fail──▶ failed
failed / cancelled ──jobs.retry（attempt+1）──▶ queued
```

`cancel` 在任何提交门之前有效；进入 `committing` 后只在真实提交完成/失败后由 `job.changed` 通知，不假报已取消。`naming/analyzing` 在 Windows 可取消（Mac 66 不允许），取消后已封存的逐字稿保留。

### 4.2 取消的精确行为

| 取消位置 | 受理与返回 | 对 worker/网络 | 结果与保留 |
|---|---|---|---|
| `queued` | 立即返回 Job `stage=cancelled`；不产生新 attempt。 | 无 worker、无云端请求。 | 若来自合并任务，只取消该 Job；旧版本不变。 |
| `transcribing`（本地解码/ASR） | 返回 `cancelling`，随后 `cancelled`。 | 发 cancel；2s 宽限后终止 Job Object；未验证输出丢弃。 | 完成且已验证的 checkpoint 保留；旧稿、原始音频不动。 |
| `transcribing`（Qwen 上传、提交前） | 返回 `cancelling`；若提交尚未发出，中止上传/请求。 | 停止轮询与传输；不产生第二次付费提交。 | 回执/intent 保留；重试若可确认未受理则不重提，否则按 §4.3 处理。 |
| `transcribing`（Qwen 已受理、轮询/下载） | 返回 `cancelling`，随后 `cancelled`。 | 停轮询；下载取消；**不删除 task_id**；云端可能继续运行并计费。 | 回执保留；重试只查询同 task；迟到的结果不得发布。 |
| `localSpeakers/normalizing/naming` | 返回 `cancelling`，随后 `cancelled`。 | 终止本地模型/子进程；停止后续阶段。 | 已提交的上一步和已验证 checkpoint 保留；人工层不动；旧稿/旧纪要保留。 |
| `analyzing` | 返回 `cancelling`，随后 `cancelled`。 | 中止本地/远程请求与后续窗口；不写半成品原因。 | 旧纪要、逐字稿、人工层保留；已校验窗口 checkpoint 可续。 |
| `committing`（任一提交门） | 返回结果错误 `COMMITTING`，Job 状态不变；UI 等真实结果。 | 不终止提交；不发送取消。 | 提交成功则版本上线且 Job `complete`；失败则 `failed`，active 不变。 |
| `cancelling`/`cancelled` | 幂等返回当前 Job。 | 不重复发信号。 | 原保留不变。 |
| `failed`/`complete` | 返回当前终态 Job；`canCancel=false`。 | 无。 | 不能通过 cancel 改变；重试另走 retry。 |
| attempt 不匹配 | 错误 `STALE_ATTEMPT`。 | 不操作当前 Job。 | 客户端刷新 Job 状态。 |

- 取消必须先提交“已取消/正在取消”再杀 worker；若宿主在杀 worker 前崩溃，重启按 `cancel_requested` 处理为 `cancelled`，绝不自动续跑。
- 仅终止本 Job 创建的进程树（Job Object），禁止按 PID 通配 `taskkill /T`，避免 PID 复用误杀。云端 HTTP 由宿主取消；已上传/已提交的远程任务无法撤回，确认文案必须说明“可能继续运行并计费”。
- 云端提交在途时收到取消：本地按取消处理，但 `cloud_submit` 可能为 `unknown`；后续 retry 不自动重提，按 §4.3 的 `NEEDS_CONFIRMATION` 分支。已发出但未完成的远程纪要/视觉请求同此规则：本地可立即停等，远端可能继续处理并计费，不自动重新 POST。

### 4.3 重试、续传与旧 attempt

- `jobs.retry` 只改变 `failed/cancelled`；活动状态返回当前 Job 且不 +1，避免双击造成双 attempt；`complete` 返回 `INVALID_REQUEST`。成功受理时 `attempt += 1`，保留 `dedupe_key/priority`，清 error，重新排队。若同 `dedupe_key` 已有另一个活动 Job（例如旧失败 Job 与新版本 Job 并存），返回 `BUSY`，不生成双活动 Job。
- 重试前校验模型/资产哈希、音频哈希、目标版本与 consent：外部任务必须有有效 consent；`NEEDS_CONFIRMATION` 没有新的显式外发同意时仍返回 `NEEDS_CONFIRMATION`，不得自动重试。
- 外部提交的判定边界：Qwen 720 秒未终态 → `failed(REMOTE_PENDING)`，保留回执与 task_id，重试只查同一 task；明确未受理（连接未发送、鉴权/参数拒绝、429 且有明确响应）无回执，可按退避重试；已经发出请求但超时/5xx/响应截断/宿主崩溃 → `cloud_submit=unknown`，进入 `NEEDS_CONFIRMATION`。纪要/视觉的 Chat Completions POST 同样适用：请求已发出但未得到完整响应仍在 unknown 处理，不自动重发；明确未受理的 4xx 可按错误类型处理。`NEEDS_CONFIRMATION` 的 retry 必须带失败后新签发的 consent，原 consent 不足以重提；重新提交需记审计。每次上传、提交和远程生成前复核 consent，撤销即 `NO_CONSENT` 且不再外发；已受理的云端任务仍可能计费。
- 检查点复用规则：记录按 `jobId + attempt + step + part` 隔离；跨 attempt 复用查询按 `jobId + step + part + input_hash`，且输出 SHA-256 重算、状态为 `verified` 后才生效。旧 attempt 的未验证输出、迟到 `result/error`、旧 worker 的 `job.changed` 一律丢弃并记审计日志，不能改新 attempt 的状态或 active 指针。
- 阶段续做：`transcribing` 只重做未完成轨；Qwen 已受理时只查询/下载同 task；`localSpeakers/normalizing` 复用封存 raw 与云端结果；`analyzing` 只补失败/缺失窗口，已完成窗口和审计不得重跑（除非模板/输入/算法哈希变化）；`committing` 不自动续，崩溃后不进自动恢复队列，重试从最近封存点重新做提交校验。
- 提交前依赖变更：minute 目标 version 不可用或输入哈希不符 → `STALE_REVISION`，不拿“最新稿”顶替；会后阶段重新快照后继续，旧 attempt 的任何结果不得写入。
- 旧 Job 终态仍在；新 Job 重做产生新 Doc/Minutes 版本，旧稿/人工层/旧分钟都保留；`transcript.restore` 走独立 CAS，不复活旧 Job。
- `attempt` 在事件与 worker 协议中必填。宿主的取消/重试/提交同时按 `jobId` 与 `attempt` 判定；旧 worker 在收到取消前发出的结果在进入提交门时因 attempt 或取消标志被拒。

### 4.4 启动恢复与 journal/outbox

```text
on_boot():
  取得单实例 + 库租约；先完成 CLI/worker 分派，不先创建窗口
  1. 读 journal：未完成 commit_* 先把文件放回/完成不可变落位；按 DB active 指针判定是否已提交
  2. 遍历非终态 jobs：
     cancel_requested=1 或 stage=cancelling → 置 cancelled；确认旧 worker 树已死；清本 Job 临时区
     stage=committing → journal 已 committed 且版本 active：置 complete；否则 failed（COMMIT_INTERRUPTED）
     cloud_submit accepted(task_id) → 保留回执，进入续查；unknown → failed(NEEDS_CONFIRMATION)，不自动重提
     其余 pre-commit 活动 stage → 确认旧 worker 已死；attempt += 1；置 queued；保留 verified checkpoints/receipts
     queued（未启动、未取消）→ 保持 queued，attempt 不变；由调度器继续
     failed/complete/cancelled → 保持，不自动重跑
  3. 重放 outbox（从客户端 afterSeq 之后）；无新版本则返回快照
  4. 清理：只清 Jobs 下无 journal 引用的临时/孤儿文件；不删音轨、旧版本、人工层、回执、归档
  5. 录音空闲且无阻塞时启动调度；归档待同步状态置 pending，由归档服务独立补同步
```

- `cancel_requested` 是取消优先于续传的持久标记：启动时只要它为 1（或 stage 为 `cancelling`）就不得重新入队；若数据损坏导致无法判定，宁可不启动并显示可操作错误，不能自动重提云端。
- `committing` 的崩溃恢复只信 SQLite 提交结果与 journal 目标哈希：要么版本完整 active，要么 failed；绝不发布半成品，也不把未提交算成功。
- 云端回执与原始结果分开：有回执先查原任务；结果 URL 失效/下载失败按网络错误处理，保留回执；`unknown` 状态必须人工确认后带新 consent 才能重新提交。
- `WORKER_DIED`（宿主仍在）→ `failed`，保留 checkpoint，等待用户 `jobs.retry`；宿主崩溃后由 boot 流程重排。OOM、超时、管道断开同样处理；不自动选择收费云端。
- 磁盘满：提交/下载失败返回 `DISK_FULL`，原始音频和旧版本不删；清理工作只删本次临时文件，释放空间后重试。
- UI 收到 `complete/failed/cancelled` 后再发通知；失败通知带“可在会议里继续”，成功不打扰；只对正式库发系统通知（Mac 66 仅标准库发通知），测试库只记日志，避免测试数据泄露。错误横幅、进度卡和成功提示都按 `jobId/meetingId` 归属，切换会议不得把 A 场的错误/成功显示到 B 场；`jobs.get(meetingId)` 是每条列表状态的来源。

## 5. 纪要流水线与数据提交

本节只定义**任务状态与提交边界**；分块、提示词、审计窗口算法、解析细节与预算按 cloud.md §5。Mac 66 的审计 findings 不独立持久化、只由 reconcile 消费；Windows 按契约持久化。

### 5.1 输入、生成与多阶段提交

- 触发：`post_meeting.transcriptAndSummary` 的 `analyzing` 阶段；或显式 `minutes.generate`。无稿/空稿不创建 Job（`minutes.generate` 拒绝）；不调用远程，不消费费用。`minutes.generate` 抓取 `meetingId/versionId/templateId` 与当前 provider/Skill/consent 快照；`versionId` 必须为合法 Doc 版本，不能由“当前窗口”补全。
- 固定顺序：快照 → 截图 OCR/视觉、手记与逐字稿证据集 → 分块抽取/合并 → 生成首稿 → 独立证据审计（逐窗，受审查）→ 对账/复核 → 责任人/期限/人工层 → 引用回填与校验 → 空结果/格式校验 → 提交新 Minutes 版本。提交门前的每一步都可取消；`analyzing` 被取消或失败时旧 Minutes、逐字稿、人工层不变。
- 证据审计：以原始发言为单位，800 字符切行、12,500 UTF-8 字节窗口且保留前窗末两行、每窗每类零到六个 T 号；缺类/越界/重复/格式错计失败窗。审计提案不得直接改写结论，只允许对账器提升；失败窗必须进入 findings/复核队列，不能当“无任务”。Windows 在每个审计窗与每个抽取窗写 checkpoint，并在结果中持久化 `auditCoverage`、`failedWindows`、`rejected`（放 `minutes.findings_json` 的 audit 元数据）；重试只补失败窗。长会必须覆盖末段与隐藏回声占位规则，不得截尾。
- 复核队列：`findings`（证据不足、审计不完整、负责人/期限争议、引用失效、未解决候选）与 `Task` 的 `ownerState/reason/evidence` 构成统一复核视图。每个独立任务要么有可回放证据，要么有明确 `reason`/finding；不因缺姓名/期限删任务，不凭空补人，不用主题相似从别场推人。`Finding.resolved` 由后续负责人确认、证据修复或重新生成消解；v1 没有单独 dismiss 端口，见 §8。
- 自动模式的跳过与保护：`transcriptAndSummary` 仅在稿非空且没有 fresh 纪要及时分析；当前稿已有 `manualText`、人工负责人改动或待保存编辑时，自动作业不得覆盖当前纪要，保留旧版并提示“来源有更新”，由用户显式 `minutes.generate`；自动生成的新版本可成为 active 的前提是无用户层且输入未变。`transcript` 模式永不自动分析。手动 `minutes.generate` 是显式动作：输入不变且无人工层时可生成新版本并保留旧版；有用户层或生成期间出现用户编辑时，新结果只能作为非 active 候选，需显式采用（采用端口见 §8）。
- “来源有更新”：读取当前 active Minutes 时用快照重算 `isCurrent`：文档/文稿版本哈希、时间轴哈希、模板/Skill 版本、provider/模型、审计/算法版本任一变化即为 stale；标题、说话人显示名、`manualText`、负责人人工选择、勾选和归档状态不使内容 stale（它们属于显示/人工层；仅改名的负责人投影按 §5.2 同步）。stale 时 UI 只提示并给重做入口，不自动重跑；旧版可读。当前契约/schema 对 `Minutes.current` 的 active 与 fresh 两义混用，见 §8。
- 纪要提交新版本：`minutes.revision` 递增，旧版本保存（`SummaryHistory` 对应 DB 历史行不可覆盖）；仅当输入/版本未变且无并发人工层时才切 active；否则非 active 候选或失败，绝不以 last-writer-wins 覆盖人工内容。归档作为提交后的独立副作用。

### 5.2 人工负责人集中提交

- `minutes.owner(summaryId, changes)` 为批量事务：`changes` 一次提交所有修改（`set`/`restoreAuto`），不逐条写；`expectedRevision` 必填。任一条不合法则全部拒绝，不部分生效。
- 校验：summary 存在且是当前 active、`expectedRevision` 等于当前 revision、任务 id 存在、speaker id 属于来源文稿、每个 `speakerIds` 无重复；`restoreAuto` 的 `speakerIds` 必须为空。服务端另记录并核对内部 `ownerEdit` 与来源 `inputRevision/assignmentRevision`：来源分配变更或输入 revision 改变 → `STALE_REVISION`/`OWNER_UNCERTAIN`，要求刷新或重新生成；不得用新名字猜旧行。Mac 的 `createdAt/ownerEdit/inputRevision` 多重乐观锁在 Windows 由 revision CAS + 内部快照哈希承接；当前 DTO 未暴露 createdAt/ownerEdit，不能要求客户端提交它们（见 §8）。
- 语义：`set` 写 `tasks.human`，`ownerState='manual'`，保留原 `refs/support/reason`；`restoreAuto` 清 `human`，按本地复核重新显示 candidate/explicit/unknown。未确认的说话人名继续标“姓名待确认”；不因人工选择自动确认声纹或身份。重渲染基于保存的 `taskBody`/结构化任务，不在最终 Markdown 上做字符串替换；保留原话与引用。Mac 的 `assignmentRevision` 规则、负责人字段替换范围和旧版保留在 Windows 保持。
- 提交时重渲染 Markdown，写新 revision、`ownerEdit`、旧版保留；归档触发刷新。若 current 已有 `manualText`，负责人批量更新结构化 tasks 和生成块但不改人工文本；界面必须提示“人工文本优先”，避免用户以为正文已变。编辑冲突/失败时保留 UI 草稿，重新拉取后再提交；不能吞掉失败。
- 说话人改名/合并等源变更若仅改显示名，应通过同一负责人投影刷新并保留 `human`；内容/时间/归属变化则标记 stale 或 `OWNER_UNCERTAIN`，由 `minutes.audit`/重新生成处理。`minutes.audit` 返回含 `resolved` 标志的 findings，不写库。
- 复核来源与边界：`TaskResponsibility` 只从复核后的行动项行解析“事项/负责人/截止/T 引用”，模型关系仅 `SELF/OTHER/GROUP/UNKNOWN` 且必须引用允许的 T；`ResponsibilityVoice` 只对“我”的承诺做本机声纹旁证，结果永远是候选（不保存向量、不改段边界、不自动确认），仅在至少 3 个独立样本、中位相似度 ≥0.50 且领先次名 ≥0.20 时给候选；长段或声音变化只标“需回听确认”。`MeetingTaskOverview` 从复核后的正文重建固定总览，截图/手记只作上下文，不能提升为决议或指派；决议、行动、待确认各自保留证据。任何缺人、缺期限、双轨冲突、接收人≠执行人、后续改派/取消都必须留下候选/待确认与理由，不丢任务、不硬猜。
- 数据投影：`results`/`owner_review_json` 保存 `TaskResponsibility` 的原始复核字段（role/candidate/reason/support/human/aiRelation/aiEvidence 等）；对外 `Task` 只投影 `ownerState/owners/evidence`，复核理由进入 findings/复核队列，不丢字段。期限保留原词（周五/下周一）并写 `dueText`，不能确定日期时 `dueDate` 留空，不跨时区推日；`Task.checked` 只读镜像见 §5.4。

### 5.3 `minutes.edit`、人工文本与引用

- `minutes.edit(summaryId, manualText)` 设置或清空（空串/仅空白视为清除）人工文本，要求 `expectedRevision` 且 summary 为 active。它只生成新 revision 的 `manual_text` 层，**不改** `markdown/tasks/references/findings`；旧版保留。人工文本优先于生成 Markdown 用于显示、复制与归档；负责人变更仍维护结构化 `tasks`/生成 `markdown`，但显示仍以 `manual_text` 为准并在 UI 明示。
- 人工文本是用户内容：AI 生成、重新生成、负责人批量、迁移都不得覆盖或清空；当前版本带人工文本时，新 AI 版本只能作为 non-active 候选等待显式采用。人工文本中的 `[mm:ss Tn]`、`[Tn]` 等标记与生成引用走同一校验入口，但不重写文本；失效时给提示，不能跳到错误段落。
- 引用生成：模型只可返回 T/I/N/H 与序号；时间、轨、说话人、原话、版本与目标 id 由程序从快照回填。`Citation` 保存 `meetingId, versionId, targetId, kind, ordinal, timeMs, track?, quote, status`。T 的 ordinal 含隐藏回声占位；隐藏回声不得成为有效引用。I/N/H 校验条目类型、时间、附件存在与文本；quote 必须来自连续原文。
- 行动项、已确认结论必须以 T（原始发言）为证据；I（截图）、N（手记）、H（重点）只能补充上下文或进入待确认，不得单独支撑决议或指派，截图文字/笔记也不能被提升为已确认结论。证据不足的条目保留原话或转入待确认/复核，不删任务。
- 引用状态在读取/审计时重算：目标版本/目标不存在 → `unknown`；段被隐藏、条目删除/时间改变、引文/类型不符 → `stale`；全部匹配 → `valid`。提交前对每条强制校验，模型给的错误时间以程序回填为准；无可靠目标的引用不进 `references`，进入 findings。旧版引用不因新稿变化而删除，仍针对其版本有效。
- 点击引用：优先用 `versionId` + 目标 id/ordinal + 时间基准 + 原文校验；若目标是旧版本且校验有效，允许切到该版本回读（`transcript.select` 只读），不能把旧引用强套到新稿。校验失败或目标被隐藏/删除时明确提示“引用已失效”并按安全回退（可只跳到时间点，不定位/不高亮/不错播）；`E15` 的“一次点击自动切稿、清筛选、定位、高亮、播放”只在有效时执行，旧引用失效不能错引 T6。

### 5.4 任务勾选与归档触发

- 任务勾选以归档 Markdown 的 `## 待办` 用户区为唯一真相（见 archive.md）：同步只追加缺失待办一次，不重建、不合并、不改已有勾选；`Task.checked` 是只读镜像，由读归档解析回 DB，**没有写端口**，也不得用 DB 值重写文件。若产品要在应用内勾选，须新增端口并定义双向冲突；v1 不做。
- 勾选镜像更新不改材料 revision、不触发回写归档、不发 `minutes.changed`，避免“读勾选→归档→再读”自激；它只是读侧缓存。
- 生成新纪要后任务 id/文本/引用变化时，旧待办行原样保留；只有能按稳定任务键匹配的行才更新镜像，否则保留为未映射；不得删除用户勾选或手写补充。重命名、重新归档、改模板都不得全库批发改写历史笔记。
- 自动归档触发于材料提交门成功之后：逐字稿/纪要新版本、负责人/人工文本、标题、时间轴、说话人/术语等新版本，以及 `text.proof` 完成；每个会议串行合并触发，最终反映最新版本。自动失败只更新 Archive status/reason，不回滚材料、不使 Job 失败；手动 `archive.sync` 重试。打开/播放/仅切换模型不触发；无稿不创建空归档（见 archive.md §4）。
- 归档是同步端口/独立副作用，不是 Job；没有 attempt，也不进入 `jobs` 表。它使用会议级归档锁、文件哈希复核与 `ARCHIVE_CONFLICT` 停写；自动触发与手动同步互斥并串行。具体冲突、附件、改名、CRLF 保留、任务区协议由 archive.md 定义，本篇只要求“提交后触发、失败独立、绝不回滚”。

### 5.5 跨会任务

- `minutes.multi` 创建 `kind=minutes_multi` 的 Job：选择 2–30 个不重复的会议与一个问题；原文/已保存纪要按会快照（版本 id、模型、内容哈希、预算、是否截断/缺失），不把不同会议的同名文件混用。预算与截断规则按 09-data/cloud 基线；源缺失、截断和部分失败进入结果元数据与 findings，不静默补造。
- 产物是独立会话级报告，不改任何单场 `minutes.active/doc.active`；引用必须带 `meetingId`、时间/段 id，必要时标 `truncated`；提取出的跨会待办保留来源场次与时间，不自动写回单场任务，也不混入单场勾选。跨会报告不参与单场“来源有更新”判断。
- 取消、重试、attempt 与提交门同 §2/§4；分析期间源场次变化不影响已锁定快照，但提交时若快照版本不可用则 `EVIDENCE_STALE`/`STALE_REVISION`，重试不静默换最新版本。至少 2 场可用，否则 `NO_SPEECH`/`INVALID_REQUEST`；外部 provider 需要 consent。当前缺跨会结果读取端口，见 §8。

## 6. 端口：触发、返回、错误与并发

通用规则：所有写端口要求 `requestId` 幂等、scope 与 ID 归属一致；修改现有实体的写入带 `expectedRevision`（`minutes.edit/owner`、`text.review`、`transcript.echo/restore`）；`confirm=true` 用于删除/覆盖/恢复类动作；错误为统一 `Fault`。错误码复用现有 `codes`（`INVALID_REQUEST/BUSY/STALE_REVISION/WRONG_SCOPE/NOT_FOUND/SOURCE_UNAVAILABLE/MODEL_MISSING/ASSET_MISSING/HASH_MISMATCH/NO_SPEECH/UNSUPPORTED_MEDIA/DISK_FULL/NO_CONSENT/AUTH_FAILED/RATE_LIMIT/NETWORK/REMOTE_PENDING/CANCELLED/COMMITTING/WORKER_DIED/EVIDENCE_STALE/OWNER_UNCERTAIN/ARCHIVE_CONFLICT/PERMISSION_DENIED`），并建议新增三个码：`STALE_ATTEMPT`（attempt 不符/旧结果）、`NEEDS_CONFIRMATION`（云端提交结果不明）、`EMPTY_RESULT`（模型输出为空/不可解析）。

| 端口 | 触发与返回 | 失败码（典型） | 并发/修订保护 |
|---|---|---|---|
| `jobs.get` | 启动、重连、收到 `job.changed` 后补读；按 `meetingId?` 返回 Job[]。活动在前，终态按 kind/model 最近一条；跨会 Job 只在无过滤时显示。 | `WRONG_SCOPE/NOT_FOUND`。 | 只读；不含正文/密钥；不等待 worker；快照带 outbox seq，客户端补读实体。 |
| `jobs.enqueue` | 录音保存后按 mode/model 自动入队；手动“重新转写/重做/重新校对 Qwen”；导入后显式入队。返回新建或合并后的 Job。 | `INVALID_REQUEST`（manual/坏参数/不兼容 mode 降级）、`NOT_FOUND/SOURCE_UNAVAILABLE/NO_CONSENT/MODEL_MISSING/BUSY/STALE_REVISION`。 | 单飞见 §1.3；同键活动合并；跨 kind 同场同模型 `BUSY`；Qwen 无 consent 不建可运行 Job；自动入队失败不回滚录音。 |
| `jobs.retry` | 失败/取消后继续。返回当前 Job；活动/等待中幂等返回，不 +attempt；`failed/cancelled` 则 attempt+1 排队。 | `INVALID_REQUEST`（complete/不可重试）、`NOT_FOUND/WRONG_SCOPE/NO_CONSENT/MODEL_MISSING/NEEDS_CONFIRMATION/BUSY`。 | 同 Job 门内 CAS；旧 worker 必须先死；checkpoint 重算哈希；`NEEDS_CONFIRMATION` 需新 consent；不重复计费。 |
| `jobs.cancel` | 任务按钮/进度卡取消。返回 Job（queued→cancelled；运行→cancelling），终态返回当前；committing 抛错。 | `STALE_ATTEMPT/NOT_FOUND/WRONG_SCOPE/COMMITTING`。 | 与提交同一持久化判定；取消先落盘再发信号；旧 attempt 不可改；2s 宽限后杀本 Job 树。 |
| `meeting.title` | 显式 AI 命名；返回 title Job；自动命名在 `post_meeting.naming` 内执行，不另建 Job。 | `STALE_REVISION`（手动改名抢先）、`NO_SPEECH/EMPTY_RESULT/MODEL_MISSING/NOT_FOUND/BUSY`。 | 标题 CAS 与 `title_jobs`/`titleRevision`；手动保存也不被在途命名覆盖；录音中拒绝；旧标题任务不重写。 |
| `meeting.import` | 导入单文件音频；返回 import Job；只做解码/落库，不隐式转写、命名、纪要或云调用。 | `INVALID_REQUEST/UNSUPPORTED_MEDIA/SOURCE_UNAVAILABLE/DISK_FULL`。 | 导入锁与新会议 ID；文件/哈希校验；mode 只记录上下文；客户端需另行 `jobs.enqueue`。 |
| `transcript.select` | 打开会议、切换模型、查看历史版本。返回 Doc 或 null（显式 versionId 无效报错）；不启动、不改变 active。 | `NOT_FOUND/WRONG_SCOPE/STALE_REVISION`（显式旧版本不存在）。 | 只读；按 meeting+model+version 校验；无稿返回 null，不伪造。 |
| `transcript.history` | 查看模型可用文稿版本；返回 Doc[]（只读元数据/摘要，不隐式选 active）。 | `NOT_FOUND/WRONG_SCOPE`。 | 版本不可变；隐藏/人工层按版本返回。 |
| `transcript.restore` | “恢复上一版”；`confirm=true` 后把选定版本置为 active；返回新/选定 Doc。 | `INVALID_REQUEST`（未确认/状态不允许）、`NOT_FOUND/STALE_REVISION/BUSY`。 | 需同场同模型无活动写 Job；CAS `expectedRevision`；以选定版本为基建立新版本，保留当前人工层可映射项，冲突进复核；旧版本不删；不复活旧 Job。 |
| `transcript.dedupe` | 独立“去重”；返回 dedupe Job。只改隐藏标志，不改原文/时间/段序/人工层。 | `NOT_FOUND/NO_SPEECH/BUSY/STALE_REVISION` + 运行期 `WORKER_DIED/CANCELLED/DISK_FULL`。 | 同场同模型单写锁；目标 version 固定；重复请求合并；人工编辑/回声恢复优先；失败不改稿。 |
| `transcript.echo` | 恢复/隐藏单个疑似回声段；返回 Doc；不建 Job。 | `INVALID_REQUEST/NOT_FOUND/STALE_REVISION/BUSY`。 | `expectedRevision`；只允许隐藏回声段；保留原段 id/时间/引用；记 manual 层并优先于自动去重；与活动 Job 冲突返回 BUSY。 |
| `text.proof` | “按术语库重新校对”；返回 proof Job（阶段 `normalizing`）。保留 raw，写标注层/版本，不动说话人、人工文本。 | `NOT_FOUND/NO_SPEECH/BUSY/STALE_REVISION` + 运行期 `WORKER_DIED/CANCELLED/DISK_FULL`。 | 固定 versionId；同场同模型单写；Qwen 含金额，本地是否含金额按 speech.md；历史版本/待确认保留。 |
| `text.review` | 接受/拒绝/手动确认术语或金额；返回 Doc。 | `INVALID_REQUEST/NOT_FOUND/STALE_REVISION/BUSY`。 | 不覆盖人工文本；review id 与版本匹配；同文档写锁；部分写入禁止。 |
| `speaker.reidentify` | “重新识别说话人”；返回 reidentify Job。原音频/文字/时间不变，更新候选人；不自动确认、不保存新声纹。 | `NOT_FOUND/NO_SPEECH/BUSY/STALE_REVISION/ASSET_MISSING` + 运行期 `WORKER_DIED/CANCELLED`。 | 固定 versionId，同场同模型单写；人工改派/确认/回声恢复保留；失败保留现说话人；候选需复核。 |
| `minutes.generate` | 用户“生成/重新生成”；返回 minutes Job（`queued→analyzing→committing`）。自动 `analyzing` 阶段复用同一服务与提交门，不重复建 Job。 | `INVALID_REQUEST/NO_SPEECH/NOT_FOUND/NO_CONSENT/MODEL_MISSING/BUSY/STALE_REVISION`。 | 同场同模型单写；固定 versionId/template 快照；同场同模型已有活动 Job 时相同请求合并、不同请求 `BUSY`；无稿/空稿不调用模型；旧纪要/人工层保护见 §5。 |
| `minutes.cancel` | 取消 minutes/minutes_multi Job；与 `jobs.cancel` 同一实现；返回 Job。 | `STALE_ATTEMPT/COMMITTING/WRONG_SCOPE/NOT_FOUND`。 | 只接受 minutes 家族 kind；attempt 必填；其它规则同 `jobs.cancel`。 |
| `minutes.audit` | 读取某份纪要的复核项/重新计算引用与覆盖；返回 Finding[]（只读）。 | `NOT_FOUND/WRONG_SCOPE`。 | 不写 active、不自动解决；依据已保存快照重算，结果可含 `resolved`；无显式 dismiss 写端口（§8）。 |
| `minutes.owner` | 负责人批量确认/手选/恢复自动；返回新 revision Minutes。 | `INVALID_REQUEST(STALE_REVISION/确认缺失/重复 speaker)`、`OWNER_UNCERTAIN`、`EVIDENCE_STALE`、`NOT_FOUND/BUSY`。 | 集中提交 all-or-nothing；`expectedRevision` + 内部 ownerEdit/输入快照校验；同场写锁；保留旧版、证据与人工文本；冲突保留草稿。 |
| `minutes.multi` | 跨会议总结；返回 minutes_multi Job；输入 2–30 个会议、不重复。 | `INVALID_REQUEST/NO_SPEECH/NO_CONSENT/NOT_FOUND/BUSY` + 运行期 `CANCELLED/WORKER_DIED/NETWORK/AUTH_FAILED`。 | 固定每会版本快照；同一库单飞；不改单场 active；源变更不混入；输出读取缺口见 §8。 |
| `minutes.read` | 读取当前（或指定 summaryId）纪要；返回 Minutes 或 null。 | `NOT_FOUND/WRONG_SCOPE`。 | 只读；返回 active + 重算引用/新鲜度；跨会不适用。`current` 语义见 §8。 |
| `minutes.history` | 读取某会议所有纪要版本；返回 Minutes[]。 | `NOT_FOUND/WRONG_SCOPE`。 | 只读；不切 active；旧版可读可查引用；不删人工层。 |
| `minutes.edit` | 编辑/清除人工文本；返回新 revision Minutes。 | `INVALID_REQUEST/NOT_FOUND/STALE_REVISION/BUSY`。 | `expectedRevision`；同场写锁；只改该 revision 的 manual_text，不改生成内容/tasks；旧版保留；并发 AI 不覆盖；归档刷新。 |
| `vision.analyze` | 用户对单张截图“分析画面”；返回 vision Job；OCR 始终保留，视觉结果单独缓存。未要求原图且本机视觉不可用时可 OCR-only 完成并标“未做画面分析”；要求原图则不满足许可/能力即失败，不静默降级为只发文字。 | `NOT_FOUND/NO_CONSENT/UNSUPPORTED_MEDIA/ASSET_MISSING/HASH_MISMATCH` + 运行期 `NETWORK/RATE_LIMIT/AUTH_FAILED/EMPTY_RESULT/CANCELLED`。 | 按 `(meetingId,entryId)` 单飞；附件/图片许可快照；不自动发原图；视觉请求失败保留 OCR、任务可重试视觉；不修改图片/时间轴；取消后不得复用未验证输出；其他任务可按 entry 串行。 |
| `archive.sync` | 手动立即更新归档；返回 Archive（成功/冲突/失败用 `status+reason` 表达，不是 Job）。 | `INVALID_REQUEST/NOT_FOUND/WRONG_SCOPE`；归档问题见 status 与 archive.md（`ARCHIVE_CONFLICT` 等）。 | 会议级归档锁、读后文件哈希复核、原子替换；自动触发与手动串行；不改材料、不改 active；失败独立重试；版本选择与任务区协议按 archive.md。 |
| `archive.folder` | 选择/更换归档目录，可选 `syncMeetingId` 立即同步；返回 Archive。 | `INVALID_REQUEST/NOT_FOUND/PERMISSION_DENIED` + Archive failed/conflict。 | 不迁移旧目录文件、不全库扫描；不创建 Job；无效目录保留旧位置。 |

## 7. Windows 实现建议

### 7.1 宿主与 worker 分工

- 同一个 `Shengji.exe` 在入口最前面分派 `--worker-job`，不得先初始化窗口/WebView/托盘/单实例 UI；退出码和 stderr 只写入 job 日志（脱敏）。worker 只做本地推理与媒体处理：ASR、分人/声纹、回声、本地 OCR/视觉、本地 llama；**宿主**做所有网络（Qwen 上传/提交/轮询/下载、远程纪要）、consent 校验、回执、attempt/提交门、SQLite 与 active 指针。这样 worker 不继承任何 API key/无关凭据，唯一持久化写者是宿主，云端回执也不会因 worker 崩溃丢失。
- worker 由固定绝对路径启动（自身 exe，校验非 symlink/重解析点），参数数组，不经 shell；工作目录 `Jobs/<jobId>/<attempt>/`；环境块仅保留必要系统项，剔除 `DASHSCOPE_API_KEY`、用户密钥、临时 token 等；每个 attempt 一个专属 Job Object。
- 输入只给 job 临时区中的只读授权/哈希；输出只写本 attempt 的 `out/`、`checkpoints/`；宿主接收前重算 SHA-256、检查 schema、边界和路径仍在库内。worker 不得写 `Meetings/`、SQLite、归档目录或 active 指针。
- 本地模型进程（独立 exe/llama-server）也必须归入该 Job Object；取消只终止本 Job 树，禁止按 PID 通配 `taskkill /T`。

### 7.2 IPC、Job Object 与取消

- 主通道为命名管道（`\\.\pipe\shengji-job-<sid-hash>-<library-hash>-<nonce>`），`PIPE_REJECT_REMOTE_CLIENTS`，ACL 仅当前用户/SYSTEM；宿主先建管道再以挂起方式启动 worker，分配 Job Object 并恢复线程，避免子进程先逃逸。校验 `GetNamedPipeClientProcessId` 为刚启动 PID、session 一致。
- 消息为 length-prefixed JSON（4 字节长度 + UTF-8 JSON，单条上限 1 MiB），每条含 `jobId, attempt, seq`。`host→worker`: `start{spec}`、`yield{attempt}`、`resume{attempt}`、`cancel{attempt}`、`shutdown`；`worker→host`: `ready`、`heartbeat`、`progress{done,total,phase}`、`yielded{step}`、`checkpoint{step,part,path,sha256}`、`result{outputs,sha256}`、`error{code,message,retryable}`。宿主校验 attempt/seq，断线即视 worker 死；`yield` 在工作线程的安全检查点生效，未到检查点前不谎报已暂停。
- 测试/无管道环境可加 `--transport=file`：同一消息写入 `events.ndjson`，取消写 `cancel` 文件；生产仍以管道为准。文件事件可作崩溃审计，不得替代 DB 状态。
- Job Object：`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`、禁止 breakaway、限定活动进程数；宿主退出/崩溃时 OS 自动杀树。取消：发 `cancel` → 最多等 2 秒 → 仍存活则 `TerminateJobObject` → 等退出 → 关闭句柄；随后清临时输出并落终态。提交门内不发送 cancel。云端请求用宿主 cancellation token 取消，并记录回执/unknown。
- 进度：阶段切换立即写；worker 进度最多 2 Hz 落库并触发 `job.changed`；无确定总量时省略 `progress`，不伪造百分比。心跳超时 15 秒视为 `WORKER_DIED`；崩溃恢复按 §4.4。

### 7.3 验收测试清单

| 用例 | 操作与断言 |
|---|---|
| 28 秒金标 | 导入 `15-fixtures/Mac-Example`；`transcript` 只做转写与命名、不生成纪要；`transcriptAndSummary` 生成 T5（12s，许宁/周五）、T7/T8 决议；`manual` 无 Job；T6 额外承诺保留在复核；不把 expected 当成答案。 |
| E04 模式与命名竞态 | 空白标题停止，三种 mode 各跑一次；仅指定步骤执行；命名/分析时手动改名不被覆盖；`title_job` 与手动改名并发返回正确结果。 |
| E11 阶段取消 | 在 queued、音频读取、模型运行、云上传、云已提交轮询、分人、校对、命名、分析、提交门前后分别取消并重启；未提交取消不复活；提交门后返回 `COMMITTING`；旧稿/人工层不覆盖；不二次提交。 |
| 录音优先 | 长会后处理运行中开始录音并持续数分钟：录音启动不等待队列；worker 降优先级并 `yielded`，录音结束后 `resume` 同 attempt 继续；不得为让路杀正在提交的任务，也不得静默丢弃结果。 |
| E12 网络/恢复 | 断网、401、429、5xx、结果 URL 失效、提交响应丢失、部分空轨、错模型、断电；断言退避/不盲重发/回执查询/`NEEDS_CONFIRMATION`、空轨缓存、旧稿保留。 |
| E13 长会（75/120/30） | `python 15-fixtures/long_case.py --minutes {75,120,30} --out <不存在文件>`；75 分钟 900 段/30 任务，120 分钟 1440 段/30 任务；在运行中杀 worker、重启续做；另做长会中途 `jobs.cancel` 后重启，断言取消不自动重跑、已封存/已校验检查点保留；断言 03 取消、01 改派（周蕾/下周一）、最终 29 条有效任务、证据保留、尾段不漏、审计窗口覆盖率 100%；不得把 expected 送模型。另做任务取消/改派语义与旧任务不残留为开放待办。 |
| E15 引用 | 在有效、改模板、换模型、人工改稿、删段/隐藏回声、旧版本等情况下点击 T/I/N/H；有效时一次点击切稿/清筛选/定位/高亮/播放；失效时明确提示，不得错引 T6 或不跳错段。 |
| E18 勾选与归档 | 加手写段、勾选任务、两次同步、改名后同步、并发修改归档、改受管块；断言任务区/手写区逐字节保留、勾选镜像正确、冲突停写、重复同步幂等；自动归档失败不使 Job 失败。 |
| 负责人/人工层 | `minutes.owner` 批量全成功或全失败；`expectedRevision` 过期或来源分配变更拒绝；旧稿/人工文本/旧版保留；恢复自动、候选确认、未确认姓名、改名同步；`minutes.edit` 后 AI 不覆盖。 |
| 长文与失败窗 | 构造 >12500 字节、隐藏回声、800 字符长段、跨窗取消/改派、审计缺类/越界/服务失败；断言覆盖、失败窗 findings、重启只补失败窗、不把失败当无任务。 |
| Worker/安全 | 畸形管道帧、错 attempt、伪造 jobId、断线、OOM、超时、子进程孙进程；断言只杀本 Job 树、宿主和其他 Job 不受影响；参数/环境/日志无密钥与正文；管道 ACL 拒绝其他用户/远程客户端。 |
| 幂等/并发 | 同 requestId 重复 enqueue/cancel/retry；双击重试不产生双 attempt；同场同模型合并、跨模型排队、跨 kind `BUSY`；并发取消/提交用屏障反复竞争，只出现一个合法终态。 |
| 跨会 | 2–30 场、重复 ID、缺失/截断/无稿、源改动、取消/失败/重试；引用带会议 ID/时间；不写单场 active；至少两场可用；跨会不串会。 |

## 8. 契约与规格缺口（不在本包改源文件）

1. **`Minutes.current` 两义冲突** `[新增]`：`import.md` 映射为 active，而 Mac `isCurrent`、`archive.md`、`cloud.md` 把它当“来源最新”。v1 建议明确：DB `minutes.active` 决定默认读取，DTO `current` = 来源 fresh；另增 `active: bool` 与 `staleReason?`（或 `stale: bool`）。本文件按 `current=fresh` 描述来源提示；若契约冻结为 active，必须新增 stale 字段并同步 archive/import 实现。
2. **跨会 Job 的字段** `[新增]`：现有 `Job.meetingId: Id`、`Job.model: Model` 无法表达 `minutes_multi` 的多会/混合模型。需新增 `meetingIds: Id[]`（或允许 `meetingId=null`）与 provider/model 元数据；否则跨会 Job 归属、`jobs.get` 过滤、权限校验和 UI 路由都会错。本文不把首场会议 ID 冒充全范围。
3. **跨会结果读取** `[新增]`：`minutes.multi` 返回 Job，但 ports 里没有读取跨会报告/引用的端口，`minutes.read` 只认单会。需补 `minutes.multiRead`（或扩展 `minutes.read` 的 summaryId 语义）；否则 Job 完成后无获取产物的路径。
4. **任务勾选**：`Task.checked` 已存在，但无写入端口；按 archive.md/Mac 基线，v1 授权在归档文件，DB 仅只读镜像（`archive.sync` 回写）。若要在应用内勾选，须新增批量任务状态端口、定义与文件勾选的双向冲突/优先级；不要把 `checked` 塞进 `minutes.edit` 或 `minutes.owner`。
5. **finding 的 resolve**：`Finding.resolved` 已存在，但没有写端口/表列；v1 只由负责人确认、证据修复或重新生成派生，不支持单独 dismiss。若要求“忽略/已处理”，需 `minutes.finding` 端口与持久字段。
6. **候选纪要采用**：AI 在人工层存在时只能产出非 active 候选，但 ports 没有 adopt/restore 纪要版本入口（`transcript.restore` 只对文稿）。需补 `minutes.adopt/restore`（或扩展 generate 语义）与 active/候选区分。
7. **Job 警告**：部分空轨、降级的分人/去重/命名需要在 Job 完成时可见，但 `Job` 无 `warnings` 字段；建议新增 `warnings?: Fault[]`，或约定进入 `Detail`/findings。不能塞入 `error` 伪装失败。
8. **新增错误码**：`STALE_ATTEMPT`、`NEEDS_CONFIRMATION`、`EMPTY_RESULT` 当前不在 `codes`；建议新增，其余沿用。`COMMITTING` 保持为提交门拒绝取消的专用码。confirm 缺失/非法状态归 `INVALID_REQUEST`；若团队要求独立 `CONFIRM_REQUIRED` 可再拆。
9. **三处 schema 补齐** `[新增]`：`jobs.dedupe_key/priority/commit_started_at/cancel_acked_at/started_at/finished_at/worker_pid`、`checkpoints.attempt/state/output_sha256`、`journal` 的提交/云提交状态、`archives` 的 `folder/reason`（与 archive.md 一致）需迁移；当前 002 只有 `progress/error_json/created_at/can_cancel/base_doc_id`，无法可靠实现合并、启动恢复和 audit 重放。
