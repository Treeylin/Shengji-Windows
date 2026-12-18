import { useEffect, useMemo, useRef, useState } from 'react';
import { invokePort } from '@/api/bridge';
import type { Assignment, Citation, Doc, Entry, Job, Meeting, Minutes, Segment, Speaker, Template } from '@/api/contracts';
import type { ExtendedPreferences, MinutesExt } from '@/api/extensions';
import { formatClock, formatDateTime, summaryProviderLabel, summaryTargetHost } from '@/lib/format';
import { faultMessage, isNeedsConfirmation, needsConfirmationConfirmOptions } from '@/lib/fault';
import { isAssetInstalled } from '@/lib/models';
import { MarkdownBlocks } from '@/lib/markdown';
import { useAppStore } from '@/store/app';
import { Icon } from '@/components/icons';
import { Banner, Button, Menu, Modal, Popup, ProgressBar, Spinner, cx, type MenuItem } from '@/components/ui';
import { ModelDownloadRow } from '@/components/ModelRow';

function isActiveJob(stage: string): boolean {
  return stage !== 'complete' && stage !== 'failed' && stage !== 'cancelled';
}

/* ============================== 负责人核对 ============================== */

interface OwnerReviewProps {
  minutes: MinutesExt;
  speakers: Speaker[];
  readOnly: boolean;
  expanded: boolean;
  onToggle: () => void;
  onJump: (citation: Citation) => void;
}

function OwnerReview({ minutes, speakers, readOnly, expanded, onToggle, onJump }: OwnerReviewProps): JSX.Element {
  const showToast = useAppStore((s) => s.showToast);
  const refreshMeeting = useAppStore((s) => s.refreshMeeting);
  const [draft, setDraft] = useState<Map<string, Assignment>>(new Map());
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [picker, setPicker] = useState<{ taskId: string; rect: DOMRect } | null>(null);

  useEffect(() => {
    setDraft(new Map());
    setError(null);
    setPicker(null);
    setSaving(false);
  }, [minutes.id, minutes.revision]);

  const speakerName = useMemo(() => new Map(speakers.map((s) => [s.id, s.name])), [speakers]);
  const tasks = minutes.tasks;
  const dirty = draft.size > 0;

  const draftFor = (taskId: string): Assignment | undefined => draft.get(taskId);

  const effectiveOwners = (taskId: string): string[] | null => {
    const d = draft.get(taskId);
    if (!d) return null;
    if (d.operation === 'restoreAuto') return null;
    return d.speakerIds;
  };

  const setTaskDraft = (taskId: string, next: Assignment | null) => {
    setDraft((prev) => {
      const map = new Map(prev);
      if (next) map.set(taskId, next);
      else map.delete(taskId);
      return map;
    });
    setError(null);
  };

  const confirmCandidate = (task: Minutes['tasks'][number]) => {
    setTaskDraft(task.id, { taskId: task.id, operation: 'set', speakerIds: [...task.owners] });
  };

  const restoreAuto = (taskId: string) => {
    setTaskDraft(taskId, { taskId, operation: 'restoreAuto', speakerIds: [] });
  };

  const toggleOwner = (task: Minutes['tasks'][number], speakerId: string) => {
    const current = effectiveOwners(task.id) ?? task.owners;
    const next = current.includes(speakerId) ? current.filter((id) => id !== speakerId) : [...current, speakerId];
    const unchanged = next.length === task.owners.length && next.every((id) => task.owners.includes(id));
    if (unchanged) {
      setTaskDraft(task.id, null);
    } else {
      setTaskDraft(task.id, { taskId: task.id, operation: 'set', speakerIds: next });
    }
  };

  const save = async () => {
    if (!dirty || saving || readOnly) return;
    setSaving(true);
    setError(null);
    const changes = Array.from(draft.values()).map((d) => ({
      taskId: d.taskId,
      operation: d.operation,
      speakerIds: d.operation === 'set' ? d.speakerIds : [],
    }));
    const res = await invokePort('minutes.owner', { summaryId: minutes.id, changes }, minutes.revision);
    setSaving(false);
    if (!res.ok) {
      const message =
        res.error.code === 'OWNER_UNCERTAIN' || res.error.code === 'EVIDENCE_STALE'
          ? `会议资料在复核负责人时已变化，请重新生成。${res.error.message}`
          : res.error.code === 'STALE_REVISION'
            ? '纪要已变化，请刷新后重试。'
            : res.error.message;
      setError(message);
      return;
    }
    setDraft(new Map());
    await refreshMeeting();
    showToast('已更新负责人，旧纪要已保留', 'success');
  };

  const pickerTask = picker ? tasks.find((t) => t.id === picker.taskId) ?? null : null;

  return (
    <div className="owner-panel" data-testid="owner-panel">
      <button
        type="button"
        className="owner-bar"
        aria-expanded={expanded}
        data-testid="owner-bar"
        onClick={onToggle}
      >
        <Icon name={expanded ? 'chevronDown' : 'chevronRight'} size={16} />
        <Icon name="personWave" size={19} />
        <span className="owner-bar-title">核对负责人 · {tasks.length} 条待办</span>
      </button>
      {expanded ? (
        <div className="owner-body">
          <p className="owner-hint">
            按时间回听，可选多人。候选人需单独确认。要给编号命名，请在右侧说话人面板修改，已关联的待办会同步更新。
          </p>
          {readOnly ? <div className="owner-readonly">旧版纪要只读；回到当前版本后才能修改负责人。</div> : null}
          {tasks.length === 0 ? (
            <div className="owner-empty">没有需要核对负责人的待办。</div>
          ) : (
            <div className="owner-tasks">
              {tasks.map((task) => {
                const d = draftFor(task.id);
                const owners = effectiveOwners(task.id);
                const effective = owners ?? (d?.operation === 'restoreAuto' ? [] : task.owners);
                const names = effective.map((id) => speakerName.get(id) ?? '待确认');
                const status = d
                  ? '待保存'
                  : task.ownerState === 'manual'
                    ? '已人工确认'
                    : task.ownerState === 'candidate'
                      ? '候选需单独确认'
                      : task.ownerState === 'unknown'
                        ? '无证据，不凭空补人'
                        : '已确认';
                return (
                  <div key={task.id} className={cx('owner-task', d && 'is-dirty')} data-testid={`owner-task-${task.id}`}>
                    <div className="owner-task-main">
                      <div className="owner-task-text">{task.text}</div>
                      <div className="owner-task-meta">
                        <button
                          type="button"
                          className="owner-pick-btn"
                          data-testid={`owner-pick-${task.id}`}
                          disabled={readOnly}
                          aria-label={`选择负责人：${names.length > 0 ? names.join('、') : d?.operation === 'restoreAuto' ? '自动判断' : '未指定'}`}
                          onClick={(event) => {
                            const rect = event.currentTarget.getBoundingClientRect();
                            setPicker((prev) => (prev?.taskId === task.id ? null : { taskId: task.id, rect }));
                          }}
                        >
                          <Icon name="user" size={14} />
                          <span>{d?.operation === 'restoreAuto' ? '自动判断' : names.length > 0 ? names.join('、') : '选择负责人'}</span>
                          <Icon name="chevronDown" size={12} />
                        </button>
                        {task.ownerState === 'candidate' && !d ? (
                          <button type="button" className="owner-chip-btn" data-testid={`owner-confirm-candidate-${task.id}`} disabled={readOnly} onClick={() => confirmCandidate(task)}>
                            确认候选
                          </button>
                        ) : null}
                        {task.ownerState === 'manual' || (d && d.operation === 'set') ? (
                          <button type="button" className="link-btn owner-restore" data-testid={`owner-restore-${task.id}`} disabled={readOnly} onClick={() => restoreAuto(task.id)}>
                            恢复自动判断
                          </button>
                        ) : null}
                        <span className={cx('owner-status', status === '待保存' && 'is-dirty', status === '候选需单独确认' && 'is-warning')} data-testid={`owner-status-${task.id}`}>
                          {status}
                        </span>
                        {task.dueText ? <span className="owner-due">截止：{task.dueText}</span> : null}
                      </div>
                      <div className="owner-evidence">
                        {task.evidence.map((citation) => (
                          <button
                            key={`${citation.kind}${citation.ordinal}`}
                            type="button"
                            className="owner-evidence-link"
                            data-testid="owner-evidence"
                            data-tip={citation.quote ? `原话：${citation.quote}` : '回听原话'}
                            onClick={() => onJump(citation)}
                          >
                            <Icon name="play" size={10} />
                            {formatClock(citation.timeMs)}
                          </button>
                        ))}
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
          {error ? (
            <div className="inline-error" role="alert" data-testid="owner-error">
              <Icon name="warning" size={14} />
              {error}
            </div>
          ) : null}
          {!readOnly ? (
            <div className="owner-foot">
              <Button variant="ghost" size="sm" disabled={!dirty || saving} onClick={() => { setDraft(new Map()); setError(null); }} data-testid="owner-cancel">
                取消修改
              </Button>
              <Button variant="primary" size="sm" disabled={!dirty} busy={saving} onClick={() => void save()} data-testid="owner-save">
                保存 {draft.size} 项修改
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}
      <Popup
        open={Boolean(picker)}
        onClose={() => setPicker(null)}
        anchor={picker?.rect ?? null}
        ariaLabel="选择负责人"
        testId="owner-picker"
        width={250}
        initialFocus="container"
      >
        {pickerTask ? (
          <div className="owner-picker">
            <div className="owner-picker-title">选择负责人（可多选）</div>
            {speakers.length === 0 ? (
              <div className="owner-empty">还没有说话人，转写后才能选择负责人。</div>
            ) : (
              speakers.map((speaker) => {
                const current = effectiveOwners(pickerTask.id) ?? pickerTask.owners;
                const checked = current.includes(speaker.id);
                return (
                  <button
                    key={speaker.id}
                    type="button"
                    role="menuitemcheckbox"
                    aria-checked={checked}
                    className={cx('owner-picker-row', checked && 'is-checked')}
                    data-testid={`owner-option-${speaker.id}`}
                    onClick={() => toggleOwner(pickerTask, speaker.id)}
                  >
                    <span className="owner-picker-check">{checked ? <Icon name="check" size={14} /> : null}</span>
                    <span>{speaker.name}</span>
                  </button>
                );
              })
            )}
            <div className="owner-picker-foot">
              <Button variant="secondary" size="sm" onClick={() => setPicker(null)}>
                完成
              </Button>
            </div>
          </div>
        ) : null}
      </Popup>
    </div>
  );
}

/* ============================== AI 纪要页 ============================== */

export interface MinutesPageProps {
  meeting: Meeting;
  doc: Doc | null;
  segments: Segment[];
  entries: Entry[];
  minutes: MinutesExt | null;
  minutesHistory: MinutesExt[];
  jobs: Job[];
  templates: Template[];
  preferences: ExtendedPreferences | null;
  assets: import('@/api/contracts').Asset[];
  ownerExpanded: boolean;
  onOwnerExpandedChange: (expanded: boolean) => void;
  onJump: (citation: Citation) => void;
  onJumpError: (message: string) => void;
  onGoTranscript: () => void;
}

export function MinutesPage({
  meeting,
  doc,
  segments,
  entries,
  minutes,
  minutesHistory,
  jobs,
  templates,
  preferences,
  assets,
  ownerExpanded,
  onOwnerExpandedChange,
  onJump,
  onJumpError,
  onGoTranscript,
}: MinutesPageProps): JSX.Element {
  const askConfirm = useAppStore((s) => s.askConfirm);
  const showToast = useAppStore((s) => s.showToast);
  const copy = useAppStore((s) => s.copy);
  const openSettings = useAppStore((s) => s.openSettings);
  const refreshMeeting = useAppStore((s) => s.refreshMeeting);
  const refreshJobs = useAppStore((s) => s.refreshJobs);
  const minutesError = useAppStore((s) => s.minutesError);

  const [viewingHistoryId, setViewingHistoryId] = useState<string | null>(null);
  const [historyMenuOpen, setHistoryMenuOpen] = useState(false);
  const historyAnchor = useRef<HTMLSpanElement>(null);
  const [starting, setStarting] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [dismissedErrorJobId, setDismissedErrorJobId] = useState<string | null>(null);
  const [showOriginal, setShowOriginal] = useState(false);
  const [manualOpen, setManualOpen] = useState(false);
  const [manualText, setManualText] = useState('');
  const [manualSaving, setManualSaving] = useState(false);
  const [manualError, setManualError] = useState<string | null>(null);
  const manualInputRef = useRef<HTMLTextAreaElement>(null);
  const [adopting, setAdopting] = useState(false);
  const [adoptError, setAdoptError] = useState<string | null>(null);
  const adoptBusyRef = useRef(false);
  const awaitingCandidateAfterRef = useRef<number | null>(null);

  const provider = preferences?.summary ?? { preset: 'local' as const, baseUrl: '', model: 'Qwen3-VL', sendsImages: false };
  const host = summaryTargetHost(provider);
  const activeSkill = templates.find((t) => t.id === preferences?.activeSkillId) ?? templates.find((t) => t.active) ?? templates[0] ?? null;
  const localMissing = provider.preset === 'local' && !isAssetInstalled(assets, 'qwen3vl');
  const cloudMissingKey = provider.preset !== 'local' && !preferences?.hasKey;

  const screenshotCount = entries.filter((e) => e.kind === 'screenshot').length;
  const noteCount = entries.filter((e) => e.kind === 'note').length;
  const hasTranscript = Boolean(doc && segments.length > 0);
  const segmentCount = doc?.segmentCount ?? segments.length;

  const historySorted = useMemo(() => {
    const map = new Map<string, MinutesExt>();
    for (const m of minutesHistory) map.set(m.id, m);
    if (minutes) map.set(minutes.id, minutes);
    return Array.from(map.values()).sort((a, b) => b.revision - a.revision);
  }, [minutes, minutesHistory]);

  const viewedHistory = viewingHistoryId ? historySorted.find((m) => m.id === viewingHistoryId) ?? null : null;
  const viewingCurrent = !viewingHistoryId || viewingHistoryId === minutes?.id || !viewedHistory;
  const viewedMinutes: MinutesExt | null = viewingCurrent ? minutes : viewedHistory;
  const activeRevision = minutes?.revision ?? -1;
  const activeStale = Boolean(minutes && (typeof minutes.stale === 'boolean' ? minutes.stale : minutes.current === false));
  const versionKind = (version: MinutesExt): 'current' | 'candidate' | 'history' => {
    if (version.id === minutes?.id) return 'current';
    return version.revision > activeRevision ? 'candidate' : 'history';
  };
  const viewedVersionKind = viewedMinutes ? versionKind(viewedMinutes) : 'current';
  const historyMenuSorted = useMemo(() => {
    const currentId = minutes?.id;
    const currentRev = minutes?.revision ?? -1;
    return [...historySorted].sort((a, b) => {
      if (a.id === currentId) return -1;
      if (b.id === currentId) return 1;
      const aNewer = a.revision > currentRev;
      const bNewer = b.revision > currentRev;
      if (aNewer !== bNewer) return aNewer ? -1 : 1;
      return b.revision - a.revision;
    });
  }, [historySorted, minutes]);
  const historyCandidateCount = historyMenuSorted.filter(
    (version) => version.id !== minutes?.id && version.revision > activeRevision,
  ).length;

  const activeMinutesJob = jobs.find((j) => j.meetingId === meeting.id && j.kind === 'minutes' && isActiveJob(j.stage)) ?? null;
  const analyzingPostJob =
    jobs.find(
      (j) =>
        j.meetingId === meeting.id &&
        j.kind === 'post_meeting' &&
        isActiveJob(j.stage) &&
        (j.stage === 'analyzing' || j.stage === 'naming'),
    ) ?? null;
  const genJob = activeMinutesJob ?? analyzingPostJob;
  const otherGenerating = jobs.some((j) => j.kind === 'minutes' && j.meetingId !== meeting.id && isActiveJob(j.stage));
  const meetingBusy = jobs.some((j) => j.meetingId === meeting.id && isActiveJob(j.stage));
  const transcribingOrBusy = meetingBusy && !genJob;

  useEffect(() => {
    if (
      viewingHistoryId &&
      (!minutes || viewingHistoryId === minutes.id || !historySorted.some((m) => m.id === viewingHistoryId))
    ) {
      setViewingHistoryId(null);
    }
  }, [minutes, viewingHistoryId, historySorted]);

  useEffect(() => {
    setAdoptError(null);
  }, [viewingHistoryId, minutes?.id]);

  useEffect(() => {
    if (genJob) setDismissedErrorJobId(null);
  }, [genJob?.id]);

  useEffect(() => {
    if (!manualOpen) return;
    const timer = window.setTimeout(() => manualInputRef.current?.focus(), 0);
    return () => window.clearTimeout(timer);
  }, [manualOpen]);

  const shownError = minutesError && minutesError.meetingId === meeting.id && minutesError.jobId !== dismissedErrorJobId ? minutesError : null;

  useEffect(() => {
    if (awaitingCandidateAfterRef.current === null) return;
    const baseline = awaitingCandidateAfterRef.current;
    const candidate = historySorted.find(
      (version) => version.id !== minutes?.id && version.revision > activeRevision && version.revision > baseline,
    );
    if (!candidate) return;
    awaitingCandidateAfterRef.current = null;
    showToast('已生成候选版本，可在历史版本中查看并采用', 'info');
  }, [historySorted, minutes, activeRevision, showToast]);

  useEffect(() => {
    if (shownError) awaitingCandidateAfterRef.current = null;
  }, [shownError]);

  const canGenerateBase = Boolean(doc && segments.length > 0) && !localMissing && !cloudMissingKey && Boolean(activeSkill);
  let generateReason: string | undefined;
  if (!doc || segments.length === 0) generateReason = '请先转写这场录音。';
  else if (localMissing) generateReason = '请先下载离线纪要模型，或在设置里更换模型。';
  else if (cloudMissingKey) generateReason = '请先在设置里填写纪要 API Key。';
  else if (!activeSkill) generateReason = '找不到可用的纪要 Skill，请检查设置。';
  else if (otherGenerating) generateReason = '另一场录音正在生成纪要';
  else if (transcribingOrBusy) generateReason = '转写完成后可以生成';

  const runGenerate = async (regenerate: boolean): Promise<void> => {
    if (starting || genJob) return;
    if (!canGenerateBase || !doc || !activeSkill) {
      showToast(generateReason ?? '暂时无法生成纪要。', 'error');
      return;
    }
  const hasManualText = Boolean(minutes?.manualText?.trim());
  // 即使失败横幅已被关闭，只要还有未确认的 NEEDS_CONFIRMATION 失败，重新生成前也必须先确认新外发。
  const retryNeedsConfirmation = isNeedsConfirmation(
    minutesError && minutesError.meetingId === meeting.id ? { code: minutesError.code, message: minutesError.message } : null,
  );
  if (retryNeedsConfirmation) {
    const ok = await askConfirm(
      needsConfirmationConfirmOptions(
        '重试',
        hasManualText ? '当前纪要含人工补充；新结果会保存为候选版本，不会覆盖当前显示，当前版本会保留。' : undefined,
      ),
    );
    if (!ok) return;
  } else if (regenerate) {
    const ok = await askConfirm({
      title: '重新生成纪要？',
      message: hasManualText
        ? '当前纪要含人工补充；新结果会保存为候选版本，不会覆盖当前显示。完成后可在历史版本中查看并采用；当前版本会保留。'
        : '旧纪要会保留在历史版本里，可随时查看；你手动确认过的负责人会保留。生成期间旧纪要仍可阅读。',
      confirmLabel: '重新生成',
      cancelLabel: '取消',
      icon: 'question',
      testId: 'regenerate-minutes-dialog',
    });
    if (!ok) return;
  }
    awaitingCandidateAfterRef.current = null;
    setStarting(true);
    setDismissedErrorJobId(null);
    let consentId: string | undefined;
    if (provider.preset !== 'local') {
      const consent = await invokePort('consent.issue', { purpose: 'summary', target: host, scope: '云纪要外发' });
      if (!consent.ok || consent.data === null) {
        setStarting(false);
        showToast(consent.ok ? '未同意将资料发送到云纪要服务，已取消。' : faultMessage(consent.error), 'error');
        return;
      }
      consentId = consent.data;
    }
    const res = await invokePort('minutes.generate', {
      meetingId: meeting.id,
      versionId: doc.id,
      templateId: activeSkill.id,
      ...(consentId ? { consentId } : {}),
    });
    setStarting(false);
    if (!res.ok) {
      showToast(faultMessage(res.error), 'error');
      return;
    }
    awaitingCandidateAfterRef.current = hasManualText
      ? Math.max(minutes?.revision ?? 0, ...historySorted.map((version) => version.revision))
      : null;
    setViewingHistoryId(null);
    setShowOriginal(false);
    await refreshJobs();
  };

  const cancelGenerate = async (): Promise<void> => {
    if (!genJob || cancelling) return;
    if (genJob.stage === 'committing' || genJob.canCancel === false) return;
    setCancelling(true);
    const res =
      genJob.kind === 'minutes'
        ? await invokePort('minutes.cancel', { jobId: genJob.id, attempt: genJob.attempt })
        : await invokePort('jobs.cancel', { jobId: genJob.id, attempt: genJob.attempt });
    setCancelling(false);
    if (!res.ok) {
      showToast(res.error.message, 'error');
      return;
    }
    awaitingCandidateAfterRef.current = null;
    await refreshJobs();
  };

  const copyMinutes = () => {
    if (!viewedMinutes) return;
    void copy('minutes', meeting.id, viewingCurrent ? undefined : viewedMinutes.id, '已复制纪要');
  };

  const openManual = () => {
    if (!viewedMinutes || !viewingCurrent) return;
    setManualText(viewedMinutes.manualText ?? '');
    setManualError(null);
    setManualOpen(true);
  };

  const saveManual = async (): Promise<void> => {
    if (!viewedMinutes || manualSaving) return;
    setManualSaving(true);
    setManualError(null);
    const res = await invokePort('minutes.edit', { summaryId: viewedMinutes.id, manualText }, viewedMinutes.revision);
    setManualSaving(false);
    if (!res.ok) {
      setManualError(res.error.code === 'STALE_REVISION' ? '纪要已变化，请刷新后重试。' : res.error.message);
      return;
    }
    setManualOpen(false);
    setShowOriginal(false);
    await refreshMeeting();
    showToast(manualText.trim() ? '已保存人工补充。' : '已清除人工补充。', 'success');
  };

  const clearManual = async (): Promise<void> => {
    if (!viewedMinutes || !viewingCurrent) return;
    const ok = await askConfirm({
      title: '清除人工补充？',
      message: '清除后，页面、复制和归档会重新使用 AI 纪要正文。AI 原文仍保留。',
      confirmLabel: '清除',
      cancelLabel: '取消',
      tone: 'danger',
      icon: 'trash',
      testId: 'clear-manual-dialog',
    });
    if (!ok) return;
    const res = await invokePort('minutes.edit', { summaryId: viewedMinutes.id, manualText: '' }, viewedMinutes.revision);
    if (!res.ok) {
      showToast(res.error.message, 'error');
      return;
    }
    setShowOriginal(false);
    await refreshMeeting();
    showToast('已清除人工补充。', 'success');
  };

  const adoptViewedVersion = async (): Promise<void> => {
    if (!viewedMinutes || viewingCurrent || adoptBusyRef.current) return;
    const target = viewedMinutes;
    const ok = await askConfirm({
      title: '采用此版本？',
      message:
        '采用后，该版本成为当前纪要；当前版本会保留在历史版本中，不会丢失。若版本含人工补充，人工补充文本优先于 AI 正文用于显示、复制与归档。',
      confirmLabel: '采用此版本',
      cancelLabel: '取消',
      icon: 'question',
      testId: 'adopt-minutes-dialog',
    });
    if (!ok) return;
    adoptBusyRef.current = true;
    setAdopting(true);
    setAdoptError(null);
    try {
      const res = await invokePort('minutes.adopt', { summaryId: target.id });
      if (!res.ok) {
        const fallback =
          res.error.code === 'BUSY'
            ? '正在生成或处理其他任务，请稍后再采用。'
            : res.error.code === 'NOT_FOUND'
              ? '找不到该纪要版本，可能已被更新或删除。'
              : '采用该版本失败，请重试。';
        setAdoptError(res.error.message || fallback);
        return;
      }
      awaitingCandidateAfterRef.current = null;
      await refreshMeeting();
      setViewingHistoryId(null);
      setShowOriginal(false);
      setAdoptError(null);
      showToast('已采用此版本为当前纪要', 'success');
    } finally {
      adoptBusyRef.current = false;
      setAdopting(false);
    }
  };

  const metaTime = viewedMinutes?.createdAt ?? viewedMinutes?.generatedAt;
  const metaText = viewedMinutes
    ? `${metaTime ? `${formatDateTime(metaTime)} 生成` : '已生成'} · ${segmentCount} 段逐字稿${screenshotCount > 0 ? ` · ${screenshotCount} 张截图` : ''}${noteCount > 0 ? ` · ${noteCount} 条笔记` : ''}`
    : '';
  const manualTextValue = viewedMinutes?.manualText?.trim() ? viewedMinutes.manualText : '';
  const showManualBody = Boolean(manualTextValue) && !showOriginal;
  const citations = viewedMinutes?.references ?? [];
  const generating = Boolean(genJob);
  const cancelDisabled = Boolean(genJob && (genJob.stage === 'cancelling' || genJob.stage === 'committing' || genJob.canCancel === false || cancelling));
  const generateBusy = starting || generating;

  const historyItems: MenuItem[] = [
    { id: 'history-heading', heading: '纪要版本' },
    ...historyMenuSorted.map((m): MenuItem => {
      const kind = versionKind(m);
      const kindLabel = kind === 'current' ? (activeStale ? '当前（来源有更新）' : '当前') : kind === 'candidate' ? '候选' : '历史';
      const timeLabel = m.createdAt ?? m.generatedAt ? formatDateTime(m.createdAt ?? m.generatedAt ?? '') : `v${m.revision}`;
      return {
        id: m.id,
        label: `${kindLabel} · ${timeLabel}`,
        icon: kind === 'candidate' ? 'sparkles' : kind === 'history' ? 'history' : 'checkCircle',
        checked: kind === 'current' ? viewingCurrent : m.id === viewingHistoryId,
        testId: `minutes-history-item-${m.id}`,
        onSelect: () => {
          setViewingHistoryId(m.id === minutes?.id ? null : m.id);
          setShowOriginal(false);
          setAdoptError(null);
        },
      };
    }),
  ];

  return (
    <div className="minutes-page" data-testid="minutes-page">
      <div className="minutes-model-row" data-testid="minutes-model-row">
        <span className="minutes-model">
          <Icon name="sparkles" size={15} />
          <span>{summaryProviderLabel(provider)}</span>
          {activeSkill ? <span>· Skill「{activeSkill.name}」</span> : null}
          {provider.preset !== 'local' ? <span>· 资料会发送到 {host || '云服务'}</span> : null}
        </span>
        <button type="button" className="link-btn" data-testid="minutes-change-model" onClick={() => void openSettings('transcription')}>
          更改
        </button>
      </div>

      {generating && genJob ? (
        <div className="minutes-generating" data-testid="minutes-generating" role="status" aria-busy="true">
          <div className="minutes-generating-head">
            <Spinner size={16} />
            <span className="minutes-generating-title">
              {genJob.kind === 'post_meeting' ? '会后整理：正在生成纪要…' : genJob.stage === 'cancelling' || cancelling ? '正在取消…' : '正在生成纪要…'}
            </span>
            <span className="spacer" />
            <button
              type="button"
              className="link-btn"
              data-testid="minutes-cancel"
              data-tip={cancelDisabled && genJob.stage === 'committing' ? '正在保存，无法取消' : '停止生成纪要'}
              aria-disabled={cancelDisabled || undefined}
              onClick={() => {
                if (!cancelDisabled) void cancelGenerate();
              }}
            >
              {genJob.stage === 'cancelling' || cancelling ? '正在取消…' : '取消'}
            </button>
          </div>
          <div className="minutes-generating-desc">
            读取逐字稿、{screenshotCount} 张截图和 {noteCount} 条笔记。可以切到别的录音，完成后自动保存。
          </div>
          <ProgressBar value={typeof genJob.progress === 'number' ? genJob.progress : undefined} label="纪要生成进度" />
        </div>
      ) : null}

      {shownError ? (
        <div className="minutes-error-area" data-testid="minutes-error">
          <Banner
            text={`纪要生成失败：${faultMessage({ code: shownError.code, message: shownError.message })}`}
            kind="error"
            onClose={() => setDismissedErrorJobId(shownError.jobId)}
            testId="minutes-error-banner"
          />
          <div className="minutes-error-actions">
            <Button
              variant="secondary"
              size="sm"
              icon="refresh"
              disabled={!canGenerateBase || Boolean(genJob) || starting}
              disabledReason={generateReason}
              busy={starting}
              onClick={() => void runGenerate(true)}
              data-testid="minutes-retry"
            >
              {isNeedsConfirmation(shownError) ? '确认后重试' : '重试'}
            </Button>
          </div>
        </div>
      ) : null}

      {!viewingCurrent && viewedMinutes ? (
        <div className="minutes-old-bar" data-testid="minutes-old-bar">
          <Icon name={viewedVersionKind === 'candidate' ? 'sparkles' : 'history'} size={15} />
          <span>
            正在查看{viewedVersionKind === 'candidate' ? '候选版本' : '历史版本'}（v{viewedMinutes.revision}）；当前纪要未改变。
          </span>
          <Button
            variant="primary"
            size="sm"
            icon="check"
            className="minutes-adopt-btn"
            busy={adopting}
            disabled={adopting}
            onClick={() => void adoptViewedVersion()}
            data-testid="minutes-adopt"
          >
            采用此版本
          </Button>
          <button
            type="button"
            className="link-btn"
            onClick={() => {
              setViewingHistoryId(null);
              setShowOriginal(false);
              setAdoptError(null);
            }}
            data-testid="minutes-back-current"
          >
            回到当前
          </button>
        </div>
      ) : null}
      {adoptError ? (
        <div className="inline-error" role="alert" data-testid="minutes-adopt-error">
          <Icon name="warning" size={14} />
          <span>{adoptError}</span>
        </div>
      ) : null}

      {viewedMinutes && viewingCurrent && activeStale && !generating ? (
        <div className="minutes-stale" data-testid="minutes-stale">
          <Icon name="history" size={15} />
          <span>来源有更新，建议重新生成</span>
          <button
            type="button"
            className="link-btn"
            data-testid="minutes-stale-regenerate"
            data-tip="按最新资料和设置重新生成"
            disabled={!canGenerateBase || Boolean(genJob) || starting}
            aria-disabled={!canGenerateBase || Boolean(genJob) || starting || undefined}
            onClick={() => {
              if (!canGenerateBase || genJob || starting) return;
              void runGenerate(true);
            }}
          >
            重新生成
          </button>
        </div>
      ) : null}

      {viewedMinutes ? (
        <>
          <div className="minutes-meta-row">
            <span className="minutes-meta" data-testid="minutes-meta">
              {metaText}
            </span>
            <div className="minutes-meta-actions">
              {historySorted.length > 1 ? (
                <span ref={historyAnchor} className="minutes-history-wrap">
                  <button
                    type="button"
                    className="minutes-text-action"
                    data-testid="minutes-history"
                    data-tip="查看历史版本"
                    aria-expanded={historyMenuOpen}
                    onClick={() => setHistoryMenuOpen((v) => !v)}
                  >
                    <Icon name="history" size={14} />
                    历史版本{historyCandidateCount > 0 ? ` · 候选 ${historyCandidateCount}` : ''}
                    <Icon name="chevronDown" size={11} />
                  </button>
                  <Menu
                    open={historyMenuOpen}
                    onClose={() => setHistoryMenuOpen(false)}
                    anchor={historyAnchor}
                    items={historyItems}
                    ariaLabel="纪要版本"
                    testId="minutes-history-menu"
                    width={280}
                    align="end"
                  />
                </span>
              ) : null}
              {viewingCurrent && !showManualBody ? (
                <button
                  type="button"
                  className="minutes-text-action"
                  data-testid="minutes-manual-edit"
                  data-tip="编辑人工补充；保存后替代 AI 纪要正文用于显示、复制与归档"
                  onClick={openManual}
                >
                  <Icon name="pencil" size={14} />
                  人工补充
                </button>
              ) : null}
              <button
                type="button"
                className="minutes-text-action"
                data-testid="minutes-copy"
                data-tip="复制纪要（Markdown）"
                onClick={copyMinutes}
              >
                <Icon name="copy" size={14} />
                复制
              </button>
              {viewingCurrent ? (
                <button
                  type="button"
                  className="minutes-text-action"
                  data-testid="minutes-regenerate"
                  data-tip={generateReason ?? '按当前设置重新生成纪要'}
                  aria-disabled={!canGenerateBase || Boolean(genJob) || starting || undefined}
                  onClick={() => {
                    if (!canGenerateBase || genJob || starting) return;
                    void runGenerate(true);
                  }}
                >
                  <Icon name="refresh" size={14} />
                  重新生成
                </button>
              ) : (
                <button type="button" className="minutes-text-action" data-testid="minutes-back-current-2" onClick={() => setViewingHistoryId(null)}>
                  <Icon name="arrowLeft" size={14} />
                  回到当前
                </button>
              )}
            </div>
          </div>

          {manualTextValue ? (
            <div className="minutes-manual-bar" data-testid="minutes-manual-bar">
              <Icon name="note" size={15} />
              <span>
                {showOriginal
                  ? '正在查看 AI 纪要原文；保存、复制和归档仍使用人工补充内容。'
                  : viewingCurrent
                    ? '当前显示人工补充内容（替代 AI 纪要正文）。'
                    : '该版本显示人工补充内容（替代 AI 纪要正文）。'}
              </span>
              <span className="spacer" />
              <button type="button" className="link-btn" data-testid="minutes-toggle-original" onClick={() => setShowOriginal((v) => !v)}>
                {showOriginal ? '查看人工补充' : '查看 AI 原文'}
              </button>
              {viewingCurrent ? (
                <>
                  <button type="button" className="link-btn" onClick={openManual} data-testid="minutes-manual-edit-2">
                    编辑补充
                  </button>
                  <button type="button" className="link-btn is-danger" onClick={() => void clearManual()} data-testid="minutes-clear-manual">
                    清除补充
                  </button>
                </>
              ) : null}
            </div>
          ) : null}

          <div className={cx('minutes-content', generating && 'is-generating')}>
            <OwnerReview
              key={`${viewedMinutes.id}-${viewedMinutes.revision}`}
              minutes={viewedMinutes}
              speakers={doc?.speakers ?? []}
              readOnly={!viewingCurrent}
              expanded={ownerExpanded}
              onToggle={() => onOwnerExpandedChange(!ownerExpanded)}
              onJump={onJump}
            />
            <div className="minutes-markdown" data-testid="minutes-markdown">
              <MarkdownBlocks
                markdown={showManualBody ? manualTextValue : viewedMinutes.markdown}
                citations={citations}
                onJump={onJump}
                onJumpError={onJumpError}
                testId="minutes-body"
              />
            </div>
          </div>
        </>
      ) : generating ? null : (
        <div className="minutes-empty" data-testid="minutes-empty">
          <div className="minutes-empty-head">
            <h2>把这场会议整理成纪要</h2>
            <p>按时间对齐逐字稿、截图和笔记，输出摘要、已确认结论、行动项和待确认事项，每条都附上依据的时间点。</p>
          </div>
          <div className="minutes-sources">
            <div className="minutes-source-row">
              <Icon name="quote" size={18} />
              <span className="minutes-source-name">逐字稿</span>
              <span className={cx('minutes-source-value', hasTranscript && 'is-ready')}>{hasTranscript ? `${segmentCount} 段` : '尚未转写'}</span>
            </div>
            <div className="minutes-source-sep" />
            <div className="minutes-source-row">
              <Icon name="camera" size={18} />
              <span className="minutes-source-name">录音中截图</span>
              <span className={cx('minutes-source-value', screenshotCount > 0 && 'is-ready')}>{screenshotCount > 0 ? `${screenshotCount} 张` : '无'}</span>
            </div>
            <div className="minutes-source-sep" />
            <div className="minutes-source-row">
              <Icon name="note" size={18} />
              <span className="minutes-source-name">文字笔记</span>
              <span className={cx('minutes-source-value', noteCount > 0 && 'is-ready')}>{noteCount > 0 ? `${noteCount} 条` : '无'}</span>
            </div>
          </div>
          <div className="minutes-empty-model">
            <span className="minutes-model">
              <Icon name="sparkles" size={15} />
              <span>{summaryProviderLabel(provider)}</span>
              {activeSkill ? <span>· Skill「{activeSkill.name}」</span> : null}
              {provider.preset !== 'local' ? <span>· 资料会发送到 {host || '云服务'}</span> : null}
            </span>
            <button type="button" className="link-btn" data-testid="minutes-empty-change" onClick={() => void openSettings('transcription')}>
              更改
            </button>
          </div>
          {localMissing ? (
            <div className="minutes-empty-download">
              <div className="minutes-empty-download-desc">本机纪要模型尚未安装。下载后即可在本机生成，不需要 API Key。</div>
              <ModelDownloadRow assetId="qwen3vl" testIdPrefix="minutes" />
            </div>
          ) : null}
          {cloudMissingKey ? (
            <div className="minutes-empty-warning" role="status">
              <Icon name="warning" size={15} />
              <span>还没有配置云纪要 API Key。请在「转写与纪要」填写后再生成。</span>
              <button type="button" className="link-btn" onClick={() => void openSettings('transcription')}>
                去设置
              </button>
            </div>
          ) : null}
          {generateReason && !localMissing && !cloudMissingKey ? (
            <div className="minutes-empty-reason" data-testid="minutes-generate-reason">
              {generateReason}
            </div>
          ) : null}
          <div className="minutes-empty-actions">
            {hasTranscript ? (
              <Button
                variant="primary"
                size="lg"
                icon="sparkles"
                disabled={Boolean(generateReason)}
                disabledReason={generateReason}
                busy={generateBusy}
                onClick={() => void runGenerate(false)}
                data-testid="minutes-generate"
              >
                生成纪要
              </Button>
            ) : (
              <Button variant="primary" size="lg" icon="fileText" onClick={onGoTranscript} data-testid="minutes-go-transcript">
                先生成逐字稿
              </Button>
            )}
            {!hasTranscript && otherGenerating ? <span className="minutes-empty-reason">另一场录音正在生成纪要</span> : null}
          </div>
          <div className="minutes-empty-hint">生成时会读取逐字稿、截图和笔记；旧纪要会保留在历史版本中。</div>
        </div>
      )}

      <Modal
        open={manualOpen}
        onClose={() => setManualOpen(false)}
        title="人工补充"
        icon="note"
        width={520}
        testId="manual-edit-dialog"
        ariaLabel="人工补充"
        footer={
          <>
            <Button variant="secondary" onClick={() => setManualOpen(false)} data-testid="manual-cancel">
              取消
            </Button>
            <Button variant="primary" busy={manualSaving} onClick={() => void saveManual()} data-testid="manual-save">
              保存
            </Button>
          </>
        }
      >
        <p className="manual-desc">保存后，人工补充会替代 AI 纪要正文用于显示、复制与归档；AI 原文仍保留。留空保存会清除人工补充。</p>
        <textarea
          ref={manualInputRef}
          className="manual-input"
          data-testid="manual-input"
          rows={9}
          placeholder="写下你要补充或修正的纪要内容，支持 Markdown。"
          value={manualText}
          onChange={(event) => setManualText(event.target.value)}
        />
        {manualError ? (
          <div className="inline-error" role="alert" data-testid="manual-error">
            <Icon name="warning" size={14} />
            {manualError}
          </div>
        ) : null}
      </Modal>
    </div>
  );
}

export default MinutesPage;
