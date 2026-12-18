import type { Citation, Entry, Segment, Track } from '@/api/contracts';
import { formatClock } from './format';
import { sortEntries, sortSegments } from './transcript';

export interface EvidenceTarget {
  kind: Citation['kind'];
  targetId: string;
  positionMs: number;
  track?: Track;
  quote: string;
  playable: boolean;
  message?: string;
  segmentId?: string;
  entryId?: string;
}

export type EvidenceResolution = { ok: true; target: EvidenceTarget } | { ok: false; message: string };

export interface EvidenceContext {
  segments: Segment[];
  entries: Entry[];
  meetingTracks: Track[];
  activeTrack?: Track;
}

const ENTRY_KIND: Record<'I' | 'N' | 'H', Entry['kind']> = {
  I: 'screenshot',
  N: 'note',
  H: 'highlight',
};

const TIME_TOLERANCE_MS = 1500;

export const EVIDENCE_TIME_MISMATCH = '这条引用与当前逐字稿不一致，请核对原话。';
export const EVIDENCE_ENTRY_MISSING = '这条时间轴记录已变更，无法定位。';
export const EVIDENCE_STALE = '引用需复核：这条引用基于旧版资料，请核对原话。';
export const EVIDENCE_TRACK_UNAVAILABLE = '已定位原文，原音轨不可用。';

function normalizeText(text: string): string {
  return text.replace(/\s+/g, '').replace(/[，。！？；：、,.!?;:]/g, '');
}

function pickTrack(
  citation: Citation,
  timeMs: number,
  segments: Segment[],
  meetingTracks: Track[],
  activeTrack?: Track,
): Track | undefined {
  if (citation.track && meetingTracks.includes(citation.track)) return citation.track;
  const covering = sortSegments(segments).filter((s) => !s.hiddenEcho && s.startMs <= timeMs && timeMs < s.endMs);
  if (activeTrack && meetingTracks.includes(activeTrack) && covering.some((s) => s.track === activeTrack)) return activeTrack;
  if (meetingTracks.includes('meeting') && covering.some((s) => s.track === 'meeting')) return 'meeting';
  const firstCovering = covering.find((s) => meetingTracks.includes(s.track));
  if (firstCovering) return firstCovering.track;
  if (activeTrack && meetingTracks.includes(activeTrack)) return activeTrack;
  return meetingTracks[0];
}

/**
 * 校验并解析一条纪要引用：优先稳定 ID；其次序号 + 时间基准核对；不按时长比例乱跳。
 */
export function resolveCitation(citation: Citation, ctx: EvidenceContext): EvidenceResolution {
  if (citation.status !== 'valid') {
    return { ok: false, message: EVIDENCE_STALE };
  }
  const segments = sortSegments(ctx.segments);
  const entries = sortEntries(ctx.entries);
  const tracks = ctx.meetingTracks;

  if (citation.kind === 'T') {
    let segment = segments.find((s) => s.id === citation.targetId) ?? null;
    if (!segment) {
      const byOrdinal = segments.find((s) => s.ordinal === citation.ordinal) ?? null;
      if (byOrdinal) {
        const timeOk = Math.abs(byOrdinal.startMs - citation.timeMs) <= TIME_TOLERANCE_MS;
        const quoteOk = !citation.quote || normalizeText(byOrdinal.display).includes(normalizeText(citation.quote)) || normalizeText(citation.quote).includes(normalizeText(byOrdinal.display));
        if (timeOk && quoteOk) segment = byOrdinal;
      }
    }
    if (!segment) return { ok: false, message: EVIDENCE_TIME_MISMATCH };
    if (segment.hiddenEcho) return { ok: false, message: EVIDENCE_TIME_MISMATCH };
    const track = segment.track;
    const available = tracks.includes(track);
    const target: EvidenceTarget = {
      kind: 'T',
      targetId: segment.id,
      segmentId: segment.id,
      positionMs: segment.startMs,
      track: available ? track : undefined,
      quote: segment.display,
      playable: available,
      ...(available ? {} : { message: EVIDENCE_TRACK_UNAVAILABLE }),
    };
    return { ok: true, target };
  }

  const expectedKind = ENTRY_KIND[citation.kind];
  let entry = entries.find((e) => e.id === citation.targetId) ?? null;
  if (!entry) {
    const byOrdinal = entries[citation.ordinal - 1] ?? null;
    if (byOrdinal && byOrdinal.kind === expectedKind && Math.abs(byOrdinal.timeMs - citation.timeMs) <= TIME_TOLERANCE_MS) {
      entry = byOrdinal;
    }
  }
  if (!entry || entry.kind !== expectedKind) return { ok: false, message: EVIDENCE_ENTRY_MISSING };
  const track = pickTrack(citation, entry.timeMs, segments, tracks, ctx.activeTrack);
  const available = track !== undefined && tracks.includes(track);
  const target: EvidenceTarget = {
    kind: citation.kind,
    targetId: entry.id,
    entryId: entry.id,
    positionMs: entry.timeMs,
    track: available ? track : undefined,
    quote: entry.text ?? citation.quote,
    playable: available,
    ...(available ? {} : { message: EVIDENCE_TRACK_UNAVAILABLE }),
  };
  return { ok: true, target };
}

export interface ParsedMeetingTime {
  timeMs: number;
  kind?: Citation['kind'];
  ordinal?: number;
}

/** meetingtime:秒[/Tn|/In|/Nn|/Hn] */
export function parseMeetingTimeHref(href: string): ParsedMeetingTime | null {
  const match = /^meetingtime:(\d+(?:\.\d+)?)(?:\/([TINH])(\d+))?$/i.exec(href.trim());
  if (!match) return null;
  const seconds = Number(match[1]);
  if (!Number.isFinite(seconds)) return null;
  const kind = match[2] ? (match[2].toUpperCase() as Citation['kind']) : undefined;
  const ordinal = match[3] ? Number(match[3]) : undefined;
  return {
    timeMs: Math.round(seconds * 1000),
    ...(kind ? { kind } : {}),
    ...(ordinal !== undefined ? { ordinal } : {}),
  };
}

export function isMeetingTimeHref(href: string): boolean {
  return /^meetingtime:/i.test(href.trim());
}

export function citationRefKey(citation: Pick<Citation, 'kind' | 'ordinal'>): string {
  return `${citation.kind}${citation.ordinal}`;
}

export function citationLabel(citation: Pick<Citation, 'kind' | 'ordinal' | 'timeMs'>): string {
  return `${formatClock(citation.timeMs)} ${citation.kind}${citation.ordinal}`;
}

export type HrefResolution = { ok: true; citation: Citation } | { ok: false; message: string };

/** 只处理 meetingtime: 业务引用；其他 URL 在渲染层不获得跳转权限。 */
export function resolveEvidenceHref(href: string, citations: Citation[]): HrefResolution {
  const parsed = parseMeetingTimeHref(href);
  if (!parsed) return { ok: false, message: '这条引用无法识别。' };
  if (parsed.kind && parsed.ordinal !== undefined) {
    const exact = citations.filter((c) => c.kind === parsed.kind && c.ordinal === parsed.ordinal);
    if (exact.length === 0) return { ok: false, message: '引用需复核：这条引用在当前纪要中找不到对应依据。' };
    const sorted = [...exact].sort((a, b) => Math.abs(a.timeMs - parsed.timeMs) - Math.abs(b.timeMs - parsed.timeMs));
    return { ok: true, citation: sorted[0] };
  }
  const byTime = [...citations].sort((a, b) => Math.abs(a.timeMs - parsed.timeMs) - Math.abs(b.timeMs - parsed.timeMs))[0];
  if (byTime && Math.abs(byTime.timeMs - parsed.timeMs) <= 500) return { ok: true, citation: byTime };
  return { ok: false, message: '引用需复核：这条引用在当前纪要中找不到对应依据。' };
}
