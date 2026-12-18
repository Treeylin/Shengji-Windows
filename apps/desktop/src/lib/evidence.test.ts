import { describe, expect, it } from 'vitest';
import type { Citation, Entry } from '@/api/contracts';
import {
  EVIDENCE_ENTRY_MISSING,
  EVIDENCE_STALE,
  EVIDENCE_TIME_MISMATCH,
  EVIDENCE_TRACK_UNAVAILABLE,
  parseMeetingTimeHref,
  resolveCitation,
  resolveEvidenceHref,
} from '@/lib/evidence';
import {
  REVIEW_DOC_ID,
  REVIEW_DURATION,
  REVIEW_MEETING_ID,
  SAMPLE_CITATIONS,
  SAMPLE_ENTRIES,
  SAMPLE_SEGMENTS,
  makeSegment,
} from '@/test/fixtures';

const ctx = {
  segments: SAMPLE_SEGMENTS,
  entries: SAMPLE_ENTRIES,
  meetingTracks: ['meeting', 'microphone'] as ('meeting' | 'microphone')[],
};

function citation(overrides: Partial<Citation> & Pick<Citation, 'kind' | 'ordinal' | 'targetId' | 'timeMs'>): Citation {
  return {
    meetingId: REVIEW_MEETING_ID,
    versionId: REVIEW_DOC_ID,
    quote: '',
    status: 'valid',
    ...overrides,
  };
}

describe('resolveCitation：AI 纪要引用跳转参数', () => {
  it('T5 → 稳定 ID seg-5，从 00:12 会议声音回听', () => {
    const t5 = SAMPLE_CITATIONS.find((c) => c.kind === 'T' && c.ordinal === 5)!;
    const resolved = resolveCitation(t5, ctx);
    expect(resolved.ok).toBe(true);
    if (!resolved.ok) return;
    expect(resolved.target).toMatchObject({
      kind: 'T',
      targetId: 'seg-5',
      segmentId: 'seg-5',
      positionMs: 12000,
      track: 'meeting',
      playable: true,
    });
    expect(resolved.target.message).toBeUndefined();
  });

  it('T7/T8 → 00:18.4 / 00:21 的会议声音；不按时长比例乱跳', () => {
    for (const ordinal of [7, 8]) {
      const c = SAMPLE_CITATIONS.find((x) => x.kind === 'T' && x.ordinal === ordinal)!;
      const resolved = resolveCitation(c, ctx);
      expect(resolved.ok).toBe(true);
      if (!resolved.ok) continue;
      expect(resolved.target.targetId).toBe(`seg-${ordinal}`);
      expect(resolved.target.positionMs).toBe(ordinal === 7 ? 18400 : 21000);
      expect(resolved.target.track).toBe('meeting');
    }
  });

  it('targetId 失效时按序号 + 时间容差 + 引文校验回退；时间不符拒绝', () => {
    const byOrdinal = citation({
      kind: 'T',
      ordinal: 5,
      targetId: 'seg-stale',
      timeMs: 12000,
      quote: '许宁负责',
      track: 'meeting',
    });
    const ok = resolveCitation(byOrdinal, ctx);
    expect(ok.ok).toBe(true);
    if (ok.ok) expect(ok.target.targetId).toBe('seg-5');

    const wrongTime = citation({ kind: 'T', ordinal: 5, targetId: 'seg-stale', timeMs: 12000 + 1501, quote: '许宁负责' });
    expect(resolveCitation(wrongTime, ctx)).toEqual({ ok: false, message: EVIDENCE_TIME_MISMATCH });

    const wrongQuote = citation({ kind: 'T', ordinal: 5, targetId: 'seg-stale', timeMs: 12000, quote: '完全不相干的句子' });
    expect(resolveCitation(wrongQuote, ctx)).toEqual({ ok: false, message: EVIDENCE_TIME_MISMATCH });
  });

  it('I1 / N2 / H3 → 记录 ID 与时间点，优先用引用指定音轨', () => {
    const i1 = SAMPLE_CITATIONS.find((c) => c.kind === 'I')!;
    const n2 = SAMPLE_CITATIONS.find((c) => c.kind === 'N')!;
    const h3 = SAMPLE_CITATIONS.find((c) => c.kind === 'H')!;
    const ri = resolveCitation(i1, ctx);
    const rn = resolveCitation(n2, ctx);
    const rh = resolveCitation(h3, ctx);
    expect(ri.ok && ri.target).toMatchObject({ kind: 'I', entryId: 'e-shot', targetId: 'e-shot', positionMs: 5000, track: 'meeting', playable: true });
    expect(rn.ok && rn.target).toMatchObject({ kind: 'N', entryId: 'e-note', targetId: 'e-note', positionMs: 8000, track: 'meeting' });
    expect(rh.ok && rh.target).toMatchObject({ kind: 'H', entryId: 'e-mark', targetId: 'e-mark', positionMs: 12000, track: 'meeting' });
  });

  it('记录 targetId 失效时按序号 + 时间回退；序号指向错误类型拒绝', () => {
    const fallback = citation({ kind: 'N', ordinal: 2, targetId: 'gone', timeMs: 8000, track: 'meeting' });
    const resolved = resolveCitation(fallback, ctx);
    expect(resolved.ok).toBe(true);
    if (resolved.ok) expect(resolved.target.targetId).toBe('e-note');

    const wrongKind = citation({ kind: 'N', ordinal: 3, targetId: 'gone', timeMs: 12000 });
    expect(resolveCitation(wrongKind, ctx)).toEqual({ ok: false, message: EVIDENCE_ENTRY_MISSING });

    const missing = citation({ kind: 'I', ordinal: 9, targetId: 'gone', timeMs: 5000 });
    expect(resolveCitation(missing, ctx)).toEqual({ ok: false, message: EVIDENCE_ENTRY_MISSING });
  });

  it('过期引用需复核，不定位', () => {
    const stale = { ...SAMPLE_CITATIONS[4], status: 'stale' as const };
    expect(resolveCitation(stale, ctx)).toEqual({ ok: false, message: EVIDENCE_STALE });
    const unknown = { ...SAMPLE_CITATIONS[4], status: 'unknown' as const };
    expect(resolveCitation(unknown, ctx)).toEqual({ ok: false, message: EVIDENCE_STALE });
  });

  it('隐藏回声不自动定位', () => {
    const echo = makeSegment({ id: 'seg-echo-2', ordinal: 4.5, startMs: 9500, endMs: 10000, display: '回声', raw: '回声', hiddenEcho: true });
    const c = citation({ kind: 'T', ordinal: 5, targetId: 'seg-echo-2', timeMs: 9500, quote: '回声' });
    expect(resolveCitation(c, { ...ctx, segments: [...SAMPLE_SEGMENTS, echo] })).toEqual({ ok: false, message: EVIDENCE_TIME_MISMATCH });
  });

  it('原音轨不可用时仍定位原文，但标记不可播放并给出说明', () => {
    const t5 = SAMPLE_CITATIONS.find((c) => c.kind === 'T' && c.ordinal === 5)!;
    const resolved = resolveCitation(t5, { ...ctx, meetingTracks: ['microphone'] });
    expect(resolved.ok).toBe(true);
    if (!resolved.ok) return;
    expect(resolved.target).toMatchObject({ targetId: 'seg-5', positionMs: 12000, playable: false, message: EVIDENCE_TRACK_UNAVAILABLE });
    expect(resolved.target.track).toBeUndefined();

    const n2 = SAMPLE_CITATIONS.find((c) => c.kind === 'N')!;
    const rn = resolveCitation({ ...n2, track: undefined }, { ...ctx, meetingTracks: [] });
    expect(rn.ok).toBe(true);
    if (rn.ok) {
      expect(rn.target.playable).toBe(false);
      expect(rn.target.message).toBe(EVIDENCE_TRACK_UNAVAILABLE);
    }
  });

  it('记录定位可选择 activeTrack（仅在覆盖该时间的音轨内）', () => {
    const entries: Entry[] = [{ id: 'e-late', meetingId: REVIEW_MEETING_ID, timeMs: 16000, kind: 'note', text: '晚一点', revision: 1 }];
    const c = citation({ kind: 'N', ordinal: 1, targetId: 'e-late', timeMs: 16000 });
    const resolved = resolveCitation(c, {
      ...ctx,
      entries,
      meetingTracks: ['meeting', 'microphone'],
      activeTrack: 'microphone',
    });
    expect(resolved.ok).toBe(true);
    if (resolved.ok) expect(resolved.target.track).toBe('microphone');
  });
});

describe('meetingtime 链接解析', () => {
  it('解析秒数与 /Tn 引用；支持小数', () => {
    expect(parseMeetingTimeHref('meetingtime:12/T5')).toEqual({ timeMs: 12000, kind: 'T', ordinal: 5 });
    expect(parseMeetingTimeHref('meetingtime:8.4/N2')).toEqual({ timeMs: 8400, kind: 'N', ordinal: 2 });
    expect(parseMeetingTimeHref('meetingtime:5/I1')).toEqual({ timeMs: 5000, kind: 'I', ordinal: 1 });
    expect(parseMeetingTimeHref('meetingtime:12')).toEqual({ timeMs: 12000 });
    expect(parseMeetingTimeHref('https://example.com/meetingtime:12')).toBeNull();
  });

  it('按 kind+ordinal 精确匹配，再按时间选最近；无对应依据时提示复核', () => {
    const ok = resolveEvidenceHref('meetingtime:12/T5', SAMPLE_CITATIONS);
    expect(ok.ok).toBe(true);
    if (ok.ok) expect(ok.citation.targetId).toBe('seg-5');

    const nearest = resolveEvidenceHref('meetingtime:12.2', SAMPLE_CITATIONS);
    expect(nearest.ok).toBe(true);
    if (nearest.ok) expect(nearest.citation.kind).toBe('T');

    expect(resolveEvidenceHref('meetingtime:12/T9', SAMPLE_CITATIONS)).toMatchObject({ ok: false });
    expect(resolveEvidenceHref('https://example.com', SAMPLE_CITATIONS)).toEqual({ ok: false, message: '这条引用无法识别。' });
  });

  it('有效引用覆盖示例纪要的全部 11 条依据', () => {
    expect(SAMPLE_CITATIONS).toHaveLength(11);
    for (const c of SAMPLE_CITATIONS) {
      expect(resolveCitation(c, ctx).ok).toBe(true);
    }
    expect(REVIEW_DOC_ID).toBe('doc-review');
    expect(REVIEW_DURATION).toBe(28000);
  });
});
