import { describe, expect, it } from 'vitest';
import type { Entry } from '@/api/contracts';
import type { SegmentExt } from '@/api/extensions';
import {
  buildFilterCounts,
  buildTranscriptView,
  computeTranscriptLayout,
  findActiveSegment,
  needsJoinSpace,
  reviewRange,
  runLength,
  segmentReadingText,
  type ParagraphRow,
} from '@/lib/transcript';
import {
  SAMPLE_DURATION,
  SAMPLE_ENTRIES,
  SAMPLE_SEGMENTS,
  SAMPLE_SPEAKERS,
  makeSegment,
} from '@/test/fixtures';

describe('segmentReadingText：74 EchoExcerpt 只裁显示不改 display', () => {
  const withExcerpt = (raw: string, start: number, end: number, extra: Partial<SegmentExt> = {}) =>
    makeSegment({ raw, display: raw, echoExcerpt: { original: 0, start, end, sourceTimeMs: 0 }, ...extra });

  it('UTF-16 边界与 emoji/组合字符', () => {
    expect(segmentReadingText(withExcerpt('A𠮷B', 1, 3))).toBe('A…B');
    expect(segmentReadingText(withExcerpt('A👩‍💻B', 1, 6))).toBe('A…B');
    // Splitting a surrogate pair or grapheme cluster falls back to display.
    expect(segmentReadingText(withExcerpt('A𠮷B', 2, 3))).toBe('A𠮷B');
    expect(segmentReadingText(withExcerpt('e\u0301X', 1, 2))).toBe('e\u0301X');
    expect(segmentReadingText(withExcerpt('A👩‍💻B', 2, 5))).toBe('A👩‍💻B');
  });

  it('受保护、待确认或 display 非 raw 时不裁剪', () => {
    const base = withExcerpt('A𠮷B', 1, 3);
    expect(segmentReadingText(base)).toBe('A…B');
    for (const extra of [
      { hiddenEcho: true },
      { manualText: '改' },
      { speakerOverride: true },
      { needsReview: true },
      { restored: true },
      { echoReviewed: true },
      { display: 'A吉B' },
      { reviews: [{ id: 'r1', kind: 'term', original: '𠮷', candidates: ['吉'] }] },
    ] as Partial<SegmentExt>[]) {
      expect(segmentReadingText({ ...base, ...extra } as SegmentExt)).toBe(
        extra.display ?? base.raw,
      );
    }
    expect(segmentReadingText(withExcerpt('A𠮷B', 0, 4))).toBe('A𠮷B');
    expect(segmentReadingText(withExcerpt('A𠮷B', 3, 1))).toBe('A𠮷B');
  });
});

const baseLayout = {
  segmentCount: 8,
  inspectorOpen: false,
  hasMarginEntries: true,
  hasTranscript: true,
  filter: { kind: 'all' as const },
};

function paragraphs(view: ReturnType<typeof buildTranscriptView>): ParagraphRow[] {
  return view.rows.filter((row): row is ParagraphRow => row.kind === 'paragraph');
}

describe('computeTranscriptLayout 布局阈值', () => {
  it('A=859 不显示边注，A=860 进入边注模式', () => {
    const at859 = computeTranscriptLayout({ ...baseLayout, W: 859 });
    expect(at859.showMargin).toBe(false);
    expect(at859.A).toBe(859);
    expect(at859.contentMax).toBe(780);
    expect(at859.rowWidth).toBe(780);
    expect(at859.textWidth).toBe(780);

    const at860 = computeTranscriptLayout({ ...baseLayout, W: 860 });
    expect(at860.showMargin).toBe(true);
    expect(at860.marginMode).toBe(true);
    expect(at860.A).toBe(860);
    expect(at860.contentMax).toBe(1074);
    expect(at860.rowWidth).toBe(860);
    expect(at860.textWidth).toBe(566);
  });

  it('宽窗下内容列封顶 1074（正文 780 + 边注 270 + 间距 24）', () => {
    const wide = computeTranscriptLayout({ ...baseLayout, W: 1400 });
    expect(wide.rowWidth).toBe(1074);
    expect(wide.textWidth).toBe(780);
    expect(wide.centered).toBe(true);
  });

  it('W=440 仍保持 440 正文宽；W=730 不进入边注', () => {
    const w440 = computeTranscriptLayout({ ...baseLayout, W: 440 });
    expect(w440.showMargin).toBe(false);
    expect(w440.rowWidth).toBe(440);
    expect(w440.textWidth).toBe(440);

    const w730 = computeTranscriptLayout({ ...baseLayout, W: 730 });
    expect(w730.showMargin).toBe(false);
    expect(w730.rowWidth).toBe(730);
    expect(w730.textWidth).toBe(730);
  });

  it('长稿（≥500 段）在 W≥731 且检查器关闭时预留 291；检查器打开不再二次扣除', () => {
    const longBase = { ...baseLayout, segmentCount: 500 };
    const w730 = computeTranscriptLayout({ ...longBase, W: 730 });
    expect(w730.reserve).toBe(false);
    expect(w730.A).toBe(730);
    expect(w730.reserveSpace).toBe(0);

    const w731 = computeTranscriptLayout({ ...longBase, W: 731 });
    expect(w731.reserve).toBe(true);
    expect(w731.A).toBe(440);
    expect(w731.rowWidth).toBe(440);
    expect(w731.textWidth).toBe(440);
    expect(w731.centered).toBe(false);
    expect(w731.reserveSpace).toBe(291);

    const withInspector = computeTranscriptLayout({ ...longBase, W: 731, inspectorOpen: true });
    expect(withInspector.reserve).toBe(false);
    expect(withInspector.A).toBe(731);
    expect(withInspector.reserveSpace).toBe(0);

    const wideInspector = computeTranscriptLayout({ ...longBase, W: 1000, inspectorOpen: true });
    expect(wideInspector.reserve).toBe(false);
    expect(wideInspector.A).toBe(1000);
    expect(wideInspector.showMargin).toBe(true);
    expect(wideInspector.rowWidth).toBe(1000);
    expect(wideInspector.textWidth).toBe(706);
    expect(wideInspector.reserveSpace).toBe(0);

    const wideClosed = computeTranscriptLayout({ ...longBase, W: 1000, inspectorOpen: false });
    expect(wideClosed.reserve).toBe(true);
    expect(wideClosed.A).toBe(709);
    expect(wideClosed.showMargin).toBe(false);
    expect(wideClosed.rowWidth).toBe(709);
    expect(wideClosed.centered).toBe(false);
  });

  it('annotations 筛选强制行内、不进入边注模式', () => {
    const view = computeTranscriptLayout({ ...baseLayout, W: 1000, filter: { kind: 'annotations' } });
    expect(view.showMargin).toBe(false);
    expect(view.rowWidth).toBe(780);
    expect(view.textWidth).toBe(780);
    expect(view.contentMax).toBe(780);
  });

  it('少于 500 段时居中；达到 500 段不居中', () => {
    expect(computeTranscriptLayout({ ...baseLayout, W: 1200 }).centered).toBe(true);
    expect(computeTranscriptLayout({ ...baseLayout, segmentCount: 500, W: 1200 }).centered).toBe(false);
  });
});

describe('buildTranscriptView 段落 / 边注 / 筛选', () => {
  const build = (input: Partial<Parameters<typeof buildTranscriptView>[0]> = {}) =>
    buildTranscriptView({
      segments: SAMPLE_SEGMENTS,
      speakers: SAMPLE_SPEAKERS,
      entries: SAMPLE_ENTRIES,
      filter: { kind: 'all' },
      marginMode: true,
      durationMs: SAMPLE_DURATION,
      ...input,
    });

  it('边注模式：T3+T4 合并、重点打断后 T5 独立且无头、T7+T8 合并', () => {
    const view = build();
    expect(view.rows.map((row) => row.kind)).toEqual([
      'paragraph',
      'paragraph',
      'paragraph',
      'entry',
      'paragraph',
      'paragraph',
      'paragraph',
    ]);
    const rows = paragraphs(view);
    expect(rows.map((row) => row.segments.map((s) => s.id))).toEqual([
      ['seg-1'],
      ['seg-2'],
      ['seg-3', 'seg-4'],
      ['seg-5'],
      ['seg-6'],
      ['seg-7', 'seg-8'],
    ]);
    expect(rows[0].startsTurn).toBe(true);
    expect(rows[1].startsTurn).toBe(true);
    expect(rows[2].startsTurn).toBe(true);
    const t5 = rows[3];
    expect(t5.startsTurn).toBe(false);
    expect(t5.speaker?.name).toBe('林晨');
    expect(rows[5].startsTurn).toBe(true);
    expect(rows[5].segments.map((s) => s.id)).toEqual(['seg-7', 'seg-8']);
    expect(view.rows[3]).toMatchObject({ kind: 'entry', entry: { id: 'e-mark' } });
  });

  it('边注归属：5s 截图、8s 笔记都归到 T3/T4 段落；重点保持行内', () => {
    const view = build();
    const rows = paragraphs(view);
    expect(rows[2].margin.map((e) => e.id)).toEqual(['e-shot', 'e-note']);
    expect(rows[3].margin).toEqual([]);
    expect(view.visibleEntryIds.size).toBe(3);
  });

  it('行内模式：记录按时间插在段落之间，T3/T4 被记录打断', () => {
    const view = build({ marginMode: false });
    expect(view.rows.map((row) => (row.kind === 'paragraph' ? row.segments.map((s) => s.id).join('+') : `entry:${row.entry.id}`))).toEqual([
      'seg-1',
      'seg-2',
      'entry:e-shot',
      'seg-3',
      'entry:e-note',
      'seg-4',
      'entry:e-mark',
      'seg-5',
      'seg-6',
      'seg-7+seg-8',
    ]);
  });

  it('annotations 筛选直接列出全部条目', () => {
    const view = build({ filter: { kind: 'annotations' } });
    expect(view.rows.map((row) => (row.kind === 'entry' ? row.entry.id : 'paragraph'))).toEqual(['e-shot', 'e-note', 'e-mark']);
    expect(view.visibleSegments).toEqual([]);
    expect(view.visibleEntryIds.size).toBe(3);
    expect(view.marginEntries.map((e) => e.id)).toEqual(['e-shot', 'e-note']);
  });

  it('隐藏回声：全部视图不显示且不打断合并；回声筛选只显示隐藏回声', () => {
    const echo: SegmentExt = makeSegment({
      id: 'seg-echo',
      ordinal: 4.5,
      startMs: 9500,
      endMs: 10000,
      raw: '回声',
      display: '回声',
      hiddenEcho: true,
    });
    const segments = [...SAMPLE_SEGMENTS, echo];
    const all = build({ segments });
    expect(all.visibleSegmentIds.has('seg-echo')).toBe(false);
    expect(paragraphs(all).map((p) => p.segments.map((s) => s.id))).toContainEqual(['seg-3', 'seg-4']);
    expect(paragraphs(all).map((p) => p.segments.map((s) => s.id))).toContainEqual(['seg-7', 'seg-8']);

    const echoes = build({ segments, filter: { kind: 'echoes' } });
    expect(echoes.rows).toHaveLength(1);
    expect(echoes.rows[0]).toMatchObject({ kind: 'paragraph' });
    expect(paragraphs(echoes)[0].segments.map((s) => s.id)).toEqual(['seg-echo']);
    expect(echoes.hiddenEchoCount).toBe(1);
  });

  it('有人工修改 / 术语待确认时进入待确认筛选并计数', () => {
    const segments = SAMPLE_SEGMENTS.map((s) =>
      s.id === 'seg-5'
        ? {
            ...s,
            needsReview: true,
            reviews: [{ id: 'rev-1', kind: 'term' as const, original: '样机', candidates: ['样品'] }],
          }
        : s,
    );
    const view = build({ segments, filter: { kind: 'unconfirmed' } });
    expect(view.needsReviewCount).toBe(1);
    expect(Array.from(view.visibleSegmentIds)).toEqual(['seg-5']);
    // 边注（截图 / 笔记）仍附着到当前可见段落；重点记录不参与待确认筛选。
    expect(Array.from(view.visibleEntryIds).sort()).toEqual(['e-note', 'e-shot']);
    expect(view.rows[0]).toMatchObject({ kind: 'paragraph' });
    expect(paragraphs(view)[0].margin.map((e) => e.id)).toEqual(['e-shot', 'e-note']);
  });

  it('重点筛选按标记前后窗口选段，不换轨道', () => {
    const view = build({ filter: { kind: 'highlights' } });
    expect(Array.from(view.visibleSegmentIds)).toEqual(['seg-2', 'seg-3', 'seg-4', 'seg-5', 'seg-6', 'seg-7', 'seg-8']);
    expect(paragraphs(view).flatMap((p) => p.segments).every((s) => s.track === 'meeting' || s.track === 'microphone')).toBe(true);
  });

  it('说话人 / 音轨筛选与计数', () => {
    const counts = buildFilterCounts({ segments: SAMPLE_SEGMENTS, speakers: SAMPLE_SPEAKERS, entries: SAMPLE_ENTRIES });
    expect(counts).toMatchObject({ highlights: 1, annotations: 3, hiddenEchoes: 0, needsReview: 0 });
    expect(counts.speakerCounts.get('spk-lin')).toBe(6);
    expect(counts.speakerCounts.get('spk-xu')).toBe(2);
    expect(counts.trackCounts.get('meeting')).toBe(6);
    expect(counts.trackCounts.get('microphone')).toBe(2);

    const xu = build({ filter: { kind: 'speaker', speakerId: 'spk-xu' } });
    expect(paragraphs(xu).flatMap((p) => p.segments).map((s) => s.id)).toEqual(['seg-2', 'seg-6']);

    const mic = build({ filter: { kind: 'track', track: 'microphone' } });
    expect(paragraphs(mic).flatMap((p) => p.segments).map((s) => s.id)).toEqual(['seg-2', 'seg-6']);
  });

  it('T5 重点后无头段落：startsTurn 由源实现决定的连续说话人状态给出', () => {
    const view = build();
    const t5 = paragraphs(view).find((p) => p.segments[0].id === 'seg-5')!;
    expect(t5.startsTurn).toBe(false);
    // 句间空格规则：中文句号后不加空格。
    expect(paragraphs(view).find((p) => p.segments.length === 2)!.joinSpaces).toEqual([false, false]);
  });
});

describe('merge 条件（由源实现算法驱动）', () => {
  const build = (segments: SegmentExt[]) =>
    buildTranscriptView({
      segments,
      speakers: SAMPLE_SPEAKERS,
      entries: [],
      filter: { kind: 'all' },
      marginMode: true,
      durationMs: SAMPLE_DURATION,
    });

  it('间隔 ≥12 秒不合并', () => {
    const a = makeSegment({ id: 'a', ordinal: 1, startMs: 0, endMs: 2000, display: '第一句。', raw: '第一句。' });
    const b = makeSegment({ id: 'b', ordinal: 2, startMs: 14000, endMs: 16000, display: '第二句。', raw: '第二句。' });
    expect(paragraphs(build([a, b])).map((p) => p.segments.map((s) => s.id))).toEqual([['a'], ['b']]);
  });

  it('文本超过 300 字不合并；边界换行不合并', () => {
    const longText = '长'.repeat(200);
    const a = makeSegment({ id: 'a', ordinal: 1, startMs: 0, endMs: 2000, display: longText, raw: longText });
    const b = makeSegment({ id: 'b', ordinal: 2, startMs: 2500, endMs: 4500, display: longText, raw: longText });
    expect(paragraphs(build([a, b])).map((p) => p.segments.map((s) => s.id))).toEqual([['a'], ['b']]);

    const c = makeSegment({ id: 'c', ordinal: 3, startMs: 5000, endMs: 7000, display: '第一行\n', raw: '第一行\n' });
    const d = makeSegment({ id: 'd', ordinal: 4, startMs: 7500, endMs: 9000, display: '第二行', raw: '第二行' });
    expect(paragraphs(build([c, d])).map((p) => p.segments.map((s) => s.id))).toEqual([['c'], ['d']]);
  });

  it('未确认说话人不合并', () => {
    const speakers = SAMPLE_SPEAKERS.map((s) => (s.id === 'spk-lin' ? { ...s, confirmed: false } : s));
    const view = buildTranscriptView({
      segments: SAMPLE_SEGMENTS,
      speakers,
      entries: [],
      filter: { kind: 'all' },
      marginMode: true,
      durationMs: SAMPLE_DURATION,
    });
    expect(paragraphs(view).map((p) => p.segments.map((s) => s.id))).toContainEqual(['seg-3']);
    expect(paragraphs(view).map((p) => p.segments.map((s) => s.id))).toContainEqual(['seg-4']);
  });

  it('英文句间加空格', () => {
    expect(needsJoinSpace('Hello.', 'World')).toBe(true);
    expect(needsJoinSpace('你好。', '世界')).toBe(false);
  });
});

describe('reviewRange / findActiveSegment / runLength', () => {
  it('重点回听前后 8s/12s 并裁到录音边界', () => {
    expect(reviewRange({ id: 'h', meetingId: 'm', timeMs: 12000, kind: 'highlight', revision: 1 }, 28000)).toEqual({
      startMs: 4000,
      endMs: 24000,
    });
    expect(reviewRange({ id: 'h', meetingId: 'm', timeMs: 5000, kind: 'highlight', revision: 1 }, 28000)).toEqual({
      startMs: 0,
      endMs: 17000,
    });
    expect(reviewRange({ id: 'h', meetingId: 'm', timeMs: 25000, kind: 'highlight', revision: 1 }, 28000)).toEqual({
      startMs: 17000,
      endMs: 28000,
    });
  });

  it('当前播放段按时间与音轨定位，不按比例跳', () => {
    expect(findActiveSegment(SAMPLE_SEGMENTS, 9000, 'meeting')?.id).toBe('seg-4');
    expect(findActiveSegment(SAMPLE_SEGMENTS, 5300, 'meeting')?.id).toBe('seg-3');
    expect(findActiveSegment(SAMPLE_SEGMENTS, 12300, 'meeting')?.id).toBe('seg-5');
    expect(findActiveSegment(SAMPLE_SEGMENTS, 16000, 'microphone')?.id).toBe('seg-6');
    expect(findActiveSegment(SAMPLE_SEGMENTS, 27000, 'meeting')).toBeNull();
  });

  it('“连同后面 N 段”不跨说话人', () => {
    expect(runLength(SAMPLE_SEGMENTS, 'seg-3')).toBe(2);
    expect(runLength(SAMPLE_SEGMENTS, 'seg-5')).toBe(0);
    expect(runLength(SAMPLE_SEGMENTS, 'seg-7')).toBe(1);
    expect(runLength(SAMPLE_SEGMENTS, 'seg-x')).toBe(0);
  });

  it('annotations 数量与筛选计数使用原始记录', () => {
    const entries: Entry[] = [...SAMPLE_ENTRIES, { id: 'e-extra', meetingId: 'm', timeMs: 15000, kind: 'note', text: '补充', revision: 1 }];
    const counts = buildFilterCounts({ segments: SAMPLE_SEGMENTS, speakers: SAMPLE_SPEAKERS, entries });
    expect(counts.annotations).toBe(4);
    expect(counts.highlights).toBe(1);
  });
});
