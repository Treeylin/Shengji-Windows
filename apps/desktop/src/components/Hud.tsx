import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { IS_FIXTURE, invokePort, startWindowDrag } from '@/api/bridge';
import type { Anchor, Entry, Session, Track } from '@/api/contracts';
import { formatClock } from '@/lib/format';
import { sortEntries } from '@/lib/transcript';
import { useAppStore } from '@/store/app';
import { Icon } from '@/components/icons';
import { IconButton, Spinner, cx } from '@/components/ui';

function phaseText(phase: Session['phase'] | undefined): string {
  switch (phase) {
    case 'starting':
      return '正在启动';
    case 'saving':
      return '正在保存';
    case 'recovering':
      return '正在恢复';
    case 'recording':
    default:
      return '录音中';
  }
}

function sourceText(session: Session): string {
  const meeting = session.streams.find((s) => s.track === 'meeting');
  if (!meeting) return '现场录音';
  if (meeting.state === 'reconnecting') return '飞书正在重连';
  if (meeting.state === 'failed') return '飞书声音暂不可用';
  if (meeting.state === 'connecting' || meeting.state === 'waiting') return '正在连接飞书';
  return '飞书双轨';
}

function trackStatus(stream: { state: string; track: Track }): string {
  switch (stream.state) {
    case 'live':
      return '正在收音';
    case 'silent':
      return '已连接 · 暂无声音';
    case 'connecting':
    case 'waiting':
      return stream.track === 'meeting' ? '正在连接飞书' : '正在连接';
    case 'reconnecting':
      return '正在重连';
    case 'failed':
      return stream.track === 'meeting' ? '飞书声音暂不可用' : '麦克风没有数据';
    default:
      return '等待';
  }
}

function entryText(entry: Entry): string {
  if (entry.kind === 'note') return entry.text ?? '';
  if (entry.kind === 'screenshot') return '截图';
  return '重点标记';
}

function entryIcon(entry: Entry): 'camera' | 'note' | 'starFilled' {
  return entry.kind === 'screenshot' ? 'camera' : entry.kind === 'note' ? 'note' : 'starFilled';
}

function HUDNoteInput({
  value,
  onChange,
  onKeyDown,
  onFocus,
  onBlur,
  inputRef,
  disabled,
}: {
  value: string;
  onChange: (event: React.ChangeEvent<HTMLTextAreaElement>) => void;
  onKeyDown: (event: React.KeyboardEvent<HTMLTextAreaElement>) => void;
  onFocus: () => void;
  onBlur: () => void;
  inputRef: React.RefObject<HTMLTextAreaElement>;
  disabled?: boolean;
}): JSX.Element {
  return (
    <textarea
      ref={inputRef}
      className="hud-note-input"
      data-testid="hud-note-input"
      aria-label="记一笔"
      placeholder="记一笔，回车保存"
      rows={3}
      value={value}
      disabled={disabled}
      onChange={onChange}
      onKeyDown={onKeyDown}
      onFocus={onFocus}
      onBlur={onBlur}
    />
  );
}

export function Hud(): JSX.Element {
  const session = useAppStore((s) => s.session);
  const liveEntries = useAppStore((s) => s.liveEntries);
  const meetings = useAppStore((s) => s.meetings);
  const recordingTitle = useAppStore((s) => s.recordingTitle);
  const preferences = useAppStore((s) => s.preferences);
  const hudCommand = useAppStore((s) => s.hudCommand);
  const shutterFlashSeq = useAppStore((s) => s.shutterFlashSeq);

  const [expanded, setExpanded] = useState(false);
  const [hidden, setHidden] = useState(false);
  const [noteText, setNoteText] = useState('');
  const [noteAnchorMs, setNoteAnchorMs] = useState<number | null>(null);
  const [noteSaving, setNoteSaving] = useState(false);
  const [noteError, setNoteError] = useState<string | null>(null);
  const [marked, setMarked] = useState(false);
  const [marking, setMarking] = useState(false);
  const [cameraState, setCameraState] = useState<'idle' | 'busy' | 'ok' | 'error'>('idle');
  const [stopping, setStopping] = useState(false);
  const [feedback, setFeedback] = useState<{ text: string; kind: 'success' | 'error' | 'warning' } | null>(null);
  const [everHadSession, setEverHadSession] = useState(Boolean(session));
  const [lastMeetingId, setLastMeetingId] = useState<string | null>(session?.meetingId ?? null);
  const [noteFocused, setNoteFocused] = useState(false);
  const [dragOffset, setDragOffset] = useState({ x: 0, y: 0 });

  const inputRef = useRef<HTMLTextAreaElement>(null);
  const noteTextRef = useRef('');
  const noteAnchorRef = useRef<Anchor | null>(null);
  const anchorPromiseRef = useRef<Promise<Anchor | null> | null>(null);
  const feedbackTimer = useRef<number | null>(null);
  const cameraTimer = useRef<number | null>(null);
  const lastHudRef = useRef('');
  const expandedRef = useRef(false);
  const savingRef = useRef(false);
  const shutterSeqRef = useRef(shutterFlashSeq);
  const dragRef = useRef<{ x: number; y: number; moved: boolean; ox: number; oy: number } | null>(null);
  const dragOffsetRef = useRef({ x: 0, y: 0 });

  expandedRef.current = expanded;
  savingRef.current = noteSaving;
  dragOffsetRef.current = dragOffset;
  noteTextRef.current = noteText;

  const saving = session?.phase === 'saving';
  const canAct = Boolean(session && (session.phase === 'recording' || session.phase === 'starting'));
  const sortedLive = useMemo(() => sortEntries(liveEntries), [liveEntries]);
  const recent = sortedLive.slice(-3);
  const title = useMemo(() => {
    if (!session) return '';
    const found = meetings.find((m) => m.id === session.meetingId);
    return recordingTitle ?? found?.title ?? '会议录音';
  }, [meetings, recordingTitle, session]);
  const hasIssue = Boolean(
    session &&
      (session.streams.some((s) => s.state === 'failed' || s.state === 'reconnecting') || session.issues.length > 0),
  );
  const markKey = preferences?.hotkeys.mark ?? 'Ctrl+Alt+M';

  const showFeedback = useCallback((text: string, kind: 'success' | 'error' | 'warning' = 'success') => {
    if (feedbackTimer.current) window.clearTimeout(feedbackTimer.current);
    setFeedback({ text, kind });
    feedbackTimer.current = window.setTimeout(() => {
      setFeedback(null);
      feedbackTimer.current = null;
    }, kind === 'error' ? 3600 : 2600);
  }, []);

  const flashCameraOk = useCallback(() => {
    if (cameraTimer.current) window.clearTimeout(cameraTimer.current);
    setCameraState('ok');
    cameraTimer.current = window.setTimeout(() => {
      setCameraState('idle');
      cameraTimer.current = null;
    }, 1800);
  }, []);

  const emitHud = useCallback((nextExpanded: boolean, focusNote: boolean) => {
    const key = `${nextExpanded}:${focusNote}`;
    if (lastHudRef.current === key) return;
    lastHudRef.current = key;
    void invokePort('hud.expand', { expanded: nextExpanded, focusNote }).catch(() => undefined);
  }, []);

  useEffect(() => {
    setEverHadSession((prev) => prev || Boolean(session));
    if (session) setLastMeetingId(session.meetingId);
  }, [session]);

  useEffect(() => {
    // 新会话：清空草稿和状态。
    setNoteText('');
    setNoteAnchorMs(null);
    setNoteError(null);
    setFeedback(null);
    setMarked(false);
    setCameraState('idle');
    setStopping(false);
    noteAnchorRef.current = null;
    anchorPromiseRef.current = null;
  }, [session?.id]);

  useEffect(() => {
    return () => {
      if (feedbackTimer.current) window.clearTimeout(feedbackTimer.current);
      if (cameraTimer.current) window.clearTimeout(cameraTimer.current);
    };
  }, []);

  // 后端 hud.state：切换紧凑/展开，并按需聚焦备注输入框。
  useEffect(() => {
    if (!hudCommand) return;
    lastHudRef.current = `${hudCommand.expanded}:${hudCommand.focusNote}`;
    setExpanded(hudCommand.expanded);
    if (hudCommand.focusNote && hudCommand.expanded) {
      setHidden(false);
      window.setTimeout(() => inputRef.current?.focus(), 30);
    } else if (!hudCommand.expanded) {
      setNoteFocused(false);
      inputRef.current?.blur();
    }
  }, [hudCommand]);

  // 截图成功：后端柔光事件到达时短暂显示绿勾。
  useEffect(() => {
    if (shutterFlashSeq > shutterSeqRef.current) {
      shutterSeqRef.current = shutterFlashSeq;
      flashCameraOk();
    } else {
      shutterSeqRef.current = shutterFlashSeq;
    }
  }, [shutterFlashSeq, flashCameraOk]);

  const acquireNoteAnchor = useCallback(async (): Promise<Anchor | null> => {
    if (noteAnchorRef.current) return noteAnchorRef.current;
    if (anchorPromiseRef.current) return anchorPromiseRef.current;
    const promise = (async () => {
      const anchor = await useAppStore.getState().acquireAnchor();
      if (!anchor) return null;
      if (!noteTextRef.current.trim()) {
        anchorPromiseRef.current = null;
        return null;
      }
      noteAnchorRef.current = anchor;
      setNoteAnchorMs(anchor.positionMs);
      return anchor;
    })();
    anchorPromiseRef.current = promise;
    const resolved = await promise;
    if (!noteAnchorRef.current) anchorPromiseRef.current = null;
    return resolved;
  }, []);

  const handleNoteChange = (event: React.ChangeEvent<HTMLTextAreaElement>) => {
    const value = event.target.value;
    setNoteText(value);
    noteTextRef.current = value;
    if (!value.trim()) {
      noteAnchorRef.current = null;
      anchorPromiseRef.current = null;
      setNoteAnchorMs(null);
      setNoteError(null);
    } else if (!noteAnchorRef.current && !anchorPromiseRef.current) {
      void acquireNoteAnchor();
    }
  };

  const finishNote = useCallback(
    (text: string) => {
      showFeedback(text, 'success');
      setNoteText('');
      noteTextRef.current = '';
      noteAnchorRef.current = null;
      anchorPromiseRef.current = null;
      setNoteAnchorMs(null);
      setNoteError(null);
      inputRef.current?.blur();
      setNoteFocused(false);
      emitHud(true, false);
    },
    [emitHud, showFeedback],
  );

  const saveNote = useCallback(async () => {
    const raw = noteTextRef.current;
    const text = raw.trim();
    if (!session || savingRef.current || !text) return;
    setNoteSaving(true);
    savingRef.current = true;
    setNoteError(null);
    const anchor = noteAnchorRef.current ?? (await acquireNoteAnchor());
    if (!anchor) {
      setNoteSaving(false);
      savingRef.current = false;
      setNoteError('无法锁定时间点，请重试。');
      return;
    }
    const res = await invokePort('timeline.note', { meetingId: session.meetingId, anchor, text: raw });
    setNoteSaving(false);
    savingRef.current = false;
    if (!res.ok) {
      setNoteError(res.error.message || '保存失败，已保留输入。');
      return;
    }
    finishNote(`已记下 · ${formatClock(anchor.positionMs)}`);
    if (session) void useAppStore.getState().loadLiveEntries(session.meetingId);
  }, [acquireNoteAnchor, finishNote, session]);

  const cancelNote = useCallback(() => {
    if (savingRef.current) return;
    setNoteText('');
    noteTextRef.current = '';
    noteAnchorRef.current = null;
    anchorPromiseRef.current = null;
    setNoteAnchorMs(null);
    setNoteError(null);
    inputRef.current?.blur();
    setNoteFocused(false);
    emitHud(true, false);
  }, [emitHud]);

  const doMark = async () => {
    if (!canAct || marking) return;
    setMarking(true);
    const res = await useAppStore.getState().markHighlight();
    setMarking(false);
    if (!res.ok) {
      showFeedback(res.error.message || '标记失败，请重试。', 'error');
      return;
    }
    setMarked(true);
    showFeedback(`已标记重点 · ${formatClock(res.entry.timeMs)}`, 'success');
  };

  const doCapture = async () => {
    if (!canAct || cameraState === 'busy') return;
    if (cameraTimer.current) {
      window.clearTimeout(cameraTimer.current);
      cameraTimer.current = null;
    }
    setCameraState('busy');
    const res = await useAppStore.getState().captureScreenshot();
    if (!res.ok) {
      setCameraState('error');
      showFeedback(res.error.message || '截图失败，请重试。', 'error');
      cameraTimer.current = window.setTimeout(() => {
        setCameraState('idle');
        cameraTimer.current = null;
      }, 2400);
      return;
    }
    flashCameraOk();
    showFeedback(`已截图 · ${formatClock(res.entry.timeMs)}`, 'success');
    if (session) void useAppStore.getState().loadLiveEntries(session.meetingId);
  };

  const doStop = async () => {
    if (!session || stopping) return;
    setStopping(true);
    setFeedback(null);
    const res = await useAppStore.getState().stopRecording();
    setStopping(false);
    if (!res.ok) {
      showFeedback(res.error?.message ?? '保存失败，已保留录音，请重试。', 'error');
    }
  };

  const openMain = async () => {
    const meetingId = session?.meetingId ?? lastMeetingId;
    const res = await invokePort('app.activate', { target: { name: 'live', ...(meetingId ? { meetingId } : {}) } });
    if (!res.ok) showFeedback(res.error.message, 'error');
  };

  const closeHud = () => {
    void invokePort('hud.close', {}).catch(() => undefined);
  };

  const expand = () => {
    setExpanded(true);
    setHidden(false);
    emitHud(true, false);
  };

  const collapse = () => {
    setExpanded(false);
    setNoteFocused(false);
    emitHud(false, false);
  };

  const hide = () => {
    setHidden(true);
    if (inputRef.current) inputRef.current.blur();
    emitHud(false, false);
    window.dispatchEvent(new CustomEvent('sj-tooltip-hide'));
  };

  /* ---------------- 拖动：空白区超过 4 DIP 才启动；按钮/输入不触发 ---------------- */

  const handlePointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    const target = event.target as Element | null;
    if (target && target.closest('button, input, textarea, select, a, label')) return;
    dragRef.current = {
      x: event.clientX,
      y: event.clientY,
      moved: false,
      ox: dragOffsetRef.current.x,
      oy: dragOffsetRef.current.y,
    };
    try {
      event.currentTarget.setPointerCapture(event.pointerId);
    } catch {
      /* ignore */
    }
  };

  const handlePointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag) return;
    const dx = event.clientX - drag.x;
    const dy = event.clientY - drag.y;
    if (!drag.moved && Math.hypot(dx, dy) >= 4) {
      drag.moved = true;
      if (!IS_FIXTURE) {
        void startWindowDrag();
      }
    }
    if (drag.moved && IS_FIXTURE) {
      setDragOffset({ x: drag.ox + dx, y: drag.oy + dy });
    }
  };

  const handlePointerUp = (event: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    dragRef.current = null;
    try {
      event.currentTarget.releasePointerCapture(event.pointerId);
    } catch {
      /* ignore */
    }
    if (!drag || !drag.moved) return;
    const offset = dragOffsetRef.current;
    const x = Math.round((typeof window !== 'undefined' ? window.screenX : 0) + offset.x);
    const y = Math.round((typeof window !== 'undefined' ? window.screenY : 0) + offset.y);
    // displayId 为空时由宿主解析为当前/主显示器；位置在拖动结束后回写，便于多屏夹取与吸附。
    void invokePort('hud.move', { displayId: '', xDip: x, yDip: y }).catch(() => undefined);
  };

  /* ---------------- 渲染 ---------------- */

  if (!session) {
    if (everHadSession) {
      return (
        <div className="hud-root hud-ended-root">
          <div className="hud-ended" data-testid="hud-ended">
            <div className="hud-ended-title">
              <Icon name="checkCircle" size={18} />
              录音已保存
            </div>
            <div className="hud-ended-desc">逐字稿和纪要可以稍后在会议窗口里查看。</div>
            <div className="hud-ended-actions">
              <button
                type="button"
                className="hud-ended-btn"
                data-testid="hud-open-main"
                onClick={() => {
                  void (async () => {
                    try {
                      await invokePort('app.activate', { target: { name: 'live', ...(lastMeetingId ? { meetingId: lastMeetingId } : {}) } });
                    } catch {
                      /* ignore */
                    }
                  })();
                }}
              >
                打开会议窗口
              </button>
              <button type="button" className="hud-ended-btn is-secondary" data-testid="hud-close" onClick={closeHud}>
                关闭
              </button>
            </div>
          </div>
        </div>
      );
    }
    return (
      <div className="hud-root hud-ended-root">
        <div className="hud-ended" data-testid="hud-idle">
          <div className="hud-ended-title">当前没有正在进行的录音</div>
          <div className="hud-ended-desc">开始录音后，悬浮条会显示在这里。</div>
          <div className="hud-ended-actions">
            <button type="button" className="hud-ended-btn" onClick={() => void openMain()}>
              打开会议窗口
            </button>
            <button type="button" className="hud-ended-btn is-secondary" data-testid="hud-close" onClick={closeHud}>
              关闭
            </button>
          </div>
        </div>
      </div>
    );
  }

  const rootStyle = IS_FIXTURE && (dragOffset.x !== 0 || dragOffset.y !== 0) ? { transform: `translate(${dragOffset.x}px, ${dragOffset.y}px)` } : undefined;

  if (hidden) {
    return (
      <div className="hud-root hud-hidden-root" style={rootStyle} onPointerDown={handlePointerDown} onPointerMove={handlePointerMove} onPointerUp={handlePointerUp}>
        <button
          type="button"
          className="hud-hidden-pill"
          data-testid="hud-unhide"
          data-tip="显示悬浮条"
          onClick={() => setHidden(false)}
        >
          <span className="hud-rec-dot" aria-hidden="true" />
          {phaseText(session.phase)} {formatClock(session.timeMs)}
        </button>
      </div>
    );
  }

  if (!expanded) {
    return (
      <div
        className="hud-root hud-compact-root"
        style={rootStyle}
        data-testid="hud-compact-root"
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerUp}
      >
        <div className="hud-compact" data-testid="hud-compact" role="toolbar" aria-label="录音悬浮条">
          <button type="button" className="hud-hide-btn" aria-label="隐藏悬浮条（录音继续，可从托盘再打开）" data-tip="隐藏悬浮条（录音继续，可从托盘再打开）" data-testid="hud-hide" onClick={hide}>
            <Icon name="x" size={11} />
          </button>
          <IconButton
            icon={marked ? 'starFilled' : 'star'}
            label="标记重点"
            tip={`标记重点${markKey ? ` · ${markKey}` : ''}`}
            iconSize={20}
            tone="ghost"
            className={cx('hud-btn', marked && 'is-marked')}
            disabled={!canAct || marking}
            busy={marking}
            onClick={() => void doMark()}
            data-testid="hud-mark"
          />
          <button
            type="button"
            className={cx('hud-btn', cameraState === 'ok' && 'is-ok', cameraState === 'error' && 'is-error')}
            aria-label={cameraState === 'busy' ? '正在截图…' : cameraState === 'ok' ? '已截图' : cameraState === 'error' ? '截图失败，点击重试' : '截图'}
            data-testid="hud-capture"
            data-tip={cameraState === 'error' ? '截图失败，点击重试' : '截图'}
            aria-disabled={!canAct || cameraState === 'busy' || undefined}
            onClick={() => void doCapture()}
          >
            {cameraState === 'busy' ? <Spinner size={18} /> : cameraState === 'ok' ? <Icon name="checkCircle" size={20} /> : cameraState === 'error' ? <Icon name="warning" size={20} /> : <Icon name="camera" size={20} />}
          </button>
          <button
            type="button"
            className={cx('hud-btn hud-expand-btn', hasIssue && 'has-issue')}
            aria-label={hasIssue ? '收音异常，展开查看' : '展开，查看录音状态和记笔记'}
            data-testid="hud-expand"
            data-tip={hasIssue ? '收音异常，展开查看' : '展开，查看录音状态和记笔记'}
            onClick={expand}
          >
            <Icon name="expand" size={19} />
            {hasIssue ? <span className="hud-issue-dot" aria-hidden="true" /> : null}
          </button>
          <button
            type="button"
            className={cx('hud-stop-circle', (saving || stopping) && 'is-busy')}
            aria-label={saving || stopping ? '正在保存…' : '结束并保存'}
            data-testid="hud-stop"
            data-tip={saving || stopping ? '正在保存…' : '结束并保存'}
            aria-disabled={saving || stopping || undefined}
            onClick={() => {
              if (saving || stopping) return;
              void doStop();
            }}
          >
            {saving || stopping ? <Spinner size={14} /> : <span className="hud-stop-square" aria-hidden="true" />}
          </button>
        </div>
      </div>
    );
  }

  return (
    <div
      className="hud-root hud-expanded-root"
      style={rootStyle}
      data-testid="hud-expanded-root"
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
    >
      <div className="hud-panel" data-testid="hud-expanded" role="dialog" aria-label="录音悬浮条">
        <button type="button" className="hud-hide-btn" aria-label="隐藏悬浮条（录音继续，可从托盘再打开）" data-tip="隐藏悬浮条（录音继续，可从托盘再打开）" data-testid="hud-hide" onClick={hide}>
          <Icon name="x" size={11} />
        </button>
        <div className="hud-status-row">
          <span className={cx('hud-status', hasIssue && 'is-warn')}>
            <span className="hud-rec-dot" aria-hidden="true" />
            {phaseText(session.phase)}
          </span>
          <span className="hud-source" data-testid="hud-source">
            {sourceText(session)}
          </span>
          <span className="spacer" />
          <IconButton icon="windowIcon" label="打开会议窗口" tip="打开会议窗口" iconSize={17} tone="ghost" onClick={() => void openMain()} data-testid="hud-open-main" />
          <IconButton icon="collapse" label="收起" tip="收起" iconSize={17} tone="ghost" onClick={collapse} data-testid="hud-collapse" />
        </div>
        <div className="hud-title-row">
          <span className="hud-timer" data-testid="hud-timer">
            {formatClock(session.timeMs)}
          </span>
          <span className="hud-title" title={title}>
            {title}
          </span>
        </div>
        <div className="hud-tracks">
          {session.streams.map((stream) => {
            const live = stream.state === 'live' || stream.state === 'silent';
            const width = live ? Math.round(18 + Math.min(1, Math.max(0, stream.peak)) * 60) : 10;
            return (
              <div key={stream.track} className="hud-track-row" data-testid={`hud-track-${stream.track}`}>
                <Icon name={stream.track === 'meeting' ? 'volume' : 'mic'} size={16} />
                <span className="hud-track-name">{stream.track === 'meeting' ? '会议声音' : '内置麦克风'}</span>
                <span className={cx('hud-track-status', live ? 'is-live' : 'is-idle')}>{trackStatus(stream)}</span>
                <span className="hud-level" aria-hidden="true">
                  <span style={{ width: `${width}%` }} />
                </span>
              </div>
            );
          })}
        </div>
        <div
          className={cx('hud-note-card', noteFocused && 'is-focused', noteError && 'is-error')}
          data-tip={noteFocused ? undefined : '点这里记一笔，回车保存'}
          onPointerDown={(event) => event.stopPropagation()}
        >
          <span className="hud-note-icon">
            <Icon name="note" size={18} />
          </span>
          {noteAnchorMs !== null ? (
            <span className="hud-note-anchor" data-testid="hud-note-anchor">
              {formatClock(noteAnchorMs)}
            </span>
          ) : null}
          <HUDNoteInput
            value={noteText}
            onChange={handleNoteChange}
            inputRef={inputRef}
            disabled={!canAct || noteSaving}
            onFocus={() => {
              setNoteFocused(true);
              emitHud(true, true);
            }}
            onBlur={() => {
              setNoteFocused(false);
              if (!savingRef.current) emitHud(expandedRef.current, false);
            }}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing || event.keyCode === 229) return;
              if (event.key === 'Enter' && !event.shiftKey) {
                event.preventDefault();
                event.stopPropagation();
                void saveNote();
              } else if (event.key === 'Escape') {
                event.preventDefault();
                event.stopPropagation();
                cancelNote();
              }
            }}
          />
          {noteSaving ? (
            <span className="hud-note-saving">
              <Spinner size={13} />
            </span>
          ) : null}
        </div>
        {noteError ? (
          <div className="hud-note-error" role="alert" data-testid="hud-note-error">
            <Icon name="warning" size={13} />
            {noteError}
          </div>
        ) : null}
        {feedback ? (
          <div className={cx('hud-feedback', `is-${feedback.kind}`)} role="status" data-testid="hud-feedback">
            <Icon name={feedback.kind === 'success' ? 'checkCircle' : 'warning'} size={14} />
            <span>{feedback.text}</span>
          </div>
        ) : recent.length > 0 ? (
          <div className="hud-recent" data-testid="hud-recent">
            {recent.map((entry) => (
              <div key={entry.id} className="hud-recent-row">
                <span className="hud-recent-time">{formatClock(entry.timeMs)}</span>
                <Icon name={entryIcon(entry)} size={14} />
                <span className="hud-recent-text">{entryText(entry)}</span>
              </div>
            ))}
          </div>
        ) : (
          <div className="hud-recent-empty">本场记录会显示在这里。</div>
        )}
        <div className="hud-bottom">
          <button
            type="button"
            className={cx('hud-bottom-btn', marked && 'is-marked')}
            data-testid="hud-mark"
            data-tip={`标记重点 · ${markKey}`}
            aria-label="标记重点"
            aria-disabled={!canAct || marking || undefined}
            onClick={() => void doMark()}
          >
            {marking ? <Spinner size={17} /> : <Icon name={marked ? 'starFilled' : 'star'} size={20} />}
          </button>
          <button
            type="button"
            className={cx('hud-bottom-btn hud-bottom-capture', cameraState === 'ok' && 'is-ok', cameraState === 'error' && 'is-error')}
            data-testid="hud-capture"
            data-tip={cameraState === 'error' ? '截图失败，点击重试' : '截图'}
            aria-label={cameraState === 'busy' ? '正在截图…' : cameraState === 'ok' ? '已截图' : cameraState === 'error' ? '截图失败，点击重试' : '截图'}
            aria-disabled={!canAct || cameraState === 'busy' || undefined}
            onClick={() => void doCapture()}
          >
            {cameraState === 'busy' ? <Spinner size={18} /> : cameraState === 'ok' ? <Icon name="checkCircle" size={20} /> : cameraState === 'error' ? <Icon name="warning" size={20} /> : <Icon name="camera" size={20} />}
            <span>截图</span>
          </button>
          <span className="spacer" />
          <button
            type="button"
            className={cx('hud-end-btn', (saving || stopping) && 'is-busy')}
            data-testid="hud-stop"
            data-tip="结束并保存"
            aria-disabled={saving || stopping || undefined}
            onClick={() => {
              if (saving || stopping) return;
              void doStop();
            }}
          >
            {saving || stopping ? <Spinner size={13} /> : <span className="hud-stop-square" aria-hidden="true" />}
            <span>{saving || stopping ? '正在保存…' : '结束'}</span>
          </button>
        </div>
      </div>
    </div>
  );
}

export default Hud;
