# 会议 MCP · 逐项行为索引

JSON 文件提供嵌套类型、必填项和枚举。下表为主返回结构速查，具体条件分支、默认值和返回字段沿用构建 59 的 MeetingMCPActions.swift。字段后的问号代表可省略。所有写命令都通过共享的领域服务，严禁生成绕过 busy 或 revision 检查的替代入口。

## 01 · list_meetings

按标题、来源或时间范围查询会议。from 包含，until 不包含。日期用 YYYY-MM-DD 或 ISO 8601。

只读和读写均可见。 参数 `from?`、`limit?`、`offset?`、`query?`、`source?`、`until?`。

成功返回 meetings[],total,next_offset。定位 `MeetingMCPActions.swift` 第 42 行。

## 02 · get_meeting

读取单场会议和音轨元数据。

只读和读写均可见。 参数 `meeting_id`。

成功返回 会议元数据；异步场景见 Mac 分支。定位 `MeetingMCPActions.swift` 第 44 行。

## 03 · get_meeting_transcript

分页读取逐字稿，返回原文或校对文字、时间和说话人。

只读和读写均可见。 参数 `limit?`、`meeting_id`、`model?`、`offset?`、`raw?`。

成功返回 meeting_id,model,segments[],total,next_offset。定位 `MeetingMCPActions.swift` 第 97 行。

## 04 · get_transcript_replacement_preview

预览单场逐字稿批量替换，返回命中数、预览及替换用 revision。有 segment_index 时仅预览该段。

只读和读写均可见。 参数 `case_sensitive?`、`meeting_id`、`model?`、`replacement`、`search`、`segment_index?`、`whole_words?`。

成功返回 revision,count,segments,preview[0..30]。定位 `MeetingMCPActions.swift` 第 107 行。

## 05 · replace_meeting_transcript_text

按预览批量替换单场逐字稿，保留原始稿。

仅读写连接可见。 参数 `case_sensitive?`、`confirm`、`meeting_id`、`model?`、`replacement`、`revision`、`search`、`segment_index?`、`whole_words?`。

成功返回 meeting_id,count,segments。定位 `MeetingMCPActions.swift` 第 209 行。

## 06 · undo_meeting_transcript_replacement

撤销该会议在指定转写模型的上一次批量替换。

仅读写连接可见。 参数 `confirm`、`meeting_id`、`model?`。

成功返回 meeting_id,updated。定位 `MeetingMCPActions.swift` 第 218 行。

## 07 · get_meeting_summary

读取已生成的纪要，返回 Markdown 和是否过期。

只读和读写均可见。 参数 `meeting_id`、`model?`。

成功返回 meeting_id,markdown,generated_at,current。定位 `MeetingMCPActions.swift` 第 111 行。

## 08 · get_meeting_timeline

分页读取截图、手记、重点和时间点。截图返回本地文件路径。

只读和读写均可见。 参数 `limit?`、`meeting_id`、`offset?`。

成功返回 entries[],total,next_offset。定位 `MeetingMCPActions.swift` 第 116 行。

## 09 · get_meeting_audio

返回已保存原生音轨的本地 PCM 路径和格式。

只读和读写均可见。 参数 `meeting_id`。

成功返回 meeting_id,tracks[]。定位 `MeetingMCPActions.swift` 第 123 行。

## 10 · get_meeting_statistics

统计会议数、总时长、已转写及已生成纪要的数量，并按日期和来源分组。

只读和读写均可见。 参数 `from?`、`query?`、`source?`、`until?`。

成功返回 timezone,totals,by_date,by_source。定位 `MeetingMCPActions.swift` 第 46 行。

## 11 · get_multi_meeting_context

读取明确选定的 1–30 场会议，用于在 MCP 客户端归纳跨会议结论、重复行动和未决事项。引用会议 ID 和原时间点。

只读和读写均可见。 参数 `characters_per_meeting?`、`content?`、`meeting_ids`。

成功返回 meetings[],guidance。定位 `MeetingMCPActions.swift` 第 48 行。

## 12 · generate_multi_meeting_summary

用声迹当前引擎汇总选定会议，返回中文 Markdown 与可传给 play_meeting_audio 的来源场次、音轨和秒数。外部 API 模式须明确确认发送。

仅读写连接可见。 参数 `confirm_external?`、`meeting_ids`。

成功返回 markdown,meeting_ids[] 与来源范围。定位 `MeetingMCPActions.swift` 第 50 行。

## 13 · get_summary_settings

读取纪要引擎、非敏感接口设置和当前 Skill。

只读和读写均可见。 参数 无。

成功返回 connection,active_skill,selected_preset,model_presets；按操作补充字段。定位 `MeetingMCPActions.swift` 第 52 行。

## 14 · set_summary_settings

设置纪要引擎和外部接口。API Key 在声迹的安全输入框设置。启用远端时明确传 confirm_external。

仅读写连接可见。 参数 `confirm_external?`、`endpoint?`、`model?`、`preset?`、`remote?`、`sends_images?`。

成功返回 connection,active_skill,selected_preset,model_presets；按操作补充字段。定位 `MeetingMCPActions.swift` 第 52,507 行。

## 15 · list_summary_skills

列出纪要 Skill，包括 Markdown 正文。

只读和读写均可见。 参数 无。

成功返回 active,skills[]。定位 `MeetingMCPActions.swift` 第 52,505 行。

## 16 · save_summary_skill

保存或更新一个纪要 Skill，保存后选用它。

仅读写连接可见。 参数 `id?`、`instructions`、`name`。

成功返回 connection,active_skill,selected_preset,model_presets；按操作补充字段。定位 `MeetingMCPActions.swift` 第 52,544 行。

## 17 · activate_summary_skill

选定已有的 Skill。

仅读写连接可见。 参数 `id`。

成功返回 connection,active_skill,selected_preset,model_presets；按操作补充字段。定位 `MeetingMCPActions.swift` 第 53,553 行。

## 18 · delete_summary_skill

删除未在使用的 Skill。

仅读写连接可见。 参数 `id`。

成功返回 connection,active_skill,selected_preset,model_presets；按操作补充字段。定位 `MeetingMCPActions.swift` 第 53,556 行。

## 19 · get_meeting_glossary

分页查询术语及分类。

只读和读写均可见。 参数 `category?`、`limit?`、`offset?`、`query?`。

成功返回 entries[],total,next_offset,categories。定位 `MeetingMCPActions.swift` 第 55 行。

## 20 · import_meeting_glossary

向声迹提交术语导入，在声迹审核后生效。

仅读写连接可见。 参数 `entries`。

成功返回 batch_id,pending_review。定位 `MeetingMCPActions.swift` 第 67 行。

## 21 · rename_meeting

修改已保存录音的标题。

仅读写连接可见。 参数 `meeting_id`、`title`。

成功返回 会议元数据；异步场景见 Mac 分支。定位 `MeetingMCPActions.swift` 第 151 行。

## 22 · add_meeting_note

向已保存会议追加带时间点的文字笔记。

仅读写连接可见。 参数 `meeting_id`、`seconds`、`text`。

成功返回 事件对象 id,seconds,kind,text?。定位 `MeetingMCPActions.swift` 第 168,173 行。

## 23 · add_meeting_highlight

向已保存会议追加重点时间标记。

仅读写连接可见。 参数 `meeting_id`、`seconds`。

成功返回 事件对象 id,seconds,kind,text?。定位 `MeetingMCPActions.swift` 第 168 行。

## 24 · rename_meeting_speaker

批量修改一位说话人的显示名称，不采样声纹。

仅读写连接可见。 参数 `meeting_id`、`model?`、`name`、`speaker_id`。

成功返回 meeting_id,updated。定位 `MeetingMCPActions.swift` 第 177,179 行。

## 25 · assign_meeting_speaker

修改单段逐字稿的说话人归属。speaker_id 可为 null（待确认）。

仅读写连接可见。 参数 `meeting_id`、`model?`、`segment_index`、`speaker_id`。

成功返回 meeting_id,updated。定位 `MeetingMCPActions.swift` 第 177 行。

## 26 · transcribe_meeting

转写录音。使用 Qwen 时需 confirm_external=true，将录音发送至阿里云百炼。

仅读写连接可见。 参数 `confirm_external?`、`meeting_id`、`model?`。

成功返回 meeting_id,accepted 或同步结果，详见实现定位。定位 `MeetingMCPActions.swift` 第 227 行。

## 27 · reidentify_meeting_speakers

离线重新识别说话人，保留原录音和逐字稿文件。

仅读写连接可见。 参数 `meeting_id`、`model?`。

成功返回 meeting_id,accepted 或同步结果，详见实现定位。定位 `MeetingMCPActions.swift` 第 248 行。

## 28 · generate_meeting_summary

用声迹当前模型和 Skill 生成并保存单场纪要。外部 API 会收到所需会议资料。

仅读写连接可见。 参数 `confirm_external?`、`meeting_id`、`model?`。

成功返回 meeting_id,accepted 或同步结果，详见实现定位。定位 `MeetingMCPActions.swift` 第 259 行。

## 29 · archive_meeting

归档到声迹设置的 Obsidian 文件夹。沿用原有冲突校验。

仅读写连接可见。 参数 `meeting_id`、`model?`。

成功返回 archive_path。定位 `MeetingMCPActions.swift` 第 273 行。

## 30 · delete_meeting

把已保存的录音移到废纸篓，须显式传 confirm=true。

仅读写连接可见。 参数 `confirm`、`meeting_id`。

成功返回 meeting_id,trashed。定位 `MeetingMCPActions.swift` 第 276 行。

## 31 · get_live_recording

读取声迹窗口的录音状态、时间及标记。

只读和读写均可见。 参数 无。

成功返回 phase,seconds,meeting_id,annotations,feedback,selected_id,is_playing,playback_position,playing_track。定位 `MeetingMCPActions.swift` 第 15,294 行。

## 32 · start_recording

通过打开的声迹开始录音，使用软件内置的音轨自动接入。

仅读写连接可见。 参数 `title?`。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 15,300 行。

## 33 · stop_recording

结束并保存声迹窗口正在进行的录音。

仅读写连接可见。 参数 无。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 15,304 行。

## 34 · reconnect_recording

请求当前录音重连会议声音。

仅读写连接可见。 参数 无。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 15,307 行。

## 35 · mark_live_highlight

给当前录音添加一个重点。

仅读写连接可见。 参数 无。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 15,310,312 行。

## 36 · capture_live_screenshot

通过声迹的录音截图功能添加图片，遵循 macOS 授权。

仅读写连接可见。 参数 无。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 16,310,313 行。

## 37 · add_live_note

给当前录音写入一条带当前时间的笔记。

仅读写连接可见。 参数 `text`。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 16,310,317 行。

## 38 · play_meeting_audio

在声迹中播放选定音轨。此操作会发声。

仅读写连接可见。 参数 `meeting_id`、`seconds?`、`track`。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 16,318 行。

## 39 · pause_meeting_audio

暂停声迹当前播放。

仅读写连接可见。 参数 无。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 16,324 行。

## 40 · import_meeting_audio

从显式指定的本机音频路径导入录音。

仅读写连接可见。 参数 `path`。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 39,486 行。

## 41 · restore_meeting_transcript

恢复指定会议上一版逐字稿。

仅读写连接可见。 参数 `meeting_id`、`model?`。

成功返回 meeting_id,updated。定位 `MeetingMCPActions.swift` 第 223 行。

## 42 · list_voice_profiles

列出本机声纹档案的显示名称等元数据。

只读和读写均可见。 参数 无。

成功返回 profiles[]。定位 `MeetingMCPActions.swift` 第 30 行。

## 43 · forget_voice_profile

删除指定声纹档案。

仅读写连接可见。 参数 `confirm`、`id`。

成功返回 deleted。定位 `MeetingMCPActions.swift` 第 39,420 行。

## 44 · set_post_meeting_mode

设置会后整理。选择 Qwen 自动转写需 confirm_external=true，后续录音将发送至阿里云百炼。

仅读写连接可见。 参数 `confirm_external?`、`mode`、`transcription_model?`。

成功返回 mode,transcription_model。定位 `MeetingMCPActions.swift` 第 39,425 行。

## 45 · get_archive_settings

查看 Obsidian 归档目录和录完后的整理方式。

只读和读写均可见。 参数 无。

成功返回 directory,post_meeting_mode,automatic_transcription_model。定位 `MeetingMCPActions.swift` 第 35 行。

## 46 · set_archive_directory

设置一个已存在的本机 Obsidian 归档目录。

仅读写连接可见。 参数 `path`。

成功返回 directory。定位 `MeetingMCPActions.swift` 第 39,448 行。

## 47 · get_post_meeting_job

读取会议会后整理任务的阶段和失败原因。

只读和读写均可见。 参数 `meeting_id`。

成功返回 job 或 null。定位 `MeetingMCPActions.swift` 第 85 行。

## 48 · retry_post_meeting

重试声迹窗口中该会议失败的会后任务。

仅读写连接可见。 参数 `meeting_id`。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 16,375 行。

## 49 · get_recording_preflight

获取麦克风和飞书音源的开录前状态。

只读和读写均可见。 参数 无。

成功返回 microphone,meeting_audio,checking。定位 `MeetingMCPActions.swift` 第 17,368 行。

## 50 · test_recording_inputs

在声迹里进行约三秒的试收音。

仅读写连接可见。 参数 无。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 17,372 行。

## 51 · save_glossary_entry

新增或编辑一条术语。传 id 时修改已有术语。

仅读写连接可见。 参数 `aliases?`、`category?`、`confirmed_aliases?`、`id?`、`note?`、`policy?`、`standard`、`variants?`。

成功返回 id,saved。定位 `MeetingMCPActions.swift` 第 40,457 行。

## 52 · remove_glossary_entry

显式确认后删除一条术语。

仅读写连接可见。 参数 `confirm`、`id`。

成功返回 deleted。定位 `MeetingMCPActions.swift` 第 40,478,481 行。

## 53 · create_glossary_category

新增术语分类。

仅读写连接可见。 参数 `name`。

成功返回 category。定位 `MeetingMCPActions.swift` 第 40,484 行。

## 54 · delete_glossary_category

确认后移除空的自定义术语分类。

仅读写连接可见。 参数 `confirm`、`name`。

成功返回 deleted。定位 `MeetingMCPActions.swift` 第 40,478 行。

## 55 · rename_meeting_with_ai

用本地 AI 从当前逐字稿重新生成会议标题。

仅读写连接可见。 参数 `meeting_id`、`model?`。

成功返回 会议元数据；异步场景见 Mac 分支。定位 `MeetingMCPActions.swift` 第 159,379 行。

## 56 · remember_speaker_voice

明确确认后记住一位已确认姓名的说话人的声音。

仅读写连接可见。 参数 `confirm`、`meeting_id`、`model?`、`speaker_id`。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 18,379,384 行。

## 57 · start_self_voice_enrollment

明确确认后在声迹开始本人声纹采样。

仅读写连接可见。 参数 `confirm`、`name`。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 18,399 行。

## 58 · cancel_self_voice_enrollment

取消本人声纹采样。

仅读写连接可见。 参数 无。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 18,403 行。

## 59 · get_self_voice_enrollment

读取本人声纹采样状态。

只读和读写均可见。 参数 无。

成功返回 active,seconds,message。定位 `MeetingMCPActions.swift` 第 18,404 行。

## 60 · get_meeting_speakers

读取说话人档案、片段数和声纹匹配状态。

只读和读写均可见。 参数 `meeting_id`、`model?`。

成功返回 meeting_id,speakers[]。定位 `MeetingMCPActions.swift` 第 89 行。

## 61 · add_meeting_speaker

通过打开的声迹新增一位说话人。

仅读写连接可见。 参数 `meeting_id`、`model?`。

成功返回 meeting_id,updated。定位 `MeetingMCPActions.swift` 第 19,339,349 行。

## 62 · merge_meeting_speakers

把来源说话人的所有片段合并到目标说话人。

仅读写连接可见。 参数 `meeting_id`、`model?`、`speaker_id`、`target_id`。

成功返回 meeting_id,updated。定位 `MeetingMCPActions.swift` 第 19,339,351 行。

## 63 · review_speaker_voice_match

接受或拒绝当前声纹匹配。

仅读写连接可见。 参数 `accept`、`meeting_id`、`model?`、`speaker_id`。

成功返回 meeting_id,updated。定位 `MeetingMCPActions.swift` 第 19,339 行。

## 64 · proofread_meeting_transcript

按本机术语库校对逐字稿。原始文本保留。

仅读写连接可见。 参数 `meeting_id`、`model?`。

成功返回 meeting_id,updated。定位 `MeetingMCPActions.swift` 第 203 行。

## 65 · seek_meeting_playback

移动声迹当前回听时间，不会启动已暂停播放器。

仅读写连接可见。 参数 `seconds`。

成功返回 accepted 或操作状态。定位 `MeetingMCPActions.swift` 第 20,325 行。

## 66 · get_recording_shortcut

读取录音快捷键及 Carbon 键码。

只读和读写均可见。 参数 无。

成功返回 key_code,modifiers,label。定位 `MeetingMCPActions.swift` 第 23 行。

## 67 · set_recording_shortcut

设置全局录音快捷键。修改时需打开声迹以检查按键占用。

仅读写连接可见。 参数 `key_code`、`modifiers`。

成功返回 label。定位 `MeetingMCPActions.swift` 第 20,330 行。

## 68 · list_glossary_imports

列出术语库收到的待审核批次。

只读和读写均可见。 参数 无。

成功返回 imports[]。定位 `MeetingMCPActions.swift` 第 27 行。
