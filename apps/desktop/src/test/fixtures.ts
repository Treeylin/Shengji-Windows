import type { Citation, Doc, Entry, Job, Meeting, Player, Preferences, Segment, Session, Speaker } from '@/api/contracts';
import type { SegmentExt } from '@/api/extensions';
import { DEFAULT_HOTKEYS } from '@/lib/hotkey';

export const REVIEW_MEETING_ID = 'meet-review';
export const REVIEW_DOC_ID = 'doc-review';
export const REVIEW_DURATION = 28000;
export const SAMPLE_DURATION = REVIEW_DURATION;

export const SAMPLE_SPEAKERS: Speaker[] = [
  { id: 'spk-lin', name: '林晨', confirmed: true, match: 'manual' },
  { id: 'spk-xu', name: '许宁', confirmed: true, match: 'automatic' },
];

export const SAMPLE_MEETING: Meeting = {
  id: REVIEW_MEETING_ID,
  title: '新品设计评审',
  manualTitle: false,
  source: 'feishu',
  startedAt: '2026-12-15T03:00:00.000Z',
  durationMs: REVIEW_DURATION,
  status: 'complete',
  tracks: ['meeting', 'microphone'],
  revision: 1,
};

export const SAMPLE_DOC: Doc = {
  id: REVIEW_DOC_ID,
  meetingId: REVIEW_MEETING_ID,
  model: 'senseVoice',
  revision: 1,
  segmentCount: 8,
  speakers: SAMPLE_SPEAKERS,
  createdAt: '2026-12-15T03:01:00.000Z',
};

export const SAMPLE_SEGMENTS: SegmentExt[] = [
  seg('seg-1', 1, 'meeting', 0, 2000, 'spk-lin', '大家好，今天我们来评审新品设计。'),
  seg('seg-2', 2, 'microphone', 2450, 4500, 'spk-xu', '我先把这一版的样机情况说一下。'),
  seg('seg-3', 3, 'meeting', 5000, 7500, 'spk-lin', '外观部分我们倾向于浅色机身，这样看起来更轻。'),
  seg('seg-4', 4, 'meeting', 8000, 11000, 'spk-lin', '屏幕边框再窄一点，夜间模式亮度降低一些。'),
  seg('seg-5', 5, 'meeting', 12000, 14800, 'spk-lin', '这批样机，许宁负责，周五寄出。', { startsTurn: false }),
  seg('seg-6', 6, 'microphone', 15400, 18000, 'spk-xu', '收到，我周五之前安排寄出。'),
  seg('seg-7', 7, 'meeting', 18400, 20500, 'spk-lin', '好，那结论是浅色机身和窄边框沿用这一版。'),
  seg('seg-8', 8, 'meeting', 21000, 24000, 'spk-lin', '下周同一个时间我们再对一下样机。'),
];

function seg(
  id: string,
  ordinal: number,
  track: 'meeting' | 'microphone',
  startMs: number,
  endMs: number,
  speakerId: string | null,
  text: string,
  extra: Partial<SegmentExt> = {},
): SegmentExt {
  return {
    id,
    ordinal,
    track,
    startMs,
    endMs,
    raw: text,
    display: text,
    speakerId,
    speakerOverride: false,
    hiddenEcho: false,
    possibleEcho: false,
    restored: false,
    needsReview: false,
    ...extra,
  };
}

export const SAMPLE_ENTRIES: Entry[] = [
  { id: 'e-shot', meetingId: REVIEW_MEETING_ID, timeMs: 5000, kind: 'screenshot', attachmentId: 'shot-1', revision: 1 },
  { id: 'e-note', meetingId: REVIEW_MEETING_ID, timeMs: 8000, kind: 'note', text: '夜间亮度降低 50%', revision: 1 },
  { id: 'e-mark', meetingId: REVIEW_MEETING_ID, timeMs: 12000, kind: 'highlight', text: '重点标记', revision: 1 },
];

export const T_CITATIONS: Citation[] = SAMPLE_SEGMENTS.map((s, i) => ({
  meetingId: REVIEW_MEETING_ID,
  versionId: REVIEW_DOC_ID,
  targetId: s.id,
  kind: 'T' as const,
  ordinal: i + 1,
  timeMs: s.startMs,
  track: s.track,
  quote: s.display,
  status: 'valid' as const,
}));

export const SAMPLE_CITATIONS: Citation[] = [
  ...T_CITATIONS,
  {
    meetingId: REVIEW_MEETING_ID,
    versionId: REVIEW_DOC_ID,
    targetId: 'e-shot',
    kind: 'I',
    ordinal: 1,
    timeMs: 5000,
    track: 'meeting',
    quote: '截图',
    status: 'valid',
  },
  {
    meetingId: REVIEW_MEETING_ID,
    versionId: REVIEW_DOC_ID,
    targetId: 'e-note',
    kind: 'N',
    ordinal: 2,
    timeMs: 8000,
    track: 'meeting',
    quote: '夜间亮度降低 50%',
    status: 'valid',
  },
  {
    meetingId: REVIEW_MEETING_ID,
    versionId: REVIEW_DOC_ID,
    targetId: 'e-mark',
    kind: 'H',
    ordinal: 3,
    timeMs: 12000,
    track: 'meeting',
    quote: '重点标记',
    status: 'valid',
  },
];

export const SAMPLE_PREFERENCES: Preferences = {
  mode: 'transcript',
  model: 'senseVoice',
  summary: { preset: 'local', baseUrl: '', model: 'Qwen3-VL', sendsImages: false },
  hotkeys: { ...DEFAULT_HOTKEYS },
  activeSkillId: 'skill-general',
  hasKey: false,
  revision: 1,
};

export const SAMPLE_SESSION: Session = {
  id: 'session-1',
  meetingId: REVIEW_MEETING_ID,
  phase: 'recording',
  timeMs: 8000,
  streams: [
    { track: 'microphone', state: 'live', peak: 0.45, frames: 120, lastFrameMs: 7800 },
    { track: 'meeting', state: 'live', peak: 0.22, frames: 110, lastFrameMs: 7780 },
  ],
  issues: [],
};

export const SAMPLE_PLAYER: Player = {
  id: 'player-1',
  meetingId: REVIEW_MEETING_ID,
  track: 'meeting',
  positionMs: 5300,
  playing: false,
  durationMs: REVIEW_DURATION,
};

export const SAMPLE_JOBS: Job[] = [];

export function makeSegment(overrides: Partial<SegmentExt> & { id?: string } = {}): SegmentExt {
  return { ...SAMPLE_SEGMENTS[2], ...overrides } as SegmentExt;
}

export { SAMPLE_SEGMENTS as segments };
export type { Segment };
