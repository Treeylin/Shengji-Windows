import { useEffect, useMemo, useRef, useState } from 'react';
import type { Anchor, Entry, Stream, Track } from '@/api/contracts';
import { formatClock } from '@/lib/format';
import { useEscape } from '@/lib/escape';
import { sortEntries } from '@/lib/transcript';
import { useAppStore } from '@/store/app';
import { Icon } from '@/components/icons';
import { Button, EmptyState, IconButton, Spinner, cx } from '@/components/ui';

function phaseTitle(phase: string | undefined): string {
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

function trackTitle(track: Track): string {
  return track === 'meeting' ? '会议声音' : '内置麦克风';
}

function trackDevice(track: Track): string {
  return track === 'meeting' ? '飞书会议声音' : '默认输入设备';
}

function streamStateText(stream: Stream, track: Track): string {
  switch (stream.state) {
    case 'live':
      if (track === 'meeting') return stream.peak < 0.08 ? '已连接 · 对方暂时没说话' : '正在收音';
      return '正在收音';
    case 'silent':
      return track === 'meeting' ? '已连接 · 对方暂时没说话' : '已连接 · 暂无声音';
    case 'connecting':
      return track === 'meeting' ? '正在连接飞书' : '正在连接';
    case 'waiting':
      return track === 'meeting' ? '等待飞书音源' : '等待麦克风';
    case 'reconnecting':
      return '正在重连';
    case 'failed':
      return track === 'meeting' ? '飞书声音暂不可用' : '麦克风没有数据';
    default:
      return '等待';
  }
}

function trackIssue(stream: Stream): string | null {
  if (stream.state === 'failed') {
    return stream.track === 'meeting' ? '这段时间的会议声音没有录进来，正在自动重连。' : '麦克风没有数据，正在自动重连。';
  }
  return null;
}

export function TrackLiveCard({
  stream,
  timeMs,
  reconnectBusy,
  onReconnect,
}: {
  stream: Stream;
  timeMs: number;
  reconnectBusy: boolean;
  onReconnect: (track: Track) => void;
}): JSX.Element {
  const title = trackTitle(stream.track);
  const stateText = streamStateText(stream, stream.track);
  const isLive = stream.state === 'live' || stream.state === 'silent';
  const isPaused = stream.state === 'connecting' || stream.state === 'waiting' || stream.state === 'reconnecting';
  const issue = trackIssue(stream);
  const bars = 36;
  const heights = Array.from({ length: bars }, (_, index) => {
    if (!isLive) return 3 + (index % 3);
    const wave = 0.3 + 0.7 * Math.abs(Math.sin(index * 0.62 + timeMs / 520 + (stream.track === 'meeting' ? 1.2 : 0)));
    return Math.max(4, Math.min(40, 4 + stream.peak * 36 * wave));
  });
  return (
    <div className={cx('track-card', `is-${stream.state}`)} data-testid={`live-track-${stream.track}`} data-state={stream.state}>
      <div className="track-card-head">
        <span className="track-icon">
          <Icon name={stream.track === 'meeting' ? 'volume' : 'mic'} size={18} />
        </span>
        <div className="track-names">
          <span className="track-name">{title}</span>
          <span className="track-device">{trackDevice(stream.track)}</span>
        </div>
        <div className="track-status">
          <span className={cx('state-dot', isLive ? 'is-ok' : isPaused ? 'is-warn' : 'is-bad')} aria-hidden="true" />
          <span className="track-state-text">{stateText}</span>
        </div>
      </div>
      <div className={cx('track-wave', !isLive && 'is-idle')} aria-hidden="true" data-testid={`live-wave-${stream.track}`}>
        {heights.map((height, index) => (
          <span key={index} style={{ height: `${height}px`, opacity: isLive ? 0.45 + (index % 4) * 0.14 : 0.3 }} />
        ))}
      </div>
      {issue ? (
        <div className="track-issue" role="status">
          <Icon name="warning" size={14} />
          <span>{issue}</span>
          <button
            type="button"
            className="link-btn"
            data-testid={`live-reconnect-${stream.track}`}
            data-tip={stream.track === 'meeting' ? '重新接入飞书会议声音' : '重新连接麦克风'}
            aria-disabled={reconnectBusy || undefined}
            onClick={() => {
              if (!reconnectBusy) onReconnect(stream.track);
            }}
          >
            {reconnectBusy ? '正在重连…' : stream.track === 'meeting' ? '立即重连' : '重新连接麦克风'}
          </button>
        </div>
      ) : null}
    </div>
  );
}

function LiveRecordCard({
  entry,
  imageUrl,
  onDelete,
}: {
  entry: Entry;
  imageUrl?: string;
  onDelete: (entry: Entry) => void;
}): JSX.Element {
  const label = entry.kind === 'screenshot' ? '截图' : entry.kind === 'note' ? '笔记' : '重点';
  return (
    <div className={cx('live-record-card', `is-${entry.kind}`)} data-testid="live-record-card" data-entry-id={entry.id} data-kind={entry.kind}>
      <div className="live-record-head">
        <Icon name={entry.kind === 'screenshot' ? 'camera' : entry.kind === 'note' ? 'note' : 'starFilled'} size={13} />
        <span>{label}</span>
        <span className="live-record-time">{formatClock(entry.timeMs)}</span>
        <span className="spacer" />
        <IconButton
          icon="x"
          label={`删除${label}`}
          tip={`删除${label}`}
          iconSize={12}
          tone="ghost"
          onClick={() => onDelete(entry)}
          data-testid="live-record-delete"
        />
      </div>
      {entry.kind === 'note' ? (
        <div className="live-record-text">{entry.text}</div>
      ) : entry.kind === 'screenshot' ? (
        imageUrl ? (
          <img className="live-record-image" src={imageUrl} alt={`截图 ${formatClock(entry.timeMs)}`} />
        ) : (
          <div className="live-record-image live-record-image-empty">
            <Icon name="image" size={18} />
          </div>
        )
      ) : (
        <div className="live-record-text live-record-highlight">
          <Icon name="starFilled" size={14} />
          <span>重点标记</span>
        </div>
      )}
    </div>
  );
}

export function Live(): JSX.Element {
  const session = useAppStore((s) => s.session);
  const liveEntries = useAppStore((s) => s.liveEntries);
  const imageUrls = useAppStore((s) => s.imageUrls);
  const meetings = useAppStore((s) => s.meetings);
  const recordingTitle = useAppStore((s) => s.recordingTitle);
  const preferences = useAppStore((s) => s.preferences);
  const captureScreenshot = useAppStore((s) => s.captureScreenshot);
  const markHighlight = useAppStore((s) => s.markHighlight);
  const reconnectTrack = useAppStore((s) => s.reconnectTrack);
  const stopRecording = useAppStore((s) => s.stopRecording);
  const acquireAnchor = useAppStore((s) => s.acquireAnchor);
  const addNote = useAppStore((s) => s.addNote);
  const deleteEntry = useAppStore((s) => s.deleteEntry);
  const goNew = useAppStore((s) => s.goNew);

  const [markBusy, setMarkBusy] = useState(false);
  const [captureBusy, setCaptureBusy] = useState(false);
  const [stopBusy, setStopBusy] = useState(false);
  const [stopError, setStopError] = useState<string | null>(null);
  const [reconnectBusy, setReconnectBusy] = useState<Track | null>(null);
  const [noteOpen, setNoteOpen] = useState(false);
  const [noteText, setNoteText] = useState('');
  const [noteAnchor, setNoteAnchor] = useState<Anchor | null>(null);
  const [noteLoading, setNoteLoading] = useState(false);
  const [noteSaving, setNoteSaving] = useState(false);
  const [noteError, setNoteError] = useState<string | null>(null);
  const noteInputRef = useRef<HTMLTextAreaElement>(null);
  const stripRef = useRef<HTMLDivElement>(null);
  const noteOpenRef = useRef(false);
  noteOpenRef.current = noteOpen;

  const phase = session?.phase;
  const recording = phase === 'recording';
  const canAct = recording && !stopBusy;
  const sortedLive = useMemo(() => sortEntries(liveEntries), [liveEntries]);
  const title = useMemo(() => {
    if (!session) return '';
    const found = meetings.find((m) => m.id === session.meetingId);
    return recordingTitle ?? found?.title ?? '会议录音';
  }, [meetings, recordingTitle, session]);

  useEscape(() => {
    if (noteOpen && !noteSaving) closeNote();
  }, noteOpen);

  useEffect(() => {
    if (!noteOpen) return;
    const timer = window.setTimeout(() => noteInputRef.current?.focus(), 0);
    return () => window.clearTimeout(timer);
  }, [noteOpen]);

  useEffect(() => {
    const el = stripRef.current;
    if (!el) return;
    el.scrollLeft = el.scrollWidth;
  }, [sortedLive.length]);

  function closeNote() {
    setNoteOpen(false);
    setNoteText('');
    setNoteError(null);
    setNoteAnchor(null);
    setNoteLoading(false);
  }

  const openNote = async () => {
    if (!session || noteOpen || !recording) return;
    setNoteOpen(true);
    setNoteText('');
    setNoteError(null);
    setNoteAnchor(null);
    setNoteLoading(true);
    const anchor = await acquireAnchor();
    setNoteLoading(false);
    setNoteAnchor(anchor ?? { meetingId: session.meetingId, positionMs: session.timeMs });
  };

  const saveNote = async () => {
    if (!session || !noteAnchor || noteSaving) return;
    const text = noteText.trim();
    if (!text) return;
    setNoteSaving(true);
    setNoteError(null);
    const res = await addNote(session.meetingId, noteAnchor, noteText, `已记下 · ${formatClock(noteAnchor.positionMs)}`);
    setNoteSaving(false);
    if (res.ok) {
      closeNote();
    } else {
      setNoteError(res.error?.message ?? '保存失败，已保留输入。');
    }
  };

  const doMark = async () => {
    if (!canAct || markBusy) return;
    setMarkBusy(true);
    const res = await markHighlight();
    setMarkBusy(false);
    if (!res.ok) useAppStore.getState().showToast(res.error.message, 'error');
    else useAppStore.getState().showToast(`已标记重点 · ${formatClock(res.entry.timeMs)}`, 'success');
  };

  const doCapture = async () => {
    if (!canAct || captureBusy) return;
    setCaptureBusy(true);
    const res = await captureScreenshot();
    setCaptureBusy(false);
    if (!res.ok) useAppStore.getState().showToast(res.error.message, 'error');
    else useAppStore.getState().showToast(`已截图 · ${formatClock(res.entry.timeMs)}`, 'success');
  };

  const doStop = async () => {
    if (!session || stopBusy) return;
    setStopBusy(true);
    setStopError(null);
    const res = await stopRecording();
    setStopBusy(false);
    if (!res.ok) setStopError(res.error?.message ?? '保存失败，已保留录音，请重试。');
  };

  const doReconnect = async (track: Track) => {
    if (!session || reconnectBusy) return;
    setReconnectBusy(track);
    await reconnectTrack(track);
    setReconnectBusy(null);
  };

  const doDelete = async (entry: Entry) => {
    await deleteEntry(entry.id, { live: true, withUndo: false });
  };

  if (!session) {
    return (
      <div className="page live-page" data-testid="live-page">
        <div className="live-empty">
          <EmptyState
            icon="record"
            title="没有正在进行的录音"
            description="开始录音后，计时、音轨状态和本场记录会显示在这里。"
            action={
              <Button variant="primary" icon="record" onClick={goNew} data-testid="live-go-new">
                新录音
              </Button>
            }
          />
        </div>
      </div>
    );
  }

  const meetingStream = session.streams.find((s) => s.track === 'meeting');
  const sourceLabel =
    meetingStream === undefined
      ? '现场录音'
      : meetingStream.state === 'reconnecting'
        ? '飞书正在重连'
        : meetingStream.state === 'failed'
          ? '飞书声音暂不可用'
          : meetingStream.state === 'connecting' || meetingStream.state === 'waiting'
            ? '正在连接飞书'
            : '飞书双轨';
  const sourceIcon = meetingStream && meetingStream.state !== 'failed' ? 'users' : 'mic';
  const markKey = preferences?.hotkeys.mark ?? 'Ctrl+Alt+M';
  const noteKey = preferences?.hotkeys.note ?? 'Ctrl+Shift+J';
  const captureKey = preferences?.hotkeys.capture ?? 'Ctrl+Shift+S';
  const reconnecting = session.streams.some((s) => s.state === 'reconnecting' || s.state === 'failed');

  return (
    <div className="page live-page" data-testid="live-page">
      <div className="live-column">
        <div className="live-top">
          <span className={cx('live-phase', phase === 'saving' && 'is-saving')} data-testid="live-phase">
            <span className={cx('live-pulse', phase !== 'saving' && 'is-pulsing')} aria-hidden="true" />
            {phaseTitle(phase)}
          </span>
          <span className="source-pill" data-testid="live-source">
            <Icon name={sourceIcon} size={14} />
            {sourceLabel}
          </span>
        </div>
        <div className="live-headline">
          <div className="live-timer" data-testid="live-timer" aria-label={`录音时间 ${formatClock(session.timeMs)}`}>
            {formatClock(session.timeMs)}
          </div>
          <div className="live-title" data-testid="live-title">
            {title}
          </div>
        </div>

        <div className="track-cards">
          {session.streams.map((stream) => (
            <TrackLiveCard
              key={stream.track}
              stream={stream}
              timeMs={session.timeMs}
              reconnectBusy={reconnectBusy === stream.track}
              onReconnect={(track) => void doReconnect(track)}
            />
          ))}
        </div>
        {reconnecting || session.issues.length > 0 ? (
          <div className="live-issues" data-testid="live-issues">
            <Icon name="warning" size={14} />
            {session.issues.length > 0 ? (
              <span>本场已中断并恢复 {session.issues.length} 次，详情保存在录音里。</span>
            ) : (
              <span>音轨正在自动重连，麦克风仍会继续录音；已录到的内容不会丢失。</span>
            )}
          </div>
        ) : null}

        <div className="live-actions" data-testid="live-actions">
          <button
            type="button"
            className="live-action-btn"
            data-testid="live-mark"
            data-tip={`标记重点 · ${markKey}`}
            aria-disabled={!canAct || markBusy || undefined}
            onClick={() => void doMark()}
          >
            {markBusy ? <Spinner size={16} /> : <Icon name="star" size={17} />}
            <span>标记重点</span>
          </button>
          <button
            type="button"
            className="live-action-btn"
            data-testid="live-capture"
            data-tip={`截取鼠标所在的屏幕 · ${captureKey}`}
            aria-disabled={!canAct || captureBusy || undefined}
            onClick={() => void doCapture()}
          >
            {captureBusy ? <Spinner size={16} /> : <Icon name="camera" size={17} />}
            <span>{captureBusy ? '正在截图…' : '截图'}</span>
          </button>
          <button
            type="button"
            className="live-action-btn"
            data-testid="live-note"
            data-tip={`记一笔，时间点按开始输入时算 · ${noteKey}`}
            aria-disabled={!canAct || noteOpen || undefined}
            onClick={() => void openNote()}
          >
            <Icon name="note" size={17} />
            <span>记一笔</span>
          </button>
          <span className="spacer" />
          <button
            type="button"
            className={cx('live-stop-btn', (phase === 'saving' || stopBusy) && 'is-busy')}
            data-testid="live-stop"
            data-tip="结束并保存"
            aria-disabled={phase === 'saving' || stopBusy || undefined}
            onClick={() => {
              if (phase === 'saving' || stopBusy) return;
              void doStop();
            }}
          >
            {phase === 'saving' || stopBusy ? <Spinner size={15} /> : <span className="live-stop-square" aria-hidden="true" />}
            <span>{phase === 'saving' || stopBusy ? '正在保存…' : '结束并保存'}</span>
          </button>
        </div>
        {stopError ? (
          <div className="inline-error" role="alert" data-testid="live-stop-error">
            <Icon name="warning" size={14} />
            {stopError}
          </div>
        ) : null}

        {noteOpen ? (
          <div className="live-note-composer" data-testid="live-note-composer">
            <div className="live-note-head">
              <span className="live-note-title">
                <Icon name="note" size={15} /> 记在 {noteAnchor ? formatClock(noteAnchor.positionMs) : '--:--'}
              </span>
              <span className="live-note-hint">{noteLoading ? '正在锁定时间点…' : '⏎ 保存 · esc 取消'}</span>
            </div>
            <textarea
              ref={noteInputRef}
              className="live-note-input"
              data-testid="live-note-input"
              placeholder="写下要点…"
              rows={3}
              value={noteText}
              onChange={(event) => setNoteText(event.target.value)}
              onKeyDown={(event) => {
                if (event.nativeEvent.isComposing || event.keyCode === 229) return;
                if (event.key === 'Enter' && !event.shiftKey) {
                  event.preventDefault();
                  event.stopPropagation();
                  void saveNote();
                } else if (event.key === 'Escape') {
                  event.preventDefault();
                  event.stopPropagation();
                  if (!noteSaving) closeNote();
                }
              }}
            />
            {noteError ? (
              <div className="inline-error" role="alert">
                <Icon name="warning" size={14} />
                {noteError}
              </div>
            ) : null}
            <div className="live-note-foot">
              <Button variant="ghost" size="sm" onClick={closeNote} disabled={noteSaving} data-testid="live-note-cancel">
                取消
              </Button>
              <Button
                variant="primary"
                size="sm"
                busy={noteSaving}
                disabled={!noteText.trim() || !noteAnchor || noteLoading}
                onClick={() => void saveNote()}
                data-testid="live-note-save"
              >
                保存
              </Button>
            </div>
          </div>
        ) : null}

        {sortedLive.length > 0 ? (
          <section className="live-records" aria-label="本场记录" data-testid="live-records">
            <div className="live-records-head">
              <span>本场记录 · {sortedLive.length}</span>
              <span className="live-records-hint">最新记录在右侧</span>
            </div>
            <div className="live-records-strip" ref={stripRef}>
              {sortedLive.map((entry) => (
                <LiveRecordCard key={entry.id} entry={entry} imageUrl={imageUrls[entry.id]} onDelete={(e) => void doDelete(e)} />
              ))}
            </div>
          </section>
        ) : null}
      </div>
    </div>
  );
}

export default Live;
