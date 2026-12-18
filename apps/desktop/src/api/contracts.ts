// 声迹 Windows v1 IPC 类型。
// 来源：Shengji-Windows/06-backend/contracts.ts（逐字段对齐，勿改字段名）。
// 领域时间均为整数毫秒，日期为 ISO 8601 UTC。注入层把 JS camelCase 映射为 Rust serde。
export type ID = string;
export type Ms = number;
export type Track = 'microphone' | 'meeting';
export type Model = 'senseVoice' | 'fireRed' | 'qwen';
export type Mode = 'manual' | 'transcript' | 'transcriptAndSummary';
export type HotAction = 'record' | 'capture' | 'note' | 'mark';
export type Route = { name: 'home' | 'live' | 'transcript' | 'summary' | 'settings' | 'library' | 'guide'; meetingId?: ID; tab?: string };
export type Page<T> = { items: T[]; total: number; nextOffset: number | null };
export type Ack = { accepted: boolean };
export type Check = { kind: string; state: 'ready' | 'waiting' | 'blocked' | 'error'; message: string; action?: string };
export type Stream = { track: Track; state: 'waiting' | 'connecting' | 'live' | 'silent' | 'reconnecting' | 'failed'; peak: number; frames: number; lastFrameMs: Ms };
export type Incident = { id: ID; track: Track; startMs: Ms; endMs?: Ms; reason: string };
export type Session = { id: ID; meetingId: ID; phase: 'starting' | 'recording' | 'saving' | 'recovering'; timeMs: Ms; streams: Stream[]; issues: Incident[] };
export type Meeting = {
  id: ID;
  title: string;
  manualTitle: boolean;
  source: 'room' | 'feishu' | 'imported' | 'tencent';
  startedAt: string;
  durationMs: Ms;
  status: 'active' | 'complete' | 'interrupted' | 'saving' | 'trashed';
  tracks: Track[];
  revision: number;
};
export type Anchor = { meetingId: ID; sessionId?: ID; positionMs: Ms; token?: ID };
export type Entry = { id: ID; meetingId: ID; timeMs: Ms; kind: 'screenshot' | 'note' | 'highlight'; text?: string; attachmentId?: ID; revision: number };
export type ImageGrant = { url: string; expiresAt: string; sha256: string };
export type Undo = { token: ID; expiresAt: string };
export type JobStage =
  | 'queued'
  | 'transcribing'
  | 'localSpeakers'
  | 'normalizing'
  | 'naming'
  | 'analyzing'
  | 'committing'
  | 'cancelling'
  | 'complete'
  | 'failed'
  | 'cancelled';
export type Job = { id: ID; meetingId: ID; kind: string; stage: JobStage; attempt: number; model: Model; mode: Mode; progress?: number; error?: Fault; canCancel: boolean };
export type Speaker = { id: ID; name: string; confirmed: boolean; match?: 'candidate' | 'automatic' | 'rejected' | 'manual'; profileId?: ID };
/** Mac 74 EchoExcerpt. `start`/`end` are UTF-16 code units into `raw`; `original` is the microphone row's index. */
export type EchoExcerpt = { original: number; start: number; end: number; sourceTimeMs: number };
/** Mac 74 TrackReview: a candidate pair for the dual-track review queue. */
export type TrackReview = { id: number; remote: number; delay: number; keepMic: boolean };
export type Segment = {
  id: ID;
  ordinal: number;
  track: Track;
  startMs: Ms;
  endMs: Ms;
  raw: string;
  display: string;
  speakerId: ID | null;
  manualText?: string;
  speakerOverride: boolean;
  hiddenEcho: boolean;
  possibleEcho: boolean;
  restored: boolean;
  needsReview: boolean;
  echoExcerpt?: EchoExcerpt;
  pairedIndex?: number;
  sharedEdge?: boolean;
  echoReviewed?: boolean;
};
export type Doc = { id: ID; meetingId: ID; model: Model; revision: number; segmentCount: number; speakers: Speaker[]; createdAt: string };
export type Preview = { token: ID; count: number; segmentCount: number; preview: { id: ID; before: string; after: string }[] };
export type Player = { id: ID; meetingId: ID; track: Track; positionMs: Ms; playing: boolean; durationMs: Ms; tourIndex?: number };
export type Profile = { id: ID; name: string; verified: boolean; sampleCount: number; modelVersion: string };
export type Enrollment = { active: boolean; elapsedMs: Ms; error?: Fault };
export type Term = {
  id?: ID;
  category: string;
  standard: string;
  variants: string[];
  aliases: string[];
  confirmedAliases: string[];
  policy: 'review' | 'automatic' | 'conservative';
  note: string;
};
export type Batch = { id: ID; count: number; conflicts: string[]; entries: Term[] };
export type Catalog = { categories: string[]; terms: Term[]; pending: Batch[]; revision: number };
export type Citation = {
  meetingId: ID;
  versionId: ID;
  targetId: ID;
  kind: 'T' | 'I' | 'N' | 'H';
  ordinal: number;
  timeMs: Ms;
  track?: Track;
  quote: string;
  status: 'valid' | 'stale' | 'unknown';
};
export type Assignment = { taskId: ID; operation: 'set' | 'restoreAuto'; speakerIds: ID[] };
export type Task = {
  id: ID;
  text: string;
  ownerState: 'explicit' | 'candidate' | 'unknown' | 'manual';
  owners: string[];
  dueText: string | null;
  dueDate?: string;
  evidence: Citation[];
  checked: boolean;
};
export type Finding = { id: ID; reason: string; resolved: boolean; evidence: Citation[] };
export type Minutes = {
  id: ID;
  versionId: ID;
  meetingId: ID;
  markdown: string;
  tasks: Task[];
  references: Citation[];
  findings: Finding[];
  current: boolean;
  /** 真实 active 行为 true；候选与历史版本为 false。旧响应可无。 */
  active?: boolean;
  /** 仅当前 active 且来源变化时为 true；历史/候选为 false。旧响应可无。 */
  stale?: boolean;
  revision: number;
  manualText?: string;
};
export type Detail = { meeting: Meeting; incidents: Incident[]; timeline: Entry[]; activeDoc: Doc | null; minutes: Minutes | null; jobs: Job[] };
export type TemplateDraft = { name: string; body: string };
export type Template = TemplateDraft & { id: ID; revision: number; active: boolean };
export type Archive = { directory: string; path?: string; status: 'configured' | 'pending' | 'synced' | 'conflict' | 'failed'; reason?: string };
export type Provider = { preset: 'local' | 'bailianFlash' | 'bailianPlus' | 'deepSeekFlash' | 'deepSeekPro' | 'other'; baseUrl: string; model: string; sendsImages: boolean };
export type Asset = { id: ID; state: 'missing' | 'downloading' | 'verifying' | 'installed' | 'failed' | 'cancelled'; bytes: number; total: number; reason?: string };
export type Preferences = {
  mode: Mode;
  model: Model;
  summary: Provider;
  hotkeys: Record<HotAction, string>;
  activeSkillId: ID;
  archiveDir?: string;
  hasKey: boolean;
  revision: number;
};
export type AppSnapshot = {
  seq: number;
  preferences: Preferences;
  guide: boolean;
  session: Session | null;
  player: Player | null;
  jobs: Job[];
  assets: Asset[];
};
export type Hit = { meetingId: ID; versionId: ID; segmentId: ID; snippet: string };
export type MigrationOptions = {
  includeGlossary: boolean;
  includeInbox: boolean;
  includeVoiceprints: boolean;
  voiceConsent: boolean;
};

export type MigrationIssue = {
  code: string;
  severity: string;
  path?: string | null;
  message: string;
};

export type MigrationGlossarySummary = {
  present: boolean;
  included: boolean;
  includeInbox: boolean;
  imported: boolean;
  categories: number;
  entries: number;
  inbox: number;
  importable: number;
  created: number;
  updated: number;
  skipped: number;
  importableCategories: number;
  createdCategories: number;
  skippedCategories: number;
  importableBatches: number;
  createdBatches: number;
  skippedBatches: number;
  conflicts: string[];
  confirmedStandard: { id: ID; standard: string; confirmedStandard: boolean }[];
};

export type MigrationOwnerProfile = {
  id: ID;
  name: string;
  note?: string;
};

export type MigrationDroppedSample = {
  profileId: ID;
  profileName: string;
  meetingID: ID;
  track: Track;
  startFrame: number;
  endFrame: number;
  reason: string;
  message: string;
};

export type MigrationVoiceprintsSummary = {
  present: boolean;
  included: boolean;
  imported: boolean;
  compatible: boolean | null;
  profiles: number;
  samples: number;
  importableProfiles: number;
  importableSamples: number;
  createdProfiles: number;
  createdSamples: number;
  skippedProfiles: number;
  skippedSamples: number;
  verifiedProfiles: number;
  consents: number;
  consentRequired: boolean;
  consentSatisfied: boolean;
  modelVersion?: string | null;
  vectorDimension?: number | null;
  sourceVectorDimensions: number[];
  ownerProfiles: MigrationOwnerProfile[];
  droppedSamples: MigrationDroppedSample[];
  conflicts: string[];
};

export type MigrationSkillPlan = {
  id: ID;
  name: string;
  action: 'import' | 'skip_builtin' | string;
};

export type MigrationCreatedSkill = {
  id: ID;
  name: string;
  origin?: string;
  active?: boolean;
};

export type MigrationSummarySettings = {
  present: boolean;
  customSkills?: number;
  active?: ID | null;
  hasConnection?: boolean;
  imported?: boolean;
  plannedSkills?: MigrationSkillPlan[];
  createdSkills?: MigrationCreatedSkill[];
  reason?: string;
};

export type MigrationLibrary = {
  glossary: MigrationGlossarySummary;
  voiceprints: MigrationVoiceprintsSummary;
  summarySettings: MigrationSummarySettings;
  issues: MigrationIssue[];
  options: MigrationOptions;
};

export type Migration = {
  token: ID;
  created: ID[];
  skipped: ID[];
  conflicts: string[];
  /** 库级导入摘要；旧响应可无。 */
  library?: MigrationLibrary;
};
export type Fault = { code: string; message: string; retryable: boolean; retained: string[]; action?: string; traceId: ID };
export type Result<T> = { ok: true; data: T; revision?: number } | { ok: false; error: Fault };
export type EventEnvelope<T> = { seq: number; type: string; at: string; meetingId?: ID; jobId?: ID; attempt?: number; revision?: number; payload: T };

export type Ports = {
  'app.bootstrap': { input: Record<string, never>; output: AppSnapshot };
  'app.activate': { input: { target: Route }; output: Ack };
  'app.exit': { input: { intent: 'cancel' | 'save' | 'quit' }; output: Ack };
  'meeting.list': { input: { query: string; offset: number; limit: number }; output: Page<Meeting> };
  'meeting.open': { input: { meetingId: ID; model?: Model }; output: Detail };
  'meeting.import': { input: { fileGrant: ID; mode: Mode }; output: Job };
  'meeting.rename': { input: { meetingId: ID; title: string }; output: Meeting };
  'meeting.title': { input: { meetingId: ID; allowOverwrite: boolean }; output: Job };
  'meeting.trash': { input: { meetingId: ID; confirm: boolean }; output: Ack };
  'clipboard.copy': { input: { kind: 'title' | 'raw' | 'corrected' | 'minutes' | 'note'; meetingId: ID; targetId?: ID }; output: Ack };
  'shell.reveal': { input: { kind: 'library' | 'meeting' | 'entry' | 'archive' | 'image'; meetingId?: ID; entryId?: ID }; output: Ack };
  'record.preflight': { input: Record<string, never>; output: Check[] };
  'record.test': { input: Record<string, never>; output: Check[] };
  'record.start': { input: { title?: string }; output: Session };
  'record.watch': { input: { sessionId: ID }; output: Session };
  'record.reconnect': { input: { sessionId: ID; track: Track }; output: Ack };
  'record.status': { input: Record<string, never>; output: Session | null };
  'record.stop': { input: { sessionId: ID }; output: Meeting };
  'record.recover': { input: Record<string, never>; output: Meeting[] };
  'hud.show': { input: { sessionId: ID }; output: Ack };
  'hud.move': { input: { displayId: string; xDip: number; yDip: number }; output: Ack };
'hud.expand': { input: { expanded: boolean; focusNote: boolean }; output: Ack };
'hud.close': { input: Record<string, never>; output: Ack };
  'timeline.capture': { input: { sessionId: ID; anchor: Anchor; displayId: string }; output: Entry };
  'timeline.note': { input: { meetingId: ID; anchor: Anchor; text: string }; output: Entry };
  'timeline.mark': { input: { sessionId: ID; anchor: Anchor }; output: Entry };
  'timeline.edit': { input: { meetingId: ID; entryId: ID; text: string }; output: Entry };
  'timeline.remove': { input: { meetingId: ID; entryId: ID }; output: Undo };
  'timeline.undo': { input: { meetingId: ID; token: ID }; output: Entry };
  'jobs.get': { input: { meetingId?: ID }; output: Job[] };
  'jobs.enqueue': { input: { meetingId: ID; model: Model; mode: Mode; refresh: boolean; consentId?: ID }; output: Job };
  'jobs.retry': { input: { jobId: ID; consentId?: ID }; output: Job };
  'jobs.cancel': { input: { jobId: ID; attempt: number }; output: Job };
  'transcript.select': { input: { meetingId: ID; model: Model; versionId?: ID }; output: Doc | null };
  'transcript.restore': { input: { meetingId: ID; versionId: ID; confirm: boolean }; output: Doc };
  'transcript.dedupe': { input: { meetingId: ID; versionId: ID }; output: Job };
  'transcript.echo': { input: { meetingId: ID; versionId: ID; segmentId: ID; restore: boolean }; output: Doc };
  'transcript.echoPairs': { input: { meetingId: ID; versionId: ID }; output: TrackReview[] };
  'transcript.echoResolve': {
    input: { meetingId: ID; versionId: ID; id: number; remote: number; fold: boolean; keepMic: boolean };
    output: Doc;
  };
  'text.preview': { input: { versionId: ID; search: string; replacement: string; caseSensitive: boolean; wholeWords: boolean; segmentId?: ID }; output: Preview };
  'text.apply': { input: { versionId: ID; token: ID; confirm: boolean }; output: Doc };
  'text.undo': { input: { versionId: ID; editId: ID }; output: Doc };
  'text.proof': { input: { versionId: ID }; output: Job };
  'text.review': { input: { versionId: ID; segmentId: ID; reviewId: ID; choice: 'accept' | 'reject' | 'manual'; text?: string }; output: Doc };
  'play.start': { input: { meetingId: ID; track: Track; positionMs: Ms; stopMs?: Ms }; output: Player };
  'play.toggle': { input: { playerId: ID; playing: boolean }; output: Player };
  'play.track': { input: { playerId: ID; track: Track }; output: Player };
  'play.seek': { input: { playerId: ID; positionMs: Ms }; output: Player };
  'play.tour': { input: { meetingId: ID; entryIds: ID[]; action: 'start' | 'next' | 'previous' | 'stop' }; output: Player };
  'speaker.save': { input: { versionId: ID; speakerId?: ID; name: string }; output: Doc };
  'speaker.assign': { input: { versionId: ID; segmentIds: ID[]; speakerId: ID | null }; output: Doc };
  'speaker.merge': { input: { versionId: ID; from: ID; to: ID; confirm: boolean }; output: Doc };
  'speaker.remove': { input: { versionId: ID; speakerId: ID }; output: Doc };
  'speaker.reidentify': { input: { meetingId: ID; versionId: ID }; output: Job };
  'voice.bind': { input: { versionId: ID; segmentIds: ID[]; profileId: ID; consentId: ID }; output: Doc };
  'voice.review': { input: { versionId: ID; speakerId: ID; profileId: ID; accept: boolean }; output: Doc };
  'voice.learn': { input: { versionId: ID; speakerId: ID; consentId: ID }; output: Profile };
  'voice.enroll': { input: { action: 'start' | 'cancel' | 'status'; name?: string; consentId?: ID }; output: Enrollment };
  'voice.forget': { input: { profileId: ID; confirm: boolean }; output: Ack };
  'glossary.category': { input: { action: 'add' | 'remove'; name: string; confirm?: boolean }; output: Catalog };
  'glossary.save': { input: { action: 'save' | 'remove'; item: Term; confirm?: boolean }; output: Catalog };
  'glossary.stage': { input: { fileGrant: ID }; output: Batch };
  'glossary.review': { input: { batchId: ID; apply: boolean }; output: Catalog };
  'glossary.learn': { input: { termId: ID; alias: string; confirmed: boolean }; output: Catalog };
  'minutes.generate': { input: { meetingId: ID; versionId: ID; templateId: ID; consentId?: ID }; output: Job };
  'minutes.cancel': { input: { jobId: ID; attempt: number }; output: Job };
  'minutes.audit': { input: { summaryId: ID }; output: Finding[] };
  'minutes.owner': { input: { summaryId: ID; changes: Assignment[] }; output: Minutes };
  'minutes.multi': { input: { meetingIds: ID[]; question: string; consentId?: ID }; output: Job };
  'vision.analyze': { input: { meetingId: ID; entryId: ID; sendOriginal: boolean; consentId?: ID }; output: Job };
  'skill.list': { input: Record<string, never>; output: Template[] };
  'skill.save': { input: { templateId?: ID; name: string; body: string }; output: Template };
  'skill.import': { input: { fileGrant: ID }; output: TemplateDraft };
  'skill.activate': { input: { templateId: ID }; output: Template };
  'skill.remove': { input: { templateId: ID; confirm: boolean }; output: Ack };
  'archive.folder': { input: { folderGrant: ID; syncMeetingId?: ID }; output: Archive };
  'archive.sync': { input: { meetingId: ID; versionId: ID }; output: Archive };
  'settings.update': { input: { mode: Mode }; output: Preferences };
  'settings.hotkey': { input: { action: HotAction; combo: string }; output: Preferences };
  'settings.models': { input: { model: Model; consentId?: ID }; output: Preferences };
  'settings.permissions': { input: { capability: string; action: 'test' | 'open' | 'check' }; output: Check };
  'provider.save': { input: { config: Provider; keyAction: 'retain' | 'replace' | 'clear'; secret?: string; consentId?: ID }; output: Preferences };
  'assets.install': { input: { assetId: ID; action: 'download' | 'cancel' | 'retry' }; output: Asset };
  'assets.scan': { input: Record<string, never>; output: Asset[] };
  'mcp.config': { input: { mode: 'readonly' | 'write' | 'glossary' }; output: string };
  'migration.run': {
    input: {
      folderGrant: ID;
      preview: boolean;
      token?: ID;
      includeGlossary?: boolean;
      includeInbox?: boolean;
      includeVoiceprints?: boolean;
      voiceConsent?: boolean;
    };
    output: Migration;
  };
  'diagnostics.export': { input: { folderGrant: ID }; output: Ack };
  'dialog.pick': { input: { purpose: 'audio' | 'archive' | 'glossary' | 'skill' | 'migration' | 'diagnostics' }; output: ID | null };
  'consent.issue': { input: { purpose: string; target: string; scope: string }; output: ID | null };
  'record.anchor': { input: { sessionId: ID }; output: Anchor };
  'timeline.list': { input: { meetingId: ID }; output: Entry[] };
  'voice.list': { input: Record<string, never>; output: Profile[] };
  'glossary.list': { input: Record<string, never>; output: Catalog };
  'minutes.read': { input: { meetingId: ID; summaryId?: ID }; output: Minutes | null };
  'text.range': { input: { versionId: ID; offset: number; limit: number }; output: Page<Segment> };
  'play.status': { input: Record<string, never>; output: Player | null };
  'app.sync': { input: { afterSeq: number }; output: AppSnapshot };
  'meeting.searchText': { input: { query: string; offset: number; limit: number }; output: Page<Hit> };
  'transcript.history': { input: { meetingId: ID; model: Model }; output: Doc[] };
  'minutes.history': { input: { meetingId: ID }; output: Minutes[] };
  'minutes.edit': { input: { summaryId: ID; manualText: string }; output: Minutes };
  'minutes.adopt': { input: { summaryId: ID }; output: Minutes };
  'timeline.image': { input: { meetingId: ID; entryId: ID; size: 'thumb' | 'full' }; output: ImageGrant };
  'settings.read': { input: Record<string, never>; output: Preferences };
};
