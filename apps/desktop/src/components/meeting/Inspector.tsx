import { useEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { invokePort } from '@/api/bridge';
import type { Asset, Doc, Meeting, Model } from '@/api/contracts';
import type { ProfileExt, SegmentExt } from '@/api/extensions';
import { isAssetInstalled } from '@/lib/models';
import { SPEAKER_PALETTE } from '@/lib/speaker';
import { useAppStore } from '@/store/app';
import { Icon } from '@/components/icons';
import { Spinner } from '@/components/ui';
import { ModelDownloadRow } from '@/components/ModelRow';

function isActiveJob(stage: string): boolean {
  return stage !== 'complete' && stage !== 'failed' && stage !== 'cancelled';
}

interface SpeakerRowProps {
  speaker: { id: string; name: string; confirmed: boolean };
  count: number;
  speakers: { id: string; name: string }[];
  disabled: boolean;
  onCommit: (name: string) => Promise<boolean>;
}

function InspectorSpeakerRow({ speaker, count, speakers, disabled, onCommit }: SpeakerRowProps): JSX.Element {
  const [draft, setDraft] = useState(speaker.name);
  const committing = useRef(false);
  const colorIndex = speakers.findIndex((s) => s.id === speaker.id);
  const color = colorIndex >= 0 ? SPEAKER_PALETTE[colorIndex % SPEAKER_PALETTE.length] : '#8A8D93';
  useEffect(() => {
    setDraft(speaker.name);
  }, [speaker.name]);

  const commit = async () => {
    if (committing.current) return;
    const clean = draft.trim();
    if (!clean || clean === speaker.name) {
      setDraft(speaker.name);
      return;
    }
    if (speakers.some((s) => s.id !== speaker.id && s.name === clean)) {
      setDraft(speaker.name);
      return;
    }
    committing.current = true;
    const ok = await onCommit(clean);
    committing.current = false;
    if (!ok) setDraft(speaker.name);
  };

  return (
    <div className="inspector-speaker-row" data-testid={`inspector-speaker-${speaker.id}`}>
      <span className="speaker-dot" style={{ background: color }} />
      <input
        className="inspector-name-input"
        value={draft}
        disabled={disabled}
        aria-label={`修改 ${speaker.name}`}
        data-testid={`inspector-speaker-input-${speaker.id}`}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={() => void commit()}
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing || event.keyCode === 229) return;
          if (event.key === 'Enter') {
            event.preventDefault();
            event.currentTarget.blur();
          } else if (event.key === 'Escape') {
            setDraft(speaker.name);
            event.currentTarget.blur();
          }
        }}
      />
      <span className="inspector-count">{count} 段</span>
    </div>
  );
}

export interface InspectorProps {
  meeting: Meeting;
  doc: Doc | null;
  segments: SegmentExt[];
  profiles: ProfileExt[];
  assets: Asset[];
  selectedModel: Model;
  transcriptionConfigured: boolean;
  locked: boolean;
  recordingThis: boolean;
  previousDoc: Doc | null;
  hasReplacementUndo: boolean;
  onSelectModel: (model: Model) => void;
  onTranscribe: () => void;
  onRestorePrevious: () => void;
  onOpenReplace: () => void;
  onProof: () => void;
  onUndoReplacement: () => void;
  onOpenSettings: () => void;
  onOpenManage: () => void;
  onOpenEchoReview?: () => void;
  header?: ReactNode;
}

export function Inspector({
  meeting,
  doc,
  segments,
  profiles,
  assets,
  selectedModel,
  transcriptionConfigured,
  locked,
  recordingThis,
  previousDoc,
  hasReplacementUndo,
  onSelectModel,
  onTranscribe,
  onRestorePrevious,
  onOpenReplace,
  onProof,
  onUndoReplacement,
  onOpenSettings,
  onOpenManage,
  onOpenEchoReview,
  header,
}: InspectorProps): JSX.Element {
  const jobs = useAppStore((s) => s.jobs);
  const applyDocResult = useAppStore((s) => s.applyDocResult);
  const refreshMeeting = useAppStore((s) => s.refreshMeeting);
  const refreshJobs = useAppStore((s) => s.refreshJobs);
  const showToast = useAppStore((s) => s.showToast);
  const [feedback, setFeedback] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const hasSegments = segments.length > 0;
  const reidentifyBusy = jobs.some((j) => j.meetingId === meeting.id && j.kind === 'reidentify' && isActiveJob(j.stage));
  const speakerNames = doc?.speakers ?? [];
  const counts = new Map<string, number>();
  for (const s of speakerNames) counts.set(s.id, 0);
  for (const seg of segments) {
    if (seg.speakerId) counts.set(seg.speakerId, (counts.get(seg.speakerId) ?? 0) + 1);
  }
  const fireRedInstalled = isAssetInstalled(assets, 'fireRed');
  const qwenDoc = doc?.model === 'qwen';
  const modelDocExists = doc?.model === selectedModel;
  const mainLabel =
    selectedModel === 'qwen'
      ? qwenDoc || modelDocExists
        ? '重新校对 Qwen 逐字稿'
        : '用 Qwen 云端转写'
      : modelDocExists
        ? '重新转写'
        : '开始转写';
  const transcribeDisabled = locked || recordingThis || meeting.tracks.length === 0;
  const transcribeReason = recordingThis
    ? '录音完成后才能转写。'
    : locked
      ? '转写或整理完成后才能操作。'
      : meeting.tracks.length === 0
        ? '这场录音没有可转写的音轨。'
        : undefined;

  const commitSpeakerRename = async (speakerId: string, name: string): Promise<boolean> => {
    if (!doc || locked || busy) return false;
    setBusy(true);
    setFeedback(null);
    const res = await invokePort('speaker.save', { versionId: doc.id, speakerId, name }, doc.revision);
    setBusy(false);
    if (!res.ok) {
      setFeedback(res.error.message);
      return false;
    }
    await applyDocResult(res.data);
    refreshMeeting();
    setFeedback(null);
    return true;
  };

  const addSpeaker = async (): Promise<void> => {
    if (!doc || locked || busy) return;
    let n = doc.speakers.length + 1;
    let name = `说话人 ${n}`;
    const names = new Set(doc.speakers.map((s) => s.name));
    while (names.has(name)) {
      n += 1;
      name = `说话人 ${n}`;
    }
    setBusy(true);
    setFeedback(null);
    const res = await invokePort('speaker.save', { versionId: doc.id, name }, doc.revision);
    setBusy(false);
    if (!res.ok) {
      setFeedback(res.error.message);
      return;
    }
    await applyDocResult(res.data);
    refreshMeeting();
    showToast(`已新建说话人「${name}」`, 'success');
  };

  const reidentify = async (): Promise<void> => {
    if (!doc || locked || reidentifyBusy) return;
    setFeedback(null);
    const res = await invokePort('speaker.reidentify', { meetingId: meeting.id, versionId: doc.id });
    if (!res.ok) {
      setFeedback(res.error.message);
      return;
    }
    setFeedback('正在重新识别说话人…');
    await refreshJobs();
  };

  return (
    <div className="inspector" data-testid="inspector">
      {header ? <div className="inspector-head">{header}</div> : null}
      <div className="inspector-inner">
        <section className="inspector-section">
          <div className="inspector-section-title">说话人</div>
          {hasSegments ? (
            <>
              <div className="inspector-card">
                {speakerNames.map((speaker, index) => (
                  <div key={speaker.id}>
                    <InspectorSpeakerRow
                      speaker={speaker}
                      count={counts.get(speaker.id) ?? 0}
                      speakers={speakerNames}
                      disabled={locked || busy}
                      onCommit={(name) => commitSpeakerRename(speaker.id, name)}
                    />
                    {index < speakerNames.length - 1 ? <div className="inspector-sep" /> : null}
                  </div>
                ))}
              </div>
              <div className="inspector-actions">
                <button
                  type="button"
                  className="inspector-action"
                  data-testid="inspector-add-speaker"
                  data-tip="手动加一位说话人"
                  disabled={locked || busy}
                  onClick={() => void addSpeaker()}
                >
                  <Icon name="plus" size={16} />
                  <span>新增说话人</span>
                </button>
                <button
                  type="button"
                  className="inspector-action"
                  data-testid="inspector-reidentify"
                  data-tip="按声纹重新分配发言人"
                  disabled={locked || reidentifyBusy}
                  onClick={() => void reidentify()}
                >
                  {reidentifyBusy ? <Spinner size={15} /> : <Icon name="personWave" size={16} />}
                  <span>{reidentifyBusy ? '正在识别说话人…' : '重新识别说话人'}</span>
                </button>
                <button
                  type="button"
                  className="inspector-action"
                  data-testid="inspector-manage-speakers"
                  data-tip="打开本场说话人列表"
                  disabled={locked}
                  onClick={onOpenManage}
                >
                  <Icon name="users" size={16} />
                  <span>管理全部说话人…</span>
                </button>
              </div>
              {feedback ? (
                <div className="inspector-feedback" role="status">
                  {feedback}
                </div>
              ) : null}
            </>
          ) : (
            <div className="inspector-empty">转写后可以在这里改名、合并说话人。</div>
          )}
          {hasSegments ? (
            <div className="inspector-hint">
              {profiles.length === 0
                ? '改名会应用到这位说话人的全部发言。要改一段，请在逐字稿里点名字。'
                : '点声纹图标可确认本场身份。只改一段时，请在逐字稿里点名字。'}
            </div>
          ) : null}
        </section>

        <section className="inspector-section">
          <div className="inspector-section-title">本场转写</div>
          <div className="inspector-card">
            <div className="inspector-model-row">
              <Icon name="wave" size={16} />
              <span className="inspector-model-label">模型</span>
              <select
                className="inspector-model-select"
                aria-label="本场转写模型"
                data-testid="inspector-model-select"
                value={selectedModel}
                disabled={locked}
                data-tip={`${selectedModel === 'senseVoice' ? 'SenseVoice · 离线多语种' : selectedModel === 'fireRed' ? 'FireRedASR2 · 普通话' : 'Qwen 3.1 · 百炼云端'}：选这一场用哪个模型转写`}
                onChange={(event) => onSelectModel(event.target.value as Model)}
              >
                <option value="senseVoice">SenseVoice · 离线多语种</option>
                <option value="fireRed">FireRedASR2 · 普通话</option>
                <option value="qwen">Qwen 3.1 · 百炼云端</option>
              </select>
            </div>
            <div className="inspector-sep" />
            {selectedModel === 'fireRed' && !fireRedInstalled ? (
              <ModelDownloadRow assetId="fireRed" compact testIdPrefix="inspector" />
            ) : selectedModel === 'qwen' && !transcriptionConfigured ? (
              <div className="inspector-qwen-missing">
                <button
                  type="button"
                  className="inspector-action is-prominent"
                  data-testid="inspector-configure-qwen"
                  onClick={onOpenSettings}
                >
                  <Icon name="key" size={16} />
                  <span>配置云端转写</span>
                </button>
                <div className="inspector-hint">请在「转写与纪要」填写百炼工作空间专属 HTTPS 地址与 API Key。</div>
              </div>
            ) : (
              <button
                type="button"
                className="inspector-action is-prominent"
                data-testid="inspector-transcribe"
                data-tip={transcribeReason ?? '用上面选的模型重新转写这一场'}
                disabled={transcribeDisabled}
                onClick={onTranscribe}
              >
                <Icon name={selectedModel === 'qwen' ? 'cloud' : 'refresh'} size={16} />
                <span>{mainLabel}</span>
              </button>
            )}
            {previousDoc ? (
              <button
                type="button"
                className="inspector-action"
                data-testid="inspector-restore"
                data-tip="撤回到上一版逐字稿"
                disabled={locked || recordingThis}
                onClick={onRestorePrevious}
              >
                <Icon name="history" size={16} />
                <span>恢复上一版</span>
              </button>
            ) : null}
          </div>
          <div className="inspector-hint">
            {selectedModel === 'qwen' ? '只影响这一场。Qwen 会把音轨发到阿里云百炼。' : '只影响这一场；默认模型在设置里改。'}
          </div>
        </section>

        {hasSegments ? (
          <section className="inspector-section">
            <div className="inspector-section-title">校对</div>
            <div className="inspector-card">
              <button
                type="button"
                className="inspector-action"
                data-testid="inspector-find-replace"
                data-tip="批量替换逐字稿里的文字"
                disabled={locked}
                onClick={onOpenReplace}
              >
                <Icon name="search" size={16} />
                <span>查找替换…</span>
              </button>
              <button
                type="button"
                className="inspector-action"
                data-testid="inspector-proof"
                data-tip="用最新术语库再校对一遍"
                disabled={locked}
                onClick={onProof}
              >
                <Icon name="bookOpen" size={16} />
                <span>按术语库重新校对</span>
              </button>
              {onOpenEchoReview ? (
                <button
                  type="button"
                  className="inspector-action"
                  data-testid="inspector-echo-review"
                  data-tip="分别回听两条音轨，确认保留还是收起重复行"
                  disabled={locked}
                  onClick={onOpenEchoReview}
                >
                  <Icon name="wave" size={16} />
                  <span>双轨复核…</span>
                </button>
              ) : null}
              {hasReplacementUndo ? (
                <button
                  type="button"
                  className="inspector-action"
                  data-testid="inspector-undo-replace"
                  data-tip="撤回最近一次批量替换"
                  disabled={locked}
                  onClick={onUndoReplacement}
                >
                  <Icon name="undo" size={16} />
                  <span>撤销上次批量替换</span>
                </button>
              ) : null}
            </div>
          </section>
        ) : null}
      </div>
    </div>
  );
}

export default Inspector;
