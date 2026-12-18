import type { Entry, Meeting, Segment, Speaker, Track } from '@/api/contracts';
import type { SegmentExt } from '@/api/extensions';
import { firstGrapheme, graphemeLength, lastGrapheme } from './format';

export type Filter =
  | { kind: 'all' }
  | { kind: 'echoes' }
  | { kind: 'unconfirmed' }
  | { kind: 'highlights' }
  | { kind: 'annotations' }
  | { kind: 'speaker'; speakerId: string }
  | { kind: 'track'; track: Track };

export const ALL_FILTER: Filter = { kind: 'all' };

export const INSPECTOR_SPACE = 291;
export const CONTENT_WIDTH = 780;
export const MARGIN_WIDTH = 270;
export const MARGIN_GAP = 24;
export const MARGIN_AT = 860;
export const LONG_TRANSCRIPT = 500;
export const REVIEW_BEFORE_MS = 8000;
export const REVIEW_AFTER_MS = 12000;
export const MIN_DETAIL_WIDTH = 440;

export function filterKey(filter: Filter): string {
  switch (filter.kind) {
    case 'all':
    case 'echoes':
    case 'unconfirmed':
    case 'highlights':
    case 'annotations':
      return filter.kind;
    case 'speaker':
      return `speaker:${filter.speakerId}`;
    case 'track':
      return `track:${filter.track}`;
    default:
      return 'all';
  }
}

export function filterEquals(a: Filter, b: Filter): boolean {
  return filterKey(a) === filterKey(b);
}

/* ------------------------------ 布局阈值（硬算法） ------------------------------ */

export interface TranscriptLayoutInput {
  /** 详情内容列实际可用宽度（已排除侧栏、检查器及 1px 分隔、页面左右内边距）。 */
  W: number;
  segmentCount: number;
  inspectorOpen: boolean;
  hasMarginEntries: boolean;
  hasTranscript: boolean;
  filter: Filter;
}

export interface TranscriptLayout {
  reserve: boolean;
  /** 扣除尾部预留后的有效宽度。 */
  A: number;
  showMargin: boolean;
  marginMode: boolean;
  contentMax: number;
  /** 正文 + 边注整体行宽。 */
  rowWidth: number;
  textWidth: number;
  centered: boolean;
  reserveSpace: number;
}

export function computeTranscriptLayout(input: TranscriptLayoutInput): TranscriptLayout {
  const W = Math.max(0, Number.isFinite(input.W) ? input.W : 0);
  const reserve = input.segmentCount >= LONG_TRANSCRIPT && !input.inspectorOpen && W - INSPECTOR_SPACE >= MIN_DETAIL_WIDTH;
  const A = W - (reserve ? INSPECTOR_SPACE : 0);
  const showMargin =
    A >= MARGIN_AT && input.hasMarginEntries && input.hasTranscript && input.filter.kind !== 'annotations';
  const contentMax = CONTENT_WIDTH + (showMargin ? MARGIN_WIDTH + MARGIN_GAP : 0);
  const rowWidth = showMargin ? Math.min(contentMax, A) : Math.min(CONTENT_WIDTH, A);
  const textWidth = showMargin ? Math.min(CONTENT_WIDTH, Math.max(MIN_DETAIL_WIDTH, rowWidth - MARGIN_WIDTH - MARGIN_GAP)) : rowWidth;
  const centered = input.segmentCount < LONG_TRANSCRIPT;
  return {
    reserve,
    A,
    showMargin,
    marginMode: showMargin,
    contentMax,
    rowWidth: Math.max(0, rowWidth),
    textWidth: Math.max(0, textWidth),
    centered,
    reserveSpace: reserve ? INSPECTOR_SPACE : 0,
  };
}

/* ------------------------------ 筛选与待确认 ------------------------------ */

export interface HighlightRange {
  startMs: number;
  endMs: number;
}

/** 重点回听/筛选窗口：标记前 8 秒到后 12 秒，裁到录音边界。 */
export function reviewRange(entry: Entry, durationMs: number): HighlightRange {
  const dur = Number.isFinite(durationMs) && durationMs > 0 ? durationMs : Number.POSITIVE_INFINITY;
  return {
    startMs: Math.max(0, entry.timeMs - REVIEW_BEFORE_MS),
    endMs: Math.min(dur, entry.timeMs + REVIEW_AFTER_MS),
  };
}

export function highlightRanges(entries: Entry[], durationMs: number): HighlightRange[] {
  return entries.filter((e) => e.kind === 'highlight').map((e) => reviewRange(e, durationMs));
}

export function rangesOverlap(a: HighlightRange, seg: Segment): boolean {
  const segEnd = Math.max(seg.startMs, seg.endMs);
  return a.startMs <= segEnd && seg.startMs <= a.endMs;
}

export function isHidden(segment: Segment): boolean {
  return Boolean(segment.hiddenEcho);
}

/** True when a UTF-16 offset is a grapheme-cluster boundary in `text`. */
function isGraphemeBoundary(text: string, offset: number): boolean {
  if (offset < 0 || offset > text.length) return false;
  if (offset > 0 && offset < text.length) {
    const before = text.charCodeAt(offset - 1);
    const after = text.charCodeAt(offset);
    const splitsSurrogate = before >= 0xd800 && before <= 0xdbff && after >= 0xdc00 && after <= 0xdfff;
    if (splitsSurrogate) return false;
  }
  try {
    const Seg = (Intl as unknown as { Segmenter?: new (locale?: string, options?: { granularity: string }) => {
      segment: (value: string) => Iterable<{ index: number }>;
    } }).Segmenter;
    if (Seg) {
      for (const part of new Seg('zh', { granularity: 'grapheme' }).segment(text)) {
        if (part.index === offset) return true;
      }
      return offset === text.length;
    }
  } catch {
    /* fall through to the surrogate check */
  }
  return true;
}

/**
 * Mac 74 `readingText` for a row with an `EchoExcerpt`. This only affects
 * reading/display helpers; `display` (search, evidence, minutes, archive) stays
 * the full text. Offsets are UTF-16 code units, matching JavaScript strings.
 */
export function segmentReadingText(segment: Segment): string {
  const part = segment.echoExcerpt;
  if (!part) return segment.display;
  if (
    segment.hiddenEcho ||
    segment.manualText !== undefined ||
    segment.speakerOverride ||
    segment.needsReview ||
    segment.restored ||
    segment.echoReviewed === true ||
    segment.display !== segment.raw
  ) {
    return segment.display;
  }
  const reviews = (segment as SegmentExt).reviews;
  if (Array.isArray(reviews) && reviews.length > 0) return segment.display;
  if (part.start < 0 || part.start >= part.end || part.end > segment.raw.length) return segment.display;
  if (part.end - part.start >= segment.raw.length) return segment.display;
  if (!isGraphemeBoundary(segment.raw, part.start) || !isGraphemeBoundary(segment.raw, part.end)) {
    return segment.display;
  }
  return `${segment.raw.slice(0, part.start)}…${segment.raw.slice(part.end)}`;
}

export function needsReview(segment: Segment, speaker?: Speaker | null): boolean {
  if (isHidden(segment)) return false;
  const reviews = (segment as SegmentExt).reviews;
  if (segment.needsReview) return true;
  if (segment.possibleEcho && segment.restored === false) {
    // 仅作为疑似回声提示，不单独计入待确认；沿用源实现，由术语/金额/说话人决定。
  }
  if (Array.isArray(reviews) && reviews.length > 0) return true;
  if (!segment.speakerId) return true;
  if (speaker?.match === 'candidate') return true;
  return false;
}

export function matchesFilter(segment: Segment, filter: Filter, ranges: HighlightRange[]): boolean {
  switch (filter.kind) {
    case 'all':
      return !isHidden(segment);
    case 'echoes':
      return isHidden(segment);
    case 'unconfirmed':
      return !isHidden(segment) && needsReview(segment);
    case 'annotations':
      return false;
    case 'highlights':
      return !isHidden(segment) && ranges.some((r) => rangesOverlap(r, segment));
    case 'speaker':
      return !isHidden(segment) && segment.speakerId === filter.speakerId;
    case 'track':
      // 源实现：音轨筛选不排除隐藏回声，便于回听两轨。
      return segment.track === filter.track;
    default:
      return true;
  }
}

export function sortEntries(entries: Entry[]): Entry[] {
  return [...entries].sort((a, b) => a.timeMs - b.timeMs || a.id.localeCompare(b.id));
}

export function sortSegments(segments: Segment[]): Segment[] {
  return [...segments].sort((a, b) => a.ordinal - b.ordinal || a.startMs - b.startMs);
}

/** 句间拼接空格：左侧是 ASCII 字母/数字或 .,!?;:，右侧是 ASCII 字母或数字。 */
export function needsJoinSpace(leftText: string, rightText: string): boolean {
  const left = lastGrapheme(leftText);
  const right = firstGrapheme(rightText);
  if (!left || !right) return false;
  return /[A-Za-z0-9.,!?;:]/.test(left) && /[A-Za-z0-9]/.test(right);
}

export function joinText(leftText: string, rightText: string): string {
  return needsJoinSpace(leftText, rightText) ? `${leftText} ${rightText}` : `${leftText}${rightText}`;
}

/* ------------------------------ 行模型 ------------------------------ */

export interface ParagraphRow {
  kind: 'paragraph';
  key: string;
  startsTurn: boolean;
  speaker: Speaker | null;
  speakerIndex: number;
  segments: Segment[];
  joinSpaces: boolean[];
  margin: Entry[];
  firstStartMs: number;
}

export interface EntryRow {
  kind: 'entry';
  key: string;
  entry: Entry;
}

export type TranscriptRow = ParagraphRow | EntryRow;

export interface TranscriptView {
  rows: TranscriptRow[];
  paragraphs: ParagraphRow[];
  visibleSegments: Segment[];
  visibleSegmentIds: Set<string>;
  visibleEntryIds: Set<string>;
  marginEntries: Entry[];
  navEntries: Entry[];
  highlightEntries: Entry[];
  needsReviewCount: number;
  hiddenEchoCount: number;
  annotationsCount: number;
  marginMode: boolean;
  filter: Filter;
}

export interface BuildTranscriptInput {
  segments: Segment[];
  speakers: Speaker[];
  entries: Entry[];
  filter: Filter;
  marginMode: boolean;
  durationMs: number;
}

interface SpeakerInfo {
  speaker: Speaker;
  index: number;
}

function compareEntry(a: Entry, b: Entry): number {
  return a.timeMs - b.timeMs || a.id.localeCompare(b.id);
}

export function buildTranscriptView(input: BuildTranscriptInput): TranscriptView {
  const segments = sortSegments(input.segments);
  const entries = sortEntries(input.entries);
  const speakers = new Map<string, SpeakerInfo>();
  input.speakers.forEach((speaker, index) => speakers.set(speaker.id, { speaker, index }));
  const filter = input.filter;
  const marginEntries = entries.filter((e) => e.kind === 'screenshot' || e.kind === 'note');
  const navEntries = [...marginEntries];
  const highlightEntries = entries.filter((e) => e.kind === 'highlight');
  const needsReviewCount = segments.filter((seg) => needsReview(seg, speakers.get(seg.speakerId ?? '')?.speaker)).length;
  const hiddenEchoCount = segments.filter(isHidden).length;
  const ranges = filter.kind === 'highlights' ? highlightRanges(entries, input.durationMs) : [];

  const base: TranscriptView = {
    rows: [],
    paragraphs: [],
    visibleSegments: [],
    visibleSegmentIds: new Set(),
    visibleEntryIds: new Set(),
    marginEntries,
    navEntries,
    highlightEntries,
    needsReviewCount,
    hiddenEchoCount,
    annotationsCount: entries.length,
    marginMode: input.marginMode,
    filter,
  };

  if (filter.kind === 'annotations') {
    const rows: EntryRow[] = entries.map((entry) => ({ kind: 'entry', key: `entry-${entry.id}`, entry }));
    return { ...base, rows, visibleEntryIds: new Set(entries.map((e) => e.id)), marginMode: false };
  }

  const pending: Entry[] = [];
  if (filter.kind === 'all' || filter.kind === 'highlights') {
    if (input.marginMode) {
      // 边注模式：截图/笔记进入 270 列；只有重点作为行内记录打断段落。
      pending.push(...highlightEntries);
    } else if (filter.kind === 'highlights') {
      pending.push(...highlightEntries);
    } else {
      pending.push(...entries);
    }
  }
  pending.sort(compareEntry);

  const rows: TranscriptRow[] = [];
  const paragraphs: ParagraphRow[] = [];
  let pendingIndex = 0;
  let current: ParagraphRow | null = null;
  let displayedSpeaker: string | null | undefined = undefined;

  const flush = (): void => {
    if (current) {
      paragraphs.push(current);
      rows.push(current);
      current = null;
    }
  };

  const newParagraph = (segment: Segment, startsTurn: boolean): ParagraphRow => {
    const info = segment.speakerId ? speakers.get(segment.speakerId) : undefined;
    return {
      kind: 'paragraph',
      key: `s${segment.id}`,
      startsTurn,
      speaker: info?.speaker ?? null,
      speakerIndex: info?.index ?? -1,
      segments: [segment],
      joinSpaces: [false],
      margin: [],
      firstStartMs: segment.startMs,
    };
  };

  const canJoin = (paragraph: ParagraphRow, segment: Segment, startsTurn: boolean): boolean => {
    if (filter.kind === 'echoes') return false;
    if (startsTurn) return false;
    if ((segment as SegmentExt).startsTurn === true) return false;
    if (!segment.speakerId) return false;
    const last = paragraph.segments[paragraph.segments.length - 1];
    if (!last || last.speakerId !== segment.speakerId) return false;
    if (isHidden(last) || isHidden(segment)) return false;
    const info = speakers.get(segment.speakerId);
    if (!info || info.speaker.confirmed !== true) return false;
    if (!(segment.startMs - last.endMs < REVIEW_AFTER_MS)) return false; // 间隔 ≥12 秒不合并
    const prevText = paragraph.segments.map((s, i) => (i === 0 ? s.display : `${paragraph.joinSpaces[i] ? ' ' : ''}${s.display}`)).join('');
    if (prevText.endsWith('\n') || segment.display.startsWith('\n')) return false;
    const space = needsJoinSpace(prevText, segment.display);
    const nextLength = graphemeLength(prevText) + (space ? 1 : 0) + graphemeLength(segment.display);
    if (nextLength > 300) return false;
    return true;
  };

  for (const segment of segments) {
    const visible = matchesFilter(segment, filter, ranges);
    let startsTurn = false;
    if (!visible && isHidden(segment)) {
      // 隐藏回声不打断当前轮次，也不重置状态。
      startsTurn = false;
    } else {
      if (segment.speakerId !== displayedSpeaker) displayedSpeaker = null;
      if (visible) {
        startsTurn = displayedSpeaker === null;
        displayedSpeaker = segment.speakerId;
      }
    }
    if (!visible) continue;

    while (pendingIndex < pending.length && pending[pendingIndex].timeMs <= segment.startMs) {
      flush();
      const entry = pending[pendingIndex];
      rows.push({ kind: 'entry', key: `entry-${entry.id}`, entry });
      pendingIndex += 1;
    }

    if (!current || !canJoin(current, segment, startsTurn)) {
      flush();
      current = newParagraph(segment, startsTurn);
    } else {
      const prev = current;
      const prevText = prev.segments
        .map((s, i) => (i === 0 ? s.display : `${prev.joinSpaces[i] ? ' ' : ''}${s.display}`))
        .join('');
      const space = needsJoinSpace(prevText, segment.display);
      prev.segments.push(segment);
      prev.joinSpaces.push(space);
    }
  }
  flush();
  while (pendingIndex < pending.length) {
    const entry = pending[pendingIndex];
    rows.push({ kind: 'entry', key: `entry-${entry.id}`, entry });
    pendingIndex += 1;
  }

  // 边注归属：归到最后一条 sentence.start <= entry.seconds + 0.5 的可见句；无则第一条。
  if (input.marginMode && marginEntries.length > 0) {
    const visibleSegs: { startMs: number; row: ParagraphRow }[] = [];
    for (const row of rows) {
      if (row.kind !== 'paragraph') continue;
      for (const seg of row.segments) visibleSegs.push({ startMs: seg.startMs, row });
    }
    if (visibleSegs.length > 0) {
      for (const entry of marginEntries) {
        let target: { startMs: number; row: ParagraphRow } | null = null;
        for (const candidate of visibleSegs) {
          if (candidate.startMs <= entry.timeMs + 500) target = candidate;
        }
        const chosen = target ?? visibleSegs[0];
        chosen.row.margin.push(entry);
      }
      for (const row of rows) {
        if (row.kind === 'paragraph') row.margin.sort(compareEntry);
      }
    }
  }

  const visibleSegments: Segment[] = [];
  const visibleSegmentIds = new Set<string>();
  const visibleEntryIds = new Set<string>();
  for (const row of rows) {
    if (row.kind === 'paragraph') {
      for (const seg of row.segments) {
        visibleSegments.push(seg);
        visibleSegmentIds.add(seg.id);
      }
      for (const entry of row.margin) visibleEntryIds.add(entry.id);
    } else {
      visibleEntryIds.add(row.entry.id);
    }
  }

  return {
    ...base,
    rows,
    paragraphs,
    visibleSegments,
    visibleSegmentIds,
    visibleEntryIds,
    marginMode: input.marginMode,
  };
}

/* ------------------------------ 统计与工具 ------------------------------ */

export function speakerSegmentCounts(segments: Segment[], speakers: Speaker[]): Map<string, number> {
  const counts = new Map<string, number>();
  for (const speaker of speakers) counts.set(speaker.id, 0);
  for (const seg of segments) {
    if (!seg.speakerId) continue;
    counts.set(seg.speakerId, (counts.get(seg.speakerId) ?? 0) + 1);
  }
  return counts;
}

export function trackSegmentCounts(segments: Segment[]): Map<Track, number> {
  const counts = new Map<Track, number>();
  for (const seg of segments) counts.set(seg.track, (counts.get(seg.track) ?? 0) + 1);
  return counts;
}

/** 该段之后连续同一说话人的段数（用于“连同后面 N 段”）。返回值不含当前段。 */
export function runLength(segments: Segment[], segmentId: string): number {
  const ordered = sortSegments(segments);
  const at = ordered.findIndex((s) => s.id === segmentId);
  if (at < 0) return 0;
  const base = ordered[at];
  let count = 0;
  for (let i = at + 1; i < ordered.length; i += 1) {
    if (ordered[i].speakerId !== base.speakerId) break;
    count += 1;
  }
  return count;
}

export function segmentIndex(segments: Segment[], segmentId: string): number {
  return sortSegments(segments).findIndex((s) => s.id === segmentId);
}

export function entryIndex(entries: Entry[], entryId: string): number {
  return sortEntries(entries).findIndex((e) => e.id === entryId);
}

/** 播放时高亮句：优先当前轨；重叠时优先当前轨；空隙不假高亮。 */
export function findActiveSegment(
  segments: Segment[],
  positionMs: number,
  track?: Track | null,
): Segment | null {
  const ordered = sortSegments(segments);
  const candidates = ordered.filter(
    (s) => !isHidden(s) && s.startMs <= positionMs + 50 && positionMs < s.endMs + 400,
  );
  if (candidates.length === 0) return null;
  if (track) {
    const onTrack = candidates.filter((s) => s.track === track);
    if (onTrack.length > 0) return onTrack.reduce((a, b) => (b.startMs >= a.startMs ? b : a));
  }
  return candidates.reduce((a, b) => (b.startMs >= a.startMs ? b : a));
}

export function meetingSourceTracks(meeting: Meeting): Track[] {
  return meeting.tracks.length ? meeting.tracks : ['microphone'];
}

export function entryRefOrdinal(entry: Entry, entries: Entry[]): number {
  return entryIndex(entries, entry.id) + 1;
}

export function buildFilterCounts(input: {
  segments: Segment[];
  speakers: Speaker[];
  entries: Entry[];
}): {
  highlights: number;
  needsReview: number;
  hiddenEchoes: number;
  annotations: number;
  speakerCounts: Map<string, number>;
  trackCounts: Map<Track, number>;
} {
  const speakerCounts = speakerSegmentCounts(input.segments, input.speakers);
  const trackCounts = trackSegmentCounts(input.segments);
  return {
    highlights: input.entries.filter((e) => e.kind === 'highlight').length,
    needsReview: input.segments.filter((s) => needsReview(s, input.speakers.find((sp) => sp.id === s.speakerId))).length,
    hiddenEchoes: input.segments.filter(isHidden).length,
    annotations: input.entries.length,
    speakerCounts,
    trackCounts,
  };
}
