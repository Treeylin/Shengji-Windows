import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { Entry, Incident, Meeting, Track } from '@/api/contracts';
import { formatClock } from '@/lib/format';
import { clamp } from '@/lib/format';
import { useAppStore } from '@/store/app';
import { Icon } from '@/components/icons';
import { Button, IconButton, Popup, Spinner, cx } from '@/components/ui';

export interface PlayerDockProps {
  meeting: Meeting;
  entries: Entry[];
  incidents: Incident[];
  activeTrack: Track;
  onTrackSelect: (track: Track) => void;
}

interface Marker {
  entry: Entry;
  fraction: number;
}

export function PlayerDock({ meeting, entries, incidents, activeTrack, onTrackSelect }: PlayerDockProps): JSX.Element {
  const player = useAppStore((s) => s.player);
  const playStart = useAppStore((s) => s.playStart);
  const playToggle = useAppStore((s) => s.playToggle);
  const playSeek = useAppStore((s) => s.playSeek);
  const playTrack = useAppStore((s) => s.playTrack);
  const addNote = useAppStore((s) => s.addNote);

  const playerForMeeting = player && player.meetingId === meeting.id ? player : null;
  const duration = Math.max(0, playerForMeeting?.durationMs ?? meeting.durationMs);
  const playing = Boolean(playerForMeeting?.playing);
  const positionMs = playerForMeeting?.positionMs ?? 0;

  const railRef = useRef<HTMLDivElement>(null);
  const noteBtnRef = useRef<HTMLSpanElement>(null);
  const [scrubbing, setScrubbing] = useState(false);
  const [scrubMs, setScrubMs] = useState<number | null>(null);
  const [busy, setBusy] = useState<'play' | 'step' | null>(null);
  const [noteOpen, setNoteOpen] = useState(false);
  const [noteText, setNoteText] = useState('');
  const [noteAnchorMs, setNoteAnchorMs] = useState(0);
  const [noteSaving, setNoteSaving] = useState(false);
  const [noteError, setNoteError] = useState<string | null>(null);

  const displayMs = scrubbing && scrubMs !== null ? scrubMs : positionMs;
  const showTracks = meeting.tracks.length > 1;

  const highlights = useMemo<Marker[]>(
    () => entries.filter((e) => e.kind === 'highlight').map((entry) => ({ entry, fraction: duration > 0 ? clamp(entry.timeMs / duration, 0, 1) : 0 })),
    [entries, duration],
  );
  const notes = useMemo<Marker[]>(
    () => entries.filter((e) => e.kind === 'note').map((entry) => ({ entry, fraction: duration > 0 ? clamp(entry.timeMs / duration, 0, 1) : 0 })),
    [entries, duration],
  );
  const shots = useMemo<Marker[]>(
    () => entries.filter((e) => e.kind === 'screenshot').map((entry) => ({ entry, fraction: duration > 0 ? clamp(entry.timeMs / duration, 0, 1) : 0 })),
    [entries, duration],
  );

  const posFromClientX = useCallback(
    (clientX: number): number => {
      const el = railRef.current;
      if (!el || duration <= 0) return 0;
      const rect = el.getBoundingClientRect();
      if (rect.width <= 0) return 0;
      return clamp(((clientX - rect.left) / rect.width) * duration, 0, duration);
    },
    [duration],
  );

  const doSeek = useCallback(
    async (ms: number) => {
      const value = clamp(ms, 0, duration);
      if (playerForMeeting) await playSeek(value);
      else if (duration > 0) await playStart(activeTrack, value);
    },
    [activeTrack, duration, playSeek, playStart, playerForMeeting],
  );

  const togglePlay = async () => {
    if (busy || duration <= 0) return;
    setBusy('play');
    try {
      if (playing) await playToggle(false);
      else if (playerForMeeting) {
        if (positionMs >= duration - 120) await playStart(activeTrack, 0);
        else await playToggle(true);
      } else {
        await playStart(activeTrack, 0);
      }
    } finally {
      setBusy(null);
    }
  };

  const step = async (delta: number) => {
    if (busy || duration <= 0) return;
    setBusy('step');
    try {
      const target = clamp(positionMs + delta, 0, duration);
      if (playerForMeeting) await playSeek(target);
      else await playStart(activeTrack, target);
    } finally {
      setBusy(null);
    }
  };

  const selectTrack = (track: Track) => {
    onTrackSelect(track);
    if (playerForMeeting && playerForMeeting.track !== track) void playTrack(track);
  };

  const openNote = () => {
    const anchor = clamp(playerForMeeting ? positionMs : 0, 0, duration);
    setNoteAnchorMs(Math.round(anchor));
    setNoteText('');
    setNoteError(null);
    setNoteOpen(true);
  };

  const saveNote = async () => {
    const text = noteText.trim();
    if (!text || noteSaving) return;
    setNoteSaving(true);
    setNoteError(null);
    const result = await addNote(
      meeting.id,
      { meetingId: meeting.id, positionMs: noteAnchorMs },
      noteText,
      `已记在 ${formatClock(noteAnchorMs)}`,
    );
    setNoteSaving(false);
    if (result.ok) {
      setNoteOpen(false);
      setNoteText('');
    } else {
      setNoteError(result.error?.message ?? '保存失败，已保留输入。');
    }
  };

  const onRailPointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if (duration <= 0) return;
    event.preventDefault();
    event.stopPropagation();
    try {
      event.currentTarget.setPointerCapture(event.pointerId);
    } catch {
      /* ignore */
    }
    setScrubbing(true);
    setScrubMs(posFromClientX(event.clientX));
  };
  const onRailPointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!scrubbing) return;
    event.preventDefault();
    setScrubMs(posFromClientX(event.clientX));
  };
  const onRailPointerUp = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!scrubbing) return;
    event.preventDefault();
    event.stopPropagation();
    try {
      event.currentTarget.releasePointerCapture(event.pointerId);
    } catch {
      /* ignore */
    }
    const value = posFromClientX(event.clientX);
    setScrubbing(false);
    setScrubMs(null);
    void doSeek(value);
  };
  const onRailKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (duration <= 0) return;
    let target: number | null = null;
    if (event.key === 'ArrowLeft' || event.key === 'ArrowDown') target = positionMs - 5000;
    else if (event.key === 'ArrowRight' || event.key === 'ArrowUp') target = positionMs + 5000;
    else if (event.key === 'Home') target = 0;
    else if (event.key === 'End') target = duration;
    if (target === null) return;
    event.preventDefault();
    event.stopPropagation();
    void doSeek(target);
  };

  const onMarkerClick = (entry: Entry) => {
    void doSeek(entry.timeMs);
  };

  const fraction = duration > 0 ? clamp(displayMs / duration, 0, 1) : 0;
  const noAudioTip = duration <= 0 ? '这场录音没有可播放的音频。' : undefined;

  useEffect(() => {
    if (!noteOpen) return;
    setNoteError(null);
  }, [noteOpen]);

  return (
    <>
      <div className="player-wrap" data-testid="player-dock">
        <div className="player">
          {showTracks ? (
            <div className="player-tracks" role="radiogroup" aria-label="音轨">
              {meeting.tracks.map((track) => (
                <button
                  key={track}
                  type="button"
                  role="radio"
                  aria-checked={activeTrack === track}
                  className={cx('player-track', activeTrack === track && 'is-selected')}
                  data-testid={`player-track-${track}`}
                  data-tip="切换音轨时会停在同一时间点"
                  onClick={() => selectTrack(track)}
                >
                  {track === 'meeting' ? '会议声音' : '内置麦克风'}
                </button>
              ))}
            </div>
          ) : null}
          <IconButton
            icon="rewind"
            label="后退 15 秒"
            tip="后退 15 秒"
            disabled={duration <= 0 || busy !== null}
            onClick={() => void step(-15000)}
            data-testid="player-back15"
          />
          <button
            type="button"
            className="player-play"
            aria-label={playing ? '暂停' : '播放'}
            data-testid="player-toggle"
            data-tip={noAudioTip ?? (playing ? '暂停' : '播放')}
            aria-disabled={duration <= 0 || busy !== null || undefined}
            onClick={() => {
              if (duration <= 0 || busy) return;
              void togglePlay();
            }}
          >
            {busy === 'play' ? <Spinner size={16} /> : <Icon name={playing ? 'pause' : 'play'} size={16} />}
          </button>
          <IconButton
            icon="forward"
            label="前进 15 秒"
            tip="前进 15 秒"
            disabled={duration <= 0 || busy !== null}
            onClick={() => void step(15000)}
            data-testid="player-forward15"
          />
          <span className="player-time" data-testid="player-current-time">
            {formatClock(displayMs)}
          </span>
          <div className="player-rail-wrap">
            <div
              ref={railRef}
              className={cx('player-rail', scrubbing && 'is-scrubbing')}
              role="slider"
              tabIndex={0}
              aria-label="播放进度"
              aria-valuemin={0}
              aria-valuemax={Math.round(duration)}
              aria-valuenow={Math.round(displayMs)}
              aria-valuetext={`${formatClock(displayMs)} / ${formatClock(duration)}`}
              aria-disabled={duration <= 0 || undefined}
              data-testid="progress-slider"
              onPointerDown={onRailPointerDown}
              onPointerMove={onRailPointerMove}
              onPointerUp={onRailPointerUp}
              onPointerCancel={onRailPointerUp}
              onKeyDown={onRailKeyDown}
            >
              <div className="player-rail-track">
                {incidents.map((incident) => {
                  const start = clamp(incident.startMs / Math.max(1, duration), 0, 1);
                  const end = clamp((incident.endMs ?? duration) / Math.max(1, duration), 0, 1);
                  return (
                    <span
                      key={incident.id}
                      className="player-incident"
                      style={{ left: `${start * 100}%`, width: `${Math.max(1.2, (end - start) * 100)}%` }}
                      data-tip="收音中断"
                    />
                  );
                })}
                <span className="player-rail-fill" style={{ width: `${fraction * 100}%` }} />
              </div>
              <span className="player-knob" style={{ left: `${fraction * 100}%` }} />
              {highlights.map(({ entry, fraction: f }) => (
                <button
                  key={entry.id}
                  type="button"
                  className="player-marker player-marker-highlight"
                  style={{ left: `${f * 100}%` }}
                  aria-label={`重点 ${formatClock(entry.timeMs)}`}
                  data-tip={`重点 ${formatClock(entry.timeMs)}`}
                  onClick={(event) => {
                    event.stopPropagation();
                    onMarkerClick(entry);
                  }}
                >
                  <Icon name="starFilled" size={9} />
                </button>
              ))}
              {notes.map(({ entry, fraction: f }) => (
                <button
                  key={entry.id}
                  type="button"
                  className="player-marker player-marker-note"
                  style={{ left: `${f * 100}%` }}
                  aria-label={`笔记 ${formatClock(entry.timeMs)}`}
                  data-tip={`笔记 ${formatClock(entry.timeMs)}`}
                  onClick={(event) => {
                    event.stopPropagation();
                    onMarkerClick(entry);
                  }}
                />
              ))}
              {shots.map(({ entry, fraction: f }) => (
                <button
                  key={entry.id}
                  type="button"
                  className="player-marker player-marker-shot"
                  style={{ left: `${f * 100}%` }}
                  aria-label={`截图 ${formatClock(entry.timeMs)}`}
                  data-tip={`截图 ${formatClock(entry.timeMs)}`}
                  onClick={(event) => {
                    event.stopPropagation();
                    onMarkerClick(entry);
                  }}
                />
              ))}
              {scrubbing && scrubMs !== null ? (
                <span className="player-scrub-tip" style={{ left: `${clamp((scrubMs / Math.max(1, duration)) * 100, 0, 100)}%` }}>
                  {formatClock(scrubMs)}
                </span>
              ) : null}
            </div>
          </div>
          <span className="player-time player-time-total" data-testid="player-total-time">
            {formatClock(duration)}
          </span>
          <span ref={noteBtnRef} className="player-note-anchor">
            <IconButton
              icon="note"
              label="在当前播放位置记一笔"
              tip="在当前播放位置记一笔"
              onClick={openNote}
              data-testid="player-note"
            />
          </span>
        </div>
      </div>
      <Popup
        open={noteOpen}
        onClose={() => setNoteOpen(false)}
        anchor={noteBtnRef}
        ariaLabel="记一笔"
        testId="player-note-popover"
        width={300}
        align="end"
        initialFocus="first"
        className="note-popover"
      >
        <div className="note-popover-head">
          <span className="note-popover-title">
            <Icon name="note" size={16} />
            记在 {formatClock(noteAnchorMs)}
          </span>
        </div>
        <textarea
          className="note-popover-input"
          data-testid="player-note-input"
          placeholder="写下要点…"
          rows={3}
          value={noteText}
          onChange={(event) => setNoteText(event.target.value)}
          aria-label="笔记内容"
        />
        {noteError ? (
          <div className="inline-error" role="alert">
            <Icon name="warning" size={14} />
            {noteError}
          </div>
        ) : null}
        <div className="note-popover-foot">
          <Button variant="ghost" size="sm" onClick={() => setNoteOpen(false)} data-testid="player-note-cancel">
            取消
          </Button>
          <Button
            variant="primary"
            size="sm"
            busy={noteSaving}
            disabled={!noteText.trim()}
            onClick={() => void saveNote()}
            data-testid="player-note-save"
          >
            保存
          </Button>
        </div>
      </Popup>
    </>
  );
}

export default PlayerDock;
