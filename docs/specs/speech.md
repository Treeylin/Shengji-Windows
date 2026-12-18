# 语音、声纹与术语规格

本文件给出 Windows 版离线转写、说话人分离、声纹、术语库、金额校正和逐字稿校对的实现契约与测试清单。第 6 节给 Rust 落地建议，第 7 节给验收清单。阈值与算法以 Mac 59/66 源码为行为参照，**不是 Windows 上线阈值**；模型或数值实现一变就必须按 6.6 重新校准。

依据优先级：`13-reference/changed-66/*`（66）> `Source/*`（59）> `Shengji-Windows/07-audio`、`08-ai`、`09-data`、`12-coverage`、`15-fixtures`。本规格只读这些材料，不修改任何源文件。

主要依据：`Source/{Voiceprints,SpeakerDiarization,VoiceprintChecks,SelfVoiceEnrollment,ResponsibilityVoice,OfflineTranscription,MeetingGlossary,GlossaryLibrary,GlossaryAliasLearning,GlossaryMCP,MonetaryNormalization,TranscriptReplacement,TranscriptEcho,PostMeetingQueue,CoreAudioCapture,UIMeeting,UIMeetingLibrary,RecorderApp,ModelAssets,MeetingMCPActions}.swift`、`changed-66/` 同名 66 版本、`Source/Diarization/Sources/MeetingDiarizationWorker/main.swift`、`Source/Transcription/Worker.cpp`、`Source/Transcription/models.sha256`、`vendor/SpeakerModels/{segmentation,embedding}.onnx`、`vendor/SpeakerDiarization/PROVENANCE.md`、`09-data/{001-initial.sql,tools.md}`、`06-backend/{contracts.ts,ports.csv}`、`15-fixtures/{README.md,expected.json,edge-cases.json}`。

| 记号 | 含义 |
|---|---|
| 【Mac】 | Mac 59/66 已验证行为，Windows 沿用语义 |
| 【Win】 | Windows 端必须新增或显式补齐的行为 |
| 【校准】 | 数值来自 Mac 基线，换模型后必须重新验证 |

## 1. 离线 ASR 接口约定

### 1.1 资产、安装检查与目录

模型在 Mac 的 `<app>/Contents/Resources/Models/`，Windows 建议 `%LOCALAPPDATA%\Shengji\Models\<id>\<digest10>\`（模型下载目录与库目录分离，见 08-ai README）。随包必需，缺一即拒绝启动转写，不得静默转云：

| 文件 | 字节 | 说明 |
|---|---:|---|
| `SenseVoice/model.int8.onnx` | 239,233,841 | 默认离线模型；sha256 `c71f0ce0…2cd51` |
| `SenseVoice/tokens.txt` | 315,894 | SenseVoice 词表；`f449eb28…9a1dc` |
| `SenseVoice/silero_vad.onnx` | 1,807,522 | VAD；`a35ebf52…f5af28` |
| `Punctuation/model.int8.onnx` | 75,519,198 | FunASR CT-Transformer 标点；`65a3fb9f…4d524b1` |
| `models.sha256` | 649 B | 清单文件，启动前必须存在（只查存在，完整性由签名包/安装校验保证） |

可选 FireRedASR2（~1.23 GB，需用户下载）：`FireRedASR2/tokens.txt`（79,172 B）、`decoder.int8.onnx`（417,291,928 B）、`encoder.int8.onnx`（817,286,833 B）；完整字节与哈希见 `08-ai/models.json` 与 `Source/Transcription/models.sha256`。默认模型为 SenseVoice；FireRed 仅在“已安装且校验通过”时可用，否则报“请先下载 FireRedASR2，或选择内置的 SenseVoice。”。

【Win】安装检查：文件存在、字节数、SHA-256 全部匹配，`models.sha256` 与 7 个文件逐一比对；下载写 `.part`、全量校验后再原子切换，取消/断网/校验失败保留旧版本。启动时做一次短静音健康检查（加载 ASR、VAD、标点、分人、声纹模型），失败进 `MODEL_MISSING`/`HASH_MISMATCH`，保留录音与旧稿。

FireRed 运行时的模型根布局：ASR  worker 期望 `root/SenseVoice`、`root/Punctuation`、`root/FireRedASR2` 同级；Mac 用临时目录建符号链接。Windows 避免依赖符号链接权限，建议 worker 接受显式路径参数，或在 job 临时目录用硬链接/副本组织同构目录。

### 1.2 输入与预处理

- 输入音轨：`Meetings/<meetingId>/microphone.pcm` 与 `meeting.pcm`，**48 kHz、单声道、s16le**，只读原始文件，不改写；只处理字节数 > 0 的轨。无任何可用轨：`NO_SPEECH`/“没有可转写的录音”。
- 解码：`int16 / 32768.0` 转 float；送入模型前重采样到 16 kHz。Mac 用 sherpa-onnx 线性重采样器（`48k→16k`，参数由库默认/源码构造）；ASR 与分人各做一次 48k→16k，结果必须一致，建议抽一个共享的重采样实现并做金标比对。
- 分轨独立：每轨独立 VAD、独立转写、独立合并；**不把两轨先混音**。导入的单文件只有 `microphone` 轨，不得据此推断“麦克风=本人”；双轨去重只在两轨都有文本时才有意义。
- 流式边界：1 小时 48k 单轨 s16le 约 345.6 MB。worker 必须顺序读 PCM、按窗送入 VAD，不能先把整段放大成 float 数组；建议单次读 4,800 样本（100 ms）级别并复用缓冲。

### 1.3 VAD、分段与标点

Worker 参数固定为 CPU、`greedy_search`、16 kHz、80 维 fbank、4 线程（ASR）；标点模型 1 线程。

| 项 | Mac 59 值 | 说明 |
|---|---|---|
| Silero VAD | threshold 0.45，min_silence 0.45 s，min_speech 0.22 s，max_speech 18.0 s，window 512，sample_rate 16000，1 线程 | 30 s 环形缓冲 |
| 喂入节奏 | 每次 1,600 样本（100 ms），循环 drain | 末尾补 8,192 样本静音并 flush 得到最后一段 |
| 解码上限 | 单次送入识别器 ≤ 18 s（288,000 样本） | 超长连续段必须切，不能交给模型 |
| 切分静音点 | 在目标点 ±1.2 s 内按 10 ms 步进、以 80 ms 窗（半窗 40 ms）找最小功率；切点要求 `min < max×0.025` 或 `min < 1e-6`；长段兜底时不要求静音点 | 兜底切在 `latest`，接缝无 gap、不重复 |
| 说话人切换切分 | 切点距段首/段尾 ≥ 0.9 s；前后说话人不同且旧说话人有效；该 turn 时长 ≥ 0.9 s；在 ±160 ms 内找到静音点才切 | 短重叠插话不切，整段留给复核 |
| 标点恢复 | 每段 ASR 结果调用 CT-Transformer；失败或空则用原始文本 | 标点差异允许出现在验收；不得用标点结果反转否定/数字 |
| 解码死循环 | tokens 数 ≥ 12，检测 lag=1..3 的连续重复（lag 1 连续 ≥12 个；lag 2 需连续 22 次相等比较、lag 3 需 33 次）；命中后在 ±0.75 s 找静音点拆两半分别解码（不再重试），合成非空才采用 | 防止重复词滚雪球；失败退回原文 |

输出单位是**识别段**：一个 VAD 段（或按说话人/长度切出的子段）一条记录，不是逐词结果。因此 `start/end` 是声学边界，不能当词级对齐使用。

### 1.4 时间戳、段映射与排序

Worker 输出 JSONL（每行一个对象）：

```json
{"track":"meeting","start":12.0,"end":14.9,"text":"这批样机，许宁负责，周五寄出。","speakerID":"meeting-0"}
```

- `start`/`end`：秒，double，`样本索引 / 16000`；只由 VAD/切分边界决定。
- `track`：`microphone` | `meeting`。
- `speakerID`：可选；worker 按本轨 turn 编号输出 `<track>-<n>`，仅作中间结果。Swift 侧随后用 `SpeakerDiarization.assign` 重新赋值，最终 ID 是 `fluid-<track>-<turnSpeaker>` 或空。
- 读取时过滤非有限、负数、`end <= start` 的行；按 `(start, track.rawValue)` 升序；同起点时 `meeting` 在 `microphone` 前（字符串序）。
- 段序号 `ordinal` 从 1 开始，按上述排序固定；**显示过滤、隐藏回声、搜索都不改 ordinal**。引用 `T<n>` 使用原始终点序号，包含被隐藏的回声段。`displayTime` 为向下取整的 `mm:ss`。
- 说话人 ID 由分人层重算；转写层不保留 worker 的 `<track>-<n>` 作为长期 ID。
- 重转写/重分人采用同一套键：`(track, start, end, text)` 用于把标注层映射到新版本；对不上就丢弃并提示待核对（见第 5 节）。

### 1.5 空结果、重跑与失败

- 首次转写无语音：保存空段文档，UI 提示“未检测到可转写的语音”；不伪造段。
- **已有旧稿时重转写得到空结果**：抛错“重新转写未检测到语音，已保留当前逐字稿”，不写 `previous`，不改旧稿。
- 重转写有结果：先把旧稿（清掉 `manualText` 后）另存 `previous`，再写新版本；`restorePrevious` 可整份回退。
- 分人失败不阻塞转写：记录“本次仅转写，暂未识别说话人”，所有段 `speakerID=nil`；分人进程退出非 0 或结果缺轨同样降级为无分人，但必须保留日志。
- 空音轨（Qwen 路径）：某轨云端空结果时，用 SenseVoice 对该轨补检；有段则并入，记日志“Qwen 空结果音轨已由 SenseVoice 检查：…，检出 N 段”。
- Qwen 所有轨都为空且补检也为空：仍写空逐字稿与 speaker pass 缓存，任务正常结束并提示“未检测到可转写的语音”，不伪造段、不自动回退重转。
- 取消：取消只允许发生在提交门之前；进入提交阶段后返回 `COMMITTING`/“逐字稿已进入保存阶段，请稍候。”，不能假报已取消。执行顺序：分人（可失败）→ ASR → 合并 → 分人归属 → 回声 → 声纹 → 术语 → `beginCommit` → 写 `previous` 与新稿 → 事件。提交前所有 `check` 点必须可中断。
- 错误文案（用户可见，保留原意）：`此构建缺少内置离线转写组件`、`离线转写进程退出（<code>）：<stderr 最后一行>`、`无法创建转写结果`、`无法加载内置转写或标点模型`、`本地声纹分析失败`、`离线说话人识别失败（<code>），已保留当前逐字稿`、`此构建缺少离线说话人识别组件`、`离线说话人结果缺少音轨`。内部栈与 PCM/文本不进日志。

### 1.6 与 66 的衔接点

- `transcribe` 后统一流程：`SpeakerDiarization.assign(retaining: 旧稿)` → `TranscriptEcho.removeDuplicates` → `VoiceprintRecognition.label` → `MeetingGlossary.apply`；离线路径**不调用** `MonetaryNormalization`（金额只在 Qwen 路径和 Qwen 重校对调用）。
- Qwen 路径：`prepareQwenSpeakers` 在云端结果上跑（空轨补检 → 分人 → 回声 → 声纹），`finishQwen` 再跑 `carryPriorEdits`、术语与金额；`finishQwen(refresh: true)` 只重算术语与金额并保存标注层。
- 旧稿人工层迁移（Qwen）：本地旧稿中 `manualText != nil` 或已确认归属/人工改派的段，按时间重叠 > `min(0.25 s, 新段长/2)` 找到对应新段；只有原文与起止边界在 ±0.45 s 内一致才迁移整段手改文本；归属可迁移时用新 ID `prior-edit-<旧 speakerID>`，并置 `speakerOverride`；有歧义则置 `priorEditsNeedReview`（仅手改文本未迁移时显示“旧稿人工修改待核对”）。
- 工作阶段：`transcribing`（ASR/云端收结果）→ `localSpeakers`（分人、回声、声纹）→ `normalizing`（术语、金额）；`naming`/`analyzing` 属纪要流程。Mac 离线把前三者装在 `transcribe` 内，Windows 按上述阶段上报更清晰，但阶段语义与失败保留规则不变。

### 1.7 Worker 进程与文件约定

Windows 可沿用同名契约以便复用测试夹具与金标；建议独立可执行 `shengji-speech-worker`，带子命令：

| 子命令 | 参数 | 输入/输出文件 |
|---|---|---|
| 转写 | `transcribe <modelsRoot> <fireRed\|senseVoice> <output.jsonl> <stagingDir> <track> <pcmPath> [<track> <pcmPath>...]` | 每个轨在 `<stagingDir>/<track>.turns` 提供 `start end speakerNumber`（每行一条，可为空）；`output.jsonl` 见 1.4；诊断写 `<stagingDir>/diagnostic.txt` |
| 分人 | `diarize <modelsDir> <result.json> <track> <pcmPath> [<track> <pcmPath>...]` | `result.json` 为 `[{"track":"...","turns":[{"start","end","speaker"}]}]`，必须覆盖传入的全部轨；日志写 staging 内 `speaker-worker.log` |
| 提取声纹 | `embed <modelsRoot> <clips.tsv> <vectors.jsonl> <microphone.pcm> <meeting.pcm>` | `clips.tsv` 见 2.6；`vectors.jsonl` 每行 `{"index":n,"vector":[512 个 f32]}`，缺失片段直接不输出行 |

约束：模型根须含 `SenseVoice/`、`Punctuation/`、`SpeakerModels/`，FireRed 时另含 `FireRedASR2/`；转写/分人只接受 `microphone`/`meeting` 轨名；参数个数、轨数不匹配、输出不完整（缺轨/截断）都按失败处理，不读半截结果。退出码非 0 时取 stderr 最后一行作为原因；取消通过终止本 job 的进程树实现。Windows 若把三段合并为常驻 worker，也必须保持文件与进度语义等价。

## 2. 说话人分离与声纹

### 2.1 模型、特征与阈值来源

Mac 59/66 的分人进程用 FluidAudio 的 Community-1 Core ML 模型（Segmentation、FBank、Embedding ResNet34、PLDA、PldaRho，见 `vendor/SpeakerDiarization/PROVENANCE.md`），**Windows 不能加载 Core ML**。Windows 候选链路为 ONNX 分割 + 3D-Speaker 嵌入 + 聚类；随包 ONNX 模型已核实：

| 模型 | 来源/许可 | 输入/输出 | 关键元数据 |
|---|---|---|---|
| `segmentation.onnx` | pyannote-segmentation-3.0，k2-fsa 导出，MIT（CNRS） | `x [N,1,T]` → `y [N,F,7]` | 16 kHz；window 160,000 样本（10 s）；shift 270；receptive field 991；powerset，`num_speakers=3`、`max_classes=2`、`num_classes=7`；sha256 `220ad67c…e1079`，5,992,913 B |
| `embedding.onnx` | 3D-Speaker ERes2Net base zh-cn 16k，Apache-2.0 | `x [N,T,80]` → `embedding [?,512]` | 16 kHz；`output_dim=512`；`normalize_samples=1`；`feature_normalize_type=global-mean`；sha256 `f1ee61be…8a1498`，39,593,762 B |

- **维度**：声纹向量 512 维 f32。Worker 运行时仍以 `SherpaOnnxSpeakerEmbeddingExtractorDim` 查询，拒绝 `dim<=0 || dim>2048`；存储/匹配时校验维度一致，不等即视为不兼容（不得截断或补零）。
- **归一化**：模型侧 `normalize_samples=1` 与 `global-mean` fbank 归一化随模型生效；应用侧只做**余弦相似度**，存储“原始向量”，不在入库时强制 L2；`ResponsibilityVoice` 比较前做 L2 归一化；`VoiceprintRecognition.similarity` 对零向量/长度不等返回 -1；`score = cosine − (同轨 ? 0 : 0.05)`。
- **阈值来源**：2.3–2.7 的 0.68 / 0.66 / 0.60 / 0.06 / 0.83 / 0.76 / 0.13、0.05 轨罚、50%/18%/26%/1.5 s、2.55 s、0.18 s 全部来自 Mac 59/66（`SpeakerDiarization.swift`、`Voiceprints.swift`、`VoiceprintChecks.swift`）。Mac 的 Community-1 与 Windows 的 pyannote-3.0+ERes2Net 是不同模型族，**这些值不得直接作为 Windows 上线阈值**；先固化“候选不自动命名”的保守档，再按 6.6 校准。
- 模型文件必须记录哈希、维度、预处理、阈值版本到 `voice_model_version`/`speech-calibration`；同一条链路的分人、注册、匹配必须用同一个 `embedding.onnx`。

### 2.2 聚类与短会/长会保守策略

【Mac】分人 worker 输入每轨 48k PCM，先低通抽取到 16 kHz（31 抽头、截止 0.15 归一化、抽取因子 3）；PCM 非偶数长度或无效即失败；不足 0.5 s（8,000 样本）的轨直接空结果；`noSpeechDetected` 视为空 turns，不抛错。随后按以下保守策略修正聚类：

FluidAudio 内部的 Community-1 聚类参数（分割窗、PLDA、阈值）在库内，并未出现在 Swift 源码中；Mac 源码可复刻的是下列复核策略与 2.3 的 App 层归属门槛。Windows 的 FastClustering 参数须自行校准（见 6.6）。

1. **短会（20–180 s）**：若整轨只聚出 1 个说话人，用 `min=2` 再聚一次；仅在“两人档案余弦 < 0.50，且每人各有 ≥3 段与对方不重叠、单段 ≥1.5 s、独立时长之和 ≥8 s”时采用 2 人结果，否则保留 1 人。
2. **长会（>180 s、1–7 人）**：另做前 150 s 的独立分人；只采信“≥3 段且单段 ≥1.5 s、总时长 ≥15 s”的强声音，要求强声音数 > 原聚类人数、≤8、两两档案余弦 < 0.50；以强声音数作为 `min` 重聚，要求重聚人数 ≥ 强声音数、每个强声音能唯一映射到一个新说话人且重叠领先 ≥3 s，映射不唯一/数量不够就保留原结果。
3. 重叠不硬分：不因“存在第二个声音”就强行加人；不以轨类型（麦克风/会议）映射身份；不得随机分人。

20 s 以下不做上述 2 人重聚/长会复核，只走常规聚类与归属门槛；结果通常更保守（宁可留“待确认”）。复核失败一律保留原聚类，不用“复核结果必须加人”作为成功条件。

【Win】sherpa-onnx 已提供离线分人 C API（`SherpaOnnxOfflineSpeakerDiarizationConfig`：pyannote 分割 + embedding + FastClustering 的 `num_clusters`/`threshold`；`min_duration_on`/`min_duration_off`）。建议先以 `num_clusters=0` + 校准阈值运行，并复刻上述短会/长会复核规则；`min_duration_on`/`min_duration_off` 起点可对齐 ASR 的 0.22/0.45 s 再调参。`threshold`（距离）与 Mac 的 `0.50`（余弦）不是同一量纲，必须用金标校准，不得直接抄。若复核逻辑成本高，可先只输出“候选”，自动命名关闭。

### 2.3 句段说话人归属

两道门，先后独立，结果以第二道（Swift/App 层）为准：

- Worker 内部分段归属（用于在 VAD 段内切句）：对候选 turn 计算覆盖 `Overlaps`；要求最佳覆盖 ≥ 句长×0.30 且领先第二名 ≥ 句长×0.15，否则 `-1`（不切分/不写 speaker）。
- App 层 `SpeakerDiarization.assign`（最终归属）：
  1. 每个段按 `track` 取 turns，指针游标前移到 `turn.end > segment.start`。无 turns 的轨，`speakerID = nil`。
  2. 对与 `[segment.start, segment.end)` 相交的 turn 累加覆盖；**同一说话人的相邻/重叠 turn 先合并**（`coveredUntil[speaker]` 剪切重叠），避免重复计时。
  3. 设句长 `L = end - start`、最佳覆盖 `best`、次佳 `other`。仅当 `best ≥ 0.50L` **且** `best − other ≥ 0.18L` **且** `other < max(1.5, 0.26L)` 才赋 `fluid-<track>-<turnSpeaker>`；否则 `speakerID = nil`（待确认）。
  4. 回填 `speakers`：按首次出现顺序命名“说话人 N”；如有旧稿则仅保留**已人工确认**的归属（见 2.4）。
- 空文本声音补人：某 `fluid-…` 说话人未出现在已归属文本中，但该轨该声音满足“≥3 个 turn、总时长 ≥15 s”，且存在同轨未归属、非 `possibleEcho` 段与其重叠 ≥1.5 s，则补一个“说话人 N”（避开已用名），按首 turn 起点排序。
- 回声与重叠：`possibleEcho` 段不参与补人；隐藏回声段不参与归属复核。麦克风轨与会议轨的样本/时间重叠不得互相证明身份。
- 人工改派/改名/合并永远优先：`speakerOverride=true` 或已确认姓名在重新分人后保留；未确认的自动分组允许被新结果替换。

### 2.4 重新分人与人工层保护

- 触发：检查器/管理窗“重新识别说话人”；要求已有非空逐字稿、无进行中的转写/整理/命名/纪要、未在导入或声纹提取、至少一轨有音频。转写进行中禁用。
- 流程：旧稿非空 → 分人（失败则报错并保留旧稿）→ 若所有 turns 为空，报“没有找到可区分的发言，已保留现有说话人。”且不写任何东西 → `assign(retaining: 旧稿)` → 回声去重 → 声纹匹配 → 保存说话人标注（不含文本层改动，不改 `manualText`、不改原始 `text`、不重排 ordinal）。
- 保留规则：旧段若 `speakerOverride=true`，或旧说话人 `isConfirmedName`（非“说话人 N”、非“待确认”；`confirmedByUser ?? (voiceMatch == nil && voiceMatchDeclined != true)`），则保留旧 `speakerID`、`speakerOverride` 与旧 speaker 元数据（含声纹匹配/拒绝状态）；仅保留 `echoRestored`。未确认的自动归属只作为“候选”，可被新结果替换。旧段匹配用 `(track,start,end,text)` 精确键。
- 名字防冲突：保留的旧名占用后，剩余新说话人从“说话人 N”中取未占用编号。
- 只改候选，不重写人工层：重分人不得清空人工改名、合并、改派、拒绝记录或手改文本；不得把“重新识别”当作“重新转写”。管理窗中“把某说话人归给某声纹档案”的范围确认见 2.7。

### 2.5 声纹存储、样本来源与证据失效

存储：`Voiceprints/profiles.json`（目录权限仅用户），`{version:1, profiles:[...]}`；写文件用原子写。字段：

- `Profile { id: UUID, name, samples: [Sample], isOwner?, sources: [Source]? }`；`isVerified = verifiedSamples(samples) 非空`。
- `Sample { meetingID, track, startFrame, endFrame, vector: [Float], source? }`；帧率 48 kHz。
- `Source { meetingID, model, speakerID, confirmedName }`：记录样本来源（哪场、哪个模型、哪个说话人、确认时姓名）。

**读取时校验证据**（不是只在写入时）：对 `sources` 与 `sample.source` 去重，读取对应 `transcript-<model>.json`，要求存在 `speaker.id == speakerID && speaker.name == confirmedName && isConfirmedName`；否则该 source 失效。samples 中带 source 的，还要求该说话人仍有一段满足：同轨、非 `possibleEcho`、非 `echoDuplicate`、`segment.start ≤ sample.startFrame/48000` 且 `segment.end ≥ sample.endFrame/48000`。无样本且无有效 source 的档案从视图移除。效果：**改归属、重转写、删会议、回声标记都会自动撤销证据**，不会用旧声纹继续匹配。

样本来源限制：只从已确认姓名的说话人采集；自动匹配结果不得入库；普通改名不算确认、不得入库；拒绝匹配后也不得入库。写入时拒绝与任何已有档案样本重叠的样本（同场、同轨、帧区间相交），跨档案同样拒绝。

容量控制：按轨只保留最近 24 段样本，且每场会议每轨最多 3 段；新增样本以“最近优先”截断。`remember` 合并策略：姓名不区分大小写/全半角；本人档案全库唯一，同名冲突报“这个姓名已属于另一个声纹档案。”；带 `profileID` 时必须与同名档案一致，否则“对应的声纹档案已更改，请重新核对。”；`source` 去重后追加；指纹不一致时不覆盖。

来源边界：本人录入（`isOwner=true`）产生的样本没有 `source`，因此不会随会议删除、重转写、改归属而自动失效，只能通过“忘记声纹”、撤销同意或模型迁移移除；从会议确认后“记住声音”的样本带 `source`，按上述证据校验自动失效。档案被删除后，旧样本不得再被任何匹配读取。

### 2.6 取样规则（片段门与一致性）

`clips(for: speaker, in: document, reviewed?: Set<Int>)`：

- 可用段：`speakerID == speaker`，非 `possibleEcho`，非 `echoDuplicate`，起止有限、`start ≥ 0`、`end ≤ 48 h`、**时长 ≥ 2.55 s**。
- 按 `track` 分组（麦克风、会议分开）；每轨内按时长从长到短；每段两端各缩 0.15 s；剩余长度 ≥6 s 时切成两段（各 ≤5 s，以中点为界），否则一段；每轨最多 3 段、全段最多 6 段。
- 重叠排除：与同轨“其他说话人”的任一段重叠 ≥0.18 s 的片段丢弃；麦克风轨还排除与任意会议轨段重叠 ≥0.18 s 的片段（不同轨不互证）。片段之间重叠也丢弃；`reviewed` 只限定候选段，重叠检查仍对整份录音。
- 注册（记住本人/记住声音）额外要求：**同轨至少 2 段且所有两两余弦 ≥0.68**，否则该轨不产出；所有轨都不满足报“没有足够一致、清晰的独立发言片段，未保存声纹。”。单段或跨轨各一段都不算验证通过。
- 提取调用：worker 以 `clips.tsv`（`index\ttrack\tstartFrame\tlength`）请求，48k 帧，单段限 2–9 s、偏移 ≤48 h；worker 逐段校验 RMS ≥0.012、削波比例 ≤1%、活跃样本（|x|≥0.015）≥1/12，不达标静默跳过（`vectors.jsonl` 无该行）；向量非有限即跳过。输出 9 位有效数字。
- 结果映射：按 `index` 回填 clip 元数据；空向量/越界行丢弃。后续注册/匹配对缺失片段按“无证据”处理，不得补零。

### 2.7 匹配、自动命名、候选确认与拒绝

匹配输入：当前候选发言人的样本（来自本场、排除回声与隐藏回声）和档案样本（**排除与查询同一 meetingID 的样本**，防止同场自证）。对每个查询样本取与档案样本的最大相似度；轨不同扣 0.05；档案强度 = 各查询最大值的平均。

硬门槛（【Mac】基线，均须保持语义，数值待校准）：

| 级别 | 条件 |
|---|---|
| 进入候选 | 顶尖档案平均 ≥0.66，且逐查询最低 ≥0.60，且领先第二名平均 ≥0.06 |
| 自动命名 | 查询样本数 ≥2；查询样本两两 `score ≥ 0.68`；该档案经受信样本（见下）在至少 **2 个不同的会议** 上独立匹配：每个会议组平均 ≥0.83、最低 ≥0.76、平均领先第二名 ≥0.13 |
| 跨会受信样本 | 同一会议、同轨、不重叠、余弦 ≥0.68 的样本对；两对不同会议的样本对，直配或交叉配的 `score` 都 ≥0.76，才把 4 段样本记为受信 |
| 入档验证 | `isVerified` = 存在上述跨会受信样本对 |
| 不匹配 | 任一门槛失败、无档案、或同分冲突 → `nil`（显示“说话人 N”，不改名） |

`label()` 行为：

- 候选说话人：未确认、未拒绝（`voiceMatchDeclined != true`）、尚无 `voiceMatch` 的 speaker。
- 占用名：已确认姓名 + 自动匹配姓名；候选若匹配到已被占用的姓名则丢弃。
- 同一档案被多个候选说话人同时匹配时全部丢弃（防“一人分饰两角”）；只保留唯一命中。
- 命中：写 `voiceMatch {profileID, name, confidence}`；`automatic` 同时把 speaker.name 改为档案名，但**不置 confirmedByUser**。`isConfirmedName` 对 automatic 仍为 false（因为 `voiceMatch != nil` 且无 `confirmedByUser`），所以自动身份不能用来采集新样本，也不能自动视为人工确认。
- `suggested` 只显示“可能是 X”，不得改 speaker.name，不得据此自动指派任务负责人（纪要层只用“已确认姓名”；建议匹配仅作为候选，见 08-ai 7）。

候选确认/拒绝：

- 确认：`renameSpeaker`（写 `confirmedByUser=true`，清空 `voiceMatch`/`voiceMatchDeclined`；重名则拒绝并提示合并）→ 以 `profileID` 记住当前已确认发言样本（写入或补充档案；若 `profileID` 对应档案已改名/改 ID 则失败并让用户重新选择）。确认后样本才会参与跨会验证。
- 拒绝：清空 `voiceMatch`，置 `voiceMatchDeclined=true`、`confirmedByUser=false`；若原为 automatic，名字还原为下一个空闲的“说话人 N”；若为 suggested，名字原本未改。拒绝后本场不再自动匹配；改名可清除拒绝状态。
- 拒绝/确认均写说话人标注层与事件，不改原始 `text`，不改 ordinal。确认项写 `voiceMatch` 状态、`match_state`（candidate/automatic/rejected/manual）与 `profileId`。
- 管理窗“从声纹库选择”：`SpeakerReview` 捕获用户看到的范围（单段或整位说话人）与整份文档快照；确认前重校验快照（说话人、段数、轨道/时间/文本/归属必须一致），档案名称/ID 必须仍存在；不一致报“说话人或逐字稿已变化，请重新选择。”。确认时：目标为同名已存在说话人则并入；整位确认保留原 speaker ID，单段确认默认新建身份；设置 `confirmedByUser=true`、写 `speakerOverride`（整位确认时隐藏回声段除外）、移除空掉的旧说话人；只把该范围样本补充到档案（单段只取该段；整位取该说话人全部段）。
- 确认提示必须说明“这些发言属于同一人、已获本人同意、可用片段会补充到本机声纹档案”。`label` 阶段若匹配姓名已被占用（已确认或自动匹配），直接丢弃该候选；手工从声纹库选择时，若本场已有同名说话人，按 `SpeakerReview` 的 `existing` 规则把所选范围并入该说话人，不静默合并整场。

### 2.8 本人录入、同意记录与删除

本人录入（本机声纹页）：

- 名称：去空白后 1–50 字；空或超长禁用；已有本人档案时按钮为“补录我的声纹”，默认名沿用本人名或“我”。
- 时长：目标 **15.0 s**；录制进度按秒上报；到 15 s 自动停；另有 15+6=21 s 超时兜底停止。录制前暂停当前回听、复位加载状态；需满足可开录（空闲、未导入、未在转写、未在声纹提取、未试音）。
- 取样固定三段：`[0.35, 4.8]`、`[5.0, 9.8]`、`[10.0, min(14.5, 已录时长)]`；要求录到 ≥14.5 s，否则“没有录到完整的声纹样本，请重试。”。三段提取后按 2.6 的一致性门（≥2 段、两两 ≥0.68）；不满足不保存。
- 保存：`remember(name, samples, isOwner: true)`，同名本人档案去重并更新姓名；成功提示“已更新/已保存…，待跨会验证”或“已记录…，声纹待验证”；只在本机，不上传。
- 取消：用户取消（`cancelMyVoiceEnrollment`）立即置取消并丢弃临时样本；提示“已取消声纹录制。”；已录到的样本不入库；录音临时目录清理。权限拒绝、录音忙、提取失败分别给可恢复提示，不留下半成品档案。
- 失败文案：`没有录到完整的声纹样本，请重试。`、`没有足够一致、清晰的独立发言片段，未保存声纹。`、`请在 Windows「设置 → 隐私和安全性 → 麦克风」中允许声迹录入。`（Windows 换系统设置入口）。

同意与删除：

- 【Mac】同意以确认弹窗/提示文案体现，不落持久记录。**Windows 必须落同意记录**（`consents` 表：purpose、target、scope、at、expires_at、revoked_at；`profiles.consent_at` 非空）。`voice.bind`、`voice.learn` 必须带 `consentId`；`voice.enroll` 的 start 虽然协议字段可选，实现应在开始录制前校验/签发同意；`consent.issue` 只能由用户在本机对具体主体/用途/范围签发；缺同意返回 `NO_CONSENT`，不得以参数 true 代替授权。
- 删除档案（忘记）：前端二次确认（“删除本机声纹？后续录音将不再匹配「X」的这份声纹。”）；删除 `Voiceprints/profiles.json` 中该档案及其样本；MCP `forget_voice_profile` 需 `confirm=true`；删除后本场及后续不再匹配该档案；**不清除历史手动命名**；撤销相关同意（`revoked_at`）。不删原始录音与逐字稿。
- 删除会议/重转写/改归属：按 2.5 自动撤销依赖它的样本与来源；建议同时清理无来源样本。删除档案即使可逆也应先保留备份或隔离，并告知还原方式。
- 模型更换：`profile.model_version` 记录 embedding 模型哈希。加载到不同维度/不同模型的向量时，不得做维度转换或“迁移成新身份”；保留备份、提示用户重新录入并重新同意。自动命名前要求档案 `model_version` 与当前模型一致。
- 补样本与拒绝：`remember_speaker_voice` MCP 需 `confirm=true` 且 speaker 已确认姓名；自动匹配/未确认说话人不得学习。`forget` 后用户重新录入属于新同意、新档案，不复用旧向量。
- MCP：`start_self_voice_enrollment` 需 `confirm=true` 与 `name`；`cancel_self_voice_enrollment` 取消；`get_self_voice_enrollment` 返回 `active/seconds/message`；`list_voice_profiles` 只返回 `id/name/is_owner` 等元数据，不返回向量。

### 2.9 责任归属的临时声纹查询（`ResponsibilityVoice`）

只围绕单个承诺段取证，**不保存向量、不新增身份、不改段边界**，结果仅作为任务负责人候选：

- 目标段条件：`start ≥ 0`、`end ≤ 48 h`、时长 ≥2 s、非隐藏回声、`speakerOverride != true`、`manualText == nil`；最多处理 40 个目标；切段数 `min(10, max(1, round(时长/3.5)))`，每片取 `min(8, 时长/切段数)` 秒。
- 锚点：同轨、有 `speakerID`、非目标、非隐藏回声、`possibleEcho != true`、`speakerOverride != true`、时长 ≥4 s 的段；按时长降序，每个说话人最多 7 个锚点，同轨锚点起始间隔 <10 s（480,000 帧）视为重复跳过；每锚取前 8 s。
- 计分：查询片与锚点同轨余弦；每个说话人取“中位数”（锚点数 ≥3 才参与）；第一 ≥0.50 且领先第二 ≥0.20 才算命中。
- 输出：若所有片命中同一人且命中片数 ≥总片数一半 → `Match(speaker, changes=false)`；若命中多人且第一片有赢家，取第一片的赢家并置 `changes=true`（提示段内可能混人，需人工复核）。其他情况不返回。
- 用途：仅生成负责人“候选”，不自动写归属、不对外发送、不写入声纹库；纪要层的负责人确认仍由人工完成。

## 3. 术语库

### 3.1 数据模型、分类与初始内容

`GlossaryEntry`（Term）字段与校验：

| 字段 | 规则 |
|---|---|
| `id` | UUID；新建自动生成；MCP 可带 id 编辑 |
| `standard` | 必填，trim 后 1–100 字，单行；按 `normalized`（trim + 大小写/全半角折叠）唯一，重名拒绝“术语库里已有同名术语，请编辑已有条目。” |
| `variants` | 误写/待替换写法，最多 100 项；每项 1–100 字、单行、去重；空项丢弃 |
| `aliases` | 待确认别称，最多合计（variants + aliases + confirmedAliases）≤100；每项 1–100 字、单行；不能等于标准词；与 confirmed 去重后单列 |
| `confirmedAliases` | 已确认别称；与 `aliases` 互斥（命中时自动归一）；每项 1–100 字、单行；不自动等于标准词 |
| `note` | 说明，≤2,000 字，trim；可为空 |
| `policy` | `review`（标为待确认）/ `automatic`（明确匹配时自动校对）/ `conservative`（仅明确误写自动校对）；新建默认 `review` |
| `category` | 可选；保存时缺省 `行业专业术语`；必须是已存在分类 |

分类：内置三个——`人名`、`行业专业术语`、`常见语`；总计 **最多 6 个**（内置也算）；自定义分类名 trim 后 **1–12 字**、单行、不区分大小写/全半角去重；重名报“已有同名分类。”；内置分类不可删除；非空分类不可删除（“请先把此分类下的术语移到其他分类。”）；删除空分类只移除标签页。**初始内容**：首次安装词库为空、无自定义分类，只有三个内置分类页签；新建条目默认归类到当前页签（默认 `行业专业术语`），默认策略 `review`。不得预置业务术语。旧库迁移可用 `--classify-glossary <文件>`：按 `key` 把来源文件中已有分类（仅三个内置分类，优先级 人名 > 常见语 > 行业专业术语）补到尚无分类的已有条目，不新增条目。

### 3.2 校对策略与替换规则

每次校对从**原始 `text`** 计算，绝不从已校对/手改文本累加；结果写入标注层 `glossaryCorrection {correctedText, replacements, reviews[]}`，原始 `text` 不变。规则展开：

| 来源 | 目标 | 生效策略 |
|---|---|---|
| `standard` | 自身 | 总是自动（原样出现时不计数） |
| `variants` | 标准词 | 该条目的 `policy` |
| `aliases` | 标准词 | 恒为 `review`（只提示，不改） |
| `confirmedAliases` | 标准词 | 恒为 `automatic` |

匹配实现约束：

- 规则键为 `normalized(variant)`（小写 + 全半角折叠）；直接做**全半角 ASCII 折叠**（U+FF01–FF5E→ASCII、U+3000→空格，保持字符/UTF-16 偏移一一对应），在折叠副本上匹配，回到原文区间替换；否则全角字符会漏匹配。
- 按变体长度降序、等长按字典序拼成一个交替式；英文/数字开头或结尾的变体加 ASCII 边界（`(?<![a-z0-9_])` / `(?![a-z0-9_])`），整体忽略大小写；中文变体不加边界。
- 每个命中（从右向左替换，避免位移）：原文 `original`、键 `key`。若 `key` 在“已确认标准写法”集合（`confirmedStandard=true` 的条目）中 → 跳过，不替换也不提示（防止已确认写法被别的变体规则再改）。取该键所有规则的标准词去重排序为 `candidates`；`candidates == [original]` 跳过。
- 自动替换条件：`candidates.count == 1` 且（存在 `automatic` 规则，或存在 `conservative` 规则且 `safeReplacement` 为真），并且 `original != target` 时替换并 `replacements += 1`。
- 否则只要有任一候选 ≠ 原文，或存在 `review` 规则 → 生成 `TermReview {original, candidates}`，按 `(original,candidates)` 去重；`reviews` 按首次出现顺序（源码因倒序扫描再反转）输出。
- `safeReplacement(key, original, target)`：保留字母和数字后的拼写（小写）相同则允许；否则只有键不是某个标准词且命中固定“已知 ASR 误写”映射才允许：`知识度平台→知识库平台`、`co拍lot→Copilot`、`co拍lo→Copilot`、`转轮工→转人工`。其余 `conservative` 情况（如 `pm→PMP`）只给 `review`。注意 `Open Day` 与 `OpenDay` 去除非字母数字后同为 `openday`，`Studygroup` 与 `Study Group` 同理，因此这两类在 conservative 下也能自动替换；`pm` 与 `PMP` 拼写不同且不在映射中，只能提示。
- `apply(to:)` 对每段 `text` 调 `correction`；无替换且无提示则 `glossaryCorrection = nil`；`displayText` 优先级：`manualText ?? amountCorrection.correctedText ?? glossaryCorrection.correctedText ?? text`。
- 提示不改变 `text`；用户可在逐字稿点“术语待确认：X”处理（第 5 节）。确认过的标准写法在后续会议不再提示/改写。
- 批量重算（`text.proof`）只写术语/金额标注层，不写 `manualText`，不改变原始文本。

### 3.3 变体、别名与已确认别名的学习

对话学习（`GlossaryAliasLearning.relations`）：

- 仅处理非 `possibleEcho` 段；按 `，。！；：？！\n` 切分句；每句匹配两条表达式：
  - 正向：`^(.{2,60}?)(?:的简称是|的别称是|也叫作|也叫|又叫作|又叫|又称为|又称|简称为|简称|别称为|别称|英文名是|英文名叫|昵称是|昵称叫)(.{2,44}?)$`
  - 反向：`^(.{2,44}?)是(.{2,60}?)的(?:简称|别称|英文名|昵称)$`
- 取标准词与别名，去首尾空白与引号（`「」『』“”"'‘’`）；要求标准词 ≥2 字、别名 2–40 字且含至少一个字母；`reference` 为 `[mm:ss Tn]`（n 为该段原始终点序号）。
- `uncertain`：整段文本含 `？` 或 `?`，或含任一提示词：`可能、好像、是不是、不确定、不叫、不能叫、以前叫、建议叫、拟叫、如果、暂定、还是`（按整段判断，非按句）。
- 只对 `人名`、`行业专业术语` 两类学习（缺分类按 `行业专业术语`）；标准词必须唯一对应一个已有条目；`standard == alias` 跳过。
- 别名已被占用（标准词/别名/变体归其他条目）或存在“同名别名指向不同标准词”的竞争关系 → 不自动加，进入待确认列表；`uncertain` 同样进入待确认列表，文案形如 `X 是否为「Y」的别称 [mm:ss Tn]`，返回去重列表供用户确认；不写库。
- 干净关系才写入条目的 `aliases`（**待确认别称**，不是 `confirmedAliases`），当前条目 `allAliases` 已有或数量 ≥100 则跳过；写库后下次校对以 review 方式提示；同批关系里标准词冲突也会被竞争检查拦下。
- “确认原文/选择标准写法”走 `confirmSpelling`：若标准词已存在条目：原词等于标准词 → `confirmedStandard=true`；原词与条目不同 → 原词加入 `confirmedAliases`（保留原 `note`、`policy`、`aliases`、`variants`、`confirmedAliases`，不改其他拼写）；若标准词不存在则新建条目（分类默认 `行业专业术语`）。`original` 校验 1–100 字单行；返回最终标准词；重复确认幂等。后续会议以 `confirmedAliases` 自动归一、`confirmedStandard` 防再改。
- 【Win】`glossary.learn {termId, alias, confirmed}`：确认时写 `confirmedAliases` 并记录来源；未确认时保持 `aliases`/待确认候选，保留来源会议、段、`T` 引用与不确定标记。不要把关系来源丢掉，也不要自动把 `aliases` 升为 `confirmedAliases`。

### 3.4 文件导入（纯文本 / JSON / Markdown）

通用：文件 ≤ **2,000,000 字节**，否则“术语文件超过 2 MB。”；不能读取/编码错误不破坏词库；导入后立即逐条校验；无效行/条目跳过或整体报错，取决于格式：

- **JSON**：`[GlossaryImportItem]`，每项 `standard` 必填，`variants/note/policy/category/aliases/confirmedAliases` 可选（缺省 `[]`/`""`/`review`/`nil`）。整份 JSON 解析失败或任一项校验失败 → 整体失败，不写入。适合脚本/迁移。
- **纯文本 / Markdown**：都按 Markdown 表格解析（非 `.json` 且要求 UTF-8；否则“请选择 UTF-8 术语文件。”）。自由段落、列表、非表格行忽略。规则：
  - 以 `#` 开头的行为标题，按层级维护所在分类（深于等于当前级的分类被替换）：标题含 `人名` 或等于 `姓名` → `人名`；含 `常见语/常用语` 或等于 `协作与管理` → `常见语`；含 `行业术语/行业专业术语/行业专有名词` 或等于 `系统与产品` → `行业专业术语`；其他不产生分类。
  - 以 `|` 开头的表格行才解析；非表格行清空表头状态。单元格 trim。首行首列为 `统一写法`、`术语`、`标准写法` 之一时记为表头；否则若已有表头才当数据行。
  - 数据行要求 ≥2 列，首列非空且含字母。首列为标准词列：去掉 `【…】` 和 `(ASR 变体补充)`，再按 `" / "` 拆分得到多个标准词（各有独立条目）；空则跳过。
  - 误写/变体列：表头包含 `误写` 或 `变体` 的列；取 `｜` 前内容，按 `、，,` 拆成别名；若首列含 `待确认` 或 `听不清`，把标准词本身也加入别名。另：除首列外的任一单元格含 `ASR…：`（`ASR.{0,15}?[：:]`）时，取冒号后到 `；;。｜` 前的内容，按同样分隔符加入别名。
  - `needsReview =` 首列含 `待确认/听不清`，或多个标准词，或任一别名含 `【（(`。条目策略：`needsReview ? review : conservative`。
  - 别名校验：清洗引号/反引号/顿号/冒号后，2–100 字、含字母、不含 `/｜\t`；否则丢弃该项。
  - `已确认别称` 列（表头为 `已确认别称/确认别称/归一别称`）：按 `、，,` 拆，去掉空、`—`、`-`、`无`；仅当只有一个标准词且首列不含 `待确认/听不清` 时作为 `confirmedAliases`，否则忽略。
  - 说明列：表头含 `说明/定义/含义`，取文本前 2,000 字；分类列：表头为 `分类`，值非空且非 `—` 时优先；否则取标题分类；表头含 `全名` 或 `姓名`（且首列命中表头触发词）时归 `人名`。
  - 无效数据行静默跳过，不中断其他行；每个目标生成一条 `GlossaryEntry`，校验失败的单条丢弃。
  - 文件样例（解析器可接受的最小模板，说明列、已确认别称列可省）：

```markdown
# 行业专业术语
| 统一写法 | 误写 | 已确认别称 | 说明 |
| --- | --- | --- | --- |
| OpenDay | Open Day | | 社区活动品牌名 |
| PMP | pm | | 项目管理专业人士 |
# 人名
| 统一写法 | 误写 | 说明 |
| --- | --- | --- |
| 林晨 | 林辰 | 产品经理 |
```

- **合并（merge）**：按标准词 `key` 合并；已存在：`variants/aliases/confirmedAliases` 取并集去重，`note` 仅原为空时补入，策略冲突时改为 `review`，分类为空时补导入分类，重新校验后写回；不存在则追加（分类 = 条目指定分类或导入默认分类，导入前必须已存在该分类，否则“请先新增「X」分类，再导入其中的术语。”）；返回新增条数；同文件重复导入新增 0。`defaultCategory` 为当前选中页签（默认 `行业专业术语`）。
- 文件导入 UI【Mac】：`readFile` → `merge` 直接生效，反馈“已处理 N 条，新增 M 条。”（不进入待审批次）；按钮导入入口选择 `.txt/.json/.md`。`stage`/`proposals` 只用于 MCP 与批处理。
- 【Win】TERM-03 要求“预览、去重、分别显示无效行”：建议拆成 `glossary.stage`（解析并预览，返回有效/无效计数与无效行号）→ `glossary.review(apply)` 才 merge；**未确认不得改库**。但为兼容 Mac 行为，直接文件导入也可保持“解析后合并”；无论哪种，无效行不得导致其他条目失败，解析失败不得部分写入。若暂不做预览，必须在验收记录中写明与 TERM-03 的偏差。

### 3.5 MCP 待审批次与三态

- 专用入口 `--glossary-mcp`：逐行 JSON-RPC、UTF-8；单行 ≤2,000,000 字节；stdout 只写协议，日志走 stderr；支持版本 `2025-11-25`（优先）/`2025-06-18`/`2025-03-26`/`2024-11-05`；serverInfo 名 `shengji-glossary`、版本 `1.0.0`。`initialize` → `notifications/initialized` 后才允许 `tools/list`、`tools/call`；实现 `ping`。错误码：`-32700` 非法 JSON、`-32600` 非法请求、`-32002` 未初始化、`-32601` 未知方法；业务失败用 `isError: true` + 可读 `text`，不抛协议错。
- 工具 `import_meeting_glossary`：入参 `entries` 1–1,000 条，每条必填 `standard`，可选 `variants/note/category/policy`（schema 的 `category` 限制 12 字符；实际由库校验分类存在）；校验失败整批报错不落盘。成功返回 `{"batch_id": "<uuid>", "pending_review": N}`；主 MCP 同名工具返回相同字段；`list_glossary_imports` 只读返回 `{"imports": [...]}`。
- `stage`：把已校验条目写入 `Glossary/Inbox/<uuid>.json`（含 `id/entries/createdAt`）；每批 **1–1,000** 条，空或超限拒绝“每批请导入 1–1000 条术语。”；读取时只认文件名为 `<id>.uuidString.json` 且可解码的批次，按 `createdAt` 排序；坏文件忽略。批次不入正式词库，未批准不影响校对。`dismiss(id)` 删除批次文件；`merge` 后仍需 `dismiss` 或由上层删除。
- UI 每 2 秒轮询待审批次；入口显示“N 批 MCP 导入待确认”。打开后展示条数、标准词、分类、策略、变体、说明；三种处置：
  1. **稍后**：关闭面板，批次保留（待审批），下次仍显示；
  2. **忽略此批**：删除该批文件，条目永不生效；
  3. **导入术语**：按当前默认分类/页签 `merge`，成功显示“已处理 N 条，新增 M 条”，删除该批；合并失败时保留批次并显示错误，允许重试。
- 主 MCP 的 `import_meeting_glossary` 也走 `stage`，不会直接写库；写库入口 `save_glossary_entry`、`remove_glossary_entry`、`create_glossary_category`、`delete_glossary_category` 的确认语义见 09-data（删除需 `confirm=true`）。`--glossary-mcp` 不开放查询/修改已有词库，仅待审导入。
- 安全：外部客户端不能通过 MCP 绕过 pending 审批；尚未批准的条目不得被校对/导出使用；批次内非法条目整批拒绝或逐条校验后拒绝该批，不写半批。

### 3.6 内置分类与初始内容小结

- 分类：三个内置（人名、行业专业术语、常见语），总计上限 6、名称 12 字、单行、去重、内置不可删、非空不可删。
- 初始词库：空；不预置任何术语。默认页签 `行业专业术语`；条目默认策略 `review`；导入默认分类为当前页签。
- 初始“模板”：Mac 不内置模板文件，可接受的导入格式是 3.4 的 Markdown 表格或 JSON；Windows 可附带示例模板供“查看模板/下载示例”，但不得自动入库。
- 迁移：旧库可保留自定义分类与条目；`classifyExisting` 只补空分类，不覆盖已有分类；分类名导入必须先建分类。

## 4. 金额与数字校正

`MonetaryNormalization` 只处理“元/块钱”与“百分之…”两类，结果写 `amountCorrection {correctedText, replacements, reviews[]}`，原始 `text` 不变；`displayText` 中金额层优先于术语层（`manualText > amount > glossary > raw`）。**Mac 只在 Qwen 路径运行**：`finishQwen` 与 Qwen 的 `refreshGlossary` 调用；离线 ASR 路径和 MCP `proofread_meeting_transcript` 不调用。Windows 若要让离线稿也有金额校正，必须显式扩展并在验收中说明，不能偷偷改变离线稿行为。

触发与排除：

- 元/块钱：正则在数字（阿拉伯数字/全角数字/中文数字/点、千分位逗号、＋−）后接 `元` 或 `块钱`。前置字符若属于 `数字/中文数字/十百千万亿/点/.,＋+-` 不匹配（避免从更长数字中截取）；后接 `角/分/整/及/万/亿/元` 不匹配（`300元整`、`3元5角`、`三元五角` 全部保持原样）。若匹配串前紧邻 `美/港/欧/日` 任一字，跳过（如“美三千元”不改成 3000 元）。
- 百分比：`百分之` + 中文数字（含点、万亿）或阿拉伯数字（可带小数）→ `N%`；先做元/块转换再做百分比，故 `百分之五十` → `50%`、`百分之3.5` → `3.5%`、`百分之三点五` → `3.5%`。
- 币种仅识别“元/块钱”，**不识别也不改写**美元、日元、欧元、港币、人民币、￥/$/USD 等；`人民币三千元` 会变成 `人民币3000元`；“美金三千元”因前缀末字是“金”会被改为“美金3000元”（Mac 现状，Windows 先按现状实现并加回归；若产品要求保护外币，须单独立项改规则）。`三千万元` 中的 `万` 属于数字本身，结果为 30000000 元；`300元万`、`300元亿` 这类“元后接万亿”因前瞻排除而不匹配。

数字解析（`number`）：

1. 全角转半角后，纯阿拉伯数字：`0`、无前导零整数、或 `1–3 位一组 + 逗号分隔的千分位`；可带 1–2 位小数；输出去掉千分位逗号（如 `3,000元→3000元`、`１２，５００元→12500元`、`12.50元` 原样）。
2. 阿拉伯数字后接 `万`/`亿`：前缀为整数或最多 4 位小数，乘 10000/100000000（`1.5万元→15000元`、`12万元→120000元`、`1.2345万元→12345元`）。
3. 中文数字：`零〇一二两三四五六七八九十百千万亿点` 与单位组合；`点` 后只能 1–2 位数字；`十` 可单用（`十元→10元`）；`零` 只能出现在中间/末尾的合法位（`一百零五元→105元`）；`万/亿` 之后若还有非零数字，只有 `万` 后紧跟 `千` 的显式下位才接受（`一万二千元→12000元`；`三万五元`、`一万二百元`、`一百五元` 判为模糊，进待确认）。
4. 阿拉伯数字与中文单位混写（如 `12万3千元`）不解析，进待确认。
5. 解析失败 → `reviews += TermReview(original, candidates: [])`，**原文字符串不改**；UI 显示“金额待确认：…”，点击后打开**单段替换**（预填该原文），由用户手动改成正确写法。

结果与边界：

- 替换按从右向左执行；若替换后文本与原文相同（如 `3000元`、`0元`、`12.50元`）不计入 `replacements`；无替换也无提示时 `amountCorrection = nil`。
- `reviews` 去重、保持发现顺序（源码倒序扫描后反转）。
- 输入是术语校正后的文本（`glossaryCorrection?.correctedText ?? text`）；因此金额层的 `correctedText` 已包含术语校正结果，两层的 `reviews` 分别保留、分别展示；提示标记为 `【金额待确认：…】`（输出拼接见第 5 节）。
- `amountReviews` 在存在 `manualText` 时只保留原词仍出现在手改文本中的条目；`termReviews` 同理（先扣除含原词的已确认候选再判断）。
- 只在“能确定为唯一规范数字”时强改；模糊、混写、外币、带单位尾巴、解析失败一律只出候选/待确认。

样例（作为单元测试基线）：

| 输入 | 输出 | replacements / reviews |
|---|---|---|
| `总共三千元。` | `总共3000元。` | 1 / 无 |
| `3,000元` | `3000元` | 1 |
| `１，０００元` | `1000元` | 1 |
| `1.5万元` | `15000元` | 1 |
| `一万二千元` | `12000元` | 1 |
| `一点五元` | `1.5元` | 1 |
| `百分之五十` | `50%` | 1 |
| `百分之三点五` | `3.5%` | 1 |
| `300元整`、`3元5角`、`三元五角` | 原样 | 0 / 无 |
| `三万五元`、`一万二百元`、`一百五元`、`百分之百` | 原样 | 0 / 1 条待确认 |
| `1.23456万元`、`百分之三点五零五`、`12万3千元` | 原样 | 0 / 1 条待确认 |
| `3,00元` | 原样 | 0 / 1 条待确认 |

## 5. 逐字稿校对、替换与待确认语义

### 5.1 文本层与版本

每段（`TranscriptSegment`）分层：

- `text`：ASR 原文，不可变（重转写会生成新文档/新段，旧稿存 `previous`）。
- `glossaryCorrection`、`amountCorrection`：自动层，按 `text` 重算；`correctedText/replacements/reviews`。
- `manualText`：人工层；批量替换、单段替换、手动确认术语写入这里；原始 `text` 仍保留，复制时可选择原始稿。
- `displayText = manualText ?? amountCorrection.correctedText ?? glossaryCorrection.correctedText ?? text`。
- 标记：`possibleEcho/echoDuplicate/echoRestored/priorEditsNeedReview/speakerOverride`；`isHiddenEcho = echoDuplicate && !echoRestored && !priorEditsNeedReview && manualText == nil && speakerOverride != true`。
- 输出文本 `textForOutput`：在 `displayText` 后追加（仅用于 AI 输入、归档、MCP/复制等对外文本，不写回显示层）：`【术语待确认：A、B】`、`【金额待确认：…】`、`【旧稿人工修改待核对】`。
- 索引：段 `index` 是原始终点序号（0 基）；`T<n>` 为 `index+1`（含隐藏回声）；`segmentId` 为稳定 ID。时间单位秒（MCP/JSON）与毫秒（Windows 领域）在边界转换。

### 5.2 `text.preview` / `text.apply` / `text.undo`

- `text.preview {search, replacement, caseSensitive=true, wholeWords=true, segmentId?}`：纯查询，不改库。对每段 `displayText` 做替换，`search` 空则 0 命中；`caseSensitive && search == replacement` 视为无操作；`wholeWords` 仅在 `search` 首/尾为 ASCII 字母数字或 `_` 时加 ASCII 边界 `(?<![A-Za-z0-9_])` / `(?![A-Za-z0-9_])`（中文不加边界）；`replacement` 为空表示删除（全篇）或移除（单段）；计数只统计“匹配文本 ≠ replacement”的命中；返回每段 `{index, seconds, before, after, count}`、`count`（总处数）、`segmentCount`（命中段数）、`token`。Mac 的 `revision = SHA256(sortedKeys JSON(matches))`，MCP 用它做提交校验；Windows `token` 至少绑定 `versionId + 当前文档 revision + 参数`，预览结果最多回显 30 段（UI 可滚动）。
- `text.apply {token, confirm=true}`：必须带确认；重算/比对当前文档与 `token` 对应匹配；若文档已变、匹配集合/计数不符 → 拒绝“逐字稿已经变化，请重新预览后替换。”/“数量与预览不符则拒绝”，不部分写入。成功：保存 `previous = current`，`current[index] = after`（一次批量替换作为一个编辑记录），写新文档 revision、刷新归档/事件；返回文档/命中数。`segmentId` 限定的替换只改该段，UI 要求替换文本非空；全篇允许删除。空检索不可提交。
- `text.undo {editId}`：撤销最近一次批量替换：把 `current` 恢复为 `previous`，清空 `previous`（只保留一级撤销）；保留 `confirmedTerms`，不重置说话人/术语/金额标注；返回文档。无上一版 → “没有可撤销的批量替换。”；`confirm` 语义按 09-data（MCP 撤销需 `confirm=true`）。【Win】TXT-15 要求“原行已另改时进入冲突处理”：撤销前比较当前 `manualText` 与当次替换后的快照；若用户后来手改过同一段，不得静默覆盖（Mac 现状会覆盖，属已知偏差，Windows 应给出冲突确认/跳过策略）。`text.undo` 的 `editId` 对应 `edits` 表中的替换批次，应可重放。
- 撤销状态存在 `text-edits-<model>-<revision>.json`（Mac），其中 `revision = SHA256(segments 的 track/start/end/text 排序键 JSON)`；重转写后原文变化 → 旧编辑自然失配，不误套到新稿；同一批替换只保留 `current/previous`。
- MCP 对应：`get_transcript_replacement_preview` 返回 `{revision,count,segments,preview[0..30]}`；`replace_meeting_transcript_text` 需 `confirm=true` 且 `revision` 匹配；`undo_meeting_transcript_replacement` 需 `confirm=true`；参数默认 `case_sensitive=true`、`whole_words=true`（与 UI 默认一致）；`replacement` 可空串（删除）。

### 5.3 `text.proof` 与 `text.review`

- `text.proof {versionId}`：对当前文档重新执行术语校对（用最新词库，基于原始 `text`）；若模型为 `qwen`，同时重算金额；写回术语/金额标注层（不动 `text`、`manualText`、说话人、ordinal）。前置：文档非空、无进行中的会后任务/改名/纪要生成；否则拒绝（`BUSY`/`STALE_REVISION`）。Mac 的 UI 是同步 `refreshGlossary`，MCP 是同步 `proofread_meeting_transcript`（只跑术语、不跑金额）；Windows 端口为 `text.proof → Job`，按 `normalizing` 阶段异步执行，完成发 `job.changed` 与 `transcript.changed`，失败保留旧标注。完成后“待确认”计数按 5.4 重算。
- `text.review {segmentId, reviewId, choice:'accept'|'reject'|'manual', text?}`：
  - `accept`（选择候选）：对术语，`candidate = text ?? 候选之一`；调用“确认术语”：把 `original → candidate` 关系写入词库（`confirmSpelling`：已有同标准词条目则补 `confirmedAliases`；`original == candidate` 时置 `confirmedStandard`；必要时新建条目），再把**本场所有段**里该原词按新规则更新（含跨轨、同段多处、手改文本与金额层），清除该原词的所有待确认提示，`text` 保持原文；返回受影响段数。金额：选择候选/手填数字 → 走 `text.apply` 单段替换（见 5.2），不改词库。
  - `manual`（输入正确写法）：同 `accept`，`text` 为自定义标准词；金额同样转单段替换。
  - `reject`（保留原文/拒绝候选）：术语按 Mac 的“确认原文”实现：调用 `confirmTerm(original, original)`（必要时以原词新建 `confirmedStandard` 条目，或标记已有标准词 `confirmedStandard=true`），清除本场该原词提示，保证后续场次不再提示。金额没有对应的 Mac 动作；【Win】需新增持久“接受原文”标记（`text.review(reject)`），保留原写作答并清除该段“金额待确认”，在 `text` 或金额重新计算变化时失效。若产品要“本次忽略但以后仍提示”，另设 dismissed 记录并与 `confirmedStandard` 区分。**不得**把 reject 做成“删掉金额/术语文字”。
  - 成功/失败：术语入库成功但逐字稿保存失败时提示“术语已入库，本场逐字稿保存失败。重新确认即可继续。”，不可回滚词库；保存成功后才上报改变；重复确认幂等（第二次通常改变 0 段）。`confirmTerm` 在整个会议范围生效，不只是当前段；`text.review` 的 `ReviewId` 应定位 `(segment, original)`，允许同段多个 review。
- 术语待确认的 UI 行为【Mac】：段内显示“术语待确认：X”，菜单列候选（去掉原文）、可“输入正确写法…”，另有“确认原文”；确认后显示“已更新本场 N 段”或“已确认本场 N 段，保留原文并保存到术语库”；手改优先：`manualText` 存在时，已确认词的新规则会同步改写 `manualText`（如“人工改句”被替换），`text` 仍保持原样；若手改文本里已不再出现原词，则对应 review 不再显示。
- 金额待确认：点击打开单段替换（`search=original`, `replacement=""`, `caseSensitive=true`, `wholeWords=true`），用户可改成正确金额；取消不改；没有候选列表、没有“确认原文”按钮（Mac 缺口，Windows 可由 `text.review(reject)` 补齐）。

### 5.4 “待确认”计数与过滤

`needsReview` 条件（隐藏回声一律不计）：`termReviews` 非空、或 `amountReviews` 非空、或 `priorEditsNeedReview && manualText == nil`、或 `speakerID == nil`、或该说话人 `voiceMatch.confidence == suggested`。UI 顶部显示“N 段待确认”，点击切换只看来确认段；数字随校对/确认/改派实时更新；为空时隐藏，焦点落下一段或完成态。说话人建议匹配计入该计数；`voice.review` 接受/拒绝后相应减少。

### 5.5 版本恢复、重转写与人工层

- 恢复上一版：`restorePrevious` 把 `transcript-<model>-previous.json` 复制为当前（含旧标注结构），归档刷新；仅在有 `previous` 时可用；注意恢复旧稿后，基于新原文的 `text-edits`/`speaker`/`glossary` 标注文件可能因 revision 不匹配而失效，需按 revision 校验再读。
- 离线重转写：新文档不自动带 `manualText`（旧稿另存 `previous` 可回退）；回声恢复、人工归属、已确认姓名按 2.4 保留；未确认归属按新结果重算。
- Qwen：`carryPriorEdits` 按 1.6 迁移手改/确认归属；冲突段置 `priorEditsNeedReview`；新文档同样重新算术语与金额。
- 回声恢复：`echoRestored` 在重分人、重算回声时保留；已恢复段的隐藏状态由 `isHiddenEcho` 计算；`transcript.echo` 端口只写恢复标记，不改文本。
- 同步到归档/AI 的文本一律 `textForOutput`（带待确认标记）或校对后文本；原始稿复制走 `text`。

## 6. 数据结构、存储映射与 Rust 实现建议

### 6.1 领域类型（对齐 `crates/domain`）

现有 `crates/domain/src/types.rs` 已有 `Track/Model/Mode/Segment/Doc/Speaker/Term/Batch/Catalog/Profile/Enrollment/Job/JobStage` 等类型，建议按下列字段/语义扩展，不另起一套：

- `Segment` 增加/明确：`text`（原始，对应 `raw`）、`glossary_correction`、`amount_correction`、`echo_duplicate/echo_restored/prior_edits_need_review/possible_echo`、`speaker_override`、`manual_text`、`ordinal`；`display` 为派生字段（只读）；`needs_review` 可派生但落库便于查询。
- `Speaker`：`id/name/confirmed` 已存在；补 `match_state: Option<MatchState>`（`candidate|automatic|rejected|manual`）、`profile_id`、`confirmed_by_user`；`is_confirmed_name` 规则同 2.4（“说话人 N”“待确认”永不算；`confirmedByUser` 优先；否则仅“无 voiceMatch 且未拒绝”算）。自动匹配写入名称不得置 confirmed。
- `Term`：现有 `category/standard/variants/aliases/confirmed_aliases/policy/note` 已对齐；增加 `confirmed_standard: bool` 与 `normalized_key`（或查询时生成）；`id` 必填内部。
- `Batch`：`id/count/conflicts/entries`；`conflicts` 填无效/待确认说明；待审批次状态在存储里用文件存在或 `term_batches.state`（`pending|applied|dismissed`）。
- `Profile`：补 `is_owner`、`model_version`、`consent_at`、`sources`；`Sample` 内部类型含 `vector: Vec<f32>`（序列化 f32le BLOB）、`source`。`Enrollment` 增 `seconds`（进度）。
- `Review`/`Correction` 结构：`TermReview {original, candidates}`、`GlossaryCorrection {corrected_text, replacements, reviews}`；`amount` 复用，不另造结构。
- `SpeakerReview`/`selected range` 属 UI/服务层请求，不落长期表；确认时用快照校验。

### 6.2 存储映射（对照 `09-data/001-initial.sql`）

| Mac 文件/概念 | SQLite 建议 |
|---|---|
| `Meetings/<id>/transcript-<model>.json`、`-previous.json` | `docs` + `segments` + `speakers`；`docs.parent_id` 记上一版；`docs.input_hash` 记 PCM/模型/配置哈希；保留 `previous` 可通过“上一版文档”实现，不单独覆盖活动稿 |
| 段对象内的 corrections/manual/echo/speaker 标注 | `segments` 列：`raw/glossary_text/amount_text/manual_text/speaker_id/speaker_override/possible_echo/duplicate/restored/needs_review`；`details_json` 存 `glossary_reviews/amount_reviews/replacement_count/correction_revision/speaker_match` 等可演进字段 |
| `speakers-<model>.json`（含 `confirmedByUser/voiceMatch/voiceMatchDeclined`） | `speakers`：`confirmed`、`match_state`、`profile_id`；拒绝状态可存 `match_state='rejected'`；旧稿保留状态时不要覆盖已确认行 |
| `glossary-<model>.json`（revision 绑定） | `segments.glossary_text/amount_text` + `details_json`；或用独立 `doc_annotations(doc_id, revision, json)`；必须带 `revision`，原文变化时拒绝套用 |
| `text-edits-<model>-<revision>.json` | `edits`（kind='replace'，`before_json/after_json`、`base_revision/new_revision`、`undone_at`）+ 当前 `segments.manual_text`；`confirmedTerms` 记为 kind='term-confirm' 或 `details_json` |
| `Voiceprints/profiles.json` | `profiles`（`id,name,model_version,verified,consent_at`）+ `samples`（`profile_id,origin_id=meeting_id,track,start_frame,end_frame,protected_vector BLOB,quality`）；`sources` 可放 `profiles` 关联表或 `details_json`；按 `meeting_id`/`track` 建索引 |
| `Voiceprints/Sources` 证据 | 不单独存；读取时按 `(meetingID, model, speakerID, confirmedName)` 校验当前 active doc；或物化 `profile_sources(profile_id, meeting_id, model, speaker_id, confirmed_name, state)` 并在改归属/删会议/重转写时同步失效 |
| `Glossary/entries.json` | `terms`（id、category_id、standard、policy、variants_json、aliases_json、confirmed_json、note、normalized_key、confirmed_standard） |
| `Glossary/categories.json` | `categories(id 或 name PK, name, builtin)`；内置三行初始化（`builtin=1`），上限 6 |
| `Glossary/Inbox/<uuid>.json` | `term_batches(id, state, created_at, payload_json, origin)`；或保持 Inbox 文件并镜像索引；三态 `pending/applied/dismissed` + 文件删除 |
| 本场“同意” | `consents(id, purpose, target, scope, at, expires_at, revoked_at)`；`voice.bind/learn/enroll` 带 `consentId`；`profiles.consent_at` 写签发时间 |
| 模型/阈值 | `assets` + `settings`（如 `speech.model_version`、`speech.calibration_version`）；模型哈希、embedding 维度、分人/声纹阈值与校准集标识 |
| 任务 | `jobs`（`kind` 区分转写/分人/校对/重分人，`model`,`stage`,`attempt`）+ `checkpoints`；阶段顺序 1.6；`outbox` 发事件 |

注意：`segments` 行同时存原始与人工层，但**原始文本一经写入版本不可被覆盖**；任何层变更都走版本＋`edits` 记录并可回退。会话索引 `docs.active` 唯一；同一 `(meeting,model)` 至多一个活动稿；`ordinal` 唯一且不重排。`samples.protected_vector` 建议存 f32le 原始 512 维（2048 B）+ 头/长度校验；如需静态加密，用 DPAPI/用户密钥包装，仍保留 `consent_at` 与撤销路径。

### 6.3 模块划分与 FFI

- `crates/speech`：
  - `asr`：PCM 读取/重采样、VAD、切分、sherpa-onnx `OfflineRecognizer` + `OfflinePunctuation`；可先在 worker 进程内实现，再按需要抽 FFI。
  - `diarization`：sherpa-onnx `OfflineSpeakerDiarization`（pyannote segmentation + embedding + FastClustering）+ 2.2 的短会长会复核与 2.3 的 App 层归属；输出 `Vec<Turn>`。
  - `embedding`：sherpa-onnx `SpeakerEmbeddingExtractor`，批量 clips；输入校验/门限与 2.6 对齐；输出 512 维 f32。
  - `voiceprint`：注册、匹配、verifiedSamples、label、证据校验、ResponsibilityVoice。
  - `glossary`：条目校验、规则构建、Markdown/JSON 解析、merge、alias learning、MCP stage。
  - `monetary`：数字解析；`replacement`：查找替换/撤销。
- Worker：建议保留独立可执行（如 `shengji-speech-worker`，或 App 自带子命令），参数与 Mac 对齐；好处是模型崩溃/取消可整进程回收，不拖垮 Tauri 主进程。若走 FFI 同进程，必须把推理放专用线程池并保证取消可打断（sherpa C API 的长调用只能在安全点检查取消；分人/ASR 拆块可缩短不可取消窗口）。
- Rust 绑定：`sherpa-onnx` Windows 构建产物（x64 CPU，动态或静态）目前未随 Mac 包提供，需在 Windows 构建链中固定版本（Mac 为 1.13.8）、许可与哈希；C API 头文件在 `vendor/sherpa-onnx-1.13.8/include/c-api.h`。不要从 Mac 拷贝 dylib。
- 线程/资源：ASR 4 线程、标点 1、VAD 1、embedding 2、分人按库默认；同一时间只跑一个重推理任务，转写与分人互不阻塞 UI；对长音频（75/120 分钟）用流式读、分块/重叠处理，限制峰值内存。分人不要像 Mac 那样把整轨 48k 全部读进 `Data`（2 小时约 691 MB/轨）再转 float；改为按块读或内存映射并保留偏移，避免同时放大两轨。
- 错误/取消：统一 `Fault` 码（`MODEL_MISSING/HASH_MISMATCH/NO_SPEECH/UNSUPPORTED_MEDIA/WORKER_DIED/CANCELLED/COMMITTING/NO_CONSENT/STALE_REVISION` 等）；worker 退出码/最后一行 stderr 映射为用户文案；提交门后禁止取消；临时目录按 job 隔离并清理；不把 PCM、向量、逐字稿写日志。
- 事件：`speaker.changed`、`transcript.changed`、`voice.changed`、`voice.progress`、`glossary.changed`、`glossary.pending`、`job.changed`，只带 ID/版本/计数，不携带文本或向量；提交后发。

### 6.4 端口对应（本规格范围）

| 端口/命令 | Mac 对应 | 关键语义 |
|---|---|---|
| `text.preview` / `text.apply` / `text.undo` | `TranscriptReplacement` / `applyReplacement` / `undoReplacement` | 5.2；token/revision 绑定，数量不符拒绝 |
| `text.proof` | `refreshGlossary` / MCP `proofread_meeting_transcript` | 只重算标注层；Qwen 含金额；异步 Job |
| `text.review` | `confirmTranscriptTerm` + 单段替换（金额） | 5.3；术语全场生效，金额走单段替换 |
| `speaker.save/assign/merge/remove` | `renameSpeaker/assignSpeaker/mergeSpeaker/removeUnusedSpeaker` | 写 `speakerOverride`/`confirmedByUser`；改名/改派不改文本；合并需按 SPK-05 保留来源映射（Mac 现状只重写 speakerID 并删来源，Windows 需补可审计映射）；空说话人才可删 |
| `speaker.reidentify` | `reidentifySpeakers` | 2.4；不重写文本/人工层；失败保留旧稿 |
| `voice.bind/review/learn/enroll/forget/list` | `rememberVoice`/`confirmVoiceMatch`/`dismissVoiceMatch`/`SpeakerReview`/`SelfVoiceEnrollment`/`forgetVoice` | 2.5–2.8；`consentId` 必填约束按 2.8 |
| `glossary.category/save/stage/review/learn/list` | `GlossaryLibrary`/`UIMeetingLibrary`/`GlossaryMCP` | 第 3 节；批次三态 |
| `transcript.history/restore` | `restorePrevious` / `hasPrevious` | `previous` 快照与版本链 |
| `consent.issue` | 弹窗告知（Mac 不落库） | 【Win】落 `consents`；签发需主体/用途/范围 |
| MCP | `--glossary-mcp` + 主 MCP 工具 | 3.5、5.2、5.3；`confirm`/`confirm_external` 语义分开；只读连接不可写 |

### 6.5 阈值与校准配置

建议把分人和声纹阈值放入版本化配置（`speech-calibration.json` 或 `settings` 的 JSON），字段至少：`model.segmentation_sha256`、`model.embedding_sha256`、`embedding_dim`、`frame_rate=48000`、`match.*`（0.66/0.60/0.06）、`verify.*`（0.68/0.76）、`auto.*`（0.83/0.76/0.13）、`track_penalty=0.05`、`assignment.*`（0.50/0.18/1.5/0.26）、`min_segment_seconds=2.55`、`overlap_guard=0.18`、`clips.max_per_track=3`、`clips.max_length=5`、`clips.trim=0.15`、`enrollment.seconds=15`、`enrollment.consistency=0.68`。首次发布默认 `auto_name=false`（只出 suggested 候选），直到完成校准并人工签字（见 6.6）。阈值文件/版本随库或安装包发布，变更记录到 `settings`；不同模型版本不得共用一套阈值。

### 6.6 校准与验收门槛【校准】

1. 数据：用户明确同意的同人/异人标注会议，至少两类设备（内置麦克风、蓝牙/耳麦、远场）、含重叠与双轨回声样本；按会议划分校准集和盲测集（同一场不得跨集），另留“从未参与调参”的盲测。
2. 报告：候选档与自动档分别报告同人命中/误接受、异人误匹配、EER、按轨/远近场分组；样本不足单列，不用总准确率掩盖。必须给出样本数、阈值、模型哈希、日期、硬件与软件版本；结果写进验收证据，不拿 Mac 数值充当 Windows 结果。
3. 自动档建议门槛（产品可调）：盲测异人误匹配率 ≤1%，同人自动覆盖可接受；未达门槛就只显示候选（`suggested`），不得自动写姓名。候选阈值可放宽以保留召回，但必须人工确认。
4. 任何模型、特征、重采样、聚类或 `embedding.onnx` 哈希变化 → 重跑校准、更新阈值版本、旧档案要求重新录入；旧向量不迁移、不混用。

### 6.7 已知差异与缺口（Windows 交付需记录）

- Mac 分人用 FluidAudio CoreML；Windows 用 ONNX（pyannote-3.0 + ERes2Net 512），`segmentation.onnx` 在 Mac 包里未被打分人 worker 使用，但哈希与许可已随包（`vendor/ASRLicenses/Pyannote-Segmentation.txt` MIT、`3D-Speaker.txt` Apache-2.0）；需保留归属并核实 Windows 再分发。
- FireRed 增量约 1.23 GB，不随轻量包；缺它只能 SenseVoice，不能静默云端。
- 金额校正 Mac 仅 Qwen 路径；离线稿是否启用需产品明确。
- 文件导入 Mac 无预览/无效行明细；TERM-03 要求预览与无效行统计，Windows 需补或记录偏差。
- 撤销替换 Mac 会覆盖替换后的后续手改；TXT-15 要求冲突处理，Windows 需补。
- 金额待确认 Mac 无“保留原文”动作；`text.review(reject)` 需定义持久忽略标记。
- `text.proof` 在 Windows 是异步 Job，Mac 是同步；MCP `proofread_meeting_transcript` 只做术语不做金额。
- 当前没有任何 Windows 真机 ASR/分人/声纹实跑结果；本规格中“模型已核实”仅指文件哈希、ONNX 输入输出与元数据（用本地解析核实），不等于精度或 Windows 运行验证。

## 7. 测试清单

测试命名建议 `tests/{contract,fixture,ui,windows}`；fixture 用 `D:\shengji-win\fixtures`（或 `15-fixtures` 的等价副本）。真实引擎测试必须记录模型哈希、命令、原始输出与人工核对结论；不要把固定输出适配器冒充通过。

### 7.1 离线 ASR

| 用例 | 预期 |
|---|---|
| `review.wav` 单文件导入 + SenseVoice/FireRed | 时长 28.0 s，单轨 `microphone`；约 8 个语音段，起止允许 ±1.0 s 与标点差异；文本去标点后核对“先看一下音箱的三款配色 / 中间这款，看着更柔和 / 外壳就用这款暖白色 / 夜间模式下，指示灯亮度降低一半 / 这批样机，许宁负责，周五寄出 / 好，我先确认一下地址 / 好，外壳就定暖白色 / 大家一致同意，夜间亮度降低一半”；姓名同音、百分比、周五、寄出与到货另按人工金标核对；缺段/并为一段要定位到 VAD/切分而非归咎标点 |
| 双轨 Mac-Example（`microphone.pcm`/`meeting.pcm`） | 两轨各 1,344,000 样本（28 s，s16le 48k）；产出 8 段与期望 speaker a/b 一致；`a` 在 meeting、`b` 在 microphone；不混轨 |
| 两轨 echo 夹具（`echo-mic.wav`/`echo-remote.wav`，测试夹具可作两轨送入） | 仅做**调用衔接**：两轨均进入 ASR；8 s 处两轨不同内容各自保留；12 s 处同内容只应隐藏一次（由递归回声模块判定）；若 ASR 未识别 8 s 插话，记上游失败，不判去重通过；不得用本规格重写回声阈值 |
| 缺模型/缺 worker/坏哈希 | 明确错误并保留旧稿；不静默切 Qwen |
| FireRed 未安装 | 选择 FireRed 时提示下载/切 SenseVoice；下载后校验通过才可用 |
| 无语音轨、静音轨、空轨 | `NO_SPEECH` 或空结果提示；已有旧稿保留；Qwen 空轨补检路径有日志 |
| 单段超 18 s 连续语音 | 被切为 ≤18 s 块且无缺口；接缝处不重复/不丢词；总时间覆盖正确 |
| 解码循环合成样本 | 触发拆分重试并输出非空；不产生 12 次重复词 |
| 标点模型失败 | 回退原文，不崩、不产生空段 |
| 取消 | 分人/ASR 阶段取消可停 worker 并清理；提交阶段取消返回 `COMMITTING`；取消后旧稿未变、旧任务不复活 |
| 重转写空结果 | 报错且旧稿保留，`previous` 不变 |
| 重转写有结果 | `previous` 可恢复；手改/确认层按 1.6、5.5 处理；ordinal 与 `(start,track)` 稳定 |
| 120 分钟/长音频 | 内存有界、无 32 位溢出；输出顺序稳定；断点/取消可恢复 |

### 7.2 分人与声纹

- 夹具 28 s：两说话人归属与 2.3 门槛边界（覆盖 50%、领先 18%、次佳 `max(1.5, 26%)`）各造合成 turn/segment 单测；覆盖 ≤49% 或领先 ≤17% 或次佳 ≥ `max(1.5 s, 26%)` → `nil`。
- 短会：单/双人 20–180 s，验证“1 人重聚成 2 人”的门槛（独立段 ≥3、每段 ≥1.5 s、总 ≥8 s、档案余弦 <0.50）；不满足保留 1 人。>180 s 验证 150 s 前段强声音复核的 15 s/3 段/0.50/领跑 3 s 条件；失败保留原聚类。
- 失败：分人 worker 退出非 0、缺轨、无语音、turn 为空 → 分别空/报错；离线转写仍保留文本且 speaker 为空。重分人无 turns → 保留原稿。
- 人工层：预置 `speakerOverride`、已确认姓名、未确认自动名、echoRestored；重分人后已确认/人工改派不变，未确认可重算；`manualText`、`raw`、`ordinal` 不变；重名/合并/改名后 `isConfirmedName` 符合 2.4；删除空说话人；有空段者不可删。
- 声纹注册：15 s 合成声音 → 3 段样本、去重、`isVerified=false`；两段一致性 0.68 边界（0.67 拒绝、0.68 通过）；仅 1 段/不足 14.5 s/静音/低 RMS → 拒绝且给出原因；样本不足不建立假通过。
- 匹配：`suggested` 边界例（`ref=[1,0]`，`query=[0.74,0.67]` → 余弦≈0.74 → 候选，不自动）；平均 0.65/最低 0.59/领先 0.05 拒绝；自动需双查询样本一致（≥0.68）且两个独立会议受信（每场平均 ≥0.83、最低 ≥0.76、领先 ≥0.13）；同一会议样本排除；跨轨扣 0.05 的翻转用例；两个相似档案并列 → 无匹配；占用名/同档案多人 → 丢弃；自动名不置 `confirmedByUser`；`VoiceprintChecks` 的“同合成声音只有一场证据 → suggested”与“陌生声音无候选”行为复现；档案只读不被匹配修改。
- 跨会验证：第一场确认入档后 `isVerified=false`；第二场确认候选后同一档案补样、`isVerified=true`；`verifiedSamples` 直配/交叉配 0.76 边界；清空/改名/改归属后旧样本失效、档案失去验证；删除会议后证据撤销；`isVerified` 展示正确。
- 来源与拒绝：普通改名不入库；自动匹配不入库；拒绝后同场不匹配且名字还原；声纹库重名冲突；`profileID` 变化报错；合并/确认范围（单段/整位）与 `SpeakerReview` 快照失效（期间改段/改说话人 → 拒绝）；隐藏回声在整位确认时保持隐藏。
- 本人录入：开始/进度/到 15 s 停/取消/忙/权限拒绝；名称 50 字边界；本人唯一；同名重复；补录；`start_self_voice_enrollment` 无 `confirm` 被拒；`get_self_voice_enrollment` 状态。
- 忘记：确认后档案消失、样本不参与匹配、历史姓名保留；撤销同意；`forget_voice_profile` 无 `confirm` 被拒；模型版本变化后旧档案不匹配、提示重新录入、备份保留。
- 责任归属临时查询：命中门槛 0.50/领先 0.20、中位数≥3 锚点、混人 `changes=true`、无持久化、不改边界。
- 性能：两小时双轨分人/声纹不被一次性 1.5 GB 以上放大内存卡死；CPU 占用与耗时记录在案。

### 7.3 术语库

- 分类：建满 6 个后第 7 个拒绝；空/13 字/换行拒绝；` 隔离类别一 ` 与已有重名拒绝；内置不可删；非空不可删；空自定分类可删；初始只有三个内置、条目为空。
- 条目：标准词 1/100/101、空、多行；变体/别称 1/100/101、超 100 项、与标准词相同、重复；说明 2000/2001；重复标准词拒绝；默认分类/策略；搜索跨分类命中标准词、说明、变体、别名（大小写不敏感）。
- 策略：`OpenDay/Open Day` 自动替换 2 处；`Studygroup→Study Group` 自动；`pm→PMP` 只提示不替换；`知识度平台→知识库平台` 可自动（conservative 特例）；`转轮工→转人工`、`co拍lot/co拍lo→Copilot`；未列特例的 conservative 只提示；`review` 恒不替换；`aliases` 恒 review；`confirmedAliases` 自动；`confirmedStandard` 命中不提示；同键多标准词只提示；ASCII 边界（`P to PX` 不动）；全半角 `Ｐ２Ｐ` 命中；原始 `text` 不变、`replacements` 计数准确；重复校对幂等。
- 别名学习：正向/反向句式、引号清理、多句；2 字/长度边界；含“？”与任一词→待确认；竞争别名/已占用别名→待确认；干净关系写入 `aliases`；写入后校对为 review；确认后写入 `confirmedAliases` 且后续自动。
- `confirmSpelling`：同词条保留 note/policy/aliases 仅补 confirmed；原词=标准词置 confirmedStandard；新标准词新建条目；重复确认幂等；`P to P` 全篇 + 跨轨 + 手改文本 + 撤销 + 后续场次行为（复现 `MeetingGlossaryChecks.checkConfirmedTerms` 的场景）。
- 文件导入：3.4 模板；JSON 全字段；纯文本按 Markdown 解析；标题分类；多标准词 “ / ”；`待确认/听不清` → review 且别名含标准词；`【…】`/`(ASR 变体补充)` 清理；ASR 说明字段；已确认别称列；分类列与 `分类` 值；无效行跳过；非 UTF-8、超大文件、坏 JSON、错误分类报错且不改库；重复导入新增 0；策略冲突合并为 review；note 不覆盖。无效 JSON 整批失败；Markdown 中坏行不拖累其他行、并在【Win】统计无效行数。
- 批次/MCP：解析 → stage 不入库；`proposals` 只认 UUID 文件名；坏批次忽略；1/1000/1001 条边界；`import_meeting_glossary` 返回 `batch_id/pending_review`；`list_glossary_imports`；三态（稍后/忽略/导入）与刷新；未初始化调用被拒；-32700/-32600/-32002/-32601；`--glossary-mcp` 不暴露写库；主 MCP 写工具需确认。
- `text.review`：同段多处/跨轨确认；手改文本被覆盖/保留行为；金额单段替换；待确认计数减少与过滤；重复确认幂等；`术语入库但逐字稿保存失败` 的恢复文案。

### 7.4 金额与数字

按 4 节样例逐条断言；另测：`0元`/`3000元` 不计 replacements；`90.00元` 不计；`12.5元` 原样；`1.5万元`、`12万元`、`3亿元`；`三千万元→30000000元`；`百分之百` 待确认；`百分之零→0%`；`百分之两百→200%`；`人民币三千元→人民币3000元`；`美金三千元→美金3000元`（记录现状）；`美三千元` 不匹配；`3,00元`、`12万3千元`、`1.23456万元`、`百分之三点五零五` 只待确认；`300元整`、`3元5角` 原样；仅 Qwen 路径应用，离线稿不应用（按现有契约）；术语校正后再做金额的叠加与 `displayText` 优先级；`manualText` 存在时 `amountReviews` 过滤；无候选只出 `TermReview(original, [])`。

### 7.5 逐字稿校对、替换与待确认

- 查找替换：空检索不执行；`caseSensitive`/`wholeWords` 四组合；`search==replacement` 无操作；中文/英文/emoji/`👩‍💻`/UTF-16 代理对不串字、不截断（边缘用例 `Lee 👩‍💻：A款`、`USB接口`）；单段与全篇；删除；多命中计数；最多 30 条预览；旧 revision 提交拒绝；apply 后人工层写入 `manualText`，`raw` 不变；撤销恢复；二次撤销拒绝；手改冲突（TXT-15）按 6.7 定义。
- `text.proof`：刷新词库后重算；`displayText` 更新、`raw` 不变、`manualText` 保留；Qwen 金额同时更新；离线稿不更新金额；重算期间并发写被拒（`BUSY`/`STALE_REVISION`）；归档/AI 使用 `textForOutput` 且带待确认标记。
- 待确认计数：术语、金额、旧稿待核对、无归属、suggested 声纹五类；隐藏回声不计；确认/拒绝/改派后计数变化与筛选；空时焦点。
- 版本：重转写后旧标注不误套；`restorePrevious` 后各标注 revision 校验；`transcript.echo` 恢复不丢其他层。
- 验收 ID 对照：AT-JOB-03（真实离线转写 + 分人 + 术语）、AT-JOB-11/12（双轨去重与恢复，调用衔接）、AT-TXT-13..17、AT-SPK-01..12、AT-TERM-01..05；每条在 `progress/features.csv` 填测试路径与证据，未执行真实模型/真机时标 `IN_PROGRESS` 或 `BLOCKED`，不得标 PASS。
