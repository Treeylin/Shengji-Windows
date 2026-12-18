import { Fragment, type MouseEvent as ReactMouseEvent } from 'react';
import type { Doc, Entry, Meeting, Segment, Speaker, Track } from '@/api/contracts';
import type { SegmentExt, SegmentReview } from '@/api/extensions';
import { formatClock, formatTimestamp } from '@/lib/format';
import { monogramFor, SPEAKER_PALETTE } from '@/lib/speaker';
import { buildTranscriptView, type Filter, type ParagraphRow, type TranscriptLayout } from '@/lib/transcript';
import { Icon } from '@/components/icons';
import { Button, EmptyState, IconButton, cx } from '@/components/ui';
import { Sentence } from './Sentence';

export type EntryAction = 'play' | 'highlight' | 'lightbox' | 'edit' | 'delete' | 'copy';
export type ReviewChoice = 'accept' | 'reject' | 'manual' | 'amount';

export interface TranscriptProps {
  meeting: Meeting;
  doc: Doc;
  segments: SegmentExt[];
  entries: Entry[];
  filter: Filter;
  layout: TranscriptLayout;
  activeSegmentId: string | null;
  activeTrack: Track;
  flash: { id: string; kind: 'segment' | 'entry' } | null;
  imageUrls: Record<string, string>;
  imageErrors: Record<string, string>;
  locked: boolean;
  onPlaySegment: (segment: Segment) => void;
  onOpenSpeaker: (segment: Segment, rect: DOMRect) => void;
  onOpenContextMenu: (segment: Segment, event: ReactMouseEvent, selection: string) => void;
  onEntryAction: (action: EntryAction, entry: Entry) => void;
  onReview: (segment: SegmentExt, review: SegmentReview, choice: ReviewChoice, text?: string) => void;
  onManualTerm: (segment: SegmentExt, review: SegmentReview) => void;
  onRestoreEcho: (segment: SegmentExt) => void;
  onResetFilter: () => void;
  onOpenReviewMenu?: (segment: SegmentExt, review: SegmentReview, anchor: DOMRect) => void;
}

function entryKindLabel(entry: Entry): string {
  return entry.kind === 'screenshot' ? '截图' : entry.kind === 'note' ? '笔记' : '重点';
}

function entryIcon(entry: Entry): 'camera' | 'note' | 'starFilled' {
  return entry.kind === 'screenshot' ? 'camera' : entry.kind === 'note' ? 'note' : 'starFilled';
}

export function Transcript({
  meeting,
  doc,
  segments,
  entries,
  filter,
  layout,
  activeSegmentId,
  flash,
  imageUrls,
  imageErrors,
  locked,
  onPlaySegment,
  onOpenSpeaker,
  onOpenContextMenu,
  onEntryAction,
  onReview,
  onManualTerm,
  onRestoreEcho,
  onResetFilter,
}: TranscriptProps): JSX.Element {
  const view = buildTranscriptView({
    segments,
    speakers: doc.speakers,
    entries,
    filter,
    marginMode: layout.marginMode,
    durationMs: meeting.durationMs,
  });
  const speakerById = new Map<string, Speaker>(doc.speakers.map((s) => [s.id, s]));
  const showsTrack = meeting.tracks.length > 1;

  if (view.rows.length === 0) {
    return (
      <div className="transcript-empty" data-testid="transcript-empty">
        <EmptyState
          compact
          icon="search"
          title="没有符合筛选条件的内容"
          description="换一个筛选条件，或查看全部内容。"
          action={
            <Button variant="secondary" size="sm" onClick={onResetFilter} data-testid="reset-filter">
              查看全部
            </Button>
          }
        />
      </div>
    );
  }

  return (
    <div className="transcript-body" data-testid="transcript">
      {view.rows.map((row) => {
        if (row.kind === 'entry') {
          const active = flash?.kind === 'entry' && flash.id === row.entry.id;
          const isHighlight = row.entry.kind === 'highlight';
          return isHighlight ? (
            <HighlightRow
              key={row.key}
              entry={row.entry}
              imageUrl={imageUrls[row.entry.id]}
              imageError={imageErrors[row.entry.id]}
              flashing={active}
              onAction={onEntryAction}
            />
          ) : (
            <InlineEntryRow
              key={row.key}
              entry={row.entry}
              imageUrl={imageUrls[row.entry.id]}
              imageError={imageErrors[row.entry.id]}
              flashing={active}
              onAction={onEntryAction}
            />
          );
        }
        return (
          <TurnRow
            key={row.key}
            row={row}
            speakerById={speakerById}
            showsTrack={showsTrack}
            activeSegmentId={activeSegmentId}
            flash={flash}
            imageUrls={imageUrls}
            imageErrors={imageErrors}
            layout={layout}
            locked={locked}
            onPlaySegment={onPlaySegment}
            onOpenSpeaker={onOpenSpeaker}
            onOpenContextMenu={onOpenContextMenu}
            onEntryAction={onEntryAction}
            onReview={onReview}
            onManualTerm={onManualTerm}
            onRestoreEcho={onRestoreEcho}
            onPlayOtherTrack={(s) => {
              const index = s.pairedIndex ?? s.echoExcerpt?.original;
              const source = index !== undefined ? segments[index] : undefined;
              if (source) onPlaySegment(source);
            }}
          />
        );
      })}
    </div>
  );
}

/* ------------------------------ 轮次行 ------------------------------ */

interface TurnRowProps {
  row: ParagraphRow;
  speakerById: Map<string, Speaker>;
  showsTrack: boolean;
  activeSegmentId: string | null;
  flash: { id: string; kind: 'segment' | 'entry' } | null;
  imageUrls: Record<string, string>;
  imageErrors: Record<string, string>;
  layout: TranscriptLayout;
  locked: boolean;
  onPlaySegment: (segment: Segment) => void;
  onOpenSpeaker: (segment: Segment, rect: DOMRect) => void;
  onOpenContextMenu: (segment: Segment, event: ReactMouseEvent, selection: string) => void;
  onEntryAction: (action: EntryAction, entry: Entry) => void;
  onReview: (segment: SegmentExt, review: SegmentReview, choice: ReviewChoice, text?: string) => void;
  onManualTerm: (segment: SegmentExt, review: SegmentReview) => void;
  onRestoreEcho: (segment: SegmentExt) => void;
  onPlayOtherTrack?: (segment: SegmentExt) => void;
}

function TurnRow({
  row,
  speakerById,
  showsTrack,
  activeSegmentId,
  flash,
  imageUrls,
  imageErrors,
  layout,
  locked,
  onPlaySegment,
  onOpenSpeaker,
  onOpenContextMenu,
  onEntryAction,
  onReview,
  onManualTerm,
  onRestoreEcho,
  onPlayOtherTrack,
}: TurnRowProps): JSX.Element {
  const first = row.segments[0] as SegmentExt;
  const speaker = first.speakerId ? speakerById.get(first.speakerId) ?? null : null;
  const speakerName = speaker?.name ?? '待确认';
  const color = row.speakerIndex >= 0 ? SPEAKER_PALETTE[row.speakerIndex % SPEAKER_PALETTE.length] : '#8A8D93';
  const monogram = monogramFor(speakerName, first.speakerId);
  const isActiveRow = activeSegmentId !== null && row.segments.some((s) => s.id === activeSegmentId);
  const trackText = first.track === 'meeting' ? '会议声音' : '内置麦克风';

  return (
    <div
      className={cx('turn-row', isActiveRow && 'is-active-row', !row.startsTurn && 'is-continuation')}
      data-testid="transcript-row"
      data-seg-id={first.id}
      data-starts-turn={row.startsTurn ? '1' : '0'}
      style={{ ['--speaker-color' as string]: color }}
    >
      <div className="turn-main" style={{ width: layout.showMargin ? layout.textWidth : '100%' }}>
        {row.startsTurn ? (
          <div className="turn-header">
            <span className="avatar" aria-hidden="true">
              {monogram}
            </span>
            <button
              type="button"
              className="speaker-name-btn"
              data-testid="speaker-name-button"
              aria-label={`发言人 ${formatTimestamp(first.startMs)} | ${speakerName}`}
              data-tip={`${speakerName} · 改名，或把这段改给别人`}
              disabled={locked}
              onClick={(event) => onOpenSpeaker(first, event.currentTarget.getBoundingClientRect())}
            >
              <span className="speaker-name">{speakerName}</span>
              <Icon name="chevronDown" size={12} className="speaker-chevron" />
            </button>
            <button
              type="button"
              className="turn-time-btn"
              data-tip={`回听 ${speakerName} ${formatTimestamp(first.startMs)}`}
              aria-label={`回听 ${speakerName} ${formatTimestamp(first.startMs)}`}
              onClick={() => onPlaySegment(first)}
            >
              {formatTimestamp(first.startMs)}
            </button>
            {showsTrack ? (
              <span className="turn-track" data-tip={trackText}>
                <Icon name={first.track === 'meeting' ? 'volume' : 'mic'} size={13} />
                <span>{trackText}</span>
              </span>
            ) : null}
            {speaker?.match === 'candidate' ? <span className="voice-mark is-warning">声纹待确认</span> : null}
            {speaker?.match === 'automatic' ? <span className="voice-mark">声纹匹配</span> : null}
          </div>
        ) : null}
        <div className="turn-body">
          <div className="turn-gutter">
            {!row.startsTurn ? (
              <button
                type="button"
                className="turn-play-btn"
                aria-label={`回听 ${speakerName} ${formatTimestamp(first.startMs)}`}
                data-tip={`${speakerName} · ${formatTimestamp(first.startMs)} · 从这里回听${trackText}`}
                onClick={() => onPlaySegment(first)}
              >
                <Icon name="play" size={10} />
              </button>
            ) : null}
          </div>
          <div className="turn-text" data-testid="turn-text">
            {row.segments.map((seg, index) => {
              const ext = seg as SegmentExt;
              return (
                <Fragment key={seg.id}>
                  {index > 0 && row.joinSpaces[index] ? ' ' : null}
                  <Sentence
                    segment={ext}
                    active={activeSegmentId === seg.id}
                    flashing={flash?.kind === 'segment' && flash.id === seg.id}
                    onPlay={onPlaySegment}
                    onAssign={(s, rect) => onOpenSpeaker(s, rect)}
                    onContextMenu={onOpenContextMenu}
                    onRestoreEcho={onRestoreEcho}
                    onPlayOtherTrack={onPlayOtherTrack}
                  />
                </Fragment>
              );
            })}
          </div>
        </div>
        {row.segments.map((seg) => (
          <ReviewStrip
            key={`review-${seg.id}`}
            segment={seg as SegmentExt}
            locked={locked}
            onReview={onReview}
            onManualTerm={onManualTerm}
            onRestoreEcho={onRestoreEcho}
          />
        ))}
      </div>
      {layout.showMargin ? (
        <div className="turn-margin" style={{ width: 270 }}>
          {row.margin.map((entry) => (
            <MarginCard
              key={entry.id}
              entry={entry}
              imageUrl={imageUrls[entry.id]}
              imageError={imageErrors[entry.id]}
              flashing={flash?.kind === 'entry' && flash.id === entry.id}
              onAction={onEntryAction}
            />
          ))}
        </div>
      ) : null}
    </div>
  );
}

/* ------------------------------ 核对条 ------------------------------ */

function ReviewStrip({
  segment,
  locked,
  onReview,
  onManualTerm,
  onRestoreEcho,
}: {
  segment: SegmentExt;
  locked: boolean;
  onReview: (segment: SegmentExt, review: SegmentReview, choice: ReviewChoice, text?: string) => void;
  onManualTerm: (segment: SegmentExt, review: SegmentReview) => void;
  onRestoreEcho: (segment: SegmentExt) => void;
}): JSX.Element | null {
  const reviews = segment.reviews ?? [];
  const manual = segment.manualText !== undefined;
  const parsed = !manual && segment.display !== segment.raw;
  const showPrior = segment.needsReview && reviews.length === 0 && !manual;
  const showPossibleEcho = segment.possibleEcho && !segment.hiddenEcho && !segment.restored;
  const showRestore = segment.possibleEcho && segment.hiddenEcho;
  if (!manual && !parsed && reviews.length === 0 && !showPrior && !showPossibleEcho && !showRestore) return null;
  return (
    <div className="review-strip" data-testid="review-strip">
      {manual ? (
        <span className="review-note" data-tip={`原始转写：${segment.raw}`}>
          <Icon name="pencil" size={12} />
          已手动修改
        </span>
      ) : parsed ? (
        <span className="review-note" data-tip={`原始转写：${segment.raw}`}>
          <Icon name="checkCircle" size={12} />
          已按术语库校对
        </span>
      ) : null}
      {reviews.map((review) => {
        if (review.kind === 'amount') {
          return (
            <button
              key={review.id}
              type="button"
              className="review-action is-warning"
              disabled={locked}
              data-testid="review-amount"
              data-tip="核对并改正金额写法（保留原始数量、币种与上下文）"
              onClick={() => onReview(segment, review, 'amount')}
            >
              <Icon name="circleQuestion" size={13} />
              金额待确认：{review.original}
            </button>
          );
        }
        const candidates = (review.candidates ?? []).filter((c) => c !== review.original);
        return (
          <span key={review.id} className="review-term-group" data-testid="review-term">
            <span className="review-action is-warning" data-tip="从候选中选择或输入正确写法">
              <Icon name="circleQuestion" size={13} />
              术语待确认：{review.original}
            </span>
            {!locked
              ? candidates.map((candidate) => (
                  <button
                    key={candidate}
                    type="button"
                    className="review-choice"
                    data-testid="review-term-candidate"
                    data-tip={`把本场「${review.original}」统一为「${candidate}」并保存到术语库`}
                    onClick={() => onReview(segment, review, 'accept', candidate)}
                  >
                    {candidate}
                  </button>
                ))
              : null}
            <button
              type="button"
              className="review-action"
              disabled={locked}
              data-testid="review-term-manual"
              data-tip="输入正确写法"
              onClick={() => onManualTerm(segment, review)}
            >
              输入正确写法…
            </button>
            <button
              type="button"
              className="review-action"
              disabled={locked}
              data-testid="review-term-reject"
            data-tip={`本场保留原文；不写入共享术语库，其他会议仍会按词库提示`}
              onClick={() => onReview(segment, review, 'reject')}
            >
              确认原文
            </button>
          </span>
        );
      })}
      {showPrior ? (
        <span className="review-note is-warning" data-tip="旧稿的人工修订仍保留。可在转写模型中切回旧逐字稿，回听后核对。">
          <Icon name="circleQuestion" size={12} />
          旧稿人工修改待核对
        </span>
      ) : null}
      {showPossibleEcho ? (
        <span className="review-note" data-tip="可能是双轨重复收音">
          <Icon name="volume" size={12} />
          可能是双轨重复收音
        </span>
      ) : null}
      {showRestore ? (
        <button
          type="button"
          className="review-action"
          disabled={locked}
          data-testid="review-restore-echo"
          data-tip="把这一段恢复到逐字稿"
          onClick={() => onRestoreEcho(segment)}
        >
          恢复到逐字稿
        </button>
      ) : null}
    </div>
  );
}

/* ------------------------------ 记录卡（行内 / 边注） ------------------------------ */

interface EntryCardProps {
  entry: Entry;
  imageUrl?: string;
  imageError?: string;
  flashing: boolean;
  onAction: (action: EntryAction, entry: Entry) => void;
  variant: 'inline' | 'margin';
}

function EntryCard({ entry, imageUrl, imageError, flashing, onAction, variant }: EntryCardProps): JSX.Element {
  const isNote = entry.kind === 'note';
  const label = entryKindLabel(entry);
  return (
    <div
      className={cx('entry-card', `entry-card-${variant}`, isNote ? 'is-note' : 'is-shot', flashing && 'is-flashing')}
      data-testid="timeline-entry"
      data-kind={entry.kind}
      data-entry-id={entry.id}
      data-locate-entry={entry.id}
    >
      <div className="entry-card-head">
        <span className="entry-kind">
          <Icon name={entryIcon(entry)} size={14} />
          <span>{label}</span>
        </span>
        {variant === 'margin' ? (
          <button
            type="button"
            className="entry-time-btn"
            data-tip={`从 ${formatClock(entry.timeMs)} 回听`}
            aria-label={`从 ${formatClock(entry.timeMs)} 回听`}
            onClick={() => onAction('play', entry)}
          >
            <Icon name="play" size={10} />
            {formatClock(entry.timeMs)}
          </button>
        ) : null}
        <span className="entry-head-actions">
          {isNote ? (
            <>
              <IconButton icon="copy" label={`复制笔记`} tip="复制笔记" iconSize={13} tone="ghost" onClick={() => onAction('copy', entry)} data-testid="entry-copy" />
              <IconButton icon="pencil" label={`编辑笔记…`} tip="编辑笔记…" iconSize={13} tone="ghost" onClick={() => onAction('edit', entry)} data-testid="entry-edit" />
            </>
          ) : null}
          <IconButton icon="trash" label={`删除${label}`} tip={`删除${label}`} iconSize={13} tone="ghost" onClick={() => onAction('delete', entry)} data-testid="entry-delete" />
        </span>
      </div>
      {isNote ? (
        <div className="entry-note-text">{entry.text || '（空笔记）'}</div>
      ) : (
        <button
          type="button"
          className="entry-image-btn"
          data-tip="查看大图"
          aria-label={`查看大图 · 截图 ${formatClock(entry.timeMs)}`}
          onClick={() => onAction('lightbox', entry)}
        >
          {imageUrl ? (
            <img className="entry-image" src={imageUrl} alt={`截图 ${formatClock(entry.timeMs)}`} loading="lazy" draggable={false} />
          ) : (
            <span className="entry-image-placeholder">
              <Icon name="imageOff" size={22} />
              <span>{imageError ? '无法读取截图' : '正在读取截图…'}</span>
            </span>
          )}
          <span className="entry-image-hover">查看大图</span>
        </button>
      )}
    </div>
  );
}

function InlineEntryRow({
  entry,
  imageUrl,
  imageError,
  flashing,
  onAction,
}: {
  entry: Entry;
  imageUrl?: string;
  imageError?: string;
  flashing: boolean;
  onAction: (action: EntryAction, entry: Entry) => void;
}): JSX.Element {
  return (
    <div className={cx('entry-row', flashing && 'is-flashing')} data-testid="timeline-entry-row" data-entry-id={entry.id}>
      <div className="entry-timecol">
        <button
          type="button"
          className="entry-time-btn"
          data-tip={`从 ${formatClock(entry.timeMs)} 回听`}
          aria-label={`从 ${formatClock(entry.timeMs)} 回听`}
          data-testid="entry-time"
          onClick={() => onAction('play', entry)}
        >
          <Icon name="play" size={10} className="entry-time-play" />
          {formatClock(entry.timeMs)}
        </button>
      </div>
      <EntryCard entry={entry} imageUrl={imageUrl} imageError={imageError} flashing={flashing} onAction={onAction} variant="inline" />
    </div>
  );
}

function MarginCard({
  entry,
  imageUrl,
  imageError,
  flashing,
  onAction,
}: {
  entry: Entry;
  imageUrl?: string;
  imageError?: string;
  flashing: boolean;
  onAction: (action: EntryAction, entry: Entry) => void;
}): JSX.Element {
  return <EntryCard entry={entry} imageUrl={imageUrl} imageError={imageError} flashing={flashing} onAction={onAction} variant="margin" />;
}

function HighlightRow({
  entry,
  flashing,
  onAction,
}: {
  entry: Entry;
  imageUrl?: string;
  imageError?: string;
  flashing: boolean;
  onAction: (action: EntryAction, entry: Entry) => void;
}): JSX.Element {
  return (
    <div className={cx('highlight-row', flashing && 'is-flashing')} data-testid="timeline-highlight" data-entry-id={entry.id} data-locate-entry={entry.id}>
      <div className="entry-timecol">
        <button
          type="button"
          className="entry-time-btn highlight-time"
          data-tip={`从 ${formatClock(entry.timeMs)} 回听`}
          aria-label={`从 ${formatClock(entry.timeMs)} 回听`}
          data-testid="entry-time"
          onClick={() => onAction('play', entry)}
        >
          {formatClock(entry.timeMs)}
        </button>
      </div>
      <div className="highlight-line">
        <Icon name="starFilled" size={15} className="highlight-star" />
        <span className="highlight-label">重点</span>
        <span className="highlight-rule" aria-hidden="true" />
        <button
          type="button"
          className="highlight-review"
          data-tip="播放这个标记前 8 秒到后 12 秒"
          data-testid="highlight-review"
          onClick={() => onAction('highlight', entry)}
        >
          <Icon name="play" size={11} />
          回听前后
        </button>
        <span className="highlight-actions">
          <IconButton icon="trash" label="删除这个重点" tip="删除这个重点" iconSize={13} tone="ghost" onClick={() => onAction('delete', entry)} data-testid="highlight-delete" />
        </span>
      </div>
    </div>
  );
}
