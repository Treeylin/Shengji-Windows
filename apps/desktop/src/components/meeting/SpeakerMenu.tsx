import { useEffect, useRef, useState } from 'react';
import { invokePort } from '@/api/bridge';
import type { Doc, Profile, Segment, Speaker } from '@/api/contracts';
import type { ProfileExt } from '@/api/extensions';
import {
  digitTargetFor,
  duplicateSpeaker,
  keycapForTarget,
  planRename,
  runSegmentIds,
  speakerColor,
  speakerTargets,
  validateSpeakerName,
  type RenameScope,
  type SpeakerTarget,
} from '@/lib/speaker';
import { useAppStore } from '@/store/app';
import { Icon } from '@/components/icons';
import { Button, IconButton, Menu, Modal, Popup, Segmented, cx } from '@/components/ui';
import { isEditableTarget } from '@/lib/escape';

function isActiveJob(stage: string): boolean {
  return stage !== 'complete' && stage !== 'failed' && stage !== 'cancelled';
}

function isTextInput(element: EventTarget | null): boolean {
  if (element instanceof HTMLElement) {
    if (element.isContentEditable || element.tagName === 'TEXTAREA' || element.tagName === 'SELECT') return true;
    if (element.tagName === 'INPUT') return true;
  }
  return isEditableTarget(element);
}

/* ============================== 说话人浮窗 ============================== */

export interface SpeakerMenuProps {
  open: boolean;
  anchor: DOMRect | null;
  segment: Segment | null;
  doc: Doc | null;
  segments: Segment[];
  profiles: ProfileExt[];
  locked?: boolean;
  onClose: () => void;
  onManage: () => void;
}

export function SpeakerMenu({ open, anchor, segment, doc, segments, profiles, locked = false, onClose, onManage }: SpeakerMenuProps): JSX.Element | null {
  const askConfirm = useAppStore((s) => s.askConfirm);
  const showToast = useAppStore((s) => s.showToast);
  const applyDocResult = useAppStore((s) => s.applyDocResult);
  const refreshMeeting = useAppStore((s) => s.refreshMeeting);
  const refreshVoice = useAppStore((s) => s.refreshVoice);

  const current: Speaker | null = segment && doc ? doc.speakers.find((s) => s.id === segment.speakerId) ?? null : null;
  const speakerSegments = current && segment ? segments.filter((s) => s.speakerId === current.id) : [];
  const targets = doc ? speakerTargets(doc.speakers, current?.id ?? null) : [];
  const run = segment ? runSegmentIds(segments, segment.id, true) : { ids: [], following: 0 };
  const runLen = run.following;
  const hasProfile = current ? profiles.some((p) => p.name.toLowerCase() === current.name.toLowerCase()) : false;
  const candidateProfile = current?.match === 'candidate' && current.profileId ? profiles.find((p) => p.id === current.profileId) ?? null : null;

  const [name, setName] = useState('');
  const [scope, setScope] = useState<RenameScope>('all');
  const [includeRun, setIncludeRun] = useState(false);
  const [voicePickerOpen, setVoicePickerOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!open || !segment || !doc) return;
    const cur = doc.speakers.find((s) => s.id === segment.speakerId) ?? null;
    setName(cur?.name ?? '');
    setScope('all');
    setIncludeRun(false);
    setVoicePickerOpen(false);
    setError(null);
    setBusy(false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, segment?.id, doc?.id]);

  if (!open || !segment || !doc || !anchor) return null;
  const clean = name.trim();
  const duplicate = current ? duplicateSpeaker(doc.speakers, clean, current.id) : null;
  const canSubmitRename = Boolean(current && clean && clean !== current.name && !locked && !busy);

  const finishDoc = async (nextDoc: Doc, toast?: string, close = true): Promise<void> => {
    await applyDocResult(nextDoc);
    refreshMeeting();
    if (toast) showToast(toast, 'success');
    if (close) onClose();
  };

  const doAssign = async (target: SpeakerTarget): Promise<void> => {
    if (locked || busy) return;
    setBusy(true);
    setError(null);
    const ids = runSegmentIds(segments, segment.id, includeRun && runLen > 0).ids;
    const res = await invokePort('speaker.assign', { versionId: doc.id, segmentIds: ids, speakerId: target.id }, doc.revision);
    setBusy(false);
    if (!res.ok) {
      setError(res.error.message);
      return;
    }
    await finishDoc(res.data);
  };

  const doRename = async (): Promise<void> => {
    if (!current || !canSubmitRename) return;
    const plan = planRename({ cleanName: name, scope, current, speakers: doc.speakers, segmentId: segment.id });
    if (plan.type === 'noop') return;
    setBusy(true);
    setError(null);
    if (plan.type === 'rename') {
      const res = await invokePort('speaker.save', { versionId: doc.id, speakerId: plan.speakerId, name: plan.name }, doc.revision);
      setBusy(false);
      if (!res.ok) {
        setError(res.error.message);
        return;
      }
      await finishDoc(res.data, `已改名为「${plan.name}」`);
      return;
    }
    if (plan.type === 'merge') {
      const res = await invokePort('speaker.merge', { versionId: doc.id, from: plan.from, to: plan.to, confirm: true }, doc.revision);
      setBusy(false);
      if (!res.ok) {
        setError(res.error.message);
        return;
      }
      await finishDoc(res.data, '已合并说话人');
      return;
    }
    if (plan.type === 'assign') {
      const res = await invokePort('speaker.assign', { versionId: doc.id, segmentIds: plan.segmentIds, speakerId: plan.speakerId }, doc.revision);
      setBusy(false);
      if (!res.ok) {
        setError(res.error.message);
        return;
      }
      await finishDoc(res.data);
      return;
    }
    // create + assign（只改这一段）
    const created = await invokePort('speaker.save', { versionId: doc.id, name: plan.name }, doc.revision);
    if (!created.ok) {
      setBusy(false);
      setError(created.error.message);
      return;
    }
    const newSpeaker = created.data.speakers.find((s) => s.name === plan.name && !doc.speakers.some((old) => old.id === s.id));
    if (!newSpeaker) {
      setBusy(false);
      await finishDoc(created.data);
      return;
    }
    const assigned = await invokePort(
      'speaker.assign',
      { versionId: created.data.id, segmentIds: [plan.segmentId], speakerId: newSpeaker.id },
      created.data.revision,
    );
    setBusy(false);
    if (!assigned.ok) {
      setError(assigned.error.message);
      return;
    }
    await finishDoc(assigned.data);
  };

  const doRemember = async (): Promise<void> => {
    if (!current || busy || locked) return;
    const ok = await askConfirm({
      title: `记住「${current.name}」的声音？`,
      message: hasProfile
        ? '请确认是同一位说话人，并已获得同意。这次确认的发言会补充到现有本机档案。'
        : '请先确认这位说话人同意。声迹会保存本次已确认的发言样本，在后续会议中继续验证。',
      confirmLabel: '记住声音',
      cancelLabel: '取消',
      icon: 'voice',
      testId: 'remember-voice-dialog',
    });
    if (!ok) return;
    setBusy(true);
    setError(null);
    const consent = await invokePort('consent.issue', { purpose: 'voice', target: 'voiceprint', scope: '本地声纹与本人采样' });
    if (!consent.ok || consent.data === null) {
      setBusy(false);
      setError(consent.ok ? '未同意保存声纹，已取消。' : consent.error.message);
      return;
    }
    const res = await invokePort('voice.learn', { versionId: doc.id, speakerId: current.id, consentId: consent.data });
    setBusy(false);
    if (!res.ok) {
      setError(res.error.message);
      return;
    }
    await refreshVoice();
    refreshMeeting();
    const profile = res.data;
    showToast(
      profile.sampleCount <= 1
        ? `已记录「${current.name}」，声纹待验证。等有清晰的独立发言后可补录。`
        : `已保存「${current.name}」的声纹样本，待跨会议验证。`,
      'success',
    );
    onClose();
  };

  const doVoiceReview = async (accept: boolean): Promise<void> => {
    if (!current || !candidateProfile || busy || locked) return;
    setBusy(true);
    setError(null);
    const res = await invokePort('voice.review', {
      versionId: doc.id,
      speakerId: current.id,
      profileId: candidateProfile.id,
      accept,
    });
    setBusy(false);
    if (!res.ok) {
      setError(res.error.message);
      return;
    }
    await finishDoc(res.data, accept ? `已确认「${current.name}」的 ${speakerSegments.length} 段发言。` : '已忽略声纹匹配。');
  };

  const doChooseProfile = async (profile: Profile): Promise<void> => {
    if (busy || locked) return;
    const ok = await askConfirm({
      title: `确认是「${profile.name}」？`,
      message: `将${current ? `「${current.name}」的${scope === 'all' ? `全部 ${speakerSegments.length} 段` : '选中的这一段'}发言` : '选中的这一段发言'}标为「${profile.name}」。请确认这些发言属于同一人，且已获得本人同意。可用片段会补充到已有的本机声纹档案。`,
      confirmLabel: '确认归属并补充声纹',
      cancelLabel: '取消',
      icon: 'voice',
      testId: 'confirm-voice-dialog',
    });
    if (!ok) return;
    setBusy(true);
    setError(null);
    const consent = await invokePort('consent.issue', { purpose: 'voice', target: profile.id, scope: '本地声纹与本人采样' });
    if (!consent.ok || consent.data === null) {
      setBusy(false);
      setError(consent.ok ? '未同意关联声纹，已取消。' : consent.error.message);
      return;
    }
    const ids = current && scope === 'all' && speakerSegments.length > 0 ? speakerSegments.map((s) => s.id) : [segment.id];
    const res = await invokePort('voice.bind', {
      versionId: doc.id,
      segmentIds: ids,
      profileId: profile.id,
      consentId: consent.data,
    });
    setBusy(false);
    if (!res.ok) {
      setError(res.error.message);
      return;
    }
    await finishDoc(
      res.data,
      `已确认「${current?.name ?? '待确认'}」的 ${ids.length} 段发言。${profile.verified ? '声纹已跨会验证。' : '已记录到本机声纹，待跨会验证。'}`,
    );
  };

  const handleKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (busy || locked) return;
    if (event.nativeEvent.isComposing) return;
    if (isTextInput(event.target)) return;
    const target = digitTargetFor(event.key, targets, { inputFocused: false, composing: false });
    if (target) {
      event.preventDefault();
      event.stopPropagation();
      void doAssign(target);
    }
  };

  const hint = (() => {
    if (!current) return null;
    if (scope === 'one') {
      const nextName = clean || '新名字';
      return clean && clean !== current.name
        ? `回车生效，只这一段改成「${nextName}」，其他段仍是 ${current.name}`
        : `回车生效，只这一段换成新名字，其他段仍是 ${current.name}`;
    }
    if (duplicate) return null;
    return `回车生效，${current.name} 的所有段落一起改`;
  })();

  return (
    <Popup
      open={open}
      onClose={onClose}
      anchor={anchor}
      ariaLabel="更改说话人"
      testId="speaker-menu"
      width={290}
      className="speaker-menu"
      initialFocus="container"
      onKeyDown={handleKeyDown}
    >
      <div className="speaker-menu-inner">
        {candidateProfile && current ? (
          <>
            <div className="speaker-candidate">
              <div className="speaker-candidate-title">
                <Icon name="wave" size={15} />
                <span>可能是 {candidateProfile.name}</span>
              </div>
              <div className="speaker-candidate-actions">
                <Button variant="secondary" size="sm" disabled={busy || locked} onClick={() => void doVoiceReview(true)} data-testid="speaker-candidate-confirm">
                  确认是 {candidateProfile.name}
                </Button>
                <Button variant="ghost" size="sm" disabled={busy || locked} onClick={() => void doVoiceReview(false)} data-testid="speaker-candidate-ignore">
                  忽略匹配
                </Button>
              </div>
            </div>
            <hr className="sep" />
          </>
        ) : null}

        {current ? (
          <>
            <div className="speaker-section">
              <div className="speaker-caption">改名</div>
              <div className="speaker-rename-row">
                <span className="speaker-dot" style={{ background: speakerColor(doc.speakers, current.id) }} />
                <input
                  className="speaker-rename-input"
                  data-testid="speaker-rename-input"
                  aria-label="说话人名称"
                  placeholder={current.name}
                  value={name}
                  disabled={locked || busy}
                  onChange={(event) => setName(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
                    if (event.key === 'Enter') {
                      event.preventDefault();
                      event.stopPropagation();
                      void doRename();
                    } else if (event.key === 'Escape') {
                      event.preventDefault();
                      event.stopPropagation();
                      onClose();
                    }
                  }}
                />
                <button
                  type="button"
                  className="speaker-confirm-btn"
                  data-testid="speaker-rename-confirm"
                  disabled={!canSubmitRename}
                  aria-disabled={!canSubmitRename || undefined}
                  data-tip={!canSubmitRename ? '输入新名字后确定' : '保存新名字'}
                  onClick={() => void doRename()}
                >
                  {busy ? '…' : '确定'}
                </button>
              </div>
              {speakerSegments.length > 1 ? (
                <div className="speaker-scope">
                  <Segmented
                    ariaLabel="改名范围"
                    size="sm"
                    value={scope}
                    onChange={(next) => setScope(next)}
                    options={[
                      { value: 'all', label: `全部 ${speakerSegments.length} 段`, testId: 'speaker-scope-all' },
                      { value: 'one', label: '只改这一段', testId: 'speaker-scope-one' },
                    ]}
                  />
                </div>
              ) : null}
              {scope === 'all' && duplicate ? (
                <button
                  type="button"
                  className="link-btn speaker-dup-link"
                  disabled={locked || busy}
                  data-testid="speaker-merge-duplicate"
                  data-tip="合并成同一位说话人"
                  onClick={() => {
                    if (locked || busy || !current) return;
                    setBusy(true);
                    setError(null);
                    void invokePort('speaker.merge', { versionId: doc.id, from: current.id, to: duplicate.id, confirm: true }, doc.revision).then(async (res) => {
                      setBusy(false);
                      if (!res.ok) {
                        setError(res.error.message);
                        return;
                      }
                      await finishDoc(res.data, '已合并说话人');
                    });
                  }}
                >
                  <Icon name="merge" size={13} />
                  已有「{duplicate.name}」，把 {current.name} 合并过去
                </button>
              ) : hint ? (
                <div className="speaker-hint">{hint}</div>
              ) : null}
            </div>
            {current.confirmed ? (
              <button
                type="button"
                className="link-btn speaker-voice-link"
                data-testid="speaker-remember"
                data-tip="保存在本机，供后续会议匹配"
                disabled={locked || busy}
                onClick={() => void doRemember()}
              >
                <Icon name="wave" size={13} />
                {hasProfile ? '补充声纹样本…' : '记住声音…'}
              </button>
            ) : null}
            <hr className="sep" />
          </>
        ) : null}

        {profiles.length > 0 ? (
          <div className="speaker-voice-picker">
            <button
              type="button"
              className="speaker-voice-btn"
              data-testid="speaker-voice-picker"
              data-tip="从声纹库选择已记住的人"
              aria-expanded={voicePickerOpen}
              disabled={locked || busy}
              onClick={() => setVoicePickerOpen((v) => !v)}
            >
              <Icon name="wave" size={15} />
              <span>从声纹库选择</span>
              <Icon name={voicePickerOpen ? 'chevronUp' : 'chevronDown'} size={14} />
            </button>
            {voicePickerOpen ? (
              <div className="speaker-voice-list" role="group" aria-label="声纹库">
                {profiles.map((profile) => (
                  <button
                    key={profile.id}
                    type="button"
                    className="speaker-voice-item"
                    data-testid={`speaker-voice-${profile.id}`}
                    disabled={locked || busy}
                    onClick={() => {
                      setVoicePickerOpen(false);
                      void doChooseProfile(profile);
                    }}
                  >
                    <Icon name="user" size={15} />
                    <span>{profile.name}</span>
                    <span className="speaker-voice-meta">{profile.verified ? '已跨会验证' : '待验证'}</span>
                  </button>
                ))}
              </div>
            ) : null}
          </div>
        ) : null}

        <div className="speaker-section">
          <div className="speaker-target-head">
            <span className="speaker-caption">这段改给</span>
            {runLen > 0 ? (
              <label className="speaker-run-check">
                <input
                  type="checkbox"
                  checked={includeRun}
                  disabled={locked || busy}
                  onChange={(event) => setIncludeRun(event.target.checked)}
                  data-testid="speaker-include-run"
                />
                <span>连同后面 {runLen} 段</span>
              </label>
            ) : null}
          </div>
          <div className="speaker-targets">
            {targets.map((target) => (
              <button
                key={target.id ?? 'unconfirmed'}
                type="button"
                className="speaker-target"
                data-testid={`speaker-target-${target.id ?? 'unconfirmed'}`}
                aria-disabled={locked || busy || undefined}
                data-tip={target.id === null ? '改为待确认，稍后再分人' : `把这段改给 ${target.name}`}
                onClick={() => void doAssign(target)}
              >
                <span
                  className="speaker-dot"
                  style={{ background: target.id === null ? 'var(--text-tertiary)' : speakerColor(doc.speakers, target.id) }}
                />
                <span className="speaker-target-name">{target.name}</span>
                {keycapForTarget(target) ? <kbd className="keycap keycap-sm">{keycapForTarget(target)}</kbd> : null}
              </button>
            ))}
          </div>
        </div>

        {error ? (
          <div className="inline-error" role="alert" data-testid="speaker-menu-error">
            <Icon name="warning" size={14} />
            <span>{error}</span>
          </div>
        ) : null}
        {locked ? <div className="speaker-hint">转写或整理完成后才能调整说话人。</div> : null}

        <hr className="sep" />
        <div className="speaker-menu-foot">
          <span className="speaker-foot-hint">{targets.length > 0 ? '按数字键快速改给' : ''}</span>
          <button
            type="button"
            className="link-btn"
            data-testid="speaker-manage-link"
            data-tip="打开本场说话人列表"
            onClick={() => {
              onClose();
              window.setTimeout(onManage, 0);
            }}
          >
            管理全部说话人…
          </button>
        </div>
      </div>
    </Popup>
  );
}

/* ============================== 管理全部说话人 ============================== */

interface ManageRowProps {
  speaker: Speaker;
  count: number;
  speakers: Speaker[];
  profiles: ProfileExt[];
  disabled: boolean;
  autoFocus: boolean;
  onRename: (speaker: Speaker, name: string) => Promise<boolean>;
  onMerge: (from: Speaker, to: Speaker) => Promise<void>;
  onVoice: (speaker: Speaker, profile: Profile) => Promise<void>;
  onRemove: (speaker: Speaker) => Promise<void>;
}

function ManageSpeakerRow({ speaker, count, speakers, profiles, disabled, autoFocus, onRename, onMerge, onVoice, onRemove }: ManageRowProps): JSX.Element {
  const [draft, setDraft] = useState(speaker.name);
  const [mergeOpen, setMergeOpen] = useState(false);
  const [voiceOpen, setVoiceOpen] = useState(false);
  const mergeRef = useRef<HTMLSpanElement>(null);
  const voiceRef = useRef<HTMLSpanElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const committing = useRef(false);

  useEffect(() => {
    setDraft(speaker.name);
  }, [speaker.name]);

  useEffect(() => {
    if (autoFocus && inputRef.current) {
      inputRef.current.focus();
      inputRef.current.select();
    }
  }, [autoFocus]);

  const commit = async () => {
    if (committing.current) return;
    const clean = draft.trim();
    if (!clean || clean === speaker.name) {
      setDraft(speaker.name);
      return;
    }
    committing.current = true;
    const ok = await onRename(speaker, clean);
    committing.current = false;
    if (!ok) setDraft(speaker.name);
  };

  return (
    <div className="manage-row" data-testid={`manage-row-${speaker.id}`}>
      <span className="speaker-dot" style={{ background: speakerColor(speakers, speaker.id) }} />
      <input
        ref={inputRef}
        className="manage-name-input"
        value={draft}
        disabled={disabled}
        placeholder={speaker.name}
        aria-label={`修改 ${speaker.name}`}
        data-testid={`manage-name-${speaker.id}`}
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
      <span className="manage-count">{count} 段</span>
      {count > 0 && profiles.length > 0 ? (
        <span ref={voiceRef} className="manage-action">
          <IconButton
            icon="wave"
            label={`为${speaker.name}选择已有声纹`}
            tip="选择已有声纹"
            tone="primary"
            iconSize={15}
            disabled={disabled}
            onClick={() => setVoiceOpen((v) => !v)}
          />
          <Menu
            open={voiceOpen}
            onClose={() => setVoiceOpen(false)}
            anchor={voiceRef}
            ariaLabel="选择已有声纹"
            width={220}
            align="end"
            items={profiles.map((profile) => ({
              id: profile.id,
              label: profile.name,
              icon: 'user',
              onSelect: () => {
                void onVoice(speaker, profile);
              },
            }))}
          />
        </span>
      ) : null}
      {count === 0 ? (
        <IconButton
          icon="trash"
          label={`删除 ${speaker.name}`}
          tip="删除这位说话人"
          tone="danger"
          iconSize={15}
          disabled={disabled}
          onClick={() => void onRemove(speaker)}
        />
      ) : speakers.length > 1 ? (
        <span ref={mergeRef} className="manage-action">
          <IconButton
            icon="merge"
            label={`合并 ${speaker.name}`}
            tip="合并到其他说话人"
            iconSize={15}
            disabled={disabled}
            onClick={() => setMergeOpen((v) => !v)}
          />
          <Menu
            open={mergeOpen}
            onClose={() => setMergeOpen(false)}
            anchor={mergeRef}
            ariaLabel={`把 ${speaker.name} 的段落合并到`}
            width={230}
            align="end"
            items={[
              { id: 'heading', heading: `把 ${speaker.name} 的段落合并到` },
              ...speakers
                .filter((target) => target.id !== speaker.id)
                .map((target) => ({
                  id: target.id,
                  label: target.name,
                  icon: 'merge' as const,
                  onSelect: () => {
                    void onMerge(speaker, target);
                  },
                })),
            ]}
          />
        </span>
      ) : null}
    </div>
  );
}

export interface ManagePeopleProps {
  open: boolean;
  doc: Doc | null;
  segments: Segment[];
  profiles: ProfileExt[];
  onClose: () => void;
}

export function ManagePeople({ open, doc, segments, profiles, onClose }: ManagePeopleProps): JSX.Element | null {
  const jobs = useAppStore((s) => s.jobs);
  const askConfirm = useAppStore((s) => s.askConfirm);
  const showToast = useAppStore((s) => s.showToast);
  const applyDocResult = useAppStore((s) => s.applyDocResult);
  const refreshMeeting = useAppStore((s) => s.refreshMeeting);
  const refreshJobs = useAppStore((s) => s.refreshJobs);
  const refreshVoice = useAppStore((s) => s.refreshVoice);
  const [feedback, setFeedback] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [focusId, setFocusId] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setFeedback(null);
    setBusy(false);
    setFocusId(null);
  }, [open, doc?.id]);

  if (!open || !doc) return null;

  const meetingId = doc.meetingId;
  const processing = jobs.some((j) => j.meetingId === meetingId && isActiveJob(j.stage));
  const reidentifying = jobs.some((j) => j.meetingId === meetingId && j.kind === 'reidentify' && isActiveJob(j.stage));
  const disabled = processing || busy;
  const counts = new Map<string, number>();
  for (const speaker of doc.speakers) counts.set(speaker.id, 0);
  for (const seg of segments) {
    if (seg.speakerId) counts.set(seg.speakerId, (counts.get(seg.speakerId) ?? 0) + 1);
  }

  const commitDoc = async (nextDoc: Doc): Promise<void> => {
    await applyDocResult(nextDoc);
    refreshMeeting();
  };

  const rename = async (speaker: Speaker, name: string): Promise<boolean> => {
    const invalid = validateSpeakerName(name);
    if (invalid) {
      setFeedback(invalid);
      return false;
    }
    setBusy(true);
    setFeedback(null);
    const res = await invokePort('speaker.save', { versionId: doc.id, speakerId: speaker.id, name }, doc.revision);
    setBusy(false);
    if (!res.ok) {
      setFeedback(res.error.message);
      return false;
    }
    await commitDoc(res.data);
    setFeedback(null);
    return true;
  };

  const remove = async (speaker: Speaker): Promise<void> => {
    setBusy(true);
    setFeedback(null);
    const res = await invokePort('speaker.remove', { versionId: doc.id, speakerId: speaker.id }, doc.revision);
    setBusy(false);
    if (!res.ok) {
      setFeedback(res.error.message);
      return;
    }
    await commitDoc(res.data);
    setFeedback(`已删除未使用的说话人「${speaker.name}」。`);
  };

  const merge = async (from: Speaker, to: Speaker): Promise<void> => {
    const fromCount = counts.get(from.id) ?? 0;
    const toCount = counts.get(to.id) ?? 0;
    const ok = await askConfirm({
      title: '合并说话人？',
      message: `将「${from.name}」的 ${fromCount} 段发言合并到「${to.name}」。合并后「${to.name}」共有 ${fromCount + toCount} 段，保留来源映射。`,
      confirmLabel: '合并',
      icon: 'merge',
      testId: 'merge-speaker-dialog',
    });
    if (!ok) return;
    setBusy(true);
    setFeedback(null);
    const res = await invokePort('speaker.merge', { versionId: doc.id, from: from.id, to: to.id, confirm: true }, doc.revision);
    setBusy(false);
    if (!res.ok) {
      setFeedback(res.error.message);
      return;
    }
    await commitDoc(res.data);
    setFeedback(`已将「${from.name}」合并到「${to.name}」。`);
    showToast('已合并说话人', 'success');
  };

  const bindVoice = async (speaker: Speaker, profile: Profile): Promise<void> => {
    const ids = segments.filter((s) => s.speakerId === speaker.id).map((s) => s.id);
    if (ids.length === 0) return;
    const ok = await askConfirm({
      title: `确认是「${profile.name}」？`,
      message: `将「${speaker.name}」的全部 ${ids.length} 段发言标为「${profile.name}」。请确认这些发言属于同一人，且已获得本人同意。可用片段会补充到已有的本机声纹档案。`,
      confirmLabel: '确认归属并补充声纹',
      icon: 'voice',
      testId: 'manage-voice-dialog',
    });
    if (!ok) return;
    setBusy(true);
    setFeedback(null);
    const consent = await invokePort('consent.issue', { purpose: 'voice', target: profile.id, scope: '本地声纹与本人采样' });
    if (!consent.ok || consent.data === null) {
      setBusy(false);
      setFeedback(consent.ok ? '未同意关联声纹，已取消。' : consent.error.message);
      return;
    }
    const res = await invokePort('voice.bind', { versionId: doc.id, segmentIds: ids, profileId: profile.id, consentId: consent.data });
    setBusy(false);
    if (!res.ok) {
      setFeedback(res.error.message);
      return;
    }
    await commitDoc(res.data);
    await refreshVoice();
    setFeedback(`已确认「${speaker.name}」的 ${ids.length} 段发言。${profile.verified ? '声纹已跨会验证。' : '已记录到本机声纹，待跨会验证。'}`);
  };

  const addSpeaker = async (): Promise<void> => {
    if (disabled) return;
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
    const created = res.data.speakers.find((s) => s.name === name && !doc.speakers.some((old) => old.id === s.id));
    await commitDoc(res.data);
    setFocusId(created?.id ?? null);
    setFeedback(`已新建说话人「${name}」。`);
  };

  const reidentify = async (): Promise<void> => {
    if (disabled || reidentifying) return;
    setFeedback(null);
    const res = await invokePort('speaker.reidentify', { meetingId, versionId: doc.id });
    if (!res.ok) {
      setFeedback(res.error.message);
      return;
    }
    setFeedback('正在重新识别说话人…');
    void refreshJobs();
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="管理全部说话人"
      width={482}
      height={450}
      testId="manage-speakers-modal"
      ariaLabel="管理全部说话人"
      headerExtra={
        <Button variant="secondary" size="sm" onClick={onClose} data-testid="manage-done">
          完成
        </Button>
      }
      footer={
        <div className="manage-foot-wrap">
          {feedback ? (
            <div className="manage-feedback" role="status" data-testid="manage-feedback">
              {feedback}
            </div>
          ) : null}
          <div className="manage-foot">
            <Button variant="secondary" size="sm" icon="plus" disabled={disabled} disabledReason={disabled ? '转写中，完成后再新增说话人。' : undefined} onClick={() => void addSpeaker()} data-testid="manage-add">
              新增说话人
            </Button>
            <span className="spacer" />
            <Button
              variant="secondary"
              size="sm"
              icon="personWave"
              busy={reidentifying}
              disabled={disabled || segments.length === 0}
              disabledReason={segments.length === 0 ? '转写后可以重新识别说话人。' : processing && !reidentifying ? '转写中，完成后再重新识别。' : undefined}
              onClick={() => void reidentify()}
              data-testid="manage-reidentify"
            >
              {reidentifying ? '正在识别说话人…' : '重新识别说话人'}
            </Button>
          </div>
        </div>
      }
    >
      <p className="manage-desc">
        {profiles.length === 0
          ? '点名字改名，或合并同一人的发言。记住声音后可从声纹库选择。'
          : '点名字改名，点声纹图标从库中选择。这里的修改作用于该说话人的全部发言。'}
      </p>
      <div className={cx('manage-list', disabled && 'is-disabled')} data-testid="manage-list">
        {doc.speakers.length === 0 ? (
          <div className="manage-empty">还没有说话人。转写后可以在这里改名、合并。</div>
        ) : (
          doc.speakers.map((speaker, index) => (
            <div key={speaker.id} className="manage-row-wrap">
              <ManageSpeakerRow
                speaker={speaker}
                count={counts.get(speaker.id) ?? 0}
                speakers={doc.speakers}
                profiles={profiles}
                disabled={disabled}
                autoFocus={focusId === speaker.id}
                onRename={rename}
                onMerge={merge}
                onVoice={bindVoice}
                onRemove={remove}
              />
              {index < doc.speakers.length - 1 ? <div className="manage-divider" /> : null}
            </div>
          ))
        )}
      </div>
    </Modal>
  );
}

export default SpeakerMenu;
