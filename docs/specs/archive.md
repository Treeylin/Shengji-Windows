# 声迹归档 Markdown 协议（Windows）

基准：Mac 构建 66 的 `ObsidianSync.swift`、`GeneratedMeetingArchive.swift`、`MeetingTimeline.swift`、`UISettings.swift`、`RecorderApp.swift` 与样例 `fixtures/archive/新品设计评审.md`（原包 `15-fixtures/archive/`）。标注 **[Win]** 的条目是 Windows 必须补齐的行为；未标注条目按源码语义逐字节复现。冲突裁决：数据保护 > 源格式兼容 > 便利。

不变量：一会一篇；受管块外用户内容逐字节保留；受管块内任一字节变化都视为用户手改；重复同步不改变字节也不改 mtime；自动归档失败不得回滚逐字稿或纪要；不批量改写旧笔记；绝不删除外部归档。

## 1. 归档 Markdown 格式

### 1.1 布局与顺序

```text
[编码 BOM + 用户前言]                              ← 可选，逐字节保留
<!-- 双轨会议逐字稿开始 -->
<!-- sha256 <64 位小写十六进制> -->
<!-- 声迹会议 <MEETING_UUID> -->

# <标题 H1>

<YYYY年M月D日 HH:mm> · <来源> · <时长>

[## 会议纪要
                                    ← 有非空纪要时出现
[> <analysisNote>
                                    ← 纪要非 current 或来自旧逐字稿时出现
<纪要 Markdown 降级一行后的正文>
                                    ← 结尾恰有一个空行
]
## <校对后逐字稿|原声逐字稿>

<模型标签>

<发言行与事件块，按第 2 节交错>
<!-- 双轨会议逐字稿结束 -->
[用户后记]                                          ← 逐字节保留
                                                    ← 可选：前置恰一空行，仅旧文件无待办标记且有待办时追加
## 待办
<!-- 声迹待办：以下由你维护，重复同步不会改动 -->

- [ ] <任务>...
```

- 新文件：UTF-8 无 BOM、LF、以 `\n` 结尾；源实现 `Data.write(options: .withoutOverwriting)`。
- 更新仅替换 `<!-- 双轨会议逐字稿开始 -->` 到 `<!-- 双轨会议逐字稿结束 -->` 的区间（含两端标记）。区间外字节、BOM、编码、CRLF、用户后记原样保留；不改写其他文件。
- 首次创建时，`block` 后先加 `\n`；有待办再加一个空行与待办区。样例第 68 行结束标记后是第 69 行空行、第 70 行 `## 待办`。
- `## 待办` 在受管块之外、永不参与 checksum；重复同步只保留，不重建、不合并、不改勾选。

### 1.2 受管块、SHA-256 与会议 ID

四个固定标记（全部 ASCII 空格与全角中文，无行尾空格）：

```text
<!-- 双轨会议逐字稿开始 -->
<!-- 双轨会议逐字稿结束 -->
<!-- sha256 <64hex> -->
<!-- 声迹会议 <UUID> -->
```

- `UUID` 为规范大写 UUID（如 `05F3AD37-55B5-483B-ABD9-233DEE026541`）；记录中的 UUID 大小写不敏感，输出与路径统一大写。归档只接受 UUID 形式 ID，避免与 Mac 协议和附件目录冲突。
- 受管正文 `body`：`begin` 后第一个 EOL 之后、`end` 前最后一个 EOL 之前的全部字符；包含会议 ID 标记行、空行、H1、元数据、纪要、逐字稿/事件。若最后输出的事件块留下空行，该空行以 LF 计入 `body` 末尾。
- `sha256` = `SHA256(UTF8(body))` 的小写十六进制。不含 BOM、begin/end 标记、sha 行与分隔它们的 EOL；`body` 自身的末尾换行（末事件后的空行）计入哈希。样例：`body` 为 UTF-8 2460 字节，SHA-256 = `0c98d2aabebfa1015d452d64cd3491536636f9e30ca7ec566c3d66ed6acf1e40`。
- 写出的受管块严格为 `begin + EOL + sha 行 + EOL + body + EOL + end`，标记间无多余空行。Linux/Mac 用 LF；外部文件为 CRLF 时 `[Win]` 按文件 EOL 写 CRLF，但 checksum 始终按 LF 归一化后的 `body` 计算（见 1.6）。
- 已有文件的识别与校验必须同时满足：`begin` 与 `end` 各字面量恰出现 1 次；`begin` 在 `end` 前；sha 行格式合法；`SHA256(normalize_eol(body))` 等于 sha 行；`body` 第 1 行是 `<!-- 声迹会议 <本会议 UUID> -->`。仅旧格式迁移例外：文件由旧文件名/数据库映射认领且整个受管区不含任何 `<!-- 声迹会议 ` 字面量时，允许缺 ID 标记，下次同步补入。
- 任一字面标记出现在用户前言/后记中也会被计入出现次数；多余标记按“标记缺失”冲突处理（与源一致）。
- 样例校验：文件 2761 字节、无 BOM、LF、73 行正文加末尾 LF；全文件 SHA-256 `5284e28b8d1500ad0f01233aa07a8e95fbd0a7d2192abfb3dee53a0b924a4ffb`；附件 PNG SHA-256 `35428b24ba3974ff82c6a1aef8dde4d7fe503b11e60fcd846771c78cee8eaccf`。

### 1.3 转义、时间与固定标签

- 文件名/H1/发言/笔记使用 `markdown()`：换行（LF、CR、CRLF、VT、FF、NEL、LS、PS；CRLF 视为一个换行）→ 一个空格；以下字符前加 `\`：反斜杠、反引号、`*`、`_`、`{`、`}`、`[`、`]`、`<`、`>`、`!`、`|`、`#`。不转义 `- + ( ) . : ~` 等。标题、说话人名、发言文本、每条笔记段落分别转义；元数据、来源、轨名、模型标签、纪要正文、待办任务、时间字符串不转义。
- 时间 `ts(sec)`：取非负整数秒（向下取整；负数显示 0）。`< 3600` 输出 `MM:SS`，`>= 3600` 输出 `HH:MM:SS`。样例 28.0 → `00:28`，3700 → `01:01:40`，262 → `04:22`。比较插入位置时使用原始毫秒/秒，不用显示后的秒。
- 时长用 `floor(duration_ms / 1000)` 后套同一 `ts()`。
- 元数据行：`<日期> · <来源> · <时长>`，中点 U+00B7，两侧各一空格。`[Win]` 日期固定中文格式 `<YYYY>年<M>月<D>日 <HH>:<mm>`（无前导零月日、24 小时制、本地时区）；源实现随系统 locale，Windows 固定格式避免跨机字节差异。日期始终取 `meeting.startedAt`，不是同步时间。
- H1 用 `meeting.title` 原文转义；文件名用 trim 后净化标题。两者允许不同。
- 来源/轨/模型标签表：

| 值 | 输出 | 值 | 输出 |
|---|---|---|---|
| `source=room` | 现场 | `source=feishu` | 飞书 |
| `source=tencent` | 腾讯会议 | `source=imported` | 导入录音 |
| `track=microphone` | 内置麦克风 | `track=meeting` | 会议声音 |
| `source=imported` 时的任意轨 | 源录音 | `model=senseVoice` | SenseVoice · 离线多语种 |
| `model=fireRed` | FireRedASR2 · 普通话 | `model=qwen` | Qwen 3.1 · 百炼云端 |

- 说话人取当前文稿 `speakers` 中 `id` 对应名字；`speakerID` 为空或未知 → `待确认`。名字经 `markdown()`。

### 1.4 各区块精确格式

**会议纪要**（可选，位于元数据后）

- 生效 Markdown：`manualText` 存在（Some）时用 `manualText`，否则用 `markdown`；生效文本 trim 后为空则不输出本节。纪要历史与旧版本由应用保留，归档只写当前生效版本。
- 判空用 trim；渲染用原文。先输出 `## 会议纪要`、空行；若有 `analysisNote`，输出 `> <note>`、空行；再输出降级后的纪要行；最后追加一个空行。即使降级后为空仍保留标题与空行（源行为）。
- `analysisNote` 仅两种固定文案：对应文稿纪要存在但不是 current → `逐字稿、时间轴或纪要设置已更新，以下为上次生成的纪要。`；无对应文稿纪要、回退到最近一份其他文稿纪要 → `以下为此前使用另一份逐字稿生成的纪要。`。current 或无回退则无 note。
- 降级规则（逐行）：先删行尾空白 `\s+$`；把 `\s{2,}\[` 压成一个空格；行首为 `#` 时，若含 `时间轴资料` 则丢弃本行并跳过后续非标题行（下一个标题重新判断），否则在行首加一个 `#`；非标题行若未在跳过状态则原样保留。最后删除结果末尾的空行。只有行首列 0 的 `#` 才是标题。
- `时间轴资料` 是纪要模板自带的索引，归档自己列出截图/笔记/重点，故整节删除；手记补充、截图内容、待确认等是纪要多级标题（源样例降级后为 `###`），整体降一级保留。归档没有独立的“手记”或“截图、手记与重点”章节：时间轴手记是 `**笔记**` 事件块，纪要中的手记补充/截图内容随纪要保留。
- 源样例第 9–41 行即降级结果：`## 会议目标` → `### 会议目标`，`## 时间轴资料` 及其条目被丢弃，`### 负责人复核` 后接一个空行。

**逐字稿标题与模型**

- 标题：任一可见发言带 `glossaryCorrection` 或 `amountCorrection`（非 nil）→ `## 校对后逐字稿`；否则 `## 原声逐字稿`。仅 `manualText`、`possibleEcho`、hidden echo 不触发“校对后”。源判断集合是过滤 hidden echo 后的发言。
- 输出空行、`<model.title>`、空行，再进入发言/事件。样例第 43–46 行。
- 模型取本次所选文稿的模型；不得用纪要模型替代。

**发言行**

```text
- `<时间>` **<转义说话人>** · <轨标签>  <output>
```

`·` 两侧各一空格；轨标签与正文之间固定 **两个空格**；正文为 `textForOutput` 再经 `markdown()`。

`textForOutput` 与 UI/复制逐字稿同源：`display = manualText ?? amount 修正文 ?? glossary 修正文 ?? raw`；随后依次追加 ` 【术语待确认：original1、original2】`、` 【金额待确认：original1、original2】`、` 【旧稿人工修改待核对】`（仅 `priorEditsNeedReview && manualText == nil`）。术语待确认只保留在人工文本中仍可命中的项；金额同理。归档直接复用领域层同一函数，避免两套格式。

可见性：Windows 用 `display_segments.hidden` 等价条件（`duplicate=1 AND restored=0 AND needs_review=0 AND manual_text IS NULL AND speaker_override=0`）；源公式为 `echoDuplicate == true && manualText == nil && speakerOverride != true`。`possibleEcho` 不隐藏。按文稿原始顺序（Windows：`ordinal` 升序）输出可见句，不重新按时间排序。无可见句但有事件时仍输出事件（见第 2 节）。

**事件块**

| 类型 | 精确内容 |
|---|---|
| 截图 | ``> `<ts>` **截图**``<br>``>``<br>``> ![截图 <ts>](./声迹附件/<MEETING_UUID>/<ENTRY_UUID>.png)`` |
| 笔记 | ``> `<ts>` **笔记**``<br>``>``<br>每段一行：`> ` + `markdown(段)` + 两个行尾空格（含最后一行） |
| 重点 | ``> `<ts>` **⭐ 重点**``（单行，无 `>` 续行） |

- 笔记按换行分段，保留空段；空段输出 `>   `（`>` + 空格 + 两个行尾空格）。CRLF 先归一化为一个换行。样例第 57–59 行，第 59 行尾有两个空格。
- 事件块前若上一行非空则补空行；块后补一个空行。因此相邻发言与事件之间、相邻事件之间恰有一个空行。
- 路径用正斜杠与 `./` 前缀；目录名为中文 `声迹附件`；文件名使用 entry 的 UUID，不是附件表 ID（源模型一截图事件对应一个附件）。多附件扩展见 2.3。

**待办**

```text
## 待办
<!-- 声迹待办：以下由你维护，重复同步不会改动 -->

- [ ] 寄出，负责人：许宁，截止：周五 [00:12 T5]
```

- 仅新建文件、或已有文件不含待办标记且本次纪要有任务时追加；追加到文件最末，前面恰留一个空行。已有标记则原样保留，不重建、不合并、不改写。
- 新文件生成时即使没有任务也不写 `## 待办`。
- 从生效纪要 Markdown 的“行动项/待办”标题解析，逐行 `trim` 后：
  1. 行以 `#` 开头：`inActions = !含"我的待办" && (含"行动项" || 含"待办")`，处理下一行；标题不输出到待办区。
  2. 仅 `inActions` 时收集 `- ` 或 `* ` 开头的行；取去掉前两个字符并 trim 的正文。
  3. 丢弃空串、以 `[ ]` 开头、以 `无` 开头的项。
  4. 若该项以 `负责人` 或 `截止` 开头，且结果最后一项也以 `负责人` 或 `截止` 开头，则合并为 `最后一项 + "，" + 该项`；否则追加。
- 新文件任务恒为 `- [ ] `，不带编号；不转义。勾选以文件为唯一真相：同步不得用数据库 `checked` 重写任务区；`Task.checked` 仅为读归档解析回的只读镜像，v1 不提供应用内写勾选端口。

### 1.5 样例逐行对照

| 样例行 | 内容 | 规则 |
|---|---|---|
| 1–3 | begin / sha256 / 会议 ID | 1.2 |
| 5 | `# 新品设计评审` | H1 |
| 7 | `2026年12月15日 10:14 · 飞书 · 00:28` | 1.3（feishu，28 秒） |
| 9–41 | 会议纪要（含手记补充、截图内容、负责人复核） | 1.4 降级；第 38 行为截图内容，第 41 行负责人复核 |
| 43–46 | 原声逐字稿标题、模型行 | 无 glossary/amount 修正 |
| 47–49 | 前三句发言 | 发言行，两个空格 |
| 50–53 | 00:05 截图块 | 第 3 行相对链接；对应 entry `2FADA4FD-...` |
| 55–59 | 00:08 发言与笔记块 | 第 59 行为 `> 夜间亮度降低 50%` + 两个空格 |
| 61–64 | 00:12 发言与重点块 | 重点块单行 |
| 65–67 | 00:15/18/21 发言 | 结尾无空行 |
| 68 | 结束标记 | 1.2 |
| 69–73 | 空行 + 待办区 | 解析自纪要行动项（样例降级后为 `### 行动项`）；`[00:12 T5]` 原样保留 |

金标复算：以样例对应的 `meeting.json`、`transcript-senseVoice.json`、`analysis-senseVoice.json`、三个 `Timeline/<entry>/entry.json` 为输入，按本节算法生成的受管块与待办区必须与 `fixtures/archive/新品设计评审.md` **逐字节相等**（2761 字节）。不得用旧 Markdown 作为生成输入。

### 1.6 读取、编码、CRLF 与校验伪代码

```text
parse_note(raw_bytes, meeting_id, legacy_allowed=false) -> Parsed | ArchiveError:
  enc, bom = sniff_bom(raw)       # UTF-8(无/有 BOM)、UTF-16LE/BE 带 BOM
  if !supported(enc) or decode fails: conflict(ENCODING)
  text = decode(raw without BOM)
  if count(text, BEGIN) != 1 or count(text, END) != 1: conflict(MARKER_MISSING)
  if pos(BEGIN) >= pos(END): conflict(MARKER_MISSING)
  inner = text[after(BEGIN) .. before(END)]
  require inner 以 EOL 开头、以 EOL 结尾       # begin + EOL + sha + EOL + body + EOL + end
  rest = strip_one_eol(inner)                  # 去掉首尾各恰好一个 EOL
  sha_line, sep, body = split_once(rest, EOL)  # body 保留内部与末尾 EOL
  require sep 存在 and sha_line == "<!-- sha256 <64hex> -->"
  require lower(sha_line.hex) == SHA256(UTF8(normalize_eol(body, LF)))
  if !legacy_allowed: require first_line(normalize_eol(body, LF)) == "<!-- 声迹会议 " + upper(meeting_id) + " -->"
  return {body, sha, encoding, bom, eol=detect(raw), prefix, suffix}
```

- 标记按字面量计数；出现 0 次、2 次以上、`end` 在 `begin` 前、sha 行/空行结构不符，均按冲突停写并保留原文件。
- `[Win]` 支持 UTF-8（可选 BOM）与带 BOM 的 UTF-16LE/BE；其他编码/非法字节序列视为冲突，提示转换为 UTF-8，不写入。保留 BOM、原编码与所有区间外字节；不在区间外做 Unicode 规范化。
- `[Win]` 文件已含 CRLF 时，新受管块也用 CRLF；新文件用 LF。校验时把 `body` 的 CRLF 归一化为 LF 再求 SHA-256，故同一逻辑内容 LF/CRLF 两种存储都验证通过；写回时保持该文件的 EOL 习惯。若文件混用 EOL，存在任一 CRLF 视为 CRLF。
- 源样例无 BOM、LF；`body` 按 LF 原样哈希即可。

## 2. 事件与逐字稿交错

### 2.1 排序与插入

- `[Win]` 事件读取全部有效时间轴条目（`kind` 仅 `screenshot|note|highlight`），按 `(timeMs 升序, ord 升序, id 大写升序)` 排序（09-data 的 `event_order`）；`timeMs` 用整数毫秒，不用显示秒。源 `ObsidianSync` 无 `ord`，按 `(seconds, id.uuidString)` 排序；迁移 Mac 条目时把同一 `timeMs` 的 `ord` 按源 UUID 顺序赋 0,1,2…，即得到源顺序，原生 Windows 的 `ord` 为创建/展示顺序。同一时间多个事件按此键稳定输出。
- 变量 `next` 指向下一个未输出事件；对每个可见句段 `row`，先循环输出所有 `event.timeMs < row.startMs` 的事件，再输出该句段；全部句段后，输出所有剩余事件（`+∞`）。
- 判据是 **严格小于**，不是 `<=`。事件与某句同起点时不插在该句前；界面回放可把同起点事件排在前，归档不得照搬（见 echo 规格）。
- 事件时间可为 0，可在首句之前；负时间、非有限时间、损坏条目或缺失附件在渲染前报错，不写半成品。
- 事件属于会议而非某句，不因 hidden echo 被丢弃；hidden echo 只是不输出句段，不影响事件时间顺序。

```text
events = sort(entries, by (time_ms, ord, upper(uuid)))
i = 0
for row in visible_segments_in_original_order:
    emit_events_while events[i].time_ms < row.start_ms
    emit_speech(row)
emit_events_while i < len(events)          # 末句后的剩余事件
```

### 2.2 交错样例

设可见发言起点为 5s、12s：

| 事件时间 | 输出位置 |
|---|---|
| 0.5 | 首句前（在模型标签后的空行之后） |
| 4.999 | 5s 发言前 |
| 5.000 | 5s 发言后、下一事件/下一句前（同起点发言在前） |
| 5.001 | 5s 发言后 |
| 11.999 | 12s 发言前 |
| 12.000 | 12s 发言后 |
| 13.000 | 末句后（进入剩余事件区） |
| 无事件 | 不输出空行；正文最后一行为最后一句发言 |

- 若两句发言同为 5.000，事件 5.000 排在两句之后（因为 `5.000 < 5.000` 不成立，且它会在下一句起点 >5 时或末尾输出）。
- 若最后输出的是事件，`body` 以事件块后的空行结束（即 `body` 末尾有一个 `\n`，结束标记前有一个空行）。若最后是发言，`body` 无末尾换行。这是 SHA 输入的一部分。
- 模型标签后已有一个空行；首条事件在 `lines.last == ""` 时不重复添加空行。

### 2.3 一条事件多附件（扩展）

源模型（构建 66）一条截图事件恰有一个 `screenshot.png`，因此样例和正常 Windows 数据必须保持 1:1。若未来/导入数据使同一截图事件关联多个附件，`[Win]` 规则如下，且不得吞掉附件：

- 附件顺序：`entries.attachment_id` 为主附件（第 1 张），其余关联记录按 `(ord, attachmentId)` 升序追加。
- 路径：第 1 张仍为 `声迹附件/<MEETING_UUID>/<ENTRY_UUID>.png`；第 n≥2 张为 `声迹附件/<MEETING_UUID>/<ENTRY_UUID>-<n>.png`。
- 仍在同一个截图块内：标题一行、`>` 空行、每张图一行 `> ![截图 <ts>](<相对路径>)`，多张图之间各插入一行 `>`；不拆成多个事件块。
- 所有附件先校验/暂存，全部成功才算事件成功；任一缺失或不一致按冲突/失败处理，不写半成品。
- 笔记的多行（`> ...  `）和多个同时间事件（各自标题块）是不同情况，不套用本扩展。

### 2.4 发言文本与事件文本的边界

- 发言正文里的换行经 `markdown()` 变为空格；不得在发言块中插入真实换行。
- 笔记正文按 1.4 输出独立 `>` 行；笔记不会与发言合并为一行。
- 事件标题块的 `**截图**`/`**笔记**`/`**⭐ 重点**` 是固定标签，不参与 `textForOutput` 计算。

## 3. 识别、增量更新、冲突、附件与命名

### 3.1 识别同一篇（会议 ID 优先）

- 归档目录扫描只取**顶层** `.md` 常规文件（大小写不敏感扩展名），不递归子目录；扫描时忽略其他扩展名，临时文件不得以 `.md` 结尾。`声迹附件` 下不扫描笔记。
- 同一会议的候选文件来源：
  1. 数据库 `archives` 映射指向的当前目录内文件（即使其标记被删，也必须进入候选并最终报“标记缺失”，不得静默另建）。
  2. 文件中出现 `<!-- 声迹会议 <本会议 UUID> -->` 字面量（文件任意位置，支持用户前言/手动改名）。
  3. 旧格式文件名 `会议 <旧标题> <UUID>.md`（以 `会议 ` 开头、以 ` <UUID>.md` 结尾）。
- 仅按文件名认领是非法的：同名的其他文件、手写文档、其他会议笔记不是本会议候选；目标重名时用后缀避让（3.5）。数据库映射 + 内嵌 ID 防止“别人的同名笔记被覆盖”。
- 候选去重后若多于 1 个：冲突 `找到多篇同一会议的归档笔记，请先确认要保留哪一篇。`；不解歧义、不写入、不选最新。
- 本会议候选必须是常规文件且不是 symlink/reparse point：旧格式命名不满足 → `旧归档不是普通文件，请检查归档目录。`；其他候选/附件目标非普通文件 → 冲突 `归档位置已有同名的非普通文件。`。新笔记同名路径（文件、目录、链接）不复用，按 3.5 顺延后缀；写入时被抢占按并发冲突/失败处理。
- 同名文件若无本会议 ID、未映射、非旧格式：不认领、不读取校验、不报冲突，作为他人文件避让；绝不可覆盖。
- `[Win]` 读取定位（`open archive`/`has archive` 类调用）必须只读：不创建目录、不写附件、不修改任何笔记，也不因读取重建映射；定位结果必须是唯一候选。读写统一走 3.2 校验。
- 已归档会议改名后，旧文件名不再是查找依据，仍按 ID 找到同一篇（3.6）。旧 Mac 扩展属性 `com.shengji.meeting-id` 不读取、不依赖；迁移文件靠内嵌 ID、旧文件名和导入后的数据库映射识别。

### 3.2 更新流程（先校验、后暂存、最后提交）

```text
lock_meeting(meeting_id); lock_folder(folder)         # 名字分配/改名也串行化
resolve_meeting, active_doc, minutes, entries         # 只读一致快照
source = find_unique_note(folder, meeting_id)         # 3.1；duplicate -> conflict
snapshot = if source: parse_note(read(source), legacy_allowed=from_legacy_name_or_mapping) else None  # 1.6
  # 校验失败：conflict(reason)，原文件原样保留，立即返回
target = choose_name(meeting, source)                 # 3.5，source 可沿用原名
plan = render(meeting, doc, minutes, entries, target) # 生成 body/sha/块/附件清单
for each screenshot in plan.attachments:
    validate source attachment + target dirs + existing target bytes
    stage missing bytes to temp (same volume)          # 暂不发布
resnapshot = read(source) if source else None
if hash(resnapshot) != hash(snapshot): conflict(CONCURRENT)
if target 不等于 source 且 target 被他人占用: 重新 choose_name 或失败
publish staged attachments (no overwrite; 同字节复用；异字节冲突)
commit note:
  if source and updated == existing:
    if moved: 备份 -> 无覆盖改名 source→target（不写内容、不改字节）
    else: 不写文件、不改 mtime
  elif moved: 备份旧文件 -> 写目标临时文件 -> 无覆盖改名 source→target -> 原子替换内容
  else: 写目标同目录临时文件 -> 复核 source 未变 -> 原子替换
  失败时回滚改名/删除新临时文件；原文件保持可恢复
verify 新文件哈希与 block/ID/checksum；更新 archives 映射与状态; emit archive.changed
```

必须遵守：

- **先读后写**：读取旧文件字节（或等价完整快照）与 SHA；只替换受管区间。两次同步之间，区间外内容（用户前言/后记）变化不冲突，重写时原样带回；同一次同步读取后发生的变化按并发冲突处理。
- **复核**：写前再读一次源文件并与初始快照比较；不同（用户/外部编辑器并发修改，包括改名期间）→ 冲突 `归档笔记刚刚被修改，原文件已保留。请重新同步。`；改名场景 → `归档笔记在改名时被修改，请重新同步。`；回滚改名。发布附件前发现的冲突不得留下新附件；已暂存临时文件必须清理。
- **写入原子性**：临时文件先写同目录、flush/落盘、验证；用原子替换（`[Win]` `ReplaceFileW` 或等价）替换。新文件用无覆盖创建/无覆盖移动；目标被抢占则重选后缀。IO 失败删除临时文件，原文件与旧映射保留。附件发布后若笔记写入失败，新附件保留供重试复用；不删除既有附件。
- **幂等**：受管区与待办区计算后与旧文件相同则跳过写（保留 mtime；仅文件名变化时仍只做移动，不重写内容）；不追加同步时间；不改附件；重复运行字节一致。重试换目标时也必须重新校验。
- **旧待办**：旧文件有标记 → 待办区原样；旧文件无标记且任务非空 → 在文件末尾追加一次；之后永不合并/覆盖。
- **锁**：每次归档持有会议级锁（跨自动/手动/MCP/多进程）；文件名分配与改名另持目录级锁；锁失败 → `无法锁定会议归档。`。锁文件放应用数据/命名互斥量，不放进用户 vault。
- **目录并发**：任务开始后若 `archiveDir` 被更改/清除或授权失效，提交前复核当前目录仍等于任务目录且可访问；不符则停写并返回 `failed`（`归档文件夹不可访问，请重新选择文件夹。`），不向旧目录提交，不删除已发布附件。
- **事务与失败**：文件操作不在数据库长事务内；准备 `journal` 记录（目标、旧哈希、新哈希、备份、附件），文件成功后短事务更新 `archives`/状态并提交事件；崩溃后按 journal 验证文件哈希并续完，未提交不标记成功。归档失败不回滚已提交的逐字稿/纪要/时间轴。
- **备份**：改名触发文件名变化时，先把旧文件字节保存在应用恢复区（按 meetingId 与时间戳），成功后保留可回退副本并在 UI 提示旧链接风险；失败恢复旧路径。正常同路径更新以临时文件+原子替换保证旧内容在成功前不丢。

### 3.3 冲突、失败与文案

以下 `reason` 为面向用户的原因文本（可带“查看差异/重试/打开归档”动作）；状态按第 4 节。`[Win]` 为 Windows 补充。目录不可写属 `failed` 而非 `conflict`，不生成候选/diff；只有内容可判定冲突时才生成候选与差异预览。

| 场景 | status | reason / 行为 |
|---|---|---|
| 用户改受管区（checksum 不符） | conflict | `归档笔记的自动更新区域已被手动修改，原文件已保留。` 生成候选与 diff，停写 |
| 标记缺失、重复、不成对、结构不符 | conflict | `Obsidian 中已有同名笔记且同步标记缺失，原文件已保留` |
| 受管区会议 ID 不匹配 | conflict | `归档中的会议编号不匹配，原文件已保留。` |
| 多篇同会议 ID 候选 | conflict | `找到多篇同一会议的归档笔记，请先确认要保留哪一篇。` |
| 改名/并发外部修改 | conflict | `归档笔记刚刚被修改，原文件已保留。请重新同步。` / `归档笔记在改名时被修改，请重新同步。` |
| 本会议旧文件、映射文件或附件目标非普通文件 | conflict | `旧归档不是普通文件，请检查归档目录。` / `归档位置已有同名的非普通文件。` |
| 附件目标已存在且字节不同 | conflict | `归档中已有同名截图且内容不同，原图已保留。请检查声迹附件目录。` |
| 附件目录是文件/reparse point/写入不安全 | conflict | `无法安全写入截图，请检查声迹附件目录。` |
| 截图缺失（时间轴校验或渲染时） | failed | `找不到时间轴中的截图` / `没有找到 <ts> 的截图，请检查会议附件。` |
| 编码非法或不受支持 `[Win]` | conflict | `归档笔记不是可保留的文本编码，原文件已保留。`（UTF-8/UTF-16 外） |
| 没有可用逐字稿（不存在或原始 `segments` 为空） | failed | `没有可归档的逐字稿。`（直接 sync 守卫为 `没有可同步的逐字稿`）；自动触发无稿时不写、不计失败 |
| 未配置目录 / 目录消失或不可访问 `[Win]` | failed | `请先选择归档文件夹。` / `归档文件夹不可访问，请重新选择文件夹。` |
| 目录不可写（设定时）`[Win]` | failed | `归档文件夹不可写，已保留原位置。`；保留旧目录、不切换 |
| 写入 IO 失败 `[Win]` | failed | `无法写入归档笔记，原文件已保留。`；可重试 |
| 等待锁失败 | failed | `无法锁定会议归档。` |
| 时间轴数据损坏 | failed | `时间轴记录损坏` / `找不到时间轴中的文字笔记` |
| 同名其他文件/目录、无本会议标记 | 非冲突 | 不作为候选；目标名顺延 `（2）`、`（3）`…；绝不覆盖 |

- 用户改受管区、并发、重复 ID、无旧标记、目录不可写、附件冲突都必须先停写并保留原文件；候选/差异只写应用临时区，不写 vault。用户恢复原文件或解决冲突后，下次同步重新校验并成功；`conflict`/`failed` 状态保留到下一次成功或下一次尝试。
- 提示前缀按源：手动触发失败 `Obsidian 同步失败。<reason>`；自动失败显示 `归档未更新。<reason>`；成功 `已归档「<文件名>」 · 逐字稿[、纪要][、N 条截图、手记与重点]`（N 为本次时间轴条目总数）。冲突 UI 可加“查看差异/打开归档/重新同步”；目录错误指向“更改归档文件夹”。

### 3.4 附件与链接

- 目录结构：`<归档目录>/声迹附件/<MEETING_UUID>/<ENTRY_UUID>.png`。目录按需创建，逐级检查确实是目录且不是 symlink/reparse point；拒绝路径穿越、相对 `..` 和指向目录外的重解析点。
- Markdown 链接固定 `![截图 <ts>](./声迹附件/<MEETING_UUID>/<ENTRY_UUID>.png)`：正斜杠、`./`、中文目录名、UUID 文件名，不做 URL 编码。样例第 53 行。
- 复制规则：源截图必须是常规文件；目标同名存在时校验为常规文件并比较完整字节（或 size+SHA-256）。相同 → 复用不写；不同 → 冲突，保留原图；不存在 → 复制原始字节（不得重编码/二次压缩）。
- 任何同步/改名/删除事件/删除会议都不删除 `声迹附件` 中的图片；同步中不做无引用清理。外部归档与附件永不随会议移入废纸篓或卸载而删除。
- 多附件扩展见 2.3；非截图事件不产生附件链接。

### 3.5 文件名规则

`noteName(meeting, number)` 生成 `<净化标题><suffix>`；1、4、6 沿用源算法，2、3、5、7、8 为 `[Win]` 补充：

1. 标题先 `trim` 首尾空白/换行。逐 grapheme 映射：`/`→`／`、`\`→`＼`、`:`→`：`、`*`→`＊`、`?`→`？`、`"`→`＂`、`<`→`＜`、`>`→`＞`、`|`→`｜`、`#`→`＃`、`^`→`＾`、`[`→`［`、`]`→`］`（沿用 Mac，后四个 Windows 本身允许，保留以保持双端命名一致）；控制字符（C0/C1）→空格；仅当名字为空且当前字符是 `.` 时输出 `．`（U+FF0E），防止生成隐藏文件。
2. 去掉末尾所有空格与 `.`（Windows 禁止尾点/尾空格）。仍为空 → `会议`。
3. 保留设备名检查：取名字第一个 `.` 前的部分并去尾空格，ASCII 大写后命中 `CON`、`PRN`、`AUX`、`NUL`、`COM1`–`COM9`、`LPT1`–`LPT9`、`CONIN$`、`CONOUT$`（以及 `COM¹²³`/`LPT¹²³`）时，在名字前加 `_`。即使带 `.md` 也按设备名处理。
4. 后缀：`number == 1` → `.md`；否则 `（<number>）.md`，括号为全角 U+FF08/U+FF09，无空格。总长度按 UTF-8 字节 ≤ 255（沿用源算法，保证 Mac/Windows 双端同步不截断）；按 grapheme 逐个追加，放不下即停；截断后再次去尾空格/点、重查设备名（加了 `_` 仍超长则再删尾部 grapheme）；最终为空 → `会议`。不截断 H1。
5. `[Win]` 目标分配：从 1 起循环；若 `number` 对应文件名等于当前旧笔记 basename（大小写不敏感比较）则复用；否则若该路径不存在（任何文件/目录/链接均视为存在，检查时不得跟随链接）则选定；否则 `number+1`。已有同名其他文件绝不复用。改名时旧笔记自身允许占回原名；其他会议或用户文件占用则顺延。
6. 例：`新品设计评审`→`新品设计评审.md`；同名第二个会议→`…（2）.md`；`A/B:C*?`→`A／B：C＊？.md`；`样机.`→`样机.md`；`CON`→`_CON.md`；空标题→`会议.md`。
7. `[Win]` 路径总长与保留名以 Win32 规则为准：文件操作使用长路径安全 API（`\\?\` 规范化/经测试的库），不要静默截断到 260 字符；目标目录与文件名组合过长时按 failed 返回，不写半截。大小写不敏感碰撞、8.3 名、尾点/空格归一化以系统实际创建结果为准；创建用 `CreateNew`/无覆盖移动原子判定，抢占后顺延。
8. `[Win]` 归档只接受 UUID 形式的会议/条目 ID；文件名含 UUID 的路径段固定大写。非法 ID 是协议错误，不做路径拼接。

### 3.6 改名与旧格式迁移

- 会议改名（手动或 AI）触发同步时，先用 ID/映射找到原笔记（即使文件名还是旧标题，或是用户手改的文件名），再按新标题分配目标名并移动同一篇。旧路径不再保留（应用恢复区保留回退副本）；不同时改其他笔记，不批处理历史会议。
- 目标被其他文件占用 → `（2）` 等；不覆盖。旧笔记被用户手动改名后，下次同步会按 ID 找回并改回会议标题名；文件内前言/后记保留。
- 改名时告警：通知/确认中提示“归档文件将改名为「…」；引用旧文件名的外部链接可能失效；已保留回退副本”。不自动重写 Obsidian 其他笔记中的链接。
- 旧 Mac 格式 `会议 <旧标题> <UUID>.md`：在无新标记但有有效旧受管块时，按旧文件名或数据库映射认领，校验旧块 checksum（旧 body 可仅含 `# 旧标题`）与 ID 迁移规则；下次同步在新标题名下落位、补 `<!-- 声迹会议 ... -->`、保留后记、按需追加待办。不得原地改写旧文件后不迁移；不得批量迁移目录内其他旧笔记。
- 样例对应 `RecorderChecks` 迁移用例：旧文件 `会议 最初的名字 <UUID>.md`（旧块 sha 仅覆盖 `# 最初的名字`）、后记 `\n我的补充\n- [x] 已完成\n`；目标标题 `同名文档` 已被他人 `同名文档.md` 占用 → 迁移为 `同名文档（2）.md`，后记保留，用户文件不动，重复同步字节不变。

## 4. 目录设置、触发、状态与错误信息

### 4.1 目录设置与生命周期

- 设置页“归档与集成”包含 `ObsidianFolderSection`：显示当前路径或“未选择”、打开归档文件夹（已选时）、选择/更改归档文件夹；提示文案沿用源：“归档文件以会议命名。截图、笔记和重点直接显示在逐字稿对应时间处，更新时保留手写补充和待办勾选。” 顶栏按钮：未配置显示“设置归档位置”，已配置显示“立即更新归档”；无逐字稿或转写中禁用。无稿时可继续添加时间轴事件，但归档入口禁用；首份逐字稿提交后自动补建。
- 从设置页选择/更改目录：校验后保存，**不**立即归档（`syncImmediately = false`）；从顶栏“设置归档位置”选择：保存后对当前会议立即同步一次（`syncImmediately = true`）。用户取消则保持原目录与原状态。
- 校验 `[Win]`：必须为存在、可访问、可写的本地目录；用临时探针文件测写并清理；非法/不可写时保留旧目录并返回 `failed`（`归档文件夹不可写，已保留原位置。`/`归档文件夹不可访问，请重新选择文件夹。`），除探针外不写任何内容。
- MCP `set_archive_directory` 同样要求绝对本地路径、已存在、目录、非设备、可写、无重解析逃逸；源只检存在与目录，Windows 补齐这些校验。
- 更改目录：旧目录中的旧归档文件**不移动、不删除**；旧目录的映射/状态不再适用于当前目录（后续状态只认当前目录）。新目录若已有同会议 ID 的笔记，按 ID 找回并原地更新；否则新建。不会全库扫描并更新历史笔记。
- 清除/取消目录：只保存本机；之后自动与手动归档均不写外部文件；旧文件保留；`archive.sync` 返回 `failed`“请先选择归档文件夹。”。
- 删除会议/移入废纸篓：外部归档与附件保留，不删除、不更新；卸载同样保留。没有明确用户指令不得遍历改写旧库或批量改名。
- 打开：`archivedNote` 只读定位，唯一候选才算已归档；未归档不显示“打开归档笔记”。已归档时，若目录或任一祖先是 Obsidian vault（含 `.obsidian` 目录），尝试 `obsidian://open?path=<百分号编码的绝对路径>&paneType=tab`（除 `A-Za-z0-9-._~` 外全部 UTF-8 百分号编码；`[Win]` 路径用正斜杠，失败则回退）；否则用系统默认程序打开文件，失败再在文件管理器中定位。打开目录失败 `无法打开归档文件夹，请重新选择文件夹。`；无归档 `这场会议尚无归档笔记，请先同步。`；打开异常 `无法打开归档笔记。<原因>`。没有 Obsidian 时仍正常生成可用 Markdown。
- 不要求 `.obsidian` 存在；不为用户创建 vault 配置；不自动开启同步服务。

### 4.2 自动同步触发与版本选择

触发（材料版本提交后，异步或同事务提交后的副作用；失败不回滚材料）：

- 逐字稿：新转写/重转写、保存文稿版本、人工文本替换/撤销、术语/金额确认、`text.proof` 校对完成、说话人改名/指派/合并/移除/重识别、恢复上一版、去重、回声恢复等产生新版本的提交。
- 纪要：生成、负责人/归属编辑、人工纪要编辑、备份回退。
- 时间轴：截图/笔记/重点的新增、修改、删除、撤销恢复。
- 会议标题：手动改名或 AI 自动命名保存。
- 会后作业：其完成阶段提交上述逐字稿/纪要/时间轴材料后由对应提交触发。

不触发：仅切换查看的逐字稿模型（不产生新版本）、仅从设置页更改目录、启动扫描、播放/回听、移入废纸篓/删除会议、仅打开归档。顶栏通过“设置归档位置”选择目录时例外：选择后立即同步当前会议一次。手动入口：顶栏“立即更新归档”、IPC `archive.sync`、MCP `archive_meeting` 均立即同步。

自动同步选择文稿/纪要（无显式版本时）：

1. 刚提交材料对应的文稿版本；时间轴/标题/目录触发时取当前活动文稿。无活动文稿 → 之前成功归档的 model → 会后队列 model → 按 `fireRed, senseVoice, qwen` 顺序找首个非空文稿（源顺序）；都没有不写文件（无稿不报错）。
2. `archive.sync(meetingId, versionId)` 只使用指定版本文稿；版本不属于该会议/不存在是协议 Fault；指定版本原始 `segments` 为空、会议仍在录音或 manifest 不存在 → failed `没有可归档的逐字稿。`；不回退别的版本。MCP `archive_meeting` 可带 `model`，解析为该模型活动版本文稿；省略时用默认模型（fireRed 已安装则 fireRed，否则 senseVoice），该模型无稿即失败、不自动回退。
3. 纪要优先取所选文稿版本的当前纪要；若无，取最近生成的其他版本纪要并加 `以下为此前使用另一份逐字稿生成的纪要。`；若有但非 current，用该纪要并加 `逐字稿、时间轴或纪要设置已更新，以下为上次生成的纪要。`；无纪要不输出纪要区。
4. 会议在录音中、无 manifest、未配置目录、逐字稿不存在或原始 `segments` 为空：自动触发直接 no-op，不创建归档、不置 `failed`；不因无稿报错。目录已配置但无逐字稿时不创建/不更新：无旧归档 → 该会议 `configured`；有旧归档 → 保留旧文件，该会议 `pending`，待有稿后同步。
5. 多次连续提交合并/串行执行，最终必须反映最新材料；归档读取文稿与纪要的同一版本/快照，不能把会议 A 的产物写入会议 B。失败仅记录归档状态与 issue，逐字稿、纪要、时间轴已提交的数据保持。

### 4.3 状态与状态解析

`Archive = { directory: string, path?: string, status: 'configured'|'pending'|'synced'|'conflict'|'failed', reason?: string }`，状态值原样使用小写英文。

| 状态 | 含义 | 条件/转换 |
|---|---|---|
| `configured` | 目录已配置，尚无该会议可归档/旧归档对象 | 当前目录未找到该会议笔记，且无逐字稿/材料待写；`archive.folder` 未带 meeting 时目录级返回；无稿且无旧归档时该会议解析结果 |
| `pending` | 有材料或目标待同步、写入未完成 | 刚选/改目录且有逐字稿、材料 revision 大于 `synced_rev`、任务排队/执行、映射文件缺失、当前目录有同会议笔记但未校验/未映射、有逐字稿但尚无归档、无逐字稿但已有旧归档 |
| `synced` | 当前目录同会议笔记已校验且最新 | 常规文件；标记/checksum/ID 通过；受管块 SHA 等于 `block_hash`；本地材料 revision 等于 `synced_rev`；有逐字稿；区间外手写修改不影响；无未清除 issue |
| `conflict` | 需用户决定的冲突，已停写 | 3.3 冲突表；保留到下一次成功同步或用户处理后重试；期间不清除 |
| `failed` | 非冲突的可重试失败 | 3.3 失败表；保留到下一次成功/重试；期间材料提交仍可继续 |

- 状态解析顺序：未配置目录 → 不返回 Archive（UI 显示未选择）；当前目录最近一次尝试为 `conflict` 或 `failed` 且没有更新的成功 → 该状态；有排队/执行中或 `pending` 条件 → `pending`；校验通过且最新 → `synced`；否则 `configured`。
- 目录变化后旧目录映射/状态不再参与解析；旧目录中文件保留。切换回旧目录时按 ID 重新发现为 `pending`，同步后 `synced`。
- `path`：`synced`/`conflict`/`failed` 指向存在的笔记时给出规范化绝对路径；`pending` 已知目标时给出；`configured` 通常无 `path`。`reason` 仅在冲突/失败出现，取 3.3 原因为准；内部错误不直接裸露系统路径/堆栈。
- `archives` 映射建议字段：`meeting_id`、`folder`、`path`（规范化绝对路径；[Win] 亦可存相对路径但必须同时存 folder 并保证唯一性）、`block_hash`（受管 body SHA-256，小写 hex）、`last_file_hash`（上次完整文件 SHA-256）、`synced_rev`（材料 revision）、`status`、`reason`、`updated_at`。schema 当前没有 `folder/reason`，按 jobs 规格迁移补齐；Mac 的 `archive-status.json` 不导入、不继承，Windows 以数据库与解析结果为准。`last_file_hash` 只用于并发与崩溃校验，不因手写区不同而报冲突。
- 状态变化、成功、冲突、失败、目录变化均发 `archive.changed`（载荷 `{meetingId?, archive}`，提交后发）；`meeting.open` 的 `Detail` 未含 Archive 字段，建议补只读 `archive` 或提供只读状态查询，UI 与 MCP 共用同一解析函数，避免各自猜状态。

### 4.4 接口与 MCP 映射

| 入口 | 行为 |
|---|---|
| `archive.folder(folderGrant, syncMeetingId?)` | 校验并持久化 `archiveDir`；无 `syncMeetingId` 时返回 `{directory, status:'configured'}`，不立即归档；带则立即同步该会议并返回其 Archive（无稿返回 failed `没有可归档的逐字稿。`）。无效/不可写返回 `failed` 并保留旧目录（无旧目录时 `directory` 为空串）；用户取消不改动目录/状态。 |
| `archive.sync(meetingId, versionId)` | 立即同步指定版本文稿；返回 Archive（成功 `synced`；冲突/失败仍以 `ok:true` 的 Archive 状态表达，UI 据此显示原因；未知会议/版本/越权为 Fault）。 |
| `archive.changed` | 归档状态/结果变化事件，前端据此刷新按钮、Toast、冲突入口与“打开归档笔记”。 |
| `shell.reveal(kind:'archive', meetingId?)` | 打开当前归档目录/笔记；未归档或无目录给出 3.3/4.1 提示；绝不以打开动作触发写入。 |
| MCP `archive_meeting` | 读写连接可用；参数 `meeting_id`、可选 `model`；成功返回 `archive_path`（绝对路径）；冲突/失败按 MCP 规则 `isError:true` 并带原因；只读连接不可见且直接调用失败。 |
| MCP `get_archive_settings` | 只读；返回 `directory`（可为 null）、`post_meeting_mode`、`automatic_transcription_model`，与 UI 设置同源。 |
| MCP `set_archive_directory` | 仅读写；参数 `path` 绝对已存在目录，校验可写；成功返回 `directory`；不立即归档；失败保留旧目录并报错。 |

- 归档操作不改变会议、文稿、时间轴；失败不回滚已提交材料。外部 MCP 与桌面同时写同一会议由会议级锁串行；跨进程锁与权限校验在宿主完成，MCP 不直接接触文件系统路径拼接。归档是独立副作用，不是会后 Job、不进入 `jobs` 表；MCP `archive_meeting` 同步转发默认 10 秒 deadline，Windows 需保证在 deadline 内完成或显式延长该工具 deadline，不能先返回后写。
- 自动归档失败只记状态与 issue；打开会议或收到 `archive.changed` 显示 `归档未更新。<reason>`；用户手动重试成功后清 issue 并恢复 `synced`。

## 5. Rust 实现建议与验收测试

### 5.1 模块与纯函数

```text
crates/archive/src/
  protocol.rs   # 常量、markdown()、ts()、纪要降级、todo 解析、render_managed、parse_note、checksum
  naming.rs     # 标题净化、reserved/trailing/length、重名后缀、目录避让
  plan.rs       # RenderPlan { bytes, body_sha, target, attachments, warnings }
  service.rs    # 锁、快照、校验、暂存、提交、回滚、映射/状态、触发合并
  fs.rs         # 编码/EOL、原子替换、无覆盖移动、reparse 检查、备份、探针
  error.rs      # ArchiveError { code, status, reason, retained, action }
```

- `protocol`/`naming` 不触碰文件系统；输入 DTO 化（`MeetingView`、`TranscriptView`、`MinutesView`、`EntryView`），输出 `RenderPlan`；`service` 只负责 IO 与状态。便于 golden/proptest 与跨端一致性。
- 转义、`ts()`、`textForOutput` 必须与 UI/复制导出共用或逐字符一致；若领域层已有 `textForOutput`，归档直接调用，不再另写后缀逻辑。日期格式化显式注入时区与 `[Win]` 中文格式，测试固定 `Asia/Shanghai` 时区。
- 解析器按字节/编码层工作，不用 `String::lines()` 掩盖 CRLF/混合行尾；保留 `Encoding`、`Eol`、`prefix/suffix` 原始字节切片。对未知标记结构严格报冲突，不“宽松解析”。
- `ArchiveError` 用枚举映射 3.3 表；`status` 明确 `Conflict/Failed`；`code` 建议：`ARCHIVE_NO_TRANSCRIPT`、`ARCHIVE_UNWRITABLE`、`ARCHIVE_ACCESS`、`ARCHIVE_LOCKED`、`ARCHIVE_MARKER_MISSING`、`ARCHIVE_CHECKSUM_MISMATCH`、`ARCHIVE_ID_MISMATCH`、`ARCHIVE_DUPLICATE_ID`、`ARCHIVE_CONCURRENT_EDIT`、`ARCHIVE_TARGET_NOT_FILE`、`ARCHIVE_ATTACHMENT_CONFLICT`、`ARCHIVE_UNSUPPORTED_ENCODING`、`ARCHIVE_IO`、`ARCHIVE_NO_FOLDER`。协议层错误才用 Fault；操作状态用 Archive。
- 对共享的渲染/解析写 property test：`render -> parse -> render` 稳定；任意合法 body 修改产生 checksum 冲突；事件排序与时间交错不变量。

### 5.2 Windows 文件安全、锁与恢复

- 路径：规范化归档目录，使用 `dunce`/长路径安全 API；所有写入目标必须在规范归档目录内；`声迹附件`、`声迹附件/<meetingID>`、目标文件逐级拒绝 symlink/junction/reparse（`FILE_ATTRIBUTE_REPARSE_POINT`）；用户选择的归档目录可为常规目录或已解析的链接，但新建/替换的子项不能穿越。
- 原子性：同目录临时文件（扩展名不是 `.md`，如 `.<uuid>.tmp`）+ `FlushFileBuffers` + `ReplaceFileW`（保留旧备份）或 `MoveFileExW`；新文件/改名用无覆盖移动（不带 `REPLACE_EXISTING`），碰撞则由目录锁保护并重选后缀；失败清理临时文件。不要持数据库事务做文件 IO。
- 锁：会议级命名互斥量/锁文件（`Local\Shengji.Archive.<meetingId>`），目录级锁可用归档目录规范路径哈希的命名互斥量（别在用户 vault 放锁文件）；与 06-backend 的“库级→会议 ID 排序→资源→短事务”锁顺序一致。自动、手动、MCP、改名都走同一锁；锁超时/失败返回 `ARCHIVE_LOCKED`。
- 备份/journal：改名或替换前把旧字节写入应用恢复区；journal 先准备记录再改文件，成功验证目标 SHA 后短事务更新 `archives` 与事件；启动时核对映射文件，恢复半完成状态，不把未提交算成功。
- 读取缓存：只缓存身份（路径+mtime+size+UUID），不缓存完整内容；任何写入前重新读盘验证标记、checksum、ID 与源快照。名字/改名分配在目录锁内做；缓存失效按文件系统变化或短 TTL。
- 不把归档目录当成 Obsidian 必需项；不创建 `.obsidian`、不改 Obsidian 配置、不启动外部同步。

### 5.3 与触发/UI/数据库的衔接

- 材料提交门成功后调用 `archive::service::refresh(meeting_id, source_version)`；per-meeting 串行队列合并重复触发；先发 `pending`/置忙，再执行；任务失败独立重试，不阻塞/回滚材料提交。
- `archive.folder`、`archive.sync`、`archive.changed`、`shell.reveal` 按 4.4 实现；`Preferences.archiveDir` 是唯一目录来源；`get_archive_settings` 与 MCP 读同一存储。补 `Detail.archive` 或只读查询以显示状态；`archive.folder` 设定失败时返回当前保留目录，前端不得自行假定已切换。
- `archives` 映射以 meetingId 为主键；状态解析函数集中实现（4.3），UI/MCP/事件共用。`block_hash` 与 `last_file_hash` 分开存：前者判冲突/最新，后者判并发/快路径。
- 迁移旧 Mac 数据：导入会议、文稿、时间轴、纪要，不导入归档路径/状态/设备 ID；同刻事件按源 `(seconds, UUID)` 顺序写入 `ord`；用户重新绑定目录后，按 ID/旧文件名找回已有笔记；没有对应笔记则新建，不批量重写。

### 5.4 必测用例

**金标与样例（先跑）**

1. `G1 源数据复算`：读 `fixtures/Mac-Example/05F3.../` 的 `meeting.json`、`transcript-senseVoice.json`、`analysis-senseVoice.json`、三个 `Timeline/*/entry.json`，调用纯函数渲染；断言输出与 `fixtures/archive/新品设计评审.md` 字节相等，`body` SHA = `0c98...`，全文件 SHA = `5284...`，总字节 2761；禁止读取旧 Markdown 作为输入。
2. `G2 复制 fixture 后同步`：递归复制 `fixtures/archive/` 到临时目录；以 fixture 会议数据执行 `archive.sync`（无 DB 映射，靠内嵌 ID 找回）；断言文件字节与 SHA 不变、不重写 mtime（若实现按相同字节跳过写）、附件不重写、状态 `synced`、`block_hash` 一致。再执行一次仍字节一致。
3. `G3 手写 + 勾选 + 重复同步`：在 G2 副本中先追加 `\n## 我的补充\n手写内容\n` 并把待办改为 `- [x]`；新增一条 00:10 笔记后同步；断言受管区更新、待办区与手写后记逐字节保留、勾选保持、恰好一个待办区/一个 `## 待办`；第二次同步（相同材料）字节与 mtime 不变；无重复附件、无重复待办。
4. `G4 改托管块 + 重复 ID`：把副本受管区内“夜间”等任一字符改掉；同步应 `conflict`、reason 含 `原文件已保留`、磁盘文件等于手改后内容、不发布新附件、状态 `conflict`，候选/diff 仅写应用临时区；恢复原受管块后重试成功，issue 清除，状态 `synced`。另在受管区外加普通前言（不含标记）→ 同步保留；复制一份含本会议 ID 的文件 → 冲突停写，不选最新。
5. `G5 改名`：改会议标题（含非法字符/空格/尾点/保留名各一例）；断言同一篇笔记移动到净化后的新名、旧路径不存在、ID 不变、仍只有一篇；后记与勾选保留、附件不复制不删除、旧标题对应用户文件不被覆盖；同名占用产生 `（2）`；再测新标题 `CON`、`样机.`、超长标题边界；冲突时回退旧路径并保留备份。
6. `G6 旧格式迁移`：按源 `RecorderChecks` 构造 `会议 最初的名字 <UUID>.md`（旧 checksum 只含 `# 最初的名字`）+ 后记 `\n我的补充\n- [x] 已完成\n`，同目录放他人 `同名文档.md`；以标题 `同名文档` 同步；断言迁移到 `同名文档（2）.md`、新增 ID 标记、后记/勾选保留、他人文件字节不变、重复同步不变。

**格式与交错**

7. `F1 交错`：构造可见句起点 5、12 秒与事件 0.5、4.999、5.000、5.001、11.999、12.000、13.000 以及同起点两句 5.000；断言逐位置与 2.2 表一致；末句后剩余事件存在且 `body` 以一个空行结束；事件 5.000 在两句之后。
8. `F2 跨小时/时间格式`：事件 3700 → `01:01:40`，262 → `04:22`，0.5 → `00:00`；`duration_ms` 3599999 → `59:59`、3600000 → `01:00:00`；断言 `ts()` 与元数据时长。
9. `F3 文本与转义`：标题/说话人/发言含反斜杠、反引号、`* _ { } [ ] < > ! | #`、换行、CRLF、emoji、组合字符；断言按 1.3 转义、换行变空格、文件名按 grapheme 截断；笔记多行/空行/行尾两空格精确；CRLF 笔记换行只产生一个分隔。
10. `F4 纪要降级与 note`：纪要含 `## 时间轴资料` 整节、`###` 子节、行尾空白、引用前多空格；断言整节删除、其余标题加一个 `#`、`\s{2,}\[` 压缩、尾部空行删除；分别测 current、stale（note1）、其他文稿回退（note2）、无纪要、纯空白纪要（省略节）；纪要 `manualText` 优先。
11. `F5 校对标题与可见性`：有 glossary/amount 修正 → `## 校对后逐字稿`；只有 manualText/possibleEcho 不切换；hidden echo 不输出，隐藏回声时间上的事件仍在正确位置；`textForOutput` 后缀顺序/全角括号正确。
12. `F6 待办解析`：行动项/待办/我的待办/其他标题切换；`* ` 与 `- `；`1. ` 有序列表不采集（源行为）；跳过 `[ ]` 与 `无`；连续 `负责人`/`截止` 碎片合并为 `，`；无任务不生成节；旧文件已有标记时不追加。
13. `F7 多附件/同刻排序`：同一截图事件两附件（扩展）按主附件 + 排序展开，两个链接/复制/哈希正确；缺任一附件失败且不写半成品；同时间两事件先按 `ord` 再按 ID 排序（ord 相同比 ID）；另验 Mac 迁入条目的 `ord` 按源 UUID 顺序赋值后与源顺序一致；事件块间恰一空行。

**增量、冲突与并发**

14. `U1 校验矩阵`：无标记、重复 begin/end、end 在前、sha 行错、sha 不匹配、ID 不匹配、多 ID 文件、旧名非普通文件/符号链接、目标非普通文件 — 逐项断言 conflict、reason 对应、无写入、无新附件；仅旧名/映射且无 ID 标记时允许迁移。
15. `U2 并发编辑`：测试钩子在快照后修改源文件（或目标改名期间修改），同步必须返回 conflict、保留外部新内容、回滚改名、清理暂存、不发布新附件。
16. `U3 并发归档`：两个任务并发 `archive.sync` 同一会议；串行且结果一致、无丢写；两会议同标题同时首次同步得到不同后缀名；目录锁下名字不冲突。
17. `U4 附件冲突与安全`：目标同名 PNG 内容不同 → conflict 保留原图；目录/文件同名被 reparse/文件占用 → `无法安全写入截图`；源图缺失；不删除旧附件、不同步清理；相同字节复用不重写。
18. `U5 编码/EOL`：把 fixture 转 UTF-8 BOM+CRLF、UTF-16LE BOM 各一份，追加手写；同步后断言 BOM/编码保留、区间外字节（含 CRLF）逐字节不变、受管块用 CRLF、SHA 仍按 LF 归一化验证；再同步稳定；非法编码/乱码文件 conflict 且原字节不变。
19. `U6 幂等/无改写`：连续两次同输入同步，文件字节/mtime/附件不变；相同材料下切换查看模型不触发写入；无稿/录音中/未配置目录自动触发不写文件；`archive.sync` 无稿失败，不创建空笔记。
20. `U7 目录`：设置页选目录不立即同步；顶栏选目录立即同步；不可写/不存在/文件路径返回 failed 且保留旧目录；目录变更不删旧文件；旧目录映射不再污染新目录；清除目录后任何自动/手动入口不写外部文件；任务中切换目录/授权失效则停写；删除会议/卸载后归档与附件保留。
21. `U8 自动触发`：按 4.2 逐项提交材料，断言每次生成/更新同一篇笔记、状态 `pending→synced`；归档失败时逐字稿/纪要/时间轴仍保存；冲突时新附件不发布；手动重试清 issue；恢复上一版/撤销替换/说话人改名后归档内容更新；改名后旧路径不残留。

**文件命名与接口**

22. `N1 文件名`：非法字符全映射表、控制字符、前导点、尾点/尾空格、`CON/PRN/AUX/NUL/COM1/LPT1/CONIN$`、大小写不敏感碰撞、`（2）`/`（3）`、空标题、255 字节边界、长路径失败路径；断言合法、可预测、无覆盖。
23. `N2 改名找回`：用户手动把归档文件改成任意名/加前言；下次同步按内嵌 ID 找回并改回标题名，前言保留；用户复制一份同 ID 文件 → 冲突；用户删旧文件 → 重建；旧 ID 大小写不同仍匹配。
24. `M1 IPC/MCP`：`archive.folder`/`archive.sync`/`archive.changed`/`shell.reveal` 契约；只读 MCP 调用 `archive_meeting`/`set_archive_directory` 被白名单拒绝；读写调用成功返回绝对 `archive_path`；冲突以 MCP `isError` 返回原因而不返回成功路径；`get_archive_settings` 与 UI 同源；路径含空格/中文/保留字符可用。
25. `M2 隔离与优先级`：文稿/纪要版本选择优先级（显式 versionId、活动文稿、previous model、queued model、fireRed→senseVoice→qwen）；A 会议归档不得读取/写入 B 会议；纪要 stale/backup 文案；无稿 fallback 不创建空归档；模型切换但未提交不重写。

**验收映射**：ARC-01（设置/可写/保留原位）、ARC-02（一会一篇/手动与自动/截图复制）、ARC-03（时间轴交错/同起点/末句后）、ARC-04（增量/勾选/原纪要备份/幂等/手改与并发冲突）、ARC-05（按 ID 改名/非法字符/重名/保留设备名）、ARC-06（打开归档/无 Obsidian 回退）；E18；LIB-13/SYS-05（外部归档不跟删）。
