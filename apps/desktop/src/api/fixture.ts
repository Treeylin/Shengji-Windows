/**
 * 声迹 fixture 内存演示后端。
 *
 * 重要：本文件只用于 UI 测试与截图（`VITE_SJ_FIXTURE=1` / `pnpm dev:fixture`）。
 * 生产构建不设置 VITE_SJ_FIXTURE；bridge 中的 fixture 分支会被静态折叠，本模块不会进入生产路径。
 * 该后端不读写真实音频、文件、凭据或数据库，所有内容均为演示数据。
 *
 * 数据基线来自 15-fixtures 的「新品设计评审」：28 秒、8 段、林晨/许宁、
 * 00:05 截图、00:08 笔记「夜间亮度降低 50%」、00:12 重点与「这批样机，许宁负责，周五寄出。」
 * 以及 1 个待复核待办「寄出，负责人：许宁，截止：周五」。
 *
 * 可选 URL 调试参数（仅 fixture）：
 * - demo=mcp：预置一批 MCP 待审批术语；demo=voice：预置两条本机声纹；demo=review：给第 8 段加术语待确认；
 *   demo=noqwen：把离线纪要模型标为未安装；demo=idle：不自动开启 HUD/LIVE 演示会话；
 *   demo=voice-incompat：让 Mac 声纹库整库不兼容；demo=voice-owner-skip：本人声纹档案无可用样本被跳过；
 *   demo=nolibrary：Mac 导出不含库级文件（术语/Inbox/声纹/模板）。
 * - fail=minutes|transcribe|title|archive|capture|screenshot|asset|migration|migration-stale|diagnostics：注入一次失败；第一次尝试失败，重试可成功。
 *   migration 的预检失败可重试；migration-stale 在确认导入时返回 STALE_REVISION 并作废预检令牌；diagnostics 在导出时失败一次。
 *   迁移默认库级：术语库（含自定义分类与待审批 Inbox 可见但不导入）与模板；声纹默认不选，选后需 voiceConsent。
 * - pick=cancel：文件选择返回 null；consent=deny：同意询问返回 null；archive=conflict：归档返回冲突状态。
 */
import type {
  Anchor,
  AppSnapshot,
  Archive,
  Asset,
  Batch,
  Catalog,
  Check,
  Citation,
  Detail,
  Doc,
  Enrollment,
  Entry,
  EventEnvelope,
  Fault,
  Finding,
  ImageGrant,
  Incident,
  Job,
  JobStage,
  Meeting,
  Migration,
  MigrationLibrary,
  MigrationOptions,
  MigrationSummarySettings,
  Mode,
  Model,
  Page,
  Player,
  Preview,
  Provider,
  Result,
  Route,
  Segment,
  Session,
  Speaker,
  Stream,
  Task,
  Template,
  TemplateDraft,
  Term,
  Track,
  Undo,
} from './contracts';
import type { ExtendedPreferences, MinutesExt, ProfileExt, SegmentExt } from './extensions';
import { toFault } from './extensions';
import {
  formatClock,
  formatDateTime,
  graphemeLength,
  newId,
  summaryTargetHost,
  utf8Bytes,
} from '@/lib/format';
import { normalizeCombo, isValidRecordingCombo } from '@/lib/hotkey';
import { sortEntries, sortSegments, reviewRange } from '@/lib/transcript';

/* ------------------------------ 常量与样例数据 ------------------------------ */

const REVIEW_ID = '05F3AD37-55B5-483B-ABD9-233DEE026541';
const REVIEW_START = '2026-12-15T02:14:00.000Z';
const LIN = 'spk-lin';
const XU = 'spk-xu';
const DEFAULT_MODEL: Model = 'senseVoice';
const SAMPLE_START = [0, 2450, 5000, 8000, 12000, 15400, 18400, 21000];
const SAMPLE_END = [2250, 4400, 7360, 11340, 14900, 17400, 20400, 23920];
const SAMPLE_TEXT = [
  '先看一下音箱的三款配色。',
  '中间这款，看着更柔和。',
  '外壳就用这款暖白色。',
  '夜间模式下，指示灯亮度降低一半。',
  '这批样机，许宁负责，周五寄出。',
  '好，我先确认一下地址。',
  '好，外壳就定暖白色。',
  '大家一致同意，夜间亮度降低一半。',
];
const SAMPLE_TRACK: Track[] = ['meeting', 'microphone', 'meeting', 'meeting', 'meeting', 'microphone', 'meeting', 'meeting'];
const SAMPLE_SPEAKER = [LIN, XU, LIN, LIN, LIN, XU, LIN, LIN];
const SHOT_ID = '2FADA4FD-CBF8-439C-9303-C9EA856215A1';
const NOTE_ID = 'CEBFEE78-B145-4BFD-803D-F855388FC3ED';
const MARK_ID = 'CD3F6962-B2FC-4BC0-A87C-BC6A41B816E2';
const REVIEW_MINUTES_ID = 'minutes-1';

function readParams(): URLSearchParams {
  try {
    if (typeof window !== 'undefined' && window.location) return new URLSearchParams(window.location.search);
  } catch {
    /* ignore */
  }
  return new URLSearchParams();
}

const PARAMS = readParams();
const DEMO = PARAMS.get('demo') ?? '';
const FAIL = PARAMS.get('fail') ?? '';
const PICK_CANCEL = PARAMS.get('pick') === 'cancel';
const CONSENT_DENY = PARAMS.get('consent') === 'deny';
const ARCHIVE_CONFLICT = PARAMS.get('archive') === 'conflict';

function nowIso(): string {
  return new Date().toISOString();
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

class FixtureFailure extends Error {
  fault: Fault;
  constructor(fault: Fault) {
    super(fault.message);
    this.fault = fault;
  }
}

function fail(code: string, message: string, extra: Partial<Fault> = {}): never {
  throw new FixtureFailure(toFault({ code, message, ...extra }));
}

function notFound(message = '找不到对应的记录。'): never {
  return fail('NOT_FOUND', message);
}

function stale(expected: number | undefined, actual: number, message = '数据已变化，请刷新后重试。'): void {
  if (expected !== undefined && expected !== actual) {
    fail('STALE_REVISION', message);
  }
}

function cloneSegments(segments: SegmentExt[]): SegmentExt[] {
  return segments.map((seg) => {
    const out: SegmentExt = { ...seg };
    if (seg.manualText !== undefined) out.manualText = seg.manualText;
    if (seg.reviews) out.reviews = seg.reviews.map((r) => ({ ...r, candidates: [...(r.candidates ?? [])] }));
    return out;
  });
}

function cloneSpeakers(speakers: Speaker[]): Speaker[] {
  return speakers.map((s) => ({ ...s }));
}

/* ------------------------------ 图片（演示用生成画面） ------------------------------ */

const SHOT_SVG = `<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="1000" viewBox="0 0 1600 1000">
<defs>
<linearGradient id="bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#efe9df"/><stop offset="1" stop-color="#dcd4c7"/></linearGradient>
<linearGradient id="c1" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#e6d9bf"/><stop offset="1" stop-color="#cbb895"/></linearGradient>
<linearGradient id="c2" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fffdf8"/><stop offset="1" stop-color="#e3dac9"/></linearGradient>
<linearGradient id="c3" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#c3c7cc"/><stop offset="1" stop-color="#9a9ea5"/></linearGradient>
<radialGradient id="sh" cx="50%" cy="50%" r="50%"><stop offset="0" stop-color="#6b6356" stop-opacity="0.28"/><stop offset="1" stop-color="#6b6356" stop-opacity="0"/></radialGradient>
</defs>
<rect width="1600" height="1000" fill="url(#bg)"/>
<rect width="1600" height="58" fill="#ffffff" opacity="0.72"/>
<circle cx="46" cy="29" r="9" fill="#31b057"/><text x="68" y="36" font-family="Microsoft YaHei UI, Microsoft YaHei, sans-serif" font-size="21" fill="#55524b">新品设计评审 · 林晨正在分享</text>
<text x="92" y="162" font-family="Segoe UI, sans-serif" font-size="20" letter-spacing="7" fill="#8b8375">AURA / SOUND</text>
<text x="86" y="258" font-family="Microsoft YaHei UI, Microsoft YaHei, sans-serif" font-size="78" font-weight="600" fill="#38352f">随行音箱</text>
<text x="92" y="310" font-family="Microsoft YaHei UI, Microsoft YaHei, sans-serif" font-size="27" fill="#8b8375">配色提案</text>
<rect x="90" y="350" width="520" height="2" fill="#cec4b2"/>
<ellipse cx="840" cy="770" rx="330" ry="42" fill="url(#sh)"/>
<rect x="610" y="480" width="170" height="270" rx="26" fill="url(#c1)"/><ellipse cx="695" cy="480" rx="85" ry="26" fill="#efe4cd"/>
<rect x="790" y="440" width="180" height="310" rx="28" fill="url(#c2)"/><ellipse cx="880" cy="440" rx="90" ry="27" fill="#fffdf8"/>
<rect x="975" y="490" width="165" height="260" rx="26" fill="url(#c3)"/><ellipse cx="1057" cy="490" rx="82" ry="25" fill="#d7dade"/>
<circle cx="676" cy="650" r="14" fill="#8a7f6c" opacity="0.55"/><circle cx="862" cy="650" r="14" fill="#b8ad97" opacity="0.7"/><circle cx="1038" cy="650" r="14" fill="#7e838a" opacity="0.6"/>
<g font-family="Microsoft YaHei UI, Microsoft YaHei, sans-serif" font-size="22" fill="#6b655a">
<circle cx="686" cy="828" r="12" fill="#cdbb9b"/><text x="708" y="836">浅砂</text>
<circle cx="852" cy="828" r="12" fill="#f6f2e8" stroke="#cfc6b6"/><text x="874" y="836">暖白</text>
<circle cx="1016" cy="828" r="12" fill="#a9adb2"/><text x="1038" y="836">雾灰</text>
</g>
<text x="90" y="928" font-family="Microsoft YaHei UI, Microsoft YaHei, sans-serif" font-size="19" fill="#8b8375">工业设计 / 产品评审</text>
<text x="1398" y="928" font-family="Segoe UI, sans-serif" font-size="19" fill="#8b8375">01 / 03</text>
</svg>`;

const SHOT_URL = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(SHOT_SVG)}`;

/* ------------------------------ 变量状态 ------------------------------ */

interface MeetingData {
  meeting: Meeting;
  incidents: Incident[];
  entries: Entry[];
  docs: Doc[];
  activeDocId: string | null;
  segmentsByDoc: Map<string, Segment[]>;
  minutes: MinutesExt[];
  activeMinutesId: string | null;
}

const data = new Map<string, MeetingData>();
const profiles: ProfileExt[] = [];
const templates: Template[] = [];
const assets: Asset[] = [];
const jobs: Job[] = [];
const consents = new Map<string, { purpose: string; target: string; scope: string; at: number }>();
const undoStore = new Map<string, { entry: Entry; meetingId: string; expiresAt: number }>();
const previewStore = new Map<string, PreviewRecord>();
const editStore = new Map<string, EditRecord>();
const jobPlans = new Map<string, JobPlan>();
const jobTimers = new Map<string, ReturnType<typeof setTimeout>[]>();
const jobDocCreated = new Set<string>();
const jobMinutesCreated = new Set<string>();
const jobNeedsConfirm = new Map<string, { purpose: string; target: string }>();
const jobFailedAt = new Map<string, number>();
const assetTimers = new Map<string, ReturnType<typeof setInterval>>();
const pendingAssetUse = new Set<string>();
const listeners = new Set<(event: EventEnvelope<unknown>) => void>();
const migrationPreviews = new Map<
  string,
  { grant: string; createdAt: number; options: Pick<MigrationOptions, 'includeGlossary' | 'includeInbox' | 'includeVoiceprints'> }
>();

interface MigrationSourceItem {
  id: string;
  title: string;
  source: Meeting['source'];
  startedAt: string;
  durationMs: number;
  segments: { speakerId: string; track: Track; startMs: number; endMs: number; text: string }[];
}

const MIGRATION_SOURCE: MigrationSourceItem[] = [
  {
    id: '11111111-1111-4111-8111-111111111111',
    title: 'Mac 迁移 · 产品周会',
    source: 'feishu',
    startedAt: '2026-12-08T06:00:00.000Z',
    durationMs: 7200,
    segments: [
      { speakerId: LIN, track: 'meeting', startMs: 0, endMs: 3000, text: '这周先确认样机的配色和寄送时间。' },
      { speakerId: XU, track: 'microphone', startMs: 3600, endMs: 6400, text: '暖白色和雾灰都可以，周五前寄出。' },
    ],
  },
  {
    id: '22222222-2222-4222-8222-222222222222',
    title: 'Mac 迁移 · 客户访谈',
    source: 'room',
    startedAt: '2026-12-09T02:30:00.000Z',
    durationMs: 8000,
    segments: [
      { speakerId: LIN, track: 'meeting', startMs: 0, endMs: 3400, text: '客户希望包装更简洁，说明书用双色印刷。' },
      { speakerId: XU, track: 'microphone', startMs: 4000, endMs: 7200, text: '我记下了，下周一给客户确认稿。' },
    ],
  },
];

const MIGRATION_CONFLICT_IDS = ['33333333-3333-4333-8333-333333333333'];

const MIGRATION_GLOSSARY_CATEGORY = '项目';
const MIGRATION_GLOSSARY_TERMS: Term[] = [
  {
    id: 'mig-term-warm',
    category: MIGRATION_GLOSSARY_CATEGORY,
    standard: '暖白色',
    variants: ['暖白'],
    aliases: [],
    confirmedAliases: [],
    policy: 'automatic',
    note: 'Mac 术语库中的配色名。',
  },
  {
    id: 'mig-term-shengji',
    category: '行业专业术语',
    standard: '声迹',
    variants: [],
    aliases: [],
    confirmedAliases: [],
    policy: 'review',
    note: '本机会议记录工具。',
  },
];
const MIGRATION_GLOSSARY_CONFLICT = 'AURA：源内同一标准词存在多条写法，跳过该条（fixture）。';
const MIGRATION_INBOX_ID = 'mig-inbox-1';
const MIGRATION_INBOX_ENTRIES: Term[] = [
  {
    id: 'mig-inbox-entry-1',
    category: MIGRATION_GLOSSARY_CATEGORY,
    standard: '飞书妙记',
    variants: ['飞书秒记'],
    aliases: [],
    confirmedAliases: [],
    policy: 'review',
    note: '',
  },
  {
    id: 'mig-inbox-entry-2',
    category: '行业专业术语',
    standard: '声迹',
    variants: [],
    aliases: [],
    confirmedAliases: [],
    policy: 'automatic',
    note: '',
  },
];
const MIGRATION_VOICE_PROFILE_ID = 'mig-profile-lin';
const MIGRATION_VOICE_PROFILE_NAME = '林晨（Mac）';
const MIGRATION_SKILL_ID = 'mig-skill-weekly';
const MIGRATION_SKILL_NAME = 'Mac 周报';
const MIGRATION_SKILL_BODY = `# Mac 周报
按项目汇总本周进展、风险和下周计划。只写会议中有依据的内容，行动项写清负责人和期限。`;

let prefs: ExtendedPreferences;
let catalog: Catalog;
let guide = false;
let eventSeq = 0;
let currentSession: Session | null = null;
let sessionStartedAt = 0;
let sessionTimer: ReturnType<typeof setInterval> | null = null;
let currentPlayer: Player | null = null;
let playerStopMs: number | null = null;
let playerTimer: ReturnType<typeof setInterval> | null = null;
let meetingSerial = 0;
let sessionSerial = 0;
let docSerial = 0;
let jobSerial = 0;
let previewSerial = 0;
let entrySerial = 0;
let consentSerial = 0;
let batchSerial = 0;
let termSerial = 0;
let skillSerial = 0;
let profileSerial = 0;
let speakerSerial = 0;
let undoSerial = 0;
let migrationSerial = 0;
let migrationFailOnce = FAIL === 'migration' ? 1 : 0;
let migrationStaleOnce = FAIL === 'migration-stale' ? 1 : 0;
let diagnosticsFailOnce = FAIL === 'diagnostics' ? 1 : 0;
let needsConfirmTranscribeOnce = FAIL === 'needs-confirm-transcribe' ? 1 : 0;
let needsConfirmMinutesOnce = FAIL === 'needs-confirm-minutes' ? 1 : 0;
let migrationGlossaryImported = false;
let migrationCategoryImported = false;
let migrationInboxImported = false;
let migrationVoiceImported = false;
let migrationSkillImported = false;
let autoDemoStarted = false;
let enrollment: Enrollment = { active: false, elapsedMs: 0 };
let enrollTimer: ReturnType<typeof setInterval> | null = null;
let enrollName = '';
let permissions = {
  microphone: 'waiting' as Check['state'],
  screenshot: 'waiting' as Check['state'],
  meetingAudio: 'ready' as Check['state'],
};
let summaryKeyHost: string | null = null;
let summaryHasKey = false;
let transcriptionBaseUrl = '';
let transcriptionHasKey = false;

const DEFAULT_HOTKEYS = {
  record: 'Ctrl+Shift+E',
  capture: 'Ctrl+Shift+S',
  note: 'Ctrl+Shift+J',
  mark: 'Ctrl+Alt+M',
};

/* ------------------------------ 种子数据 ------------------------------ */

function makeSpeakers(): Speaker[] {
  return [
    { id: LIN, name: '林晨', confirmed: true, match: 'manual' },
    { id: XU, name: '许宁', confirmed: true, match: 'manual' },
  ];
}

function makeSampleSegments(): SegmentExt[] {
  return SAMPLE_TEXT.map((text, index) => {
    const seg: SegmentExt = {
      id: `seg-${index + 1}`,
      ordinal: index + 1,
      track: SAMPLE_TRACK[index],
      startMs: SAMPLE_START[index],
      endMs: SAMPLE_END[index],
      raw: text,
      display: text,
      speakerId: SAMPLE_SPEAKER[index],
      speakerOverride: false,
      hiddenEcho: false,
      possibleEcho: false,
      restored: false,
      needsReview: false,
    };
    if (DEMO === 'review' && index === 7) {
      seg.needsReview = true;
      seg.reviews = [{ id: 'review-term-1', kind: 'term', original: '一半', candidates: ['50%'] }];
    }
    return seg;
  });
}

function makeReviewEntries(): Entry[] {
  return [
    { id: SHOT_ID, meetingId: REVIEW_ID, timeMs: 5000, kind: 'screenshot', attachmentId: 'shot-review-1', revision: 1 },
    { id: NOTE_ID, meetingId: REVIEW_ID, timeMs: 8000, kind: 'note', text: '夜间亮度降低 50%', revision: 1 },
    { id: MARK_ID, meetingId: REVIEW_ID, timeMs: 12000, kind: 'highlight', text: '重点标记', revision: 1 },
  ];
}

function newDocId(): string {
  docSerial += 1;
  return `doc-${docSerial}`;
}

function makeDoc(meetingId: string, model: Model, revision: number, speakers: Speaker[], id = newDocId()): Doc {
  return {
    id,
    meetingId,
    model,
    revision,
    segmentCount: SAMPLE_TEXT.length,
    speakers,
    createdAt: nowIso(),
  };
}

function makeEmptyData(meeting: Meeting): MeetingData {
  return {
    meeting,
    incidents: [],
    entries: [],
    docs: [],
    activeDocId: null,
    segmentsByDoc: new Map(),
    minutes: [],
    activeMinutesId: null,
  };
}

function seedReview(): void {
  const meeting: Meeting = {
    id: REVIEW_ID,
    title: '新品设计评审',
    manualTitle: true,
    source: 'feishu',
    startedAt: REVIEW_START,
    durationMs: 28000,
    status: 'complete',
    tracks: ['microphone', 'meeting'],
    revision: 3,
  };
  const segments = makeSampleSegments();
  const doc = makeDoc(REVIEW_ID, 'senseVoice', 1, makeSpeakers(), 'doc-sense-1');
  const entries = makeReviewEntries();
  const md = makeEmptyData(meeting);
  md.entries = entries;
  md.docs = [doc];
  md.activeDocId = doc.id;
  md.segmentsByDoc.set(doc.id, segments);
  const minutes = buildMinutes(meeting, doc, segments, entries, {
    id: REVIEW_MINUTES_ID,
    revision: 1,
    createdAt: '2026-12-15T03:53:00.000Z',
    current: true,
  });
  md.minutes = [minutes];
  md.activeMinutesId = minutes.id;
  data.set(meeting.id, md);
}

function seedSkills(): void {
  const simpleBody = `# 简单纪要
适合快速同步。只列已确认结论和行动项，去掉讨论过程和重复信息。
每个结论只写一句。待办逐条写明事项、执行人和期限，缺失的字段标为待确认。
保留原话引用。没有明确通过的建议不要写成结论。`;
  const generalBody = `# 通用纪要
适合例会与日常协作。概括会议目标，按议题归纳讨论要点。
分开列出已确认结论、行动项、待确认事项。排期和未定提案不要当作决议。
待办写明执行人、截止时间，缺失的字段分别标为待确认。附上对应的原话引用。`;
  const fullBody = `# 完整纪要
适合项目评审和会后跟进。先列任务总览，再按议题展开。

## 任务总览
提炼主要目标、我的待办、全体待办、会上通过的决议和对接人。任务按执行人和交付物拆分。

## 正文
分开整理目标、已确认结论、行动项、会议摘要和待确认事项。说明关键依据、分歧与风险。
保留发言引用、笔记和截图依据。核对后续改期、撤回及分工调整，责任人或期限不明时单独标注。`;
  templates.push(
    { id: 'skill-simple', name: '简单', body: simpleBody, revision: 1, active: false },
    { id: 'skill-general', name: '通用', body: generalBody, revision: 1, active: true },
    { id: 'skill-complete', name: '完整', body: fullBody, revision: 1, active: false },
  );
}

function seedAssets(): void {
  const noQwen = DEMO === 'noqwen';
  assets.push(
    {
      id: 'fireRed',
      state: 'missing',
      bytes: 0,
      total: 1_234_657_933,
    },
    {
      id: 'qwen3vl',
      state: noQwen ? 'missing' : 'installed',
      bytes: noQwen ? 0 : 1_107_409_952,
      total: 1_107_409_952,
    },
    {
      id: 'vision',
      state: 'missing',
      bytes: 0,
      total: 1_552_463_168,
    },
  );
}

function seedProfiles(): void {
  if (DEMO === 'voice') {
    profiles.push(
      { id: 'profile-lin', name: '林晨', verified: false, sampleCount: 3, modelVersion: 'v1', recordingCount: 2 },
      { id: 'profile-xu', name: '许宁', verified: true, sampleCount: 4, modelVersion: 'v1', recordingCount: 3 },
    );
  }
}

function seedCatalog(): void {
  catalog = {
    categories: ['人名', '行业专业术语', '常见语'],
    terms: [],
    pending: [],
    revision: 1,
  };
  if (DEMO === 'mcp') {
    const entries: Term[] = [
      {
        category: '行业专业术语',
        standard: '飞书妙记',
        variants: ['飞书秒记', '非书妙记'],
        aliases: [],
        confirmedAliases: [],
        policy: 'automatic',
        note: '飞书会议纪要产品名。',
      },
      {
        category: '行业专业术语',
        standard: '声迹',
        variants: [],
        aliases: [],
        confirmedAliases: [],
        policy: 'review',
        note: '本机会议记录工具。',
      },
      {
        category: '人名',
        standard: '林晨',
        variants: ['林辰'],
        aliases: [],
        confirmedAliases: [],
        policy: 'automatic',
        note: '',
      },
    ];
    catalog.pending.push({ id: 'mcp-batch-1', count: entries.length, conflicts: [], entries });
  }
}

function seedPrefs(): void {
  prefs = {
    mode: 'transcript',
    model: DEFAULT_MODEL,
    summary: { preset: 'local', baseUrl: '', model: 'Qwen3-VL', sendsImages: false },
    hotkeys: { ...DEFAULT_HOTKEYS },
    activeSkillId: 'skill-general',
    hasKey: false,
    revision: 1,
    transcription: {
      preset: 'qwen',
      baseUrl: '',
      model: 'qwen-audio-3.1-asr-flash-filetrans',
      hasKey: false,
    },
    libraryDir: 'D:\\Shengji\\录音库',
  };
  // JOB-06 fixture：让失败的是一次真实的外部请求，这样重试必须走新的显式外发同意。
  if (FAIL === 'needs-confirm-transcribe') {
    transcriptionBaseUrl = 'https://dashscope.aliyuncs.com/compatible-mode/v1';
    transcriptionHasKey = true;
    prefs.model = 'qwen';
    prefs.transcription = {
      preset: 'qwen',
      baseUrl: transcriptionBaseUrl,
      model: 'qwen-audio-3.1-asr-flash-filetrans',
      hasKey: true,
    };
  }
  if (FAIL === 'needs-confirm-minutes') {
    prefs.summary = {
      preset: 'bailianFlash',
      baseUrl: 'https://dashscope.aliyuncs.com/compatible-mode/v1',
      model: 'qwen-plus',
      sendsImages: false,
    };
    prefs.hasKey = true;
    summaryHasKey = true;
  }
}

function initFixture(): void {
  seedPrefs();
  seedSkills();
  seedAssets();
  seedProfiles();
  seedCatalog();
  seedReview();
}

declare global {
  // eslint-disable-next-line no-var
  var __SJ_FIXTURE_READY__: boolean | undefined;
}

if (!globalThis.__SJ_FIXTURE_READY__) {
  globalThis.__SJ_FIXTURE_READY__ = true;
  initFixture();
}

/* ------------------------------ 事件与任务 ------------------------------ */

function emit(type: string, payload: unknown, extra: Partial<Pick<EventEnvelope<unknown>, 'meetingId' | 'jobId' | 'attempt' | 'revision'>> = {}): void {
  eventSeq += 1;
  const envelope: EventEnvelope<unknown> = { seq: eventSeq, type, at: nowIso(), ...extra, payload };
  for (const listener of [...listeners]) {
    try {
      listener(envelope);
    } catch {
      /* 演示后端不允许单个监听器影响其他监听器 */
    }
  }
}

export function fixtureSubscribe(listener: (event: EventEnvelope<unknown>) => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function getData(meetingId: string): MeetingData {
  const d = data.get(meetingId);
  if (!d) notFound('找不到这场会议。');
  return d;
}

function activeDoc(d: MeetingData): Doc | null {
  return d.activeDocId ? d.docs.find((doc) => doc.id === d.activeDocId) ?? null : null;
}

function activeSegments(d: MeetingData): SegmentExt[] {
  const doc = activeDoc(d);
  return doc ? ((d.segmentsByDoc.get(doc.id) ?? []) as SegmentExt[]) : [];
}

function activeMinutes(d: MeetingData): MinutesExt | null {
  return d.activeMinutesId ? d.minutes.find((m) => m.id === d.activeMinutesId) ?? null : null;
}

function markMinutesStale(meetingId: string): void {
  const d = data.get(meetingId);
  if (!d) return;
  for (const m of d.minutes) {
    const active = m.id === d.activeMinutesId;
    m.active = active;
    m.current = active;
    m.stale = active;
  }
}

function markAllMinutesStale(): void {
  for (const d of data.values()) {
    markMinutesStale(d.meeting.id);
    const active = activeMinutes(d);
    if (active) {
      emit('minutes.changed', { meetingId: d.meeting.id, summaryId: active.id }, { meetingId: d.meeting.id, revision: active.revision });
    }
  }
}

function emitMeeting(meeting: Meeting): void {
  emit('meeting.changed', clone(meeting), { meetingId: meeting.id, revision: meeting.revision });
}

/* ------------------------------ 纪要生成 ------------------------------ */

function makeCitation(
  meeting: Meeting,
  versionId: string,
  kind: Citation['kind'],
  ordinal: number,
  targetId: string,
  timeMs: number,
  quote: string,
  track?: Track,
): Citation {
  return {
    meetingId: meeting.id,
    versionId,
    targetId,
    kind,
    ordinal,
    timeMs,
    track: track ?? (kind === 'T' ? 'meeting' : undefined),
    quote,
    status: 'valid',
  };
}

function buildMinutes(
  meeting: Meeting,
  doc: Doc,
  segments: Segment[],
  entries: Entry[],
  opts: {
    id?: string;
    revision: number;
    createdAt?: string;
    current: boolean;
    active?: boolean;
    stale?: boolean;
    existing?: MinutesExt | null;
  },
): MinutesExt {
  const orderedSegments = sortSegments(segments);
  const orderedEntries = sortEntries(entries);
  const speakerName = new Map(doc.speakers.map((s) => [s.id, s.name]));
  const segByOrdinal = new Map(orderedSegments.map((s) => [s.ordinal, s]));
  const links: Citation[] = [];
  const linkForSeg = (seg: Segment): { label: string; href: string } => {
    const label = `${formatClock(seg.startMs)} T${seg.ordinal}`;
    const href = `meetingtime:${Math.floor(seg.startMs / 1000)}/T${seg.ordinal}`;
    links.push(makeCitation(meeting, doc.id, 'T', seg.ordinal, seg.id, seg.startMs, seg.display, seg.track));
    return { label, href };
  };
  const segLink = (ordinal: number): string => {
    const seg = segByOrdinal.get(ordinal);
    if (!seg) return '';
    const { label, href } = linkForSeg(seg);
    return `[${label}](${href})`;
  };
  const entryLink = (entry: Entry | undefined): string => {
    if (!entry) return '';
    const idx = orderedEntries.findIndex((e) => e.id === entry.id);
    const letter = entry.kind === 'screenshot' ? 'I' : entry.kind === 'note' ? 'N' : 'H';
    const label = `${formatClock(entry.timeMs)} ${letter}${idx + 1}`;
    const href = `meetingtime:${Math.floor(entry.timeMs / 1000)}/${letter}${idx + 1}`;
    links.push(makeCitation(meeting, doc.id, letter, idx + 1, entry.id, entry.timeMs, entry.text ?? '截图', 'meeting'));
    return `[${label}](${href})`;
  };
  const screenshot = orderedEntries.find((e) => e.kind === 'screenshot');
  const note = orderedEntries.find((e) => e.kind === 'note');
  const highlight = orderedEntries.find((e) => e.kind === 'highlight');

  // 引用固定顺序：先给正文用到的 T/I/N/H 建链接，再在原声逐字稿列出其余 T。
  const lines: string[] = [];
  lines.push(`**会议时间**　${formatDateTime(meeting.startedAt, { year: true })} · ${formatClock(meeting.durationMs)}`);
  lines.push('');
  lines.push(`**参会人**　${doc.speakers.map((s) => s.name).join('、')}`);
  lines.push('');
  lines.push('### 会议目标');
  lines.push('- 无');
  lines.push('');
  const t7 = segByOrdinal.get(7);
  const t8 = segByOrdinal.get(8);
  if (t7 || t8) {
    lines.push('### 已确认结论');
    if (t7) lines.push(`- 好，外壳就定暖白色 ${segLink(7)}`);
    if (t8) lines.push(`- 大家一致同意，夜间亮度降低一半 ${segLink(8)}`);
    lines.push('');
  }
  const t5 = segByOrdinal.get(5);
  if (t5) {
    lines.push('### 行动项');
    const hlink = highlight ? `（重点 ${entryLink(highlight)}）` : '';
    lines.push(`- 寄出，负责人：许宁，截止：周五 ${segLink(5)}${hlink}`);
    lines.push('');
  }
  lines.push('### 会议摘要');
  lines.push('- 外壳选用暖白色，夜间指示灯亮度降低一半。');
  lines.push('- 许宁负责周五寄出样机，并确认收件地址。');
  lines.push('');
  if (note) {
    lines.push('### 待确认');
    lines.push(`- 手记「夜间亮度降低 50%」与逐字稿“降低一半”的表述是否统一 ${entryLink(note)}`);
    lines.push('');
  }
  lines.push('### 纪要复核');
  lines.push(`- 核对了 ${orderedSegments.length} 段发言；独立 AI 复核完成 1/1 组。`);
  if (note) lines.push(`- 手记与逐字稿均提到夜间亮度降低，均保留依据 ${entryLink(note)}。`);
  lines.push('');
  if (note) {
    lines.push('### 手记');
    lines.push(`- 夜间亮度降低 50% ${entryLink(note)}`);
    lines.push('');
  }
  if (screenshot) {
    lines.push('### 截图内容');
    lines.push(`- 画面展示三款随行音箱配色提案（浅砂、暖白、雾灰），暖白色款被选中 ${entryLink(screenshot)}`);
    lines.push('');
  }
  lines.push('### 原声逐字稿');
  for (const seg of orderedSegments) {
    const name = seg.speakerId ? speakerName.get(seg.speakerId) ?? '待确认' : '待确认';
    const track = seg.track === 'meeting' ? '会议声音' : '内置麦克风';
    lines.push(`- 00:00 **${name}** · ${track}  ${seg.display} ${segLink(seg.ordinal)}`.replace('00:00', formatClock(seg.startMs)));
  }
  lines.push('');

  // 去重引用
  const refMap = new Map<string, Citation>();
  for (const c of links) refMap.set(`${c.kind}${c.ordinal}`, c);
  const references = Array.from(refMap.values()).sort((a, b) => a.timeMs - b.timeMs || a.kind.localeCompare(b.kind) || a.ordinal - b.ordinal);

  const existingTask = opts.existing?.tasks.find((t) => t.id === 'task-1') ?? opts.existing?.tasks[0] ?? null;
  const t5Ref = t5 ? references.find((r) => r.kind === 'T' && r.ordinal === 5) : undefined;
  const tasks: Task[] = t5Ref
    ? [
        {
          id: 'task-1',
          text: '寄出，负责人：许宁，截止：周五',
          ownerState: existingTask?.ownerState === 'manual' ? 'manual' : existingTask?.ownerState === 'candidate' ? 'candidate' : 'candidate',
          owners: existingTask?.ownerState === 'manual' ? [...existingTask.owners] : [XU],
          dueText: '周五',
          evidence: [t5Ref],
          checked: false,
        },
      ]
    : [];
  const noteRef = note ? references.find((r) => r.kind === 'N') : undefined;
  const findings: Finding[] = noteRef
    ? [
        {
          id: 'finding-1',
          reason: '手记「夜间亮度降低 50%」与逐字稿“降低一半”的表述需核对。',
          resolved: false,
          evidence: [noteRef],
        },
      ]
    : [];

  const version = opts.revision;
  const active = opts.active ?? opts.current;
  const minutes: MinutesExt = {
    id: opts.id ?? `minutes-${meeting.id}-${version}`,
    versionId: doc.id,
    meetingId: meeting.id,
    markdown: lines.join('\n').trimEnd(),
    tasks,
    references,
    findings,
    current: opts.current,
    active,
    stale: opts.stale ?? false,
    revision: opts.revision,
    ...(opts.existing?.manualText ? { manualText: opts.existing.manualText } : {}),
    createdAt: opts.createdAt ?? nowIso(),
  };
  return minutes;
}

/* ------------------------------ 任务计划 ------------------------------ */

export interface FixtureRequest {
  apiVersion: number;
  command: string;
  requestId: string;
  expectedRevision?: number;
  payload: unknown;
}

interface JobStep {
  stage: JobStage;
  delay: number;
  progress: number;
  run?: (job: Job) => void;
}

interface JobPlan {
  steps: JobStep[];
}

interface PreviewRecord {
  token: string;
  versionId: string;
  baseRevision: number;
  search: string;
  replacement: string;
  caseSensitive: boolean;
  wholeWords: boolean;
  segmentId?: string;
  count: number;
  segmentCount: number;
  matches: { segmentId: string; before: string; after: string }[];
}

interface EditRecord {
  editId: string;
  token: string;
  meetingId: string;
  beforeDocId: string;
  afterDocId: string;
  previous: Record<string, { manualText?: string; display: string }>;
  after: Record<string, string>;
}

function clearJobTimers(jobId: string): void {
  const timers = jobTimers.get(jobId);
  if (timers) {
    for (const timer of timers) clearTimeout(timer);
    jobTimers.delete(jobId);
  }
}

function emitJob(job: Job): void {
  emit('job.changed', clone(job), { meetingId: job.meetingId, jobId: job.id, attempt: job.attempt, revision: job.stage === 'complete' ? job.attempt : undefined });
}

function jobActive(job: Job): boolean {
  return job.stage !== 'complete' && job.stage !== 'failed' && job.stage !== 'cancelled';
}

function canCancelStage(stage: JobStage): boolean {
  return stage === 'queued' || stage === 'transcribing' || stage === 'localSpeakers' || stage === 'normalizing' || stage === 'naming' || stage === 'analyzing';
}

function confirmNeedForJob(job: Job): { purpose: string; target: string } | null {
  if (job.kind === 'minutes' || job.kind === 'title' || job.kind === 'minutes_multi') {
    if (prefs.summary.preset === 'local') return null;
    return { purpose: 'summary', target: summaryTarget(prefs.summary) };
  }
  if (job.kind === 'post_meeting' || job.kind === 'import') {
    if (job.model === 'qwen') return { purpose: 'transcription', target: 'qwen' };
    if (job.mode === 'transcriptAndSummary' && prefs.summary.preset !== 'local') {
      return { purpose: 'summary', target: summaryTarget(prefs.summary) };
    }
  }
  return null;
}

function recordJobFailure(job: Job): void {
  jobFailedAt.set(job.id, Date.now());
  if (job.error?.code === 'NEEDS_CONFIRMATION') {
    const need = confirmNeedForJob(job);
    if (need) jobNeedsConfirm.set(job.id, need);
  }
}

function failureFaultFor(job: Job, nextStage: JobStage): Fault | null {
  if (job.attempt > 1) return null;
  const canFailStage = nextStage === 'analyzing' || nextStage === 'committing' || nextStage === 'localSpeakers' || nextStage === 'naming';
  if (needsConfirmTranscribeOnce > 0 && canFailStage && (job.kind === 'post_meeting' || job.kind === 'import')) {
    needsConfirmTranscribeOnce -= 1;
    return toFault({
      code: 'NEEDS_CONFIRMATION',
      message:
        '百炼提交请求已发出，但未得到明确结果（演示：HTTP 500，qwen · qwen-audio-3.1-asr-flash-filetrans，耗时 820 ms）。不会自动重提；请确认外发后带新的同意重试。',
      retryable: true,
      retained: ['原录音', '已有逐字稿'],
      action: 'consent',
    });
  }
  if (needsConfirmMinutesOnce > 0 && canFailStage && job.kind === 'minutes') {
    needsConfirmMinutesOnce -= 1;
    const summary = prefs.summary;
    return toFault({
      code: 'NEEDS_CONFIRMATION',
      message: `外部模型请求已发出，但未得到完整响应（演示：HTTP 500，${summary.preset} · ${summary.model}，${summaryTarget(summary)}，耗时 820 ms）。本次请求可能已产生费用，不会自动重发；请确认外发后带新的同意重试。`,
      retryable: true,
      retained: ['旧纪要', '逐字稿'],
      action: 'consent',
    });
  }
  if (FAIL === 'transcribe' && (job.kind === 'post_meeting' || job.kind === 'dedupe' || job.kind === 'reidentify' || job.kind === 'proof')) {
    return toFault({ code: 'WORKER_DIED', message: '本机转写模型暂时不可用，请重试。', retryable: true, retained: ['原录音', '已有逐字稿'] });
  }
  if (FAIL === 'minutes' && (job.kind === 'minutes' || job.kind === 'post_meeting') && (job.kind === 'minutes' || job.mode === 'transcriptAndSummary')) {
    return toFault({ code: 'EMPTY_RESULT', message: '本机纪要模型没有返回可用结果，请重试。', retryable: true, retained: ['旧纪要', '逐字稿'] });
  }
  if (FAIL === 'title' && job.kind === 'title') {
    return toFault({ code: 'EMPTY_RESULT', message: 'AI 命名模型没有返回可用结果，请重试。', retryable: true, retained: ['当前标题'] });
  }
  return null;
}

function scheduleJob(jobId: string, index: number): void {
  const job = jobs.find((j) => j.id === jobId);
  if (!job) return;
  const plan = jobPlans.get(jobId);
  const step = plan?.steps[index];
  if (!step) return;
  const timer = setTimeout(() => {
    const j = jobs.find((x) => x.id === jobId);
    if (!j) return;
    if (!jobActive(j) || j.stage === 'cancelling') return;
    const failure = failureFaultFor(j, step.stage);
    if (failure && (step.stage === 'analyzing' || step.stage === 'committing' || step.stage === 'localSpeakers' || step.stage === 'naming')) {
      clearJobTimers(jobId);
      j.stage = 'failed';
      j.error = failure;
      j.canCancel = false;
      j.progress = step.progress;
      recordJobFailure(j);
      emitJob(j);
      return;
    }
    j.stage = step.stage;
    j.progress = step.progress;
    j.canCancel = canCancelStage(step.stage);
    if (step.stage === 'complete') {
      j.canCancel = false;
      j.progress = 1;
    }
    emitJob(j);
    if (step.run) {
      try {
        step.run(j);
      } catch (error) {
        clearJobTimers(jobId);
        j.stage = 'failed';
        j.error = error instanceof FixtureFailure ? error.fault : toFault({ code: 'WORKER_DIED', message: '操作未完成，请重试。', retryable: true, retained: [] });
        j.canCancel = false;
        recordJobFailure(j);
        emitJob(j);
        return;
      }
    }
    if (step.stage === 'complete') {
      jobPlans.delete(jobId);
      return;
    }
    scheduleJob(jobId, index + 1);
  }, step.delay);
  jobTimers.set(jobId, [...(jobTimers.get(jobId) ?? []), timer]);
}

function createJob(
  meetingId: string,
  kind: string,
  model: Model,
  mode: Mode,
  steps: JobStep[],
): Job {
  jobSerial += 1;
  const job: Job = {
    id: `job-${jobSerial}`,
    meetingId,
    kind,
    stage: 'queued',
    attempt: 1,
    model,
    mode,
    progress: 0,
    canCancel: true,
  };
  jobs.push(job);
  jobPlans.set(job.id, { steps });
  emitJob(job);
  scheduleJob(job.id, 0);
  return job;
}

function findJob(jobId: string): Job {
  const job = jobs.find((j) => j.id === jobId);
  if (!job) notFound('找不到对应的任务。');
  return job;
}

function cancelJob(jobId: string, attempt?: number, kinds?: string[]): Job {
  const job = findJob(jobId);
  if (kinds && !kinds.includes(job.kind)) {
    fail('INVALID_REQUEST', '这个任务不能从这里取消。');
  }
  if (attempt !== undefined && job.attempt !== attempt) {
    fail('STALE_ATTEMPT', '任务已经变化，请刷新后重试。');
  }
  if (job.stage === 'committing') {
    fail('COMMITTING', '逐字稿已进入保存阶段，请稍候。');
  }
  if (!jobActive(job) || job.stage === 'cancelling') return job;
  clearJobTimers(jobId);
  if (job.stage === 'queued') {
    job.stage = 'cancelled';
    job.canCancel = false;
    emitJob(job);
    return job;
  }
  job.stage = 'cancelling';
  job.canCancel = false;
  emitJob(job);
  const timer = setTimeout(() => {
    const j = jobs.find((x) => x.id === jobId);
    if (!j) return;
    j.stage = 'cancelled';
    j.canCancel = false;
    emitJob(j);
  }, 180);
  jobTimers.set(jobId, [timer]);
  return job;
}

function ensurePostMeetingDoc(meetingId: string, model: Model, jobId: string): Doc | null {
  const d = getData(meetingId);
  if (jobDocCreated.has(jobId)) return activeDoc(d);
  const existingDocs = d.docs.filter((x) => x.model === model);
  const rev = existingDocs.length ? Math.max(...existingDocs.map((x) => x.revision)) + 1 : 1;
  const segments = makeSampleSegments();
  const doc = makeDoc(meetingId, model, rev, makeSpeakers());
  d.docs.push(doc);
  d.segmentsByDoc.set(doc.id, segments);
  d.activeDocId = doc.id;
  jobDocCreated.add(jobId);
  markMinutesStale(meetingId);
  emit('transcript.changed', { meetingId, versionId: doc.id }, { meetingId, revision: doc.revision });
  return doc;
}

function ensureMinutesFor(meetingId: string, jobId: string, templateId?: string): MinutesExt | null {
  if (jobMinutesCreated.has(jobId)) return activeMinutes(getData(meetingId));
  const d = getData(meetingId);
  const doc = activeDoc(d);
  if (!doc) return null;
  const segments = d.segmentsByDoc.get(doc.id) ?? [];
  if (segments.length === 0) return null;
  const old = activeMinutes(d);
  const rev = d.minutes.length ? Math.max(...d.minutes.map((m) => m.revision)) + 1 : 1;
  const previous = old ?? null;
  const hasManualText = Boolean(old?.manualText?.trim());
  if (old && hasManualText) {
    // 当前 active 含人工补充：新结果只作为非 active 候选，不改变当前显示。
    old.active = true;
    old.current = true;
    const candidate = buildMinutes(d.meeting, doc, segments, d.entries, {
      revision: rev,
      current: false,
      active: false,
      stale: false,
      existing: previous,
    });
    // 与后端一致：候选不继承人工补充；旧 active 仍保留人工层，采用后旧版仍可在历史中查看。
    delete candidate.manualText;
    d.minutes.push(candidate);
    jobMinutesCreated.add(jobId);
    emit('minutes.changed', { meetingId, summaryId: candidate.id }, { meetingId, revision: candidate.revision });
    void templateId;
    return candidate;
  }
  if (old) {
    old.current = false;
    old.active = false;
    old.stale = false;
  }
  const minutes = buildMinutes(d.meeting, doc, segments, d.entries, {
    revision: rev,
    current: true,
    active: true,
    stale: false,
    existing: previous,
  });
  // 保留人工补充文本（若旧纪要存在；此分支通常无 manualText）。
  if (previous?.manualText) minutes.manualText = previous.manualText;
  d.minutes.push(minutes);
  d.activeMinutesId = minutes.id;
  jobMinutesCreated.add(jobId);
  emit('minutes.changed', { meetingId, summaryId: minutes.id }, { meetingId, revision: minutes.revision });
  void templateId;
  return minutes;
}

function cloneMinutesAsNewActive(d: MeetingData, source: MinutesExt): MinutesExt {
  const nextRevision = d.minutes.length ? Math.max(...d.minutes.map((m) => m.revision)) + 1 : 1;
  const copy = clone(source);
  copy.id = `minutes-${d.meeting.id}-${nextRevision}`;
  copy.revision = nextRevision;
  copy.current = true;
  copy.active = true;
  copy.stale = Boolean(source.stale);
  copy.createdAt = nowIso();
  source.current = false;
  source.active = false;
  source.stale = false;
  d.minutes.push(copy);
  d.activeMinutesId = copy.id;
  return copy;
}

function postMeetingSteps(meetingId: string, model: Model, mode: Mode, jobIdHolder: { id?: string }, explicit: boolean): JobStep[] {
  const steps: JobStep[] = [
    { stage: 'transcribing', delay: 320, progress: 0.2 },
    { stage: 'localSpeakers', delay: 240, progress: 0.45 },
    { stage: 'normalizing', delay: 240, progress: 0.65 },
    {
      stage: 'committing',
      delay: 240,
      progress: 0.82,
      run: (job) => {
        void explicit;
        ensurePostMeetingDoc(meetingId, model, job.id);
      },
    },
  ];
  if (mode === 'transcriptAndSummary') {
    steps.push({ stage: 'naming', delay: 160, progress: 0.88 });
    steps.push({
      stage: 'analyzing',
      delay: 300,
      progress: 0.95,
      run: (job) => {
        ensureMinutesFor(meetingId, job.id, prefs.activeSkillId);
      },
    });
  }
  steps.push({ stage: 'complete', delay: 140, progress: 1 });
  void jobIdHolder;
  return steps;
}

function startAutoPostMeeting(meetingId: string, model: Model, mode: Mode): Job | null {
  if (mode === 'manual') return null;
  const existing = jobs.find((j) => j.meetingId === meetingId && j.kind === 'post_meeting' && jobActive(j));
  if (existing) return existing;
  return createJob(meetingId, 'post_meeting', model, mode, postMeetingSteps(meetingId, model, mode, {}, false));
}

/* ------------------------------ 录音会话 ------------------------------ */

function liveStreams(): Stream[] {
  return [
    { track: 'microphone', state: 'live', peak: 0.42, frames: 120, lastFrameMs: Date.now() },
    { track: 'meeting', state: 'live', peak: 0.3, frames: 110, lastFrameMs: Date.now() },
  ];
}

function startingStreams(): Stream[] {
  return [
    { track: 'microphone', state: 'live', peak: 0.28, frames: 4, lastFrameMs: Date.now() },
    { track: 'meeting', state: 'connecting', peak: 0, frames: 0, lastFrameMs: Date.now() },
  ];
}

function startSessionTicker(): void {
  if (sessionTimer) {
    clearInterval(sessionTimer);
    sessionTimer = null;
  }
  sessionTimer = setInterval(() => {
    const s = currentSession;
    if (!s) return;
    if (s.phase === 'saving' || s.phase === 'recovering') return;
    const elapsed = Date.now() - sessionStartedAt;
    if (s.phase === 'starting' && elapsed >= 450) {
      s.phase = 'recording';
      emit('record.phase', clone(s), { meetingId: s.meetingId });
    }
    if (s.phase !== 'recording' && s.phase !== 'starting') return;
    s.timeMs += 250;
    s.streams = s.streams.map((stream, index) => {
      let state = stream.state;
      if (state === 'connecting' || state === 'waiting') {
        if (elapsed >= 900) state = 'live';
        else state = 'connecting';
      }
      if (state === 'reconnecting' && elapsed > 0) {
        // 重连由 record.reconnect 显式完成；这里保持状态，等待计时器恢复。
        state = 'reconnecting';
      }
      const peak = state === 'live' ? 0.25 + 0.45 * Math.abs(Math.sin(s.timeMs / 700 + index * 1.3)) : 0;
      return {
        ...stream,
        state,
        peak: Number(peak.toFixed(2)),
        frames: stream.frames + (state === 'live' ? 4 : 0),
        lastFrameMs: Date.now(),
      };
    });
    emit('record.level', clone(s), { meetingId: s.meetingId });
  }, 250);
}

function startDemoSessionIfNeeded(): void {
  if (autoDemoStarted || DEMO === 'idle') return;
  const win = PARAMS.get('win');
  const route = PARAMS.get('route');
  if (win !== 'hud' && route !== 'live') return;
  autoDemoStarted = true;
  if (currentSession) return;
  const review = data.get(REVIEW_ID);
  if (!review) return;
  currentSession = {
    id: 'demo-session',
    meetingId: REVIEW_ID,
    phase: 'recording',
    timeMs: 12000,
    streams: liveStreams(),
    issues: [],
  };
  sessionStartedAt = Date.now() - 12000;
  startSessionTicker();
}

/* ------------------------------ 播放 ------------------------------ */

function availableTracks(meeting: Meeting): Track[] {
  return meeting.tracks.length ? meeting.tracks : ['microphone'];
}

function stopPlayerTimer(): void {
  if (playerTimer) {
    clearInterval(playerTimer);
    playerTimer = null;
  }
}

function startPlayerTimer(): void {
  stopPlayerTimer();
  playerTimer = setInterval(() => {
    const p = currentPlayer;
    if (!p || !p.playing) return;
    const next = Math.min(p.durationMs, p.positionMs + 200);
    let playing = true;
    let position = next;
    if (playerStopMs !== null && next >= playerStopMs) {
      position = playerStopMs;
      playing = false;
    }
    if (next >= p.durationMs) {
      position = p.durationMs;
      playing = false;
    }
    currentPlayer = { ...p, positionMs: position, playing };
    if (!playing) {
      stopPlayerTimer();
    }
    emit('play.changed', clone(currentPlayer), { meetingId: currentPlayer.meetingId });
  }, 200);
}

function emitPlayer(): void {
  if (currentPlayer) emit('play.changed', clone(currentPlayer), { meetingId: currentPlayer.meetingId });
}

/* ------------------------------ 导出：强制初始化 & 状态查询 ------------------------------ */

export { initFixture };

// 仅用于确认 fixture 模块被正确加载时的调试信息（不进入生产）。
export const __fixtureInfo = {
  reviewId: REVIEW_ID,
  demo: DEMO,
  fail: FAIL,
};

/* ------------------------------ 命令实现辅助 ------------------------------ */

function snapshot(): AppSnapshot {
  return {
    seq: eventSeq,
    preferences: clone(prefs),
    guide,
    session: clone(currentSession),
    player: clone(currentPlayer),
    jobs: clone(jobs),
    assets: clone(assets),
  };
}

function ack(): { accepted: boolean } {
  return { accepted: true };
}

function writeClipboard(text: string): void {
  try {
    if (typeof navigator === 'undefined') return;
    const clipboard = (navigator as Navigator & { clipboard?: { writeText?: (value: string) => Promise<void> } }).clipboard;
    if (clipboard && typeof clipboard.writeText === 'function') {
      void clipboard.writeText(text).catch(() => undefined);
    }
  } catch {
    /* 演示环境的剪贴板不可用不影响 Ack */
  }
}

function findEntryIn(d: MeetingData, entryId: string): Entry {
  const entry = d.entries.find((e) => e.id === entryId);
  if (!entry) notFound('这条记录已经不在了。');
  return entry;
}

function clampEntryTime(meetingId: string, raw: number): number {
  const t = Number.isFinite(raw) ? Math.max(0, Math.round(raw)) : 0;
  if (currentSession && currentSession.meetingId === meetingId) {
    return Math.min(t, Math.max(currentSession.timeMs + 1000, 1000));
  }
  const d = data.get(meetingId);
  const dur = d?.meeting.durationMs ?? 0;
  if (dur > 0 && t > dur) fail('INVALID_REQUEST', '时间点必须在会议录音范围内。');
  return dur > 0 ? Math.min(t, dur) : t;
}

function commitDoc(
  d: MeetingData,
  baseVersionId: string | undefined,
  mutate: (segments: SegmentExt[], speakers: Speaker[], doc: Doc) => void,
  markStale = true,
): Doc {
  const base = (baseVersionId ? d.docs.find((x) => x.id === baseVersionId) : undefined) ?? activeDoc(d);
  if (!base) fail('SOURCE_UNAVAILABLE', '没有可编辑的逐字稿。');
  const segments = cloneSegments((d.segmentsByDoc.get(base.id) ?? []) as SegmentExt[]);
  const speakers = cloneSpeakers(base.speakers);
  mutate(segments, speakers, base);
  const revisions = d.docs.filter((x) => x.model === base.model).map((x) => x.revision);
  const doc: Doc = {
    ...base,
    id: newDocId(),
    revision: Math.max(base.revision, ...(revisions.length ? revisions : [0])) + 1,
    segmentCount: segments.length,
    speakers,
    createdAt: nowIso(),
  };
  d.docs.push(doc);
  d.segmentsByDoc.set(doc.id, segments);
  d.activeDocId = doc.id;
  if (markStale) markMinutesStale(d.meeting.id);
  emit('transcript.changed', { meetingId: d.meeting.id, versionId: doc.id }, { meetingId: d.meeting.id, revision: doc.revision });
  emit('speaker.changed', { meetingId: d.meeting.id, versionId: doc.id }, { meetingId: d.meeting.id, revision: doc.revision });
  return doc;
}

function ensureSameContentDoc(meetingId: string, jobId: string): Doc {
  const d = getData(meetingId);
  const base = activeDoc(d);
  if (!base) fail('SOURCE_UNAVAILABLE', '没有转写稿可处理。');
  if (jobDocCreated.has(jobId)) return base;
  const doc = commitDoc(d, base.id, () => undefined);
  jobDocCreated.add(jobId);
  return doc;
}

type Capability = 'microphone' | 'meetingAudio' | 'screenshot';

function normalizeCapability(raw: string): Capability {
  const s = (raw || '').toLowerCase();
  if (s.includes('mic')) return 'microphone';
  if (s.includes('screen') || s.includes('shot') || s.includes('capture')) return 'screenshot';
  if (s.includes('meeting') || s.includes('audio') || s.includes('sound') || s.includes('system')) return 'meetingAudio';
  fail('INVALID_REQUEST', '未知的权限能力。');
}

function currentCheck(cap: Capability): Check {
  if (cap === 'microphone') {
    const state = permissions.microphone;
    const message =
      state === 'ready'
        ? '已允许'
        : state === 'blocked'
          ? '已拒绝，请在 Windows 设置 > 隐私和安全性 > 麦克风中允许声迹使用。'
          : state === 'error'
            ? '未找到可用的麦克风。'
            : '首次录音时 Windows 会请求麦克风权限。';
    return { kind: 'microphone', state, message };
  }
  if (cap === 'screenshot') {
    const state = permissions.screenshot;
    const message =
      state === 'ready'
        ? '整屏截图可用'
        : state === 'error'
          ? `整屏截图失败：${screenshotError || '原因不可用，请重试。'}`
          : state === 'blocked'
            ? '截图不可用。'
            : '尚未测试整屏截图，可在下方测试。';
    return { kind: 'screenshot', state, message };
  }
  const state = permissions.meetingAudio;
  const message =
    state === 'ready'
      ? '已检测到会议声音源；录音时会自动接入。'
      : state === 'blocked'
        ? '未检测到会议声音源；请确认会议应用正在发声。'
        : state === 'error'
          ? '当前音频设备不可用，请检查输出设备。'
          : '第一次录音时检测会议声音；未检测到会议进程时可先录现场。';
  return { kind: 'meetingAudio', state, message };
}

let screenshotError = '';

function hotkeyBlocked(): boolean {
  return normalizeCombo(prefs.hotkeys.record) === 'Ctrl+Shift+E';
}

function validateConsent(id: string | undefined, purpose: string, allowedTargets: string[], label: string): void {
  if (!id) fail('NO_CONSENT', `${label}需要先确认同意后再继续。`);
  const consent = consents.get(id);
  if (!consent) fail('NO_CONSENT', '同意已失效，请重新确认。');
  if (consent.purpose !== purpose || !allowedTargets.includes(consent.target)) {
    fail('NO_CONSENT', '同意用途或对象不匹配，请重新确认。');
  }
}

function escapeRegex(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function computeReplace(
  segments: Segment[],
  search: string,
  replacement: string,
  caseSensitive: boolean,
  wholeWords: boolean,
  segmentId?: string,
): { count: number; matches: { segmentId: string; before: string; after: string }[] } {
  if (!search) return { count: 0, matches: [] };
  if (caseSensitive && search === replacement) return { count: 0, matches: [] };
  let pattern = escapeRegex(search);
  if (wholeWords) {
    if (/^[A-Za-z0-9_]$/.test(search[0])) pattern = `(?<![A-Za-z0-9_])${pattern}`;
    if (/^[A-Za-z0-9_]$/.test(search[search.length - 1])) pattern = `${pattern}(?![A-Za-z0-9_])`;
  }
  let regex: RegExp;
  try {
    regex = new RegExp(pattern, caseSensitive ? 'g' : 'gi');
  } catch {
    fail('INVALID_REQUEST', '查找内容无法解析，请换一段文字。');
  }
  let total = 0;
  const matches: { segmentId: string; before: string; after: string }[] = [];
  for (const seg of sortSegments(segments)) {
    if (segmentId && seg.id !== segmentId) continue;
    const before = seg.display;
    let count = 0;
    const after = before.replace(regex, (matched: string) => {
      if (matched !== replacement) {
        count += 1;
        return replacement;
      }
      return matched;
    });
    if (count > 0) {
      total += count;
      matches.push({ segmentId: seg.id, before, after });
    }
  }
  return { count: total, matches };
}

function findDocByVersion(meetingId: string, versionId: string | undefined): Doc | null {
  const d = getData(meetingId);
  if (versionId) {
    const doc = d.docs.find((x) => x.id === versionId);
    if (!doc) fail('NOT_FOUND', '找不到指定的逐字稿版本。');
    return doc;
  }
  return activeDoc(d);
}

function findDocContext(versionId: string | undefined): { d: MeetingData; doc: Doc } {
  if (versionId) {
    for (const d of data.values()) {
      const doc = d.docs.find((x) => x.id === versionId);
      if (doc) return { d, doc };
    }
  }
  fail('NOT_FOUND', '找不到指定的逐字稿。');
}

function findMinutes(summaryId?: string): { d: MeetingData; minutes: MinutesExt } {
  if (summaryId) {
    for (const d of data.values()) {
      const found = d.minutes.find((m) => m.id === summaryId);
      if (found) return { d, minutes: found };
    }
    notFound('找不到这份纪要。');
  }
  for (const d of data.values()) {
    const found = activeMinutes(d);
    if (found) return { d, minutes: found };
  }
  notFound('还没有生成纪要。');
}

function safeFileName(title: string): string {
  return (title || '未命名会议').replace(/[\\/:*?"<>|]+/g, '_').trim() || '未命名会议';
}

function summaryTarget(current: Provider): string {
  return summaryTargetHost(current);
}

function updateAsset(id: string, patch: Partial<Asset>): Asset {
  const index = assets.findIndex((a) => a.id === id);
  if (index < 0) notFound('找不到这个模型。');
  assets[index] = { ...assets[index], ...patch };
  emit('asset.progress', clone(assets[index]), {});
  return assets[index];
}

function clearAssetTimer(id: string): void {
  const timer = assetTimers.get(id);
  if (timer) {
    clearInterval(timer);
    assetTimers.delete(id);
  }
}

function startAssetDownload(id: string): Asset {
  const asset = assets.find((a) => a.id === id);
  if (!asset) notFound('找不到这个模型。');
  if (asset.state === 'installed') return clone(asset);
  if (asset.state === 'downloading' || asset.state === 'verifying') return clone(asset);
  clearAssetTimer(id);
  updateAsset(id, { state: 'downloading', bytes: 0, reason: undefined });
  const timer = setInterval(() => {
    const current = assets.find((a) => a.id === id);
    if (!current || current.state !== 'downloading') {
      clearAssetTimer(id);
      return;
    }
    if (FAIL === 'asset' && (current.bytes === 0 || current.bytes > current.total * 0.3)) {
      clearAssetTimer(id);
      updateAsset(id, { state: 'failed', reason: '下载失败：网络不可用，请重试。' });
      return;
    }
    const step = Math.max(1, Math.ceil(current.total / 12));
    const nextBytes = Math.min(current.total, current.bytes + step);
    if (nextBytes >= current.total) {
      clearAssetTimer(id);
      updateAsset(id, { state: 'verifying', bytes: current.total });
      const verifyTimer = setTimeout(() => {
        updateAsset(id, { state: 'installed', bytes: current.total, reason: undefined });
        if (id === 'vision') {
          const qwen = assets.find((a) => a.id === 'qwen3vl');
          if (qwen && qwen.state !== 'installed') updateAsset('qwen3vl', { state: 'installed', bytes: qwen.total, reason: undefined });
        }
        if (pendingAssetUse.has(id)) {
          pendingAssetUse.delete(id);
          if (id === 'fireRed' || id === 'qwen3vl') {
            try {
              prefs.model = id === 'fireRed' ? 'fireRed' : 'senseVoice';
              prefs.revision += 1;
              emit('settings.changed', { revision: prefs.revision }, { revision: prefs.revision });
            } catch {
              /* ignore */
            }
          }
        }
      }, 380);
      // 将校验计时器记入 assetTimers 之外的简单管理：不可取消已进入校验的安装。
      void verifyTimer;
    } else {
      updateAsset(id, { bytes: nextBytes });
    }
  }, 180);
  assetTimers.set(id, timer);
  return clone(assets.find((a) => a.id === id)!);
}

function removeMeetingInternal(meetingId: string): void {
  data.delete(meetingId);
}

/* ------------------------------ Mac 迁移（fixture 语义） ------------------------------ */

function migrationLists(): { created: string[]; skipped: string[]; conflicts: string[] } {
  const created: string[] = [];
  const skipped: string[] = [];
  for (const item of MIGRATION_SOURCE) {
    if (data.has(item.id)) skipped.push(item.id);
    else created.push(item.id);
  }
  return { created, skipped, conflicts: [...MIGRATION_CONFLICT_IDS] };
}

function createMigrationMeeting(item: MigrationSourceItem): void {
  if (data.has(item.id)) return;
  const meeting: Meeting = {
    id: item.id,
    title: item.title,
    manualTitle: true,
    source: item.source,
    startedAt: item.startedAt,
    durationMs: item.durationMs,
    status: 'complete',
    tracks: ['meeting', 'microphone'],
    revision: 1,
  };
  const md = makeEmptyData(meeting);
  const doc = makeDoc(item.id, 'senseVoice', 1, makeSpeakers());
  const segments: SegmentExt[] = item.segments.map((s, index) => ({
    id: `seg-${index + 1}`,
    ordinal: index + 1,
    track: s.track,
    startMs: s.startMs,
    endMs: s.endMs,
    raw: s.text,
    display: s.text,
    speakerId: s.speakerId,
    speakerOverride: false,
    hiddenEcho: false,
    possibleEcho: false,
    restored: false,
    needsReview: false,
  }));
  doc.segmentCount = segments.length;
  md.docs = [doc];
  md.activeDocId = doc.id;
  md.segmentsByDoc.set(doc.id, segments);
  data.set(meeting.id, md);
  emitMeeting(meeting);
}

function migrationOptionsFromPayload(p: Record<string, unknown>): MigrationOptions {
  return {
    includeGlossary: p.includeGlossary !== false,
    includeInbox: p.includeInbox === true,
    includeVoiceprints: p.includeVoiceprints === true,
    voiceConsent: p.voiceConsent === true,
  };
}

function buildMigrationLibrary(options: MigrationOptions, phase: 'preview' | 'done'): MigrationLibrary {
  const done = phase === 'done';
  const libraryPresent = DEMO !== 'nolibrary';
  const glossaryPresent = libraryPresent;
  const voicePresent = libraryPresent;
  const settingsPresent = libraryPresent;

  const glossaryImportable = glossaryPresent && options.includeGlossary && !migrationGlossaryImported;
  const categoryImportable = glossaryPresent && options.includeGlossary && !migrationCategoryImported;
  const batchImportable = glossaryPresent && options.includeInbox && !migrationInboxImported;
  const glossary = {
    present: glossaryPresent,
    included: options.includeGlossary,
    includeInbox: options.includeInbox,
    imported: done && options.includeGlossary && glossaryPresent,
    categories: glossaryPresent ? 3 + 1 : 0,
    entries: glossaryPresent ? 3 : 0,
    inbox: glossaryPresent ? 1 : 0,
    importable: glossaryImportable ? MIGRATION_GLOSSARY_TERMS.length : 0,
    created: done && glossaryImportable ? MIGRATION_GLOSSARY_TERMS.length : 0,
    updated: 0,
    skipped: done && options.includeGlossary && glossaryPresent && migrationGlossaryImported ? MIGRATION_GLOSSARY_TERMS.length : 0,
    importableCategories: categoryImportable ? 1 : 0,
    createdCategories: done && categoryImportable ? 1 : 0,
    skippedCategories: done && options.includeGlossary && glossaryPresent && migrationCategoryImported ? 1 : 0,
    importableBatches: batchImportable ? 1 : 0,
    createdBatches: done && batchImportable ? 1 : 0,
    skippedBatches: done && options.includeInbox && glossaryPresent && migrationInboxImported ? 1 : 0,
    conflicts: glossaryPresent ? [MIGRATION_GLOSSARY_CONFLICT] : [],
    confirmedStandard: glossaryPresent ? [{ id: 'mig-term-aura', standard: 'AURA', confirmedStandard: true }] : [],
  };

  const incompatible = DEMO === 'voice-incompat';
  const ownerSkipped = DEMO === 'voice-owner-skip';
  const compatible: boolean | null = !voicePresent ? null : incompatible ? false : options.includeVoiceprints ? true : null;
  const voiceWork = options.includeVoiceprints && voicePresent && compatible === true;
  const voiceImportable = voiceWork && !migrationVoiceImported && !ownerSkipped;
  const voiceprints = {
    present: voicePresent,
    included: options.includeVoiceprints,
    imported: done && voiceWork,
    compatible,
    profiles: voicePresent ? 1 : 0,
    samples: voicePresent ? (ownerSkipped ? 2 : 5) : 0,
    importableProfiles: voiceImportable ? 1 : 0,
    importableSamples: voiceImportable ? 3 : 0,
    createdProfiles: done && voiceImportable ? 1 : 0,
    createdSamples: done && voiceImportable ? 3 : 0,
    skippedProfiles: voiceWork && (migrationVoiceImported || ownerSkipped) ? 1 : 0,
    skippedSamples: voiceWork && migrationVoiceImported ? 3 : 0,
    verifiedProfiles: voiceWork && !ownerSkipped ? 1 : 0,
    consents: done && voiceImportable && options.voiceConsent ? 1 : 0,
    consentRequired: true,
    consentSatisfied: options.voiceConsent,
    modelVersion: voicePresent ? 'fixture-model-v1' : null,
    vectorDimension: voiceWork ? 3 : null,
    sourceVectorDimensions: voicePresent ? [3] : [],
    ownerProfiles: voiceWork
      ? [
          {
            id: MIGRATION_VOICE_PROFILE_ID,
            name: MIGRATION_VOICE_PROFILE_NAME,
            note: 'Mac 本机本人身份不沿用，已作为普通档案导入；建议在 Windows 重新登记本机声纹。',
          },
        ]
      : [],
    droppedSamples: voiceWork
      ? ownerSkipped
        ? [
            {
              profileId: MIGRATION_VOICE_PROFILE_ID,
              profileName: MIGRATION_VOICE_PROFILE_NAME,
              meetingID: MIGRATION_SOURCE[0].id,
              track: 'meeting' as Track,
              startFrame: 96000,
              endFrame: 144000,
              reason: 'source_not_imported',
              message: '来源会议未导入',
            },
            {
              profileId: MIGRATION_VOICE_PROFILE_ID,
              profileName: MIGRATION_VOICE_PROFILE_NAME,
              meetingID: MIGRATION_SOURCE[1].id,
              track: 'microphone' as Track,
              startFrame: 20000,
              endFrame: 26000,
              reason: 'frame_out_of_range',
              message: '帧区间超出音轨长度',
            },
          ]
        : [
          {
            profileId: MIGRATION_VOICE_PROFILE_ID,
            profileName: MIGRATION_VOICE_PROFILE_NAME,
            meetingID: MIGRATION_SOURCE[0].id,
            track: 'meeting' as Track,
            startFrame: 96000,
            endFrame: 144000,
            reason: 'echo_segment',
            message: '覆盖该帧区间的发言被标记为回声',
          },
          {
            profileId: MIGRATION_VOICE_PROFILE_ID,
            profileName: MIGRATION_VOICE_PROFILE_NAME,
            meetingID: MIGRATION_SOURCE[1].id,
            track: 'microphone' as Track,
            startFrame: 20000,
            endFrame: 26000,
            reason: 'speaker_not_confirmed',
            message: '说话人「许宁」未确认',
          },
          ]
      : [],
    conflicts: incompatible
      ? ['声纹库 version=99 与当前兼容版本 1 不一致，整库隔离不导入。']
      : ownerSkipped && voiceWork
        ? [`声纹档案「${MIGRATION_VOICE_PROFILE_NAME}」(${MIGRATION_VOICE_PROFILE_ID}) 没有符合条件的样本，未导入。`]
        : [],
  };

  const skillsImportable = settingsPresent && !migrationSkillImported;
  const summarySettings: MigrationSummarySettings = settingsPresent
    ? {
        present: true,
        customSkills: 1,
        active: MIGRATION_SKILL_ID,
        hasConnection: true,
        imported: done,
        plannedSkills: skillsImportable
          ? [{ id: MIGRATION_SKILL_ID, name: MIGRATION_SKILL_NAME, action: 'import' }]
          : [],
        createdSkills:
          done && skillsImportable
            ? [{ id: MIGRATION_SKILL_ID, name: MIGRATION_SKILL_NAME, origin: 'mac-import', active: false }]
            : [],
        reason:
          '自定义模板/Skill 默认导入为未激活项；active 只作映射报告，不自动改写当前模板。连接配置与 Mac 密钥绝不导入。',
      }
    : { present: false };

  return {
    glossary,
    voiceprints,
    summarySettings,
    issues: [],
    options: { ...options },
  };
}

function applyMigrationLibrary(library: MigrationLibrary): void {
  if (library.glossary.created > 0 || library.glossary.createdCategories > 0) {
    if (!catalog.categories.includes(MIGRATION_GLOSSARY_CATEGORY)) catalog.categories.push(MIGRATION_GLOSSARY_CATEGORY);
    for (const term of MIGRATION_GLOSSARY_TERMS) {
      if (!catalog.terms.some((t) => t.standard === term.standard)) {
        catalog.terms.push({
          ...term,
          variants: [...term.variants],
          aliases: [...term.aliases],
          confirmedAliases: [...term.confirmedAliases],
        });
      }
    }
    catalog.revision += 1;
    migrationGlossaryImported = true;
    migrationCategoryImported = true;
  }
  if (library.glossary.createdBatches > 0 && !catalog.pending.some((b) => b.id === MIGRATION_INBOX_ID)) {
    catalog.pending.push({
      id: MIGRATION_INBOX_ID,
      count: MIGRATION_INBOX_ENTRIES.length,
      conflicts: [],
      entries: clone(MIGRATION_INBOX_ENTRIES),
    });
    catalog.revision += 1;
    migrationInboxImported = true;
  }
  if (library.voiceprints.createdProfiles > 0 && !profiles.some((p) => p.id === MIGRATION_VOICE_PROFILE_ID)) {
    profiles.push({
      id: MIGRATION_VOICE_PROFILE_ID,
      name: MIGRATION_VOICE_PROFILE_NAME,
      verified: true,
      sampleCount: library.voiceprints.createdSamples,
      modelVersion: 'fixture-model-v1',
      recordingCount: 1,
    });
    migrationVoiceImported = true;
  }
  if ((library.summarySettings.createdSkills?.length ?? 0) > 0 && !templates.some((t) => t.id === MIGRATION_SKILL_ID)) {
    templates.push({
      id: MIGRATION_SKILL_ID,
      name: MIGRATION_SKILL_NAME,
      body: MIGRATION_SKILL_BODY,
      revision: 1,
      active: false,
    });
    migrationSkillImported = true;
  }
}

function performMigrationImport(token: string, options: MigrationOptions): Migration {
  const lists = migrationLists();
  for (const item of MIGRATION_SOURCE) {
    if (lists.created.includes(item.id)) createMigrationMeeting(item);
  }
  const library = buildMigrationLibrary(options, 'done');
  applyMigrationLibrary(library);
  emit('migration.changed', {
    phase: 'done',
    token,
    created: lists.created,
    skipped: lists.skipped,
    conflicts: lists.conflicts,
  });
  return { token, ...lists, library };
}

/* ------------------------------ 命令分发 ------------------------------ */

export async function fixtureDispatch(request: FixtureRequest): Promise<Result<unknown>> {
  try {
    startDemoSessionIfNeeded();
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const p = (request.payload ?? {}) as Record<string, any>;
    const command = request.command;
    const expected = request.expectedRevision;
    switch (command) {
      case 'app.bootstrap':
      case 'app.sync':
        return { ok: true, data: snapshot() };
      case 'app.activate': {
        const target = p.target as Route | undefined;
        if (typeof window !== 'undefined' && typeof location !== 'undefined') {
          const base = location.pathname || '/';
          if (target?.name === 'settings') {
            const url = `${base}?win=preferences${target.tab ? `&tab=${encodeURIComponent(target.tab)}` : ''}`;
            try {
              window.open(url, 'shengji-preferences', 'popup=yes,width=684,height=640');
            } catch {
              /* 弹窗被拦截时静默 */
            }
          } else if (target?.name === 'library') {
            const url = `${base}?win=library${target.tab ? `&tab=${encodeURIComponent(target.tab)}` : ''}`;
            try {
              window.open(url, 'shengji-library', 'popup=yes,width=620,height=560');
            } catch {
              /* ignore */
            }
          } else if (target?.name === 'guide') {
            try {
              location.href = `${base}?win=main&guide=${encodeURIComponent(target.tab ?? '1')}`;
            } catch {
              /* ignore */
            }
          } else if (target && (target.name === 'home' || target.name === 'live' || target.name === 'transcript' || target.name === 'summary')) {
            const params = new URLSearchParams({ win: 'main' });
            if (target.name !== 'home') params.set('route', target.name);
            if (target.meetingId) params.set('meetingId', target.meetingId);
            const url = `${base}?${params.toString()}`;
            try {
              const opened = window.open(url, 'shengji-main');
              if (!opened) location.href = url;
            } catch {
              try {
                location.href = url;
              } catch {
                /* ignore */
              }
            }
          }
        }
        return { ok: true, data: ack() };
      }
      case 'app.exit':
        return { ok: true, data: ack() };
      case 'guide.dismiss':
        guide = false;
        return { ok: true, data: ack() };
      case 'clipboard.copyText': {
        writeClipboard(String(p.text ?? ''));
        return { ok: true, data: ack() };
      }
      case 'clipboard.copy': {
        const d = getData(String(p.meetingId ?? ''));
        let text = '';
        if (p.kind === 'title') text = d.meeting.title;
        else if (p.kind === 'raw') text = activeSegments(d).map((s) => s.raw).join('\n');
        else if (p.kind === 'corrected') {
          const segs = activeSegments(d);
          const names = new Map((activeDoc(d)?.speakers ?? []).map((s) => [s.id, s.name]));
          if (p.targetId) {
            const seg = segs.find((s) => s.id === p.targetId);
            if (!seg) fail('NOT_FOUND', '找不到这句逐字稿。');
            text = seg.display;
          } else {
            text = segs
              .filter((s) => !s.hiddenEcho)
              .map((s) => `[${formatClock(s.startMs)}] ${s.speakerId ? names.get(s.speakerId) ?? '待确认' : '待确认'} · ${s.track === 'meeting' ? '会议声音' : '内置麦克风'}  ${s.display}`)
              .join('\n');
          }
        } else if (p.kind === 'minutes') {
          const m = activeMinutes(d);
          if (!m) fail('NOT_FOUND', '还没有生成纪要。');
          text = m.manualText || m.markdown;
        } else if (p.kind === 'note') {
          const entry = findEntryIn(d, String(p.targetId ?? ''));
          text = entry.text ?? '';
        } else {
          fail('INVALID_REQUEST', '未知的复制内容。');
        }
        writeClipboard(text);
        return { ok: true, data: ack() };
      }
      case 'shell.reveal': {
        if (p.kind === 'archive' && !prefs.archiveDir) {
          fail('NOT_FOUND', '无法打开 Obsidian 归档文件夹，请重新选择文件夹。');
        }
        if ((p.kind === 'image' || p.kind === 'entry') && p.meetingId && p.entryId) {
          getData(String(p.meetingId));
          findEntryIn(getData(String(p.meetingId)), String(p.entryId));
        }
        return { ok: true, data: ack() };
      }
      case 'dialog.pick': {
        if (PICK_CANCEL) return { ok: true, data: null };
        const purpose = String(p.purpose ?? '');
        if (!['audio', 'archive', 'glossary', 'skill', 'migration', 'diagnostics'].includes(purpose)) {
          fail('INVALID_REQUEST', '未知的选择类型。');
        }
        return { ok: true, data: `grant-${purpose}` };
      }
      case 'consent.issue': {
        if (CONSENT_DENY) return { ok: true, data: null };
        const purpose = String(p.purpose ?? '').trim();
        const target = String(p.target ?? '').trim();
        if (!purpose || !target) fail('INVALID_REQUEST', '同意请求缺少用途或对象。');
        consentSerial += 1;
        const id = `consent-${consentSerial}`;
        consents.set(id, { purpose, target, scope: String(p.scope ?? ''), at: Date.now() });
        return { ok: true, data: id };
      }
      case 'meeting.list': {
        const query = String(p.query ?? '').trim().toLowerCase();
        const offset = Math.max(0, Number(p.offset ?? 0) || 0);
        const limit = Math.max(1, Math.min(500, Number(p.limit ?? 100) || 100));
        const all = Array.from(data.values())
          .map((d) => d.meeting)
          .filter((m) => m.status !== 'trashed' && m.status !== 'active' && m.status !== 'saving')
          .filter((m) => !query || m.title.toLowerCase().includes(query))
          .sort((a, b) => b.startedAt.localeCompare(a.startedAt) || b.id.localeCompare(a.id));
        const items = all.slice(offset, offset + limit).map((m) => clone(m));
        return { ok: true, data: { items, total: all.length, nextOffset: offset + items.length < all.length ? offset + items.length : null } satisfies Page<Meeting> };
      }
      case 'meeting.open': {
        const d = getData(String(p.meetingId ?? ''));
        const detail: Detail = {
          meeting: clone(d.meeting),
          incidents: clone(d.incidents),
          timeline: clone(sortEntries(d.entries)),
          activeDoc: activeDoc(d) ? clone(activeDoc(d)!) : null,
          minutes: activeMinutes(d) ? clone(activeMinutes(d)!) : null,
          jobs: clone(jobs.filter((j) => j.meetingId === d.meeting.id)),
        };
        return { ok: true, data: detail };
      }
      case 'meeting.import': {
        if (!p.fileGrant) fail('INVALID_REQUEST', '没有选择要导入的音频文件。');
        const mode = (p.mode ?? prefs.mode) as Mode;
        meetingSerial += 1;
        const id = `import-${meetingSerial}`;
        const meeting: Meeting = {
          id,
          title: '导入的录音',
          manualTitle: false,
          source: 'imported',
          startedAt: nowIso(),
          durationMs: 28000,
          status: 'complete',
          tracks: ['microphone', 'meeting'],
          revision: 1,
        };
        data.set(id, makeEmptyData(meeting));
        emitMeeting(meeting);
        const model: Model = prefs.model === 'fireRed' && !assets.find((a) => a.id === 'fireRed')?.state.includes('installed') ? 'senseVoice' : prefs.model;
        let job: Job;
        if (mode === 'manual') {
          job = createJob(id, 'import', model, mode, [
            { stage: 'committing', delay: 160, progress: 0.6 },
            { stage: 'complete', delay: 160, progress: 1 },
          ]);
        } else {
          job = startAutoPostMeeting(id, model, mode) ?? createJob(id, 'import', model, mode, [{ stage: 'complete', delay: 100, progress: 1 }]);
        }
        return { ok: true, data: clone(job) };
      }
      case 'meeting.rename': {
        const d = getData(String(p.meetingId ?? ''));
        const meeting = d.meeting;
        if (currentSession?.meetingId === meeting.id) fail('BUSY', '请在录音保存后修改名称。');
        const raw = String(p.title ?? '');
        if (/\r|\n/.test(raw)) fail('INVALID_REQUEST', '会议名称只能使用一行文字。');
        const title = raw.trim();
        if (!title) fail('INVALID_REQUEST', '会议名称不能为空。');
        if (graphemeLength(title) > 80) fail('INVALID_REQUEST', '会议名称最多 80 个字。');
        stale(expected, meeting.revision, '会议已变化，请刷新后重试。');
        meeting.title = title;
        meeting.manualTitle = true;
        meeting.revision += 1;
        emitMeeting(meeting);
        return { ok: true, data: clone(meeting) };
      }
      case 'meeting.title': {
        const d = getData(String(p.meetingId ?? ''));
        const meeting = d.meeting;
        if (currentSession?.meetingId === meeting.id) fail('BUSY', '请在录音保存后修改名称。');
        if (!p.allowOverwrite && meeting.manualTitle) fail('STALE_REVISION', '当前标题是手动修改的，不会自动覆盖。');
        stale(expected, meeting.revision, '会议已变化，请刷新后重试。');
        const job = createJob(meeting.id, 'title', prefs.model, prefs.mode, [
          {
            stage: 'naming',
            delay: 520,
            progress: 0.6,
            run: () => {
              const target = data.get(meeting.id);
              if (!target) return;
              target.meeting.title = '新品设计评审';
              target.meeting.manualTitle = false;
              target.meeting.revision += 1;
              emitMeeting(target.meeting);
            },
          },
          { stage: 'committing', delay: 200, progress: 0.85 },
          { stage: 'complete', delay: 120, progress: 1 },
        ]);
        return { ok: true, data: clone(job) };
      }
      case 'meeting.trash': {
        const d = getData(String(p.meetingId ?? ''));
        if (!p.confirm) fail('INVALID_REQUEST', '请确认删除录音。');
        if (currentSession?.meetingId === d.meeting.id) fail('BUSY', '请在录音保存或整理完成后删除。');
        if (jobs.some((j) => j.meetingId === d.meeting.id && jobActive(j))) fail('BUSY', '请在录音保存或整理完成后删除。');
        stale(expected, d.meeting.revision, '会议已变化，请刷新后重试。');
        removeMeetingInternal(d.meeting.id);
        emit('meeting.removed', { meetingId: d.meeting.id }, { meetingId: d.meeting.id });
        return { ok: true, data: ack() };
      }
      case 'meeting.searchText': {
        const query = String(p.query ?? '').trim().toLowerCase();
        const hits: { meetingId: string; versionId: string; segmentId: string; snippet: string }[] = [];
        for (const d of data.values()) {
          const doc = activeDoc(d);
          if (!doc) continue;
          for (const seg of d.segmentsByDoc.get(doc.id) ?? []) {
            if (!query || seg.display.toLowerCase().includes(query)) {
              hits.push({ meetingId: d.meeting.id, versionId: doc.id, segmentId: seg.id, snippet: seg.display });
            }
          }
        }
        return { ok: true, data: { items: hits.slice(0, 100), total: hits.length, nextOffset: hits.length > 100 ? 100 : null } };
      }
      case 'record.preflight': {
        const checks: Check[] = [
          currentCheck('microphone'),
          currentCheck('meetingAudio'),
          currentCheck('screenshot'),
          {
            kind: 'hotkey',
            state: hotkeyBlocked() ? 'blocked' : 'ready',
            message: hotkeyBlocked()
              ? `${prefs.hotkeys.record} 无法注册，可能已被系统或其他应用占用。请换一个组合键。`
              : '',
          },
        ];
        return { ok: true, data: checks };
      }
      case 'record.test': {
        if (currentSession) fail('BUSY', '正在录音中，无法试收音。');
        await sleep(900);
        if (FAIL === 'test') {
          return { ok: true, data: [{ kind: 'microphone', state: 'error', message: '未收到试收音状态。' }] as Check[] };
        }
        return {
          ok: true,
          data: [
            { kind: 'microphone', state: 'ready', message: '试收音已收到声音。' },
            { kind: 'meetingAudio', state: 'ready', message: '线路已连接，试收音期间暂无声音。' },
          ] as Check[],
        };
      }
      case 'record.start': {
        if (currentSession) fail('BUSY', '正在录音中。');
        if (FAIL === 'start') fail('SOURCE_UNAVAILABLE', '无法启动录音，请检查音频设备。');
        const title = String(p.title ?? '').trim();
        meetingSerial += 1;
        sessionSerial += 1;
        const day = new Date();
        const meeting: Meeting = {
          id: `rec-${meetingSerial}`,
          title: title || '会议录音',
          manualTitle: Boolean(title),
          source: 'room',
          startedAt: day.toISOString(),
          durationMs: 0,
          status: 'active',
          tracks: ['microphone', 'meeting'],
          revision: 1,
        };
        data.set(meeting.id, makeEmptyData(meeting));
        permissions.microphone = 'ready';
        currentSession = {
          id: `session-${sessionSerial}`,
          meetingId: meeting.id,
          phase: 'starting',
          timeMs: 0,
          streams: startingStreams(),
          issues: [],
        };
        sessionStartedAt = Date.now();
        startSessionTicker();
        emit('record.phase', clone(currentSession), { meetingId: meeting.id });
        return { ok: true, data: clone(currentSession) };
      }
      case 'record.watch': {
        if (!currentSession || currentSession.id !== p.sessionId) fail('NOT_FOUND', '找不到正在进行的录音。');
        return { ok: true, data: clone(currentSession) };
      }
      case 'record.status':
        return { ok: true, data: clone(currentSession) };
      case 'record.anchor': {
        if (!currentSession || currentSession.id !== p.sessionId) fail('NOT_FOUND', '找不到正在进行的录音。');
        return {
          ok: true,
          data: { meetingId: currentSession.meetingId, sessionId: currentSession.id, positionMs: currentSession.timeMs, token: newId() } satisfies Anchor,
        };
      }
      case 'record.reconnect': {
        if (!currentSession || currentSession.id !== p.sessionId) fail('NOT_FOUND', '找不到正在进行的录音。');
        const track = p.track as Track;
        if (track !== 'microphone' && track !== 'meeting') fail('INVALID_REQUEST', '未知的音轨。');
        currentSession.streams = currentSession.streams.map((stream) =>
          stream.track === track ? { ...stream, state: 'reconnecting', lastFrameMs: Date.now() } : stream,
        );
        emit('record.track', clone(currentSession), { meetingId: currentSession.meetingId });
        const sessionId = currentSession.id;
        void (async () => {
          await sleep(650);
          if (!currentSession || currentSession.id !== sessionId) return;
          currentSession.streams = currentSession.streams.map((stream) =>
            stream.track === track ? { ...stream, state: 'live', peak: 0.3, lastFrameMs: Date.now() } : stream,
          );
          emit('record.track', clone(currentSession), { meetingId: currentSession.meetingId });
        })();
        return { ok: true, data: ack() };
      }
      case 'record.stop': {
        if (!currentSession || currentSession.id !== p.sessionId) fail('NOT_FOUND', '找不到正在进行的录音。');
        if (currentSession.phase === 'saving') fail('BUSY', '正在保存录音，请稍候。');
        const session = currentSession;
        session.phase = 'saving';
        emit('record.phase', clone(session), { meetingId: session.meetingId });
        if (sessionTimer) {
          clearInterval(sessionTimer);
          sessionTimer = null;
        }
        const finalMs = Math.max(session.timeMs, 1000);
        await sleep(420);
        const d = data.get(session.meetingId);
        if (!d) {
          currentSession = null;
          fail('NOT_FOUND', '找不到这场录音。');
        }
        const meeting = d.meeting;
        if (meeting.id === REVIEW_ID) {
          meeting.durationMs = Math.max(meeting.durationMs, finalMs);
        } else {
          meeting.durationMs = finalMs;
          meeting.status = 'complete';
        }
        meeting.revision += 1;
        currentSession = null;
        emit('record.saved', { meetingId: meeting.id }, { meetingId: meeting.id, revision: meeting.revision });
        emitMeeting(meeting);
        if (meeting.id !== REVIEW_ID && prefs.mode !== 'manual') {
          const model: Model = prefs.model;
          startAutoPostMeeting(meeting.id, model, prefs.mode);
        }
        return { ok: true, data: clone(meeting) };
      }
      case 'record.recover':
        return { ok: true, data: [] as Meeting[] };
      case 'hud.show':
      case 'hud.move':
      case 'hud.expand':
      case 'hud.close':
        return { ok: true, data: ack() };
      case 'timeline.capture': {
        if (!currentSession || currentSession.id !== p.sessionId) fail('NOT_FOUND', '找不到正在进行的录音。');
        if (FAIL === 'capture') fail('SOURCE_UNAVAILABLE', '截图失败：没有找到可截图的显示器。');
        const d = getData(currentSession.meetingId);
        entrySerial += 1;
        const entryId = `entry-shot-${entrySerial}`;
        const entry: Entry = {
          id: entryId,
          meetingId: d.meeting.id,
          timeMs: clampEntryTime(d.meeting.id, Number(p.anchor?.positionMs ?? currentSession.timeMs)),
          kind: 'screenshot',
          attachmentId: `shot-${entryId}`,
          revision: 1,
        };
        d.entries.push(entry);
        markMinutesStale(d.meeting.id);
        emit('timeline.changed', { meetingId: d.meeting.id, entryId: entry.id, action: 'created' }, { meetingId: d.meeting.id });
        emit('shutter.flash', { displayId: String(p.displayId ?? '') }, { meetingId: d.meeting.id });
        return { ok: true, data: clone(entry) };
      }
      case 'timeline.mark': {
        if (!currentSession || currentSession.id !== p.sessionId) fail('NOT_FOUND', '找不到正在进行的录音。');
        const d = getData(currentSession.meetingId);
        entrySerial += 1;
        const entry: Entry = {
          id: `entry-mark-${entrySerial}`,
          meetingId: d.meeting.id,
          timeMs: clampEntryTime(d.meeting.id, Number(p.anchor?.positionMs ?? currentSession.timeMs)),
          kind: 'highlight',
          text: '重点标记',
          revision: 1,
        };
        d.entries.push(entry);
        markMinutesStale(d.meeting.id);
        emit('timeline.changed', { meetingId: d.meeting.id, entryId: entry.id, action: 'created' }, { meetingId: d.meeting.id });
        return { ok: true, data: clone(entry) };
      }
      case 'timeline.note': {
        const d = getData(String(p.meetingId ?? ''));
        const text = String(p.text ?? '').trim();
        if (!text) fail('INVALID_REQUEST', '请输入笔记内容。');
        entrySerial += 1;
        const entry: Entry = {
          id: `entry-note-${entrySerial}`,
          meetingId: d.meeting.id,
          timeMs: clampEntryTime(d.meeting.id, Number(p.anchor?.positionMs ?? 0)),
          kind: 'note',
          text,
          revision: 1,
        };
        d.entries.push(entry);
        markMinutesStale(d.meeting.id);
        emit('timeline.changed', { meetingId: d.meeting.id, entryId: entry.id, action: 'created' }, { meetingId: d.meeting.id });
        return { ok: true, data: clone(entry) };
      }
      case 'timeline.edit': {
        const d = getData(String(p.meetingId ?? ''));
        const entry = findEntryIn(d, String(p.entryId ?? ''));
        if (entry.kind !== 'note') fail('INVALID_REQUEST', '只能修改文字笔记。');
        const text = String(p.text ?? '').trim();
        if (!text) fail('INVALID_REQUEST', '请输入笔记内容。');
        stale(expected, entry.revision, '这条记录已变化，请刷新后重试。');
        entry.text = text;
        entry.revision += 1;
        markMinutesStale(d.meeting.id);
        emit('timeline.changed', { meetingId: d.meeting.id, entryId: entry.id, action: 'edited' }, { meetingId: d.meeting.id });
        return { ok: true, data: clone(entry) };
      }
      case 'timeline.remove': {
        const d = getData(String(p.meetingId ?? ''));
        const entry = findEntryIn(d, String(p.entryId ?? ''));
        stale(expected, entry.revision, '这条记录已变化，请刷新后重试。');
        d.entries = d.entries.filter((e) => e.id !== entry.id);
        undoSerial += 1;
        const token = `undo-${undoSerial}`;
        undoStore.set(token, { entry: clone(entry), meetingId: d.meeting.id, expiresAt: Date.now() + 8000 });
        markMinutesStale(d.meeting.id);
        emit('timeline.changed', { meetingId: d.meeting.id, entryId: entry.id, action: 'removed' }, { meetingId: d.meeting.id });
        return { ok: true, data: { token, expiresAt: new Date(Date.now() + 8000).toISOString() } satisfies Undo };
      }
      case 'timeline.undo': {
        const d = getData(String(p.meetingId ?? ''));
        const token = String(p.token ?? '');
        const record = undoStore.get(token);
        if (!record || record.meetingId !== d.meeting.id) fail('NOT_FOUND', '回收站里找不到这条记录，无法撤销。');
        if (record.expiresAt < Date.now()) {
          undoStore.delete(token);
          fail('NOT_FOUND', '已删除，但无法撤销。');
        }
        if (d.entries.some((e) => e.id === record.entry.id)) fail('INVALID_REQUEST', '回收站里的记录已变更，无法撤销。');
        undoStore.delete(token);
        d.entries.push(clone(record.entry));
        emit('timeline.changed', { meetingId: d.meeting.id, entryId: record.entry.id, action: 'restored' }, { meetingId: d.meeting.id });
        return { ok: true, data: clone(record.entry) };
      }
      case 'timeline.list': {
        const d = getData(String(p.meetingId ?? ''));
        return { ok: true, data: clone(sortEntries(d.entries)) };
      }
      case 'timeline.image': {
        const d = getData(String(p.meetingId ?? ''));
        const entry = findEntryIn(d, String(p.entryId ?? ''));
        if (entry.kind !== 'screenshot') fail('NOT_FOUND', '找不到时间轴中的截图。');
        const grant: ImageGrant = {
          url: SHOT_URL,
          expiresAt: new Date(Date.now() + 3600_000).toISOString(),
          sha256: 'fixture-demo-shot',
        };
        return { ok: true, data: grant };
      }
      case 'jobs.get': {
        const list = jobs
          .filter((j) => !p.meetingId || j.meetingId === p.meetingId)
          .sort((a, b) => Number(jobActive(b)) - Number(jobActive(a)));
        return { ok: true, data: clone(list) };
      }
      case 'jobs.enqueue': {
        const d = getData(String(p.meetingId ?? ''));
        const mode = p.mode as Mode;
        const model = p.model as Model;
        if (mode === 'manual') fail('INVALID_REQUEST', '手动整理模式不会创建自动任务。');
        if (!['senseVoice', 'fireRed', 'qwen'].includes(model)) fail('INVALID_REQUEST', '未知的转写模型。');
        if (currentSession?.meetingId === d.meeting.id) fail('BUSY', '录音尚未结束，请先结束并保存。');
        if (model === 'qwen') {
          if (!transcriptionBaseUrl || !transcriptionHasKey) {
            fail('AUTH_FAILED', '请在「转写与纪要」填写百炼工作空间专属 HTTPS 地址与 API Key，或切回本机转写。');
          }
          validateConsent(p.consentId ? String(p.consentId) : undefined, 'transcription', ['qwen'], 'Qwen 云端转写');
        }
        if (model === 'fireRed' && assets.find((a) => a.id === 'fireRed')?.state !== 'installed') {
          fail('MODEL_MISSING', '请先下载 FireRedASR2，或选择内置的 SenseVoice。');
        }
        const existing = jobs.find((j) => j.meetingId === d.meeting.id && j.kind === 'post_meeting' && j.model === model && jobActive(j));
        if (existing) return { ok: true, data: clone(existing) };
        const job = createJob(d.meeting.id, 'post_meeting', model, mode, postMeetingSteps(d.meeting.id, model, mode, {}, true));
        return { ok: true, data: clone(job) };
      }
      case 'jobs.retry': {
        const job = findJob(String(p.jobId ?? ''));
        if (job.stage !== 'failed' && job.stage !== 'cancelled') fail('INVALID_REQUEST', '只有失败或已取消的任务可以继续。');
        const needConfirm = jobNeedsConfirm.get(job.id);
        if (needConfirm) {
          const consentId = p.consentId ? String(p.consentId) : '';
          const consent = consentId ? consents.get(consentId) : undefined;
          const failedAt = jobFailedAt.get(job.id) ?? 0;
          const fresh =
            Boolean(consent) &&
            consent!.purpose === needConfirm.purpose &&
            consent!.target === needConfirm.target &&
            consent!.at > failedAt;
          if (!fresh) {
            fail('NEEDS_CONFIRMATION', '上次外部请求的结果尚未确认，请重新确认外发并携带新的确认后再重试。');
          }
          jobNeedsConfirm.delete(job.id);
        }
        if (!jobPlans.has(job.id)) {
          if (job.kind === 'minutes') {
            jobPlans.set(job.id, {
              steps: [
                { stage: 'analyzing', delay: 320, progress: 0.5 },
                {
                  stage: 'committing',
                  delay: 260,
                  progress: 0.85,
                  run: (j) => {
                    ensureMinutesFor(job.meetingId, j.id, prefs.activeSkillId);
                  },
                },
                { stage: 'complete', delay: 140, progress: 1 },
              ],
            });
          } else if (job.kind === 'post_meeting') {
            jobPlans.set(job.id, { steps: postMeetingSteps(job.meetingId, job.model, job.mode, {}, true) });
          } else if (job.kind === 'title') {
            jobPlans.set(job.id, {
              steps: [
                { stage: 'naming', delay: 400, progress: 0.6 },
                { stage: 'complete', delay: 120, progress: 1 },
              ],
            });
          } else {
            jobPlans.set(job.id, {
              steps: [
                { stage: 'normalizing', delay: 300, progress: 0.5 },
                { stage: 'committing', delay: 200, progress: 0.85 },
                { stage: 'complete', delay: 120, progress: 1 },
              ],
            });
          }
        }
        clearJobTimers(job.id);
        job.attempt += 1;
        job.stage = 'queued';
        job.error = undefined;
        job.canCancel = true;
        job.progress = 0;
        emitJob(job);
        scheduleJob(job.id, 0);
        return { ok: true, data: clone(job) };
      }
      case 'jobs.cancel':
        return { ok: true, data: clone(cancelJob(String(p.jobId ?? ''), Number(p.attempt), undefined)) };
      case 'transcript.select': {
        const d = getData(String(p.meetingId ?? ''));
        const model = p.model as Model;
        if (p.versionId) {
          const doc = d.docs.find((x) => x.id === p.versionId);
          if (!doc) fail('NOT_FOUND', '找不到指定的逐字稿版本。');
          return { ok: true, data: clone(doc) };
        }
        const active = activeDoc(d);
        if (active && active.model === model) return { ok: true, data: clone(active) };
        const candidates = d.docs.filter((x) => x.model === model).sort((a, b) => b.revision - a.revision);
        return { ok: true, data: candidates[0] ? clone(candidates[0]) : null };
      }
      case 'transcript.history': {
        const d = getData(String(p.meetingId ?? ''));
        const model = p.model as Model;
        const list = d.docs.filter((x) => x.model === model).sort((a, b) => b.revision - a.revision);
        return { ok: true, data: clone(list) };
      }
      case 'transcript.restore': {
        const d = getData(String(p.meetingId ?? ''));
        const target = d.docs.find((x) => x.id === p.versionId);
        if (!target) fail('NOT_FOUND', '找不到要恢复的逐字稿版本。');
        if (!p.confirm) fail('INVALID_REQUEST', '请先确认恢复上一版逐字稿。');
        const current = activeDoc(d);
        stale(expected, current?.revision ?? 0, '逐字稿已变化，请重新打开后再试。');
        d.activeDocId = target.id;
        markMinutesStale(d.meeting.id);
        emit('transcript.changed', { meetingId: d.meeting.id, versionId: target.id }, { meetingId: d.meeting.id, revision: target.revision });
        return { ok: true, data: clone(target) };
      }
      case 'transcript.echo': {
        const d = getData(String(p.meetingId ?? ''));
        const base = findDocByVersion(d.meeting.id, p.versionId);
        if (!base) fail('NOT_FOUND', '找不到指定的逐字稿。');
        stale(expected, base.revision, '逐字稿已变化，请刷新后重试。');
        const restore = Boolean(p.restore);
        const doc = commitDoc(d, base.id, (segments) => {
          const seg = segments.find((s) => s.id === p.segmentId);
          if (!seg) fail('NOT_FOUND', '找不到这段逐字稿。');
          seg.hiddenEcho = !restore;
          seg.restored = restore;
          seg.possibleEcho = true;
        });
        return { ok: true, data: clone(doc) };
      }
      case 'transcript.echoPairs': {
        const d = getData(String(p.meetingId ?? ''));
        if (!findDocByVersion(d.meeting.id, p.versionId)) fail('NOT_FOUND', '找不到指定的逐字稿。');
        return { ok: true, data: [] };
      }
      case 'transcript.echoResolve': {
        const d = getData(String(p.meetingId ?? ''));
        const base = findDocByVersion(d.meeting.id, p.versionId);
        if (!base) fail('NOT_FOUND', '找不到指定的逐字稿。');
        stale(expected, base.revision, '逐字稿已变化，请刷新后重试。');
        const fold = Boolean(p.fold);
        const doc = commitDoc(d, base.id, (segments) => {
          const id = Number(p.id);
          const remote = Number(p.remote);
          const a = segments[id];
          const b = segments[remote];
          if (!a || !b) fail('NOT_FOUND', '找不到这对双轨发言，请刷新后重试。');
          if (fold) {
            const keepMic = Boolean(p.keepMic);
            const hide = keepMic ? b : a;
            hide.hiddenEcho = true;
            hide.restored = false;
            hide.echoReviewed = true;
            hide.possibleEcho = true;
            if (keepMic) a.pairedIndex = remote;
          } else {
            for (const seg of [a, b]) {
              seg.hiddenEcho = false;
              seg.restored = true;
              seg.echoReviewed = undefined;
              seg.echoExcerpt = undefined;
              seg.pairedIndex = undefined;
            }
          }
        });
        return { ok: true, data: clone(doc) };
      }
      case 'transcript.dedupe': {
        const d = getData(String(p.meetingId ?? ''));
        const base = findDocByVersion(d.meeting.id, p.versionId);
        if (!base) fail('NOT_FOUND', '找不到指定的逐字稿。');
        const job = createJob(d.meeting.id, 'dedupe', base.model, prefs.mode, [
          { stage: 'localSpeakers', delay: 320, progress: 0.4 },
          {
            stage: 'committing',
            delay: 220,
            progress: 0.85,
            run: (j) => {
              ensureSameContentDoc(d.meeting.id, j.id);
            },
          },
          { stage: 'complete', delay: 120, progress: 1 },
        ]);
        return { ok: true, data: clone(job) };
      }
      case 'text.preview': {
        const versionId = String(p.versionId ?? '');
        const found = Array.from(data.values()).find((x) => x.docs.some((doc) => doc.id === versionId));
        if (!found) fail('NOT_FOUND', '找不到指定的逐字稿版本。');
        const doc = found.docs.find((x) => x.id === versionId)!;
        const segments = found.segmentsByDoc.get(doc.id) ?? [];
        const search = String(p.search ?? '');
        const replacement = String(p.replacement ?? '');
        const caseSensitive = p.caseSensitive !== false;
        const wholeWords = p.wholeWords !== false;
        const segmentId = p.segmentId ? String(p.segmentId) : undefined;
        const result = computeReplace(segments, search, replacement, caseSensitive, wholeWords, segmentId);
        previewSerial += 1;
        const token = `preview-${previewSerial}`;
        const record: PreviewRecord = {
          token,
          versionId,
          baseRevision: doc.revision,
          search,
          replacement,
          caseSensitive,
          wholeWords,
          ...(segmentId ? { segmentId } : {}),
          count: result.count,
          segmentCount: result.matches.length,
          matches: result.matches,
        };
        previewStore.set(token, record);
        const preview: Preview = {
          token,
          count: result.count,
          segmentCount: result.matches.length,
          preview: result.matches.slice(0, 30).map((m) => ({ id: m.segmentId, before: m.before, after: m.after })),
        };
        return { ok: true, data: preview };
      }
      case 'text.apply': {
        const versionId = String(p.versionId ?? '');
        if (p.confirm !== true) fail('INVALID_REQUEST', '请先确认替换。');
        const record = previewStore.get(String(p.token ?? ''));
        if (!record) fail('NOT_FOUND', '替换预览已过期，请重新预览。');
        if (record.versionId !== versionId) fail('STALE_REVISION', '当前会议或转写模型已变化，请重新打开查找与替换。');
        const found = Array.from(data.values()).find((x) => x.docs.some((doc) => doc.id === versionId));
        if (!found) fail('NOT_FOUND', '找不到指定的逐字稿版本。');
        const doc = found.docs.find((x) => x.id === versionId)!;
        const current = activeDoc(found);
        if (!current || current.id !== versionId) fail('STALE_REVISION', '逐字稿已经变化，请重新预览后替换。');
        stale(expected, doc.revision, '逐字稿已经变化，请重新预览后替换。');
        const segments = found.segmentsByDoc.get(doc.id) ?? [];
        const recheck = computeReplace(segments, record.search, record.replacement, record.caseSensitive, record.wholeWords, record.segmentId);
        const same =
          recheck.count === record.count &&
          recheck.matches.length === record.matches.length &&
          recheck.matches.every((m, i) => m.segmentId === record.matches[i].segmentId && m.after === record.matches[i].after);
        if (!same) fail('STALE_REVISION', '逐字稿已经变化，请重新预览后替换。');
        if (record.segmentId && record.replacement.trim() === '') fail('INVALID_REQUEST', '本段替换不能为空。');
        const beforeById = new Map(segments.map((s) => [s.id, s]));
        const previous: Record<string, { manualText?: string; display: string }> = {};
        const afterMap: Record<string, string> = {};
        for (const m of record.matches) {
          const seg = beforeById.get(m.segmentId);
          if (!seg) continue;
          previous[m.segmentId] = {
            display: seg.display,
            ...(seg.manualText !== undefined ? { manualText: seg.manualText } : {}),
          };
          afterMap[m.segmentId] = m.after;
        }
        const newDoc = commitDoc(found, doc.id, (nextSegments) => {
          for (const m of record.matches) {
            const seg = nextSegments.find((s) => s.id === m.segmentId);
            if (!seg) continue;
            seg.manualText = m.after;
            seg.display = m.after;
          }
        });
        editStore.set(record.token, {
          editId: record.token,
          token: record.token,
          meetingId: found.meeting.id,
          beforeDocId: doc.id,
          afterDocId: newDoc.id,
          previous,
          after: afterMap,
        });
        previewStore.delete(record.token);
        return { ok: true, data: { ...clone(newDoc), editId: record.token } };
      }
      case 'text.undo': {
        const edit = editStore.get(String(p.editId ?? ''));
        if (!edit) fail('NOT_FOUND', '没有可撤销的批量替换。');
        const found = Array.from(data.values()).find((x) => x.docs.some((doc) => doc.id === edit.afterDocId));
        if (!found) fail('NOT_FOUND', '没有可撤销的批量替换。');
        const doc = found.docs.find((x) => x.id === edit.afterDocId)!;
        const active = activeDoc(found);
        if (!active || active.id !== edit.afterDocId) fail('STALE_REVISION', '当前逐字稿已变化，无法撤销上次替换。');
        stale(expected, doc.revision, '当前逐字稿已变化，无法撤销上次替换。');
        const segments = cloneSegments((found.segmentsByDoc.get(doc.id) ?? []) as SegmentExt[]);
        for (const [segmentId, prev] of Object.entries(edit.previous)) {
          const seg = segments.find((s) => s.id === segmentId);
          if (!seg) continue;
          const afterText = edit.after[segmentId];
          if (afterText !== undefined && seg.display !== afterText && seg.display !== prev.display) {
            fail('STALE_REVISION', '原行已另改，无法直接撤销。');
          }
          seg.display = prev.display;
          if (prev.manualText !== undefined) seg.manualText = prev.manualText;
          else delete seg.manualText;
        }
        const updated: Doc = { ...doc, revision: doc.revision + 1, segmentCount: segments.length };
        const index = found.docs.findIndex((x) => x.id === doc.id);
        found.docs[index] = updated;
        found.segmentsByDoc.set(updated.id, segments);
        editStore.delete(edit.editId);
        markMinutesStale(found.meeting.id);
        emit('transcript.changed', { meetingId: found.meeting.id, versionId: updated.id }, { meetingId: found.meeting.id, revision: updated.revision });
        return { ok: true, data: clone(updated) };
      }
      case 'text.proof': {
        const { d, doc: base } = findDocContext(p.versionId ? String(p.versionId) : undefined);
        if ((d.segmentsByDoc.get(base.id) ?? []).length === 0) fail('NO_SPEECH', '没有可校对的逐字稿。');
        if (jobs.some((j) => j.meetingId === d.meeting.id && j.kind === 'proof' && jobActive(j))) {
          fail('BUSY', '这场会议正在校对，请稍候。');
        }
        const job = createJob(d.meeting.id, 'proof', base.model, prefs.mode, [
          {
            stage: 'normalizing',
            delay: 360,
            progress: 0.55,
            run: (j) => {
              ensureSameContentDoc(d.meeting.id, j.id);
            },
          },
          { stage: 'committing', delay: 200, progress: 0.85 },
          { stage: 'complete', delay: 120, progress: 1 },
        ]);
        return { ok: true, data: clone(job) };
      }
      case 'text.review': {
        const { d, doc: base } = findDocContext(p.versionId ? String(p.versionId) : undefined);
        stale(expected, base.revision, '逐字稿已经变化，请重新确认。');
        const segments0 = d.segmentsByDoc.get(base.id) ?? [];
        const target0 = segments0.find((s) => s.id === p.segmentId);
        if (!target0) fail('NOT_FOUND', '找不到这段逐字稿。');
        const review = (target0 as SegmentExt).reviews?.find((r) => r.id === p.reviewId);
        if (!review) fail('NOT_FOUND', '这条待确认项已处理。');
        const choice = p.choice as 'accept' | 'reject' | 'manual';
        if (!['accept', 'reject', 'manual'].includes(choice)) fail('INVALID_REQUEST', '未知的确认方式。');
        let chosen = '';
        if (choice === 'accept') chosen = String(p.text ?? '').trim() || review.candidates?.[0] || '';
        if (choice === 'manual') chosen = String(p.text ?? '').trim();
        if ((choice === 'accept' || choice === 'manual') && !chosen) fail('INVALID_REQUEST', '请输入正确写法。');
        const newDoc = commitDoc(d, base.id, (segments) => {
          const applyText = (seg: SegmentExt, original: string, next: string): void => {
            if (!next) return;
            if (seg.manualText !== undefined) {
              seg.manualText = seg.manualText.split(original).join(next);
              seg.display = seg.manualText;
            } else {
              seg.display = seg.display.split(original).join(next);
              seg.manualText = seg.display;
            }
          };
          if (review.kind === 'term') {
            for (const seg of segments) {
              const reviews = seg.reviews ?? [];
              const hasReview = reviews.some((r) => r.kind === 'term' && r.original === review.original);
              if (choice !== 'reject' && hasReview) applyText(seg, review.original, chosen);
              if (hasReview) {
                seg.reviews = reviews.filter((r) => !(r.kind === 'term' && r.original === review.original));
                seg.needsReview = (seg.reviews?.length ?? 0) > 0;
              }
            }
          } else {
            const seg = segments.find((s) => s.id === p.segmentId);
            if (seg) {
              if (choice !== 'reject') applyText(seg, review.original, chosen);
              seg.reviews = (seg.reviews ?? []).filter((r) => r.id !== review.id);
              seg.needsReview = (seg.reviews?.length ?? 0) > 0;
            }
          }
        });
        return { ok: true, data: clone(newDoc) };
      }
      case 'play.start': {
        const d = getData(String(p.meetingId ?? ''));
        const track = p.track as Track;
        if (!availableTracks(d.meeting).includes(track)) {
          fail('SOURCE_UNAVAILABLE', `仅支持音轨「${track === 'meeting' ? '会议声音' : '内置麦克风'}」。`);
        }
        const duration = Math.max(0, d.meeting.durationMs);
        if (duration <= 0) fail('SOURCE_UNAVAILABLE', '这场录音还没有可播放的音频。');
        const position = Math.min(duration, Math.max(0, Number(p.positionMs ?? 0) || 0));
        const stopMs = p.stopMs !== undefined ? Math.min(duration, Math.max(0, Number(p.stopMs) || 0)) : undefined;
        currentPlayer = {
          id: `player-${newId()}`,
          meetingId: d.meeting.id,
          track,
          positionMs: position,
          playing: true,
          durationMs: duration,
        };
        playerStopMs = stopMs ?? null;
        startPlayerTimer();
        emitPlayer();
        return { ok: true, data: clone(currentPlayer) };
      }
      case 'play.toggle': {
        if (!currentPlayer || currentPlayer.id !== p.playerId) fail('NOT_FOUND', '播放已结束，请重新开始。');
        const want = Boolean(p.playing);
        let position = currentPlayer.positionMs;
        if (want && position >= currentPlayer.durationMs) position = 0;
        if (want && playerStopMs !== null && position >= playerStopMs) {
          position = 0;
          playerStopMs = null;
        }
        currentPlayer = { ...currentPlayer, positionMs: position, playing: want };
        if (want) startPlayerTimer();
        else stopPlayerTimer();
        emitPlayer();
        return { ok: true, data: clone(currentPlayer) };
      }
      case 'play.track': {
        if (!currentPlayer || currentPlayer.id !== p.playerId) fail('NOT_FOUND', '播放已结束，请重新开始。');
        const d = getData(currentPlayer.meetingId);
        const track = p.track as Track;
        if (!availableTracks(d.meeting).includes(track)) fail('SOURCE_UNAVAILABLE', '这条音轨没有音频。');
        currentPlayer = { ...currentPlayer, track };
        emitPlayer();
        return { ok: true, data: clone(currentPlayer) };
      }
      case 'play.seek': {
        if (!currentPlayer || currentPlayer.id !== p.playerId) fail('NOT_FOUND', '播放已结束，请重新开始。');
        const position = Math.min(currentPlayer.durationMs, Math.max(0, Number(p.positionMs ?? 0) || 0));
        currentPlayer = { ...currentPlayer, positionMs: position };
        if (playerStopMs !== null && position >= playerStopMs) playerStopMs = null;
        emitPlayer();
        return { ok: true, data: clone(currentPlayer) };
      }
      case 'play.tour': {
        const d = getData(String(p.meetingId ?? ''));
        const ids: string[] = Array.isArray(p.entryIds) ? p.entryIds.map(String) : [];
        const action = p.action as 'start' | 'next' | 'previous' | 'stop';
        const entries = sortEntries(d.entries);
        const highlightIds = ids.length ? ids : entries.filter((e) => e.kind === 'highlight').map((e) => e.id);
        const meetingHighlights = entries.filter((e) => e.kind === 'highlight');
        const targetIds = highlightIds.filter((id) => meetingHighlights.some((e) => e.id === id));
        if (targetIds.length === 0) fail('INVALID_REQUEST', '没有可回听的重点。');
        const track: Track = availableTracks(d.meeting).includes('meeting') ? 'meeting' : availableTracks(d.meeting)[0];
        if (action === 'stop') {
          if (currentPlayer && currentPlayer.meetingId === d.meeting.id) {
            currentPlayer = { ...currentPlayer, tourIndex: undefined };
            playerStopMs = null;
            emitPlayer();
            return { ok: true, data: clone(currentPlayer) };
          }
          fail('NOT_FOUND', '当前没有在回听重点。');
        }
        const currentIndex = action === 'start' ? 0 : currentPlayer?.tourIndex ?? 0;
        const nextIndex = action === 'previous' ? currentIndex - 1 : action === 'next' ? currentIndex + 1 : 0;
        if (action !== 'start' && (!currentPlayer || currentPlayer.meetingId !== d.meeting.id)) {
          fail('NOT_FOUND', '当前没有在回听重点。');
        }
        if (nextIndex < 0 || nextIndex >= targetIds.length) {
          if (currentPlayer) return { ok: true, data: clone(currentPlayer) };
          fail('INVALID_REQUEST', '没有可回听的重点。');
        }
        if (currentPlayer && currentPlayer.meetingId !== d.meeting.id) {
          currentPlayer = null;
        }
        const entry = meetingHighlights.find((e) => e.id === targetIds[nextIndex]);
        if (!entry) fail('NOT_FOUND', '重点标记已变更，无法回听。');
        const duration = Math.max(0, d.meeting.durationMs);
        const range = reviewRange(entry, duration);
        currentPlayer = {
          id: currentPlayer?.id ?? `player-${newId()}`,
          meetingId: d.meeting.id,
          track: currentPlayer?.meetingId === d.meeting.id ? currentPlayer.track : track,
          positionMs: range.startMs,
          playing: true,
          durationMs: duration,
          tourIndex: nextIndex,
        };
        playerStopMs = range.endMs;
        startPlayerTimer();
        emitPlayer();
        return { ok: true, data: clone(currentPlayer) };
      }
      case 'play.status':
        return { ok: true, data: clone(currentPlayer) };
      case 'speaker.save': {
        const { d, doc: base } = findDocContext(p.versionId ? String(p.versionId) : undefined);
        stale(expected, base.revision, '说话人或逐字稿已变化，请重新选择。');
        const raw = String(p.name ?? '');
        if (/\r|\n/.test(raw)) fail('INVALID_REQUEST', '说话人名称只能使用一行文字。');
        const name = raw.trim();
        if (!name) fail('INVALID_REQUEST', '说话人名称不能为空。');
        if (graphemeLength(name) > 60) fail('INVALID_REQUEST', '说话人名称最多 60 个字。');
        const duplicate = base.speakers.find((s) => s.name === name && s.id !== p.speakerId);
        if (duplicate) fail('INVALID_REQUEST', '该名称已存在。可以使用合并说话人。');
        const doc = commitDoc(d, base.id, (segments, speakers) => {
          if (p.speakerId) {
            const speaker = speakers.find((s) => s.id === p.speakerId);
            if (!speaker) fail('NOT_FOUND', '找不到这位说话人。');
            speaker.name = name;
            speaker.confirmed = true;
            speaker.match = 'manual';
          } else {
            speakerSerial += 1;
            speakers.push({ id: `spk-${speakerSerial}`, name, confirmed: true, match: 'manual' });
          }
          void segments;
        }, !p.speakerId);
        return { ok: true, data: clone(doc) };
      }
      case 'speaker.assign': {
        const { d, doc: base } = findDocContext(p.versionId ? String(p.versionId) : undefined);
        stale(expected, base.revision, '说话人或逐字稿已变化，请重新选择。');
        const ids: string[] = Array.isArray(p.segmentIds) ? p.segmentIds.map(String) : [];
        if (ids.length === 0) fail('INVALID_REQUEST', '请选择要改派的句子。');
        const speakerId = p.speakerId === null || p.speakerId === undefined ? null : String(p.speakerId);
        if (speakerId !== null && !base.speakers.some((s) => s.id === speakerId)) {
          fail('NOT_FOUND', '找不到这位说话人。');
        }
        const doc = commitDoc(d, base.id, (segments) => {
          for (const seg of segments) {
            if (ids.includes(seg.id)) {
              seg.speakerId = speakerId;
              seg.speakerOverride = true;
            }
          }
        });
        return { ok: true, data: clone(doc) };
      }
      case 'speaker.merge': {
        const { d, doc: base } = findDocContext(p.versionId ? String(p.versionId) : undefined);
        stale(expected, base.revision, '说话人或逐字稿已变化，请重新选择。');
        if (!p.confirm) fail('INVALID_REQUEST', '请确认合并说话人。');
        if (!p.from || !p.to || p.from === p.to) fail('INVALID_REQUEST', '合并目标无效。');
        if (!base.speakers.some((s) => s.id === p.from) || !base.speakers.some((s) => s.id === p.to)) {
          fail('NOT_FOUND', '说话人或逐字稿已变化，请重新选择。');
        }
        const from = String(p.from);
        const to = String(p.to);
        const doc = commitDoc(d, base.id, (segments, speakers) => {
          for (const seg of segments) {
            if (seg.speakerId === from) {
              seg.speakerId = to;
              seg.speakerOverride = true;
            }
          }
          const target = speakers.find((s) => s.id === to);
          const source = speakers.find((s) => s.id === from);
          if (target && source) {
            if (!target.confirmed && source.confirmed) {
              target.confirmed = true;
              target.match = 'manual';
            }
            const index = speakers.findIndex((s) => s.id === from);
            speakers.splice(index, 1);
          }
        });
        return { ok: true, data: clone(doc) };
      }
      case 'speaker.remove': {
        const { d, doc: base } = findDocContext(p.versionId ? String(p.versionId) : undefined);
        stale(expected, base.revision, '说话人或逐字稿已变化，请重新选择。');
        const used = (d.segmentsByDoc.get(base.id) ?? []).filter((s) => s.speakerId === p.speakerId).length;
        if (used > 0) fail('INVALID_REQUEST', '只能删除未使用的说话人。');
        const doc = commitDoc(d, base.id, (_segments, speakers) => {
          const index = speakers.findIndex((s) => s.id === p.speakerId);
          if (index < 0) fail('NOT_FOUND', '找不到这位说话人。');
          speakers.splice(index, 1);
        });
        return { ok: true, data: clone(doc) };
      }
      case 'speaker.reidentify': {
        const d = getData(String(p.meetingId ?? ''));
        const base = findDocByVersion(d.meeting.id, p.versionId);
        if (!base) fail('NOT_FOUND', '找不到指定的逐字稿。');
        if ((d.segmentsByDoc.get(base.id) ?? []).length === 0) fail('NO_SPEECH', '没有可重新识别的逐字稿。');
        if (jobs.some((j) => j.meetingId === d.meeting.id && j.kind === 'reidentify' && jobActive(j))) {
          fail('BUSY', '正在识别说话人，请稍候。');
        }
        const job = createJob(d.meeting.id, 'reidentify', base.model, prefs.mode, [
          { stage: 'localSpeakers', delay: 340, progress: 0.4 },
          {
            stage: 'committing',
            delay: 220,
            progress: 0.85,
            run: (j) => {
              ensureSameContentDoc(d.meeting.id, j.id);
            },
          },
          { stage: 'complete', delay: 120, progress: 1 },
        ]);
        return { ok: true, data: clone(job) };
      }
      case 'voice.list':
        return { ok: true, data: clone(profiles) };
      case 'voice.bind': {
        const { d, doc: base } = findDocContext(p.versionId ? String(p.versionId) : undefined);
        const profile = profiles.find((x) => x.id === p.profileId);
        if (!profile) fail('NOT_FOUND', '找不到这个声纹档案，请重新选择。');
        validateConsent(p.consentId ? String(p.consentId) : undefined, 'voice', [String(p.profileId), 'voiceprint'], '关联声纹');
        const ids: string[] = Array.isArray(p.segmentIds) ? p.segmentIds.map(String) : [];
        if (ids.length === 0) fail('INVALID_REQUEST', '没有可关联的发言。');
        const doc = commitDoc(d, base.id, (segments, speakers) => {
          let target = speakers.find((s) => s.name === profile.name);
          if (!target) {
            speakerSerial += 1;
            target = { id: `spk-${speakerSerial}`, name: profile.name, confirmed: true, match: 'manual', profileId: profile.id };
            speakers.push(target);
          } else {
            target.confirmed = true;
            target.match = 'manual';
            target.profileId = profile.id;
          }
          const targetId = target.id;
          for (const seg of segments) {
            if (ids.includes(seg.id)) {
              seg.speakerId = targetId;
              seg.speakerOverride = true;
            }
          }
        });
        return { ok: true, data: clone(doc) };
      }
      case 'voice.review': {
        const { d, doc: base } = findDocContext(p.versionId ? String(p.versionId) : undefined);
        const profile = profiles.find((x) => x.id === p.profileId);
        if (!profile) fail('NOT_FOUND', '找不到这个声纹档案。');
        const doc = commitDoc(d, base.id, (_segments, speakers) => {
          const speaker = speakers.find((s) => s.id === p.speakerId);
          if (!speaker) fail('NOT_FOUND', '找不到这位说话人。');
          if (p.accept) {
            speaker.profileId = profile.id;
            speaker.confirmed = true;
            speaker.match = 'manual';
            const duplicate = speakers.find((s) => s.id !== speaker.id && s.name === profile.name);
            if (duplicate) {
              const from = speaker.id;
              for (const seg of _segments) {
                if (seg.speakerId === from) seg.speakerId = duplicate.id;
              }
              const index = speakers.findIndex((s) => s.id === from);
              if (index >= 0) speakers.splice(index, 1);
            } else {
              speaker.name = profile.name;
            }
          } else {
            speaker.match = 'rejected';
            speaker.confirmed = false;
            delete speaker.profileId;
          }
        });
        return { ok: true, data: clone(doc) };
      }
      case 'voice.learn': {
        const { d, doc: base } = findDocContext(p.versionId ? String(p.versionId) : undefined);
        const speaker = base.speakers.find((s) => s.id === p.speakerId);
        if (!speaker) fail('NOT_FOUND', '找不到这位说话人。');
        if (!speaker.confirmed) fail('INVALID_REQUEST', '请先确认这位说话人的姓名，再记住声音。');
        validateConsent(p.consentId ? String(p.consentId) : undefined, 'voice', ['voiceprint', String(speaker.profileId ?? speaker.id)], '记住声音');
        let profile = profiles.find((x) => x.name === speaker.name);
        if (profile) {
          profile.sampleCount += 1;
          profile.recordingCount = (profile.recordingCount ?? 0) + 1;
        } else {
          profileSerial += 1;
          profile = {
            id: `profile-${profileSerial}`,
            name: speaker.name,
            verified: false,
            sampleCount: 3,
            modelVersion: 'v1',
            recordingCount: 1,
          };
          profiles.push(profile);
        }
        const profileId = profile.id;
        commitDoc(d, base.id, (_segments, speakers) => {
          const target = speakers.find((s) => s.id === p.speakerId);
          if (target) {
            target.profileId = profileId;
            target.confirmed = true;
            target.match = 'manual';
          }
        });
        emit('voice.changed', { profiles: clone(profiles) }, {});
        return { ok: true, data: clone(profile) };
      }
      case 'voice.enroll': {
        const action = p.action as 'start' | 'cancel' | 'status';
        if (action === 'status') return { ok: true, data: clone(enrollment) };
        if (action === 'cancel') {
          if (enrollTimer) {
            clearInterval(enrollTimer);
            enrollTimer = null;
          }
          enrollment = { active: false, elapsedMs: Math.min(enrollment.elapsedMs, 15000) };
          emit('voice.progress', clone(enrollment), {});
          return { ok: true, data: clone(enrollment) };
        }
        if (enrollment.active) return { ok: true, data: clone(enrollment) };
        const name = String(p.name ?? '').trim();
        if (!name) fail('INVALID_REQUEST', '请先填写要显示的名字。');
        if (graphemeLength(name) > 50) fail('INVALID_REQUEST', '名字最多 50 个字。');
        validateConsent(p.consentId ? String(p.consentId) : undefined, 'voice', ['voiceprint'], '录制声纹');
        enrollName = name;
        enrollment = { active: true, elapsedMs: 0 };
        emit('voice.progress', clone(enrollment), {});
        let elapsed = 0;
        if (enrollTimer) clearInterval(enrollTimer);
        enrollTimer = setInterval(() => {
          elapsed += 250;
          if (elapsed >= 15000) {
            if (enrollTimer) {
              clearInterval(enrollTimer);
              enrollTimer = null;
            }
            let profile = profiles.find((x) => x.name === enrollName);
            if (profile) {
              profile.sampleCount += 3;
              profile.recordingCount = (profile.recordingCount ?? 0) + 1;
            } else {
              profileSerial += 1;
              profile = {
                id: `profile-${profileSerial}`,
                name: enrollName,
                verified: false,
                sampleCount: 3,
                modelVersion: 'v1',
                recordingCount: 1,
                isSelf: true,
              };
              profiles.push(profile);
            }
            enrollment = { active: false, elapsedMs: 15000 };
            emit('voice.progress', clone(enrollment), {});
            emit('voice.changed', { profiles: clone(profiles) }, {});
            return;
          }
          enrollment = { active: true, elapsedMs: elapsed };
          emit('voice.progress', clone(enrollment), {});
        }, 250);
        return { ok: true, data: clone(enrollment) };
      }
      case 'voice.forget': {
        if (!p.confirm) fail('INVALID_REQUEST', '请确认删除本机声纹。');
        const index = profiles.findIndex((x) => x.id === p.profileId);
        if (index < 0) fail('NOT_FOUND', '找不到这个声纹档案。');
        profiles.splice(index, 1);
        emit('voice.changed', { profiles: clone(profiles) }, {});
        return { ok: true, data: ack() };
      }
      case 'glossary.list':
        return { ok: true, data: clone(catalog) };
      case 'glossary.category': {
        if (expected !== undefined) stale(expected, catalog.revision, '术语库已变化，请刷新后重试。');
        const action = p.action as 'add' | 'remove';
        const raw = String(p.name ?? '');
        if (/\r|\n/.test(raw)) fail('INVALID_REQUEST', '分类名称请输入 1–12 个字，使用一行。');
        const name = raw.trim();
        if (!name || graphemeLength(name) > 12) fail('INVALID_REQUEST', '分类名称请输入 1–12 个字，使用一行。');
        if (action === 'add') {
          if (catalog.categories.includes(name)) fail('INVALID_REQUEST', '已有同名分类。');
          if (catalog.categories.length >= 6) fail('INVALID_REQUEST', '最多可显示 6 个分类。');
          catalog.categories.push(name);
        } else if (action === 'remove') {
          if (['人名', '行业专业术语', '常见语'].includes(name)) fail('INVALID_REQUEST', '默认分类可以继续使用。');
          if (!catalog.categories.includes(name)) fail('NOT_FOUND', '找不到这个分类。');
          if (catalog.terms.some((t) => t.category === name)) fail('INVALID_REQUEST', '请先把此分类下的术语移到其他分类。');
          if (p.confirm !== true) fail('INVALID_REQUEST', '请确认删除空分类。');
          catalog.categories = catalog.categories.filter((c) => c !== name);
        } else {
          fail('INVALID_REQUEST', '未知的分类操作。');
        }
        catalog.revision += 1;
        emit('glossary.changed', clone(catalog), {});
        return { ok: true, data: clone(catalog) };
      }
      case 'glossary.save': {
        if (expected !== undefined) stale(expected, catalog.revision, '术语库已变化，请刷新后重试。');
        const action = p.action as 'save' | 'remove';
        const item = (p.item ?? {}) as Term;
        if (action === 'remove') {
          if (!item.id) fail('INVALID_REQUEST', '找不到要删除的术语。');
          if (!p.confirm) fail('INVALID_REQUEST', '请确认删除术语。');
          if (!catalog.terms.some((t) => t.id === item.id)) fail('NOT_FOUND', '找不到要删除的术语。');
          catalog.terms = catalog.terms.filter((t) => t.id !== item.id);
          catalog.revision += 1;
          emit('glossary.changed', clone(catalog), {});
          return { ok: true, data: clone(catalog) };
        }
        const category = String(item.category ?? '').trim();
        const standard = String(item.standard ?? '').trim();
        if (!standard || standard.length > 100 || /\r|\n/.test(standard)) fail('INVALID_REQUEST', '请填写 1–100 字的标准术语');
        if (!catalog.categories.includes(category)) fail('INVALID_REQUEST', `请先新增「${category}」分类，再导入其中的术语。`);
        const normalizeList = (value: unknown): string[] => {
          if (!Array.isArray(value)) return [];
          const list: string[] = [];
          for (const raw of value) {
            const s = String(raw ?? '').trim();
            if (!s) continue;
            if (s.length > 100 || /\r|\n/.test(s)) fail('INVALID_REQUEST', '误写每项最多 100 字，说明最多 2000 字。');
            if (!list.includes(s)) list.push(s);
          }
          return list;
        };
        const variants = normalizeList(item.variants).filter((v) => v !== standard);
        const aliases = normalizeList(item.aliases).filter((v) => v !== standard);
        const confirmedAliases = normalizeList(item.confirmedAliases).filter((v) => v !== standard);
        const note = String(item.note ?? '').trim();
        if (graphemeLength(note) > 2000) fail('INVALID_REQUEST', '误写每项最多 100 字，说明最多 2000 字。');
        const policy: Term['policy'] = ['review', 'automatic', 'conservative'].includes(item.policy) ? item.policy : 'review';
        if (item.id) {
          const existing = catalog.terms.find((t) => t.id === item.id);
          if (!existing) fail('NOT_FOUND', '找不到要编辑的术语。');
          const duplicate = catalog.terms.find((t) => t.id !== item.id && t.standard === standard);
          if (duplicate) fail('INVALID_REQUEST', '术语库里已有同名术语，请编辑已有条目。');
          existing.category = category;
          existing.standard = standard;
          existing.variants = variants;
          existing.aliases = aliases;
          existing.confirmedAliases = confirmedAliases;
          existing.policy = policy;
          existing.note = note;
        } else {
          if (catalog.terms.some((t) => t.standard === standard)) fail('INVALID_REQUEST', '术语库里已有同名术语，请编辑已有条目。');
          termSerial += 1;
          catalog.terms.push({
            id: `term-${termSerial}`,
            category,
            standard,
            variants,
            aliases,
            confirmedAliases,
            policy,
            note,
          });
        }
        catalog.revision += 1;
        emit('glossary.changed', clone(catalog), {});
        return { ok: true, data: clone(catalog) };
      }
      case 'glossary.stage': {
        if (!p.fileGrant) fail('INVALID_REQUEST', '没有选择要导入的术语文件。');
        const staged: Term[] = [
          {
            category: '行业专业术语',
            standard: '飞书妙记',
            variants: ['飞书秒记', '非书妙记'],
            aliases: [],
            confirmedAliases: [],
            policy: 'automatic',
            note: '飞书会议纪要产品名。',
          },
          {
            category: '行业专业术语',
            standard: '声迹',
            variants: [],
            aliases: [],
            confirmedAliases: [],
            policy: 'review',
            note: '本机会议记录工具。',
          },
          {
            category: '人名',
            standard: '林晨',
            variants: ['林辰'],
            aliases: [],
            confirmedAliases: [],
            policy: 'automatic',
            note: '',
          },
        ];
        const conflicts = staged.filter((t) => catalog.terms.some((x) => x.standard === t.standard)).map((t) => t.standard);
        batchSerial += 1;
        const batch: Batch = { id: `batch-${batchSerial}`, count: staged.length, conflicts, entries: staged };
        catalog.pending.push(batch);
        catalog.revision += 1;
        emit('glossary.pending', { batchId: batch.id, count: batch.count }, {});
        emit('glossary.changed', clone(catalog), {});
        return { ok: true, data: clone(batch) };
      }
      case 'glossary.review': {
        const batchIndex = catalog.pending.findIndex((b) => b.id === p.batchId);
        if (batchIndex < 0) fail('NOT_FOUND', '这批 MCP 导入已经处理过了。');
        const batch = catalog.pending[batchIndex];
        catalog.pending.splice(batchIndex, 1);
        if (p.apply) {
          for (const entry of batch.entries) {
            const existing = catalog.terms.find((t) => t.standard === entry.standard);
            if (existing) {
              existing.variants = Array.from(new Set([...existing.variants, ...entry.variants]));
              existing.aliases = Array.from(new Set([...existing.aliases, ...entry.aliases]));
              existing.confirmedAliases = Array.from(new Set([...existing.confirmedAliases, ...entry.confirmedAliases]));
              if (!existing.note && entry.note) existing.note = entry.note;
            } else {
              termSerial += 1;
              catalog.terms.push({ ...entry, id: `term-${termSerial}` });
            }
          }
        }
        catalog.revision += 1;
        emit('glossary.changed', clone(catalog), {});
        return { ok: true, data: clone(catalog) };
      }
      case 'glossary.learn': {
        const term = catalog.terms.find((t) => t.id === p.termId);
        if (!term) fail('NOT_FOUND', '找不到这条术语。');
        const alias = String(p.alias ?? '').trim();
        if (!alias) fail('INVALID_REQUEST', '请输入别名。');
        if (p.confirmed) {
          if (!term.confirmedAliases.includes(alias)) term.confirmedAliases.push(alias);
          term.aliases = term.aliases.filter((a) => a !== alias);
          term.variants = term.variants.filter((a) => a !== alias);
        } else if (!term.aliases.includes(alias) && !term.confirmedAliases.includes(alias)) {
          term.aliases.push(alias);
        }
        catalog.revision += 1;
        emit('glossary.changed', clone(catalog), {});
        return { ok: true, data: clone(catalog) };
      }
      case 'text.range': {
        const { d, doc } = findDocContext(p.versionId ? String(p.versionId) : undefined);
        const segments = sortSegments(d.segmentsByDoc.get(doc.id) ?? []);
        const offset = Math.max(0, Number(p.offset ?? 0) || 0);
        const limit = Math.max(1, Math.min(500, Number(p.limit ?? 100) || 100));
        const items = clone(segments.slice(offset, offset + limit));
        return {
          ok: true,
          data: {
            items,
            total: segments.length,
            nextOffset: offset + items.length < segments.length ? offset + items.length : null,
          } satisfies Page<Segment>,
        };
      }
      case 'minutes.generate': {
        const d = getData(String(p.meetingId ?? ''));
        const versionId = p.versionId ? String(p.versionId) : d.activeDocId ?? undefined;
        const doc = findDocByVersion(d.meeting.id, versionId);
        if (!doc) fail('NOT_FOUND', '找不到指定的逐字稿。');
        const segments = d.segmentsByDoc.get(doc.id) ?? [];
        if (segments.length === 0) fail('NO_SPEECH', '请先转写这场录音。');
        const template = templates.find((t) => t.id === p.templateId) ?? templates.find((t) => t.active);
        if (!template) fail('NOT_FOUND', '找不到要使用的纪要 Skill。');
        const provider = prefs.summary;
        if (provider.preset === 'local') {
          if (assets.find((a) => a.id === 'qwen3vl')?.state !== 'installed') {
            fail('MODEL_MISSING', '请在「设置 → 转写与纪要」下载离线纪要模型，或选用云端模型。');
          }
        } else {
          if (!summaryHasKey) fail('AUTH_FAILED', '请先填写该 API 地址的 Key。');
          validateConsent(p.consentId ? String(p.consentId) : undefined, 'summary', [summaryTarget(provider)], '云纪要外发');
        }
        if (jobs.some((j) => j.meetingId === d.meeting.id && j.kind === 'minutes' && jobActive(j))) {
          fail('BUSY', '这场会议正在生成纪要，请稍候。');
        }
        if (d.activeDocId !== doc.id) {
          d.activeDocId = doc.id;
          emit('transcript.changed', { meetingId: d.meeting.id, versionId: doc.id }, { meetingId: d.meeting.id, revision: doc.revision });
        }
        const job = createJob(d.meeting.id, 'minutes', doc.model, prefs.mode, [
          { stage: 'analyzing', delay: 380, progress: 0.5 },
          {
            stage: 'committing',
            delay: 300,
            progress: 0.85,
            run: (j) => {
              ensureMinutesFor(d.meeting.id, j.id, template.id);
            },
          },
          { stage: 'complete', delay: 140, progress: 1 },
        ]);
        return { ok: true, data: clone(job) };
      }
      case 'minutes.cancel':
        return { ok: true, data: clone(cancelJob(String(p.jobId ?? ''), Number(p.attempt), ['minutes', 'minutes_multi'])) };
      case 'minutes.audit': {
        const { minutes } = findMinutes(p.summaryId ? String(p.summaryId) : undefined);
        return { ok: true, data: clone(minutes.findings) };
      }
      case 'minutes.owner': {
        const { d, minutes } = findMinutes(String(p.summaryId ?? ''));
        if (minutes.id !== d.activeMinutesId) fail('STALE_REVISION', '只能修改当前纪要，请先切换到该版本。');
        stale(expected, minutes.revision, '纪要已变化，请刷新后重试。');
        const changes: { taskId: string; operation: 'set' | 'restoreAuto'; speakerIds: string[] }[] = Array.isArray(p.changes) ? p.changes : [];
        if (changes.length === 0) fail('INVALID_REQUEST', '没有需要保存的修改。');
        const doc = findDocContext(minutes.versionId)?.doc ?? null;
        const validIds = new Set((doc?.speakers ?? []).map((s) => s.id));
        for (const change of changes) {
          const task = minutes.tasks.find((t) => t.id === change.taskId);
          if (!task) fail('NOT_FOUND', '这条待办已变化，请刷新后重试。');
          if (change.operation === 'set') {
            const ids = Array.isArray(change.speakerIds) ? Array.from(new Set(change.speakerIds.map(String))) : [];
            if (ids.some((id) => validIds.size > 0 && !validIds.has(id))) {
              fail('INVALID_REQUEST', '负责人已变化，请重新选择。');
            }
          } else if (change.operation !== 'restoreAuto') {
            fail('INVALID_REQUEST', '未知的负责人操作。');
          }
        }
        // 保留编辑前版本：旧 active 变为历史，新版本成为 active。
        const next = cloneMinutesAsNewActive(d, minutes);
        for (const change of changes) {
          const task = next.tasks.find((t) => t.id === change.taskId);
          if (!task) fail('NOT_FOUND', '这条待办已变化，请刷新后重试。');
          if (change.operation === 'restoreAuto') {
            task.ownerState = 'candidate';
            task.owners = [XU];
          } else {
            task.owners = Array.isArray(change.speakerIds) ? Array.from(new Set(change.speakerIds.map(String))) : [];
            task.ownerState = 'manual';
          }
        }
        emit(
          'minutes.changed',
          { meetingId: next.meetingId, summaryId: next.id, previousSummaryId: minutes.id },
          { meetingId: next.meetingId, revision: next.revision },
        );
        return { ok: true, data: clone(next) };
      }
      case 'minutes.edit': {
        const { d, minutes } = findMinutes(String(p.summaryId ?? ''));
        if (minutes.id !== d.activeMinutesId) fail('STALE_REVISION', '只能修改当前纪要，请先切换到该版本。');
        stale(expected, minutes.revision, '纪要已变化，请刷新后重试。');
        const next = cloneMinutesAsNewActive(d, minutes);
        const raw = String(p.manualText ?? '');
        if (raw.trim()) next.manualText = raw;
        else delete next.manualText;
        emit(
          'minutes.changed',
          { meetingId: next.meetingId, summaryId: next.id, previousSummaryId: minutes.id },
          { meetingId: next.meetingId, revision: next.revision },
        );
        return { ok: true, data: clone(next) };
      }
      case 'minutes.adopt': {
        const summaryId = String(p.summaryId ?? '');
        if (!summaryId) fail('INVALID_REQUEST', '缺少要采用的纪要版本。');
        const { d, minutes } = findMinutes(summaryId);
        if (minutes.id === d.activeMinutesId) fail('INVALID_REQUEST', '该版本已经是当前纪要。');
        if (jobs.some((j) => j.meetingId === d.meeting.id && (j.kind === 'minutes' || j.kind === 'post_meeting') && jobActive(j))) {
          fail('BUSY', '正在生成纪要，请稍后再采用。');
        }
        for (const item of d.minutes) {
          item.active = false;
          item.current = false;
          item.stale = false;
        }
        minutes.active = true;
        minutes.current = true;
        minutes.stale = false;
        d.activeMinutesId = minutes.id;
        emit('minutes.changed', { meetingId: minutes.meetingId, summaryId: minutes.id }, { meetingId: minutes.meetingId, revision: minutes.revision });
        return { ok: true, data: clone(minutes) };
      }
      case 'minutes.read': {
        const d = getData(String(p.meetingId ?? ''));
        if (p.summaryId) {
          const found = d.minutes.find((m) => m.id === p.summaryId);
          return { ok: true, data: found ? clone(found) : null };
        }
        const active = activeMinutes(d);
        return { ok: true, data: active ? clone(active) : null };
      }
      case 'minutes.history': {
        const d = getData(String(p.meetingId ?? ''));
        return { ok: true, data: clone([...d.minutes].sort((a, b) => b.revision - a.revision)) };
      }
      case 'minutes.multi':
        fail('UNSUPPORTED_COMMAND', '跨会总结请在支持本机 MCP 的客户端中使用。');
      case 'skill.list':
        return { ok: true, data: clone(templates) };
      case 'skill.save': {
        const rawName = String(p.name ?? '');
        const name = rawName.trim();
        const body = String(p.body ?? '');
        if (/\r|\n/.test(name) || !name || graphemeLength(name) > 60 || !body.trim() || utf8Bytes(body) > 18000) {
          fail('INVALID_REQUEST', '请输入 1–60 字的 Skill 名称和不超过 18 KB 的 Markdown 正文。');
        }
        if (p.templateId) {
          const existing = templates.find((t) => t.id === p.templateId);
          if (!existing) fail('NOT_FOUND', '找不到要编辑的 Skill。');
          stale(expected, existing.revision, '此 Skill 已在别处修改，请重新打开后再试。');
          const contentChanged = existing.name !== name || existing.body !== body;
          existing.name = name;
          existing.body = body;
          existing.revision += 1;
          if (existing.active && contentChanged) markAllMinutesStale();
          emit('skill.changed', { templateId: existing.id, revision: existing.revision }, { revision: existing.revision });
          return { ok: true, data: clone(existing) };
        }
        if (templates.length >= 34) fail('INVALID_REQUEST', '最多保存 34 个 Skill。');
        skillSerial += 1;
        const created: Template = { id: `skill-${skillSerial}`, name, body, revision: 1, active: false };
        templates.push(created);
        emit('skill.changed', { templateId: created.id, revision: created.revision }, { revision: created.revision });
        return { ok: true, data: clone(created) };
      }
      case 'skill.import': {
        if (!p.fileGrant) fail('INVALID_REQUEST', '没有选择要导入的 Skill 文件。');
        const draft: TemplateDraft = {
          name: '导入的 Skill',
          body: '# 导入的 Skill\n\n- 按议题整理已确认结论、行动项与待确认事项。\n- 为每条结论附上时间引用。',
        };
        return { ok: true, data: draft };
      }
      case 'skill.activate': {
        const target = templates.find((t) => t.id === p.templateId);
        if (!target) fail('NOT_FOUND', '找不到要编辑的 Skill。');
        stale(expected, target.revision, '此 Skill 已在别处修改，请重新打开后再试。');
        const switched = prefs.activeSkillId !== target.id;
        for (const item of templates) item.active = item.id === target.id;
        prefs.activeSkillId = target.id;
        prefs.revision += 1;
        if (switched) markAllMinutesStale();
        emit('skill.changed', { templateId: target.id, active: true }, { revision: target.revision });
        emit('settings.changed', { revision: prefs.revision }, { revision: prefs.revision });
        return { ok: true, data: clone(target) };
      }
      case 'skill.remove': {
        const target = templates.find((t) => t.id === p.templateId);
        if (!target) fail('NOT_FOUND', '找不到要编辑的 Skill。');
        if (!p.confirm) fail('INVALID_REQUEST', '请确认删除 Skill。');
        if (target.active) fail('INVALID_REQUEST', '请先把其他 Skill 设为当前，再删除此项。');
        if (templates.length <= 1) fail('INVALID_REQUEST', '至少保留一个 Skill。');
        const index = templates.findIndex((t) => t.id === target.id);
        templates.splice(index, 1);
        emit('skill.changed', { templateId: target.id, removed: true }, {});
        return { ok: true, data: ack() };
      }
      case 'archive.folder': {
        if (!p.folderGrant) fail('INVALID_REQUEST', '没有选择归档文件夹。');
        const folder = 'D:\\Obsidian\\声迹会议';
        prefs.archiveDir = folder;
        prefs.revision += 1;
        emit('settings.changed', { revision: prefs.revision }, { revision: prefs.revision });
        let archive: Archive = { directory: folder, status: 'configured' };
        if (p.syncMeetingId) {
          const d = getData(String(p.syncMeetingId));
          const doc = activeDoc(d);
          if (!doc) fail('SOURCE_UNAVAILABLE', '没有可同步的逐字稿。');
          archive = {
            directory: folder,
            path: `${folder}\\${safeFileName(d.meeting.title)}.md`,
            status: 'synced',
          };
        }
        emit('archive.changed', clone(archive), { meetingId: p.syncMeetingId ? String(p.syncMeetingId) : undefined });
        return { ok: true, data: clone(archive) };
      }
      case 'archive.sync': {
        const d = getData(String(p.meetingId ?? ''));
        const doc = findDocByVersion(d.meeting.id, p.versionId);
        if (!doc) fail('NOT_FOUND', '找不到要归档的逐字稿。');
        if (!prefs.archiveDir) fail('INVALID_REQUEST', '请先选择归档文件夹。');
        const path = `${prefs.archiveDir}\\${safeFileName(d.meeting.title)}.md`;
        if (FAIL === 'archive') fail('ARCHIVE_CONFLICT', '归档笔记的自动更新区域已被手动修改，原文件已保留。');
        if (ARCHIVE_CONFLICT) {
          const conflict: Archive = {
            directory: prefs.archiveDir,
            path,
            status: 'conflict',
            reason: '归档笔记刚刚被修改，原文件已保留。请重新同步。',
          };
          emit('archive.changed', clone(conflict), { meetingId: d.meeting.id });
          return { ok: true, data: clone(conflict) };
        }
        const archive: Archive = { directory: prefs.archiveDir, path, status: 'synced' };
        emit('archive.changed', clone(archive), { meetingId: d.meeting.id });
        return { ok: true, data: clone(archive) };
      }
      case 'settings.read':
        return { ok: true, data: clone(prefs) };
      case 'settings.update': {
        stale(expected, prefs.revision, '设置已变化，请刷新后重试。');
        const mode = p.mode as Mode;
        if (!['manual', 'transcript', 'transcriptAndSummary'].includes(mode)) fail('INVALID_REQUEST', '未知的录完后模式。');
        prefs.mode = mode;
        prefs.revision += 1;
        emit('settings.changed', { revision: prefs.revision }, { revision: prefs.revision });
        return { ok: true, data: clone(prefs) };
      }
      case 'settings.hotkey': {
        stale(expected, prefs.revision, '设置已变化，请刷新后重试。');
        const action = p.action as 'record' | 'capture' | 'note' | 'mark';
        if (!['record', 'capture', 'note', 'mark'].includes(action)) fail('INVALID_REQUEST', '未知的快捷键动作。');
        const normalized = normalizeCombo(String(p.combo ?? ''));
        if (!normalized || !isValidRecordingCombo(normalized)) {
          fail('INVALID_REQUEST', '请输入有效的录音快捷键');
        }
        if (action === 'record' && normalized === 'Ctrl+Shift+E') {
          fail('HOTKEY_CONFLICT', `${normalized} 无法注册，可能已被系统或其他应用占用。请换一个组合键。`);
        }
        prefs.hotkeys[action] = normalized;
        delete prefs.hotkeyIssue;
        prefs.revision += 1;
        emit('settings.changed', { revision: prefs.revision }, { revision: prefs.revision });
        return { ok: true, data: clone(prefs) };
      }
      case 'settings.models': {
        stale(expected, prefs.revision, '设置已变化，请刷新后重试。');
        const model = p.model as Model;
        if (!['senseVoice', 'fireRed', 'qwen'].includes(model)) fail('INVALID_REQUEST', '未知的转写模型。');
        if (model === 'qwen') {
          if (!transcriptionBaseUrl || !transcriptionHasKey) {
            fail('AUTH_FAILED', '请在「转写与纪要」填写百炼工作空间专属 HTTPS 地址与 API Key，或切回本机转写。');
          }
          validateConsent(p.consentId ? String(p.consentId) : undefined, 'transcription', ['qwen'], 'Qwen 云端转写');
        }
        if (model === 'fireRed' && assets.find((a) => a.id === 'fireRed')?.state !== 'installed') {
          fail('MODEL_MISSING', '请先下载 FireRedASR2，或选择内置的 SenseVoice。');
        }
        prefs.model = model;
        prefs.revision += 1;
        emit('settings.changed', { revision: prefs.revision }, { revision: prefs.revision });
        return { ok: true, data: clone(prefs) };
      }
      case 'settings.permissions': {
        const cap = normalizeCapability(String(p.capability ?? ''));
        const action = p.action as 'test' | 'open' | 'check';
        if (action === 'test') {
          if (cap !== 'screenshot') return { ok: true, data: currentCheck(cap) };
          await sleep(480);
          if (FAIL === 'screenshot') {
            permissions.screenshot = 'error';
            screenshotError = '无法捕获目标显示器。';
            return { ok: true, data: { kind: 'screenshot', state: 'error', message: '整屏截图失败：无法捕获目标显示器。' } satisfies Check };
          }
          permissions.screenshot = 'ready';
          screenshotError = '';
          return { ok: true, data: { kind: 'screenshot', state: 'ready', message: '整屏截图成功，测试图片未保存。' } satisfies Check };
        }
        if (action === 'open') {
          if (cap === 'microphone') {
            permissions.microphone = 'ready';
            return { ok: true, data: currentCheck('microphone') };
          }
          return { ok: true, data: currentCheck(cap) };
        }
        return { ok: true, data: currentCheck(cap) };
      }
      case 'provider.save': {
        stale(expected, prefs.revision, '设置已变化，请刷新后重试。');
        const config = (p.config ?? {}) as Provider;
        const keyAction = p.keyAction as 'retain' | 'replace' | 'clear';
        const secret = String(p.secret ?? '');
        const purpose = p.purpose === 'transcription' ? 'transcription' : 'summary';
        if (purpose === 'transcription') {
          if (keyAction === 'clear') {
            transcriptionHasKey = false;
            prefs.transcription = {
              preset: 'qwen',
              baseUrl: transcriptionsBaseUrlOrEmpty(),
              model: prefs.transcription?.model ?? 'qwen-audio-3.1-asr-flash-filetrans',
              hasKey: false,
            };
            if (prefs.model === 'qwen') prefs.model = 'senseVoice';
            prefs.revision += 1;
            emit('settings.changed', { revision: prefs.revision }, { revision: prefs.revision });
            return { ok: true, data: clone(prefs) };
          }
          const baseUrl = String(config.baseUrl ?? '').trim();
          if (!baseUrl || (keyAction === 'replace' && !secret.trim())) {
            fail('INVALID_REQUEST', '请先填写工作空间地址和 API Key。');
          }
          if (!/^https:\/\/[a-z0-9-]+\.(cn-beijing|ap-southeast-1)\.maas\.aliyuncs\.com\/?$/i.test(baseUrl)) {
            fail('INVALID_REQUEST', '百炼工作空间地址无效。');
          }
          if (keyAction === 'retain') {
            if (baseUrl !== transcriptionBaseUrl) fail('INVALID_REQUEST', '工作空间地址已变更，请重新填写 API Key。');
            if (!transcriptionHasKey) fail('INVALID_REQUEST', '请先填写工作空间地址和 API Key。');
          }
          transcriptionBaseUrl = baseUrl;
          transcriptionHasKey = keyAction === 'replace' ? true : transcriptionHasKey;
          prefs.transcription = {
            preset: 'qwen',
            baseUrl,
            model: String(config.model ?? '').trim() || 'qwen-audio-3.1-asr-flash-filetrans',
            hasKey: transcriptionHasKey,
          };
          prefs.revision += 1;
          emit('settings.changed', { revision: prefs.revision }, { revision: prefs.revision });
          return { ok: true, data: clone(prefs) };
        }
        const preset = config.preset;
        if (!['local', 'bailianFlash', 'bailianPlus', 'deepSeekFlash', 'deepSeekPro', 'other'].includes(preset)) {
          fail('INVALID_REQUEST', '未知的纪要模型来源。');
        }
        const model = String(config.model ?? '').trim();
        let baseUrl = String(config.baseUrl ?? '').trim();
        if (preset !== 'local') {
          if (!model) fail('INVALID_REQUEST', '请填写模型名称。');
          const validUrl = /^https:\/\//i.test(baseUrl) || /^http:\/\/(localhost|127\.0\.0\.1)(:\d+)?(\/|$)/i.test(baseUrl);
          if (!validUrl) fail('INVALID_REQUEST', '请填写有效的 HTTPS API 地址，或本机 HTTP 地址。');
          if (keyAction === 'replace' && !secret.trim()) fail('INVALID_REQUEST', '请先填写该 API 地址的 Key。');
          if (keyAction === 'retain' && !summaryHasKey) fail('INVALID_REQUEST', '请先填写该 API 地址的 Key。');
          if (keyAction === 'retain' && summaryKeyHost !== summaryTarget({ ...config, preset })) {
            fail('INVALID_REQUEST', '接口地址已变更，请重新填写 API Key。');
          }
        }
        if (keyAction === 'replace') {
          summaryKeyHost = summaryTarget({ ...config, preset });
          summaryHasKey = true;
        } else if (keyAction === 'clear') {
          summaryKeyHost = null;
          summaryHasKey = false;
        }
        const sendsImages = preset === 'deepSeekPro' ? false : Boolean(config.sendsImages);
        const previousSummary = JSON.stringify(prefs.summary);
        prefs.summary = { preset, baseUrl, model: model || 'Qwen3-VL', sendsImages };
        prefs.hasKey = summaryHasKey;
        prefs.revision += 1;
        if (JSON.stringify(prefs.summary) !== previousSummary) markAllMinutesStale();
        emit('settings.changed', { revision: prefs.revision }, { revision: prefs.revision });
        return { ok: true, data: clone(prefs) };
      }
      case 'assets.scan':
        return { ok: true, data: clone(assets) };
      case 'assets.install': {
        const assetId = String(p.assetId ?? '');
        const action = p.action as 'download' | 'cancel' | 'retry';
        const asset = assets.find((a) => a.id === assetId);
        if (!asset) fail('NOT_FOUND', '找不到这个模型。');
        if (action === 'cancel') {
          clearAssetTimer(assetId);
          if (asset.state === 'downloading' || asset.state === 'verifying') {
            updateAsset(assetId, { state: 'cancelled', reason: undefined });
          }
          return { ok: true, data: clone(assets.find((a) => a.id === assetId)!) };
        }
        if (action === 'download' || action === 'retry') {
          return { ok: true, data: startAssetDownload(assetId) };
        }
        fail('INVALID_REQUEST', '未知的模型安装操作。');
      }
      case 'mcp.config': {
        const mode = p.mode === 'write' ? 'write' : p.mode === 'glossary' ? 'glossary' : 'readonly';
        const config = {
          mcpServers: {
            shengji: {
              command: 'C:\\Program Files\\Shengji\\shengji.exe',
              args: ['mcp', '--mode', mode],
            },
          },
        };
        return { ok: true, data: JSON.stringify(config, null, 2) };
      }
      case 'migration.run': {
        const grant = String(p.folderGrant ?? '');
        if (!grant) fail('INVALID_REQUEST', '没有选择要导入的 Mac 副本目录。');
        const options = migrationOptionsFromPayload(p);
        if (migrationFailOnce > 0) {
          migrationFailOnce -= 1;
          fail('IO_ERROR', '无法读取 Mac 导出文件夹，请检查文件夹是否完整。');
        }
        if (p.preview === true) {
          const lists = migrationLists();
          migrationSerial += 1;
          const token = `migration-${migrationSerial}`;
          migrationPreviews.set(token, {
            grant,
            createdAt: Date.now(),
            options: {
              includeGlossary: options.includeGlossary,
              includeInbox: options.includeInbox,
              includeVoiceprints: options.includeVoiceprints,
            },
          });
          return {
            ok: true,
            data: { token, ...lists, library: buildMigrationLibrary(options, 'preview') } satisfies Migration,
          };
        }
        const token = p.token ? String(p.token) : '';
        if (!token) {
          migrationSerial += 1;
          return { ok: true, data: performMigrationImport(`migration-direct-${migrationSerial}`, options) };
        }
        const record = migrationPreviews.get(token);
        if (!record) fail('NOT_FOUND', '找不到预检令牌，可能已过期或已确认导入，请重新预检。');
        if (record.grant !== grant) fail('WRONG_SCOPE', '预检令牌对应的源目录与本次确认的目录不一致。');
        if (Date.now() - record.createdAt > 30 * 60 * 1000) {
          fail('STALE_REVISION', '预检已超过 30 分钟，请重新预检后再确认导入。');
        }
        if (
          record.options.includeGlossary !== options.includeGlossary ||
          record.options.includeInbox !== options.includeInbox ||
          record.options.includeVoiceprints !== options.includeVoiceprints
        ) {
          fail('STALE_REVISION', '库级导入选项（术语库/Inbox/声纹）与预检不一致，请重新预检后再确认。');
        }
        if (options.includeVoiceprints && !options.voiceConsent) {
          fail('NO_CONSENT', '导入 Mac 声纹需要用户明确勾选并同意；请确认同意后重新提交。');
        }
        if (migrationStaleOnce > 0) {
          migrationStaleOnce -= 1;
          migrationPreviews.delete(token);
          fail('STALE_REVISION', '源目录内容在预检后发生变化，请重新预检后再确认导入。');
        }
        migrationPreviews.delete(token);
        return { ok: true, data: performMigrationImport(token, options) };
      }
      case 'diagnostics.export': {
        if (!p.folderGrant) fail('INVALID_REQUEST', '没有选择诊断导出目录。');
        if (diagnosticsFailOnce > 0) {
          diagnosticsFailOnce -= 1;
          fail('IO_ERROR', '无法写入诊断包，请检查目标文件夹是否可写。');
        }
        return { ok: true, data: ack() };
      }
      case 'vision.analyze': {
        const d = getData(String(p.meetingId ?? ''));
        findEntryIn(d, String(p.entryId ?? ''));
        const job = createJob(d.meeting.id, 'vision', prefs.model, prefs.mode, [
          { stage: 'analyzing', delay: 320, progress: 0.5 },
          { stage: 'committing', delay: 200, progress: 0.85 },
          { stage: 'complete', delay: 120, progress: 1 },
        ]);
        return { ok: true, data: clone(job) };
      }
      default:
        fail('UNSUPPORTED_COMMAND', '当前后端版本不支持这项操作，请更新声迹后重试。');
    }
  } catch (error) {
    if (error instanceof FixtureFailure) {
      return { ok: false, error: clone(error.fault) };
    }
    return {
      ok: false,
      error: toFault({
        code: 'FIXTURE_ERROR',
        message: '操作未完成，请重试。',
        retryable: true,
        retained: [],
      }),
    };
  }
}

function transcriptionsBaseUrlOrEmpty(): string {
  return transcriptionBaseUrl;
}
