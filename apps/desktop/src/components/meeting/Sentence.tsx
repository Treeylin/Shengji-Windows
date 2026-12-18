import { useEffect, useRef, type MouseEvent as ReactMouseEvent } from 'react';
import type { SegmentExt } from '@/api/extensions';
import { formatClock } from '@/lib/format';
import { isInteractiveTarget, selectionText, shouldPlayOnPointerUp, type PointerStart } from '@/lib/pointer';
import { segmentReadingText } from '@/lib/transcript';
import { cx } from '@/components/ui';

let pendingPlayTimer: ReturnType<typeof setTimeout> | null = null;

export function cancelPendingSentencePlay(): void {
  if (pendingPlayTimer) {
    clearTimeout(pendingPlayTimer);
    pendingPlayTimer = null;
  }
}

export interface SentenceProps {
  segment: SegmentExt;
  active?: boolean;
  flashing?: boolean;
  disabled?: boolean;
  onPlay: (segment: SegmentExt) => void;
  onAssign?: (segment: SegmentExt, rect: DOMRect) => void;
  onContextMenu?: (segment: SegmentExt, event: ReactMouseEvent, selection: string) => void;
  onRestoreEcho?: (segment: SegmentExt) => void;
  onPlayOtherTrack?: (segment: SegmentExt) => void;
}

/** 一句话：单击回听（延迟判定，避免抢双击选词）；拖选/右键/双击/交互元素不播放。 */
export function Sentence({
  segment,
  active = false,
  flashing = false,
  disabled = false,
  onPlay,
  onAssign,
  onContextMenu,
  onRestoreEcho,
  onPlayOtherTrack,
}: SentenceProps): JSX.Element {
  const ref = useRef<HTMLSpanElement>(null);
  const mountedRef = useRef(true);
  const startRef = useRef<PointerStart | null>(null);
  const onPlayRef = useRef(onPlay);
  onPlayRef.current = onPlay;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const handleMouseDown = (event: ReactMouseEvent<HTMLSpanElement>) => {
    cancelPendingSentencePlay();
    if (event.button !== 0) {
      startRef.current = null;
      return;
    }
    if (disabled || isInteractiveTarget(event.target)) {
      startRef.current = null;
      return;
    }
    startRef.current = {
      segId: segment.id,
      x: event.clientX,
      y: event.clientY,
      time: Date.now(),
      detail: event.detail,
    };
  };

  const handleMouseUp = (event: ReactMouseEvent<HTMLSpanElement>) => {
    const start = startRef.current;
    startRef.current = null;
    if (event.button !== 0) return;
    const eligible = shouldPlayOnPointerUp({
      start,
      segId: segment.id,
      x: event.clientX,
      y: event.clientY,
      button: event.button,
      detail: event.detail,
      shiftKey: event.shiftKey,
      ctrlKey: event.ctrlKey,
      altKey: event.altKey,
      metaKey: event.metaKey,
      selectionText: selectionText(),
      interactive: isInteractiveTarget(event.target),
      distanceThreshold: 4,
    });
    if (!eligible || disabled) return;
    cancelPendingSentencePlay();
    pendingPlayTimer = setTimeout(() => {
      pendingPlayTimer = null;
      if (!mountedRef.current) return;
      // 双击选词、拖选后选区非空：不播放。
      if (selectionText().trim().length > 0) return;
      onPlayRef.current(segment);
    }, 230);
  };

  const handleKeyDown = (event: React.KeyboardEvent<HTMLSpanElement>) => {
    if (disabled) return;
    if (event.key !== 'Enter') return;
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    const target = event.target as Element | null;
    if (target && target !== ref.current && isInteractiveTarget(target)) return;
    event.preventDefault();
    event.stopPropagation();
    cancelPendingSentencePlay();
    onPlayRef.current(segment);
  };

  const handleContextMenu = (event: ReactMouseEvent<HTMLSpanElement>) => {
    cancelPendingSentencePlay();
    startRef.current = null;
    event.preventDefault();
    event.stopPropagation();
    const selected = selectionText();
    onContextMenu?.(segment, event, selected);
  };

  const tip = `从 ${formatClock(segment.startMs)} 回听 · 拖选可复制或替换`;
  const reading = segmentReadingText(segment);
  const hasCompact = reading !== segment.display;
  const otherIndex = segment.pairedIndex ?? segment.echoExcerpt?.original;
  const hasOther = otherIndex !== undefined && otherIndex !== null;
  return (
    <span
      ref={ref}
      className={cx('sentence', active && 'is-active', flashing && 'is-flashing', disabled && 'is-disabled')}
      data-seg-id={segment.id}
      data-locate-seg={segment.id}
      data-testid="sentence"
      data-tip={tip}
      tabIndex={0}
      role="button"
      aria-label={`${reading}，从 ${formatClock(segment.startMs)} 回听`}
      onMouseDown={handleMouseDown}
      onMouseUp={handleMouseUp}
      onKeyDown={handleKeyDown}
      onContextMenu={handleContextMenu}
      onDragStart={(event) => event.preventDefault()}
    >
      {reading}
      {hasCompact || hasOther ? (
        <span className="sentence-echo-actions">
          {hasCompact && onRestoreEcho ? (
            <button
              type="button"
              className="sentence-echo-action"
              data-testid="sentence-echo-restore"
              data-tip="展开原句，恢复完整显示"
              onMouseDown={(event) => {
                cancelPendingSentencePlay();
                startRef.current = null;
                event.stopPropagation();
              }}
              onClick={(event) => {
                event.preventDefault();
                event.stopPropagation();
                onRestoreEcho(segment);
              }}
            >
              展开原句
            </button>
          ) : null}
          {hasOther && onPlayOtherTrack ? (
            <button
              type="button"
              className="sentence-echo-action"
              data-testid="sentence-echo-other"
              data-tip="回听另一条音轨的同一句"
              onMouseDown={(event) => {
                cancelPendingSentencePlay();
                startRef.current = null;
                event.stopPropagation();
              }}
              onClick={(event) => {
                event.preventDefault();
                event.stopPropagation();
                onPlayOtherTrack(segment);
              }}
            >
              回听另一轨
            </button>
          ) : null}
        </span>
      ) : null}
      {onAssign ? (
        <button
          type="button"
          className="sentence-assign"
          aria-label="更改这句的说话人…"
          data-testid="sentence-assign"
          data-tip="更改这句的说话人…"
          onMouseDown={(event) => {
            cancelPendingSentencePlay();
            startRef.current = null;
            event.stopPropagation();
          }}
          onClick={(event) => {
            event.preventDefault();
            event.stopPropagation();
            const rect = ref.current?.getBoundingClientRect();
            if (rect) onAssign(segment, rect);
          }}
        >
          <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d="M12 6v12M6 12h12" />
          </svg>
        </button>
      ) : null}
    </span>
  );
}

export default Sentence;
