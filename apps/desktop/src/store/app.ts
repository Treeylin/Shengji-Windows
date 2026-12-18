import { create } from 'zustand';
import { faultMessage } from '@/lib/fault';
import type {
  Anchor,
  AppSnapshot,
  Archive,
  Asset,
  Catalog,
  Detail,
  Doc,
  Entry,
  EventEnvelope,
  Fault,
  Job,
  Meeting,
  Model,
  Player,
  Preferences,
  Route,
  Segment,
  Session,
  Template,
  Track,
} from '@/api/contracts';
import {
  IS_FIXTURE,
  getQuery,
  invokeExtension,
  invokePort,
  subscribeEvents,
} from '@/api/bridge';
import type {
  ExtendedPreferences,
  MinutesExt,
  ProfileExt,
  WindowKind,
} from '@/api/extensions';
import { toFault } from '@/api/extensions';
import { lastPathSegment } from '@/lib/format';
import { pickPreflight, type PreflightView } from '@/lib/preflight';

export type MainRoute =
  | { name: 'home' }
  | { name: 'live'; meetingId?: string }
  | { name: 'transcript'; meetingId: string }
  | { name: 'summary'; meetingId: string };

export interface ToastState {
  id: number;
  text: string;
  kind: 'success' | 'error' | 'info' | 'undo';
  undoLabel?: string;
  onUndo?: () => void | Promise<void>;
}

export interface ConfirmOptions {
  title: string;
  message?: string;
  confirmLabel?: string;
  cancelLabel?: string;
  tone?: 'primary' | 'danger';
  icon?: 'warning' | 'trash' | 'merge' | 'voice' | 'key' | 'question';
  testId?: string;
}

interface ConfirmState extends ConfirmOptions {
  resolve: (value: boolean) => void;
}

export interface AppStore {
  windowKind: WindowKind;
  initialized: boolean;
  booting: boolean;
  booted: boolean;
  bootError: string | null;
  snapshot: AppSnapshot | null;
  preferences: ExtendedPreferences | null;
  session: Session | null;
  recordingTitle: string | null;
  player: Player | null;
  jobs: Job[];
  assets: Asset[];
  preflight: PreflightView | null;
  hotkeyIssue: string | null;

  meetings: Meeting[];
  meetingsTotal: number;
  meetingsLoading: boolean;
  meetingsError: string | null;
  searchQuery: string;

  route: MainRoute;
  detail: Detail | null;
  detailLoading: boolean;
  detailError: string | null;
  doc: Doc | null;
  segments: Segment[];
  docHistory: Doc[];
  minutes: MinutesExt | null;
  minutesHistory: MinutesExt[];
  entries: Entry[];
  viewedModel: Model | null;
  imageUrls: Record<string, string>;
  imageErrors: Record<string, string>;
  liveEntries: Entry[];

  profiles: ProfileExt[];
  catalog: Catalog | null;
  templates: Template[];
  enrollment: import('@/api/contracts').Enrollment | null;
  enrollNotice: string | null;
  archive: Archive | null;
  archiveBusy: boolean;

  sidebarCollapsed: boolean;
  sidebarWidth: number;
  inspectorOpen: boolean;
  guideStep: number | null;
  guidePending: boolean;
  /** HUD 窗口收到的 hud.state 指令（展开/聚焦笔记）。 */
  hudCommand: { expanded: boolean; focusNote: boolean; seq: number } | null;
  /** 设置/资料库窗口从 app.route 收到的页签切换指令。 */
  externalTab: { tab: string; seq: number } | null;
  /** 收到 shutter.flash 的序号，HUD 据此短暂显示截图成功对勾。 */
  shutterFlashSeq: number;
  /** 最近一次纪要生成失败（按会议记录），用于纪要页的持久 Banner。 */
  minutesError: { meetingId: string; jobId: string; message: string; code?: string } | null;

  toast: ToastState | null;
  queuedToasts: ToastState[];
  banner: { text: string; kind: 'error' | 'warning' | 'info' } | null;
  confirm: ConfirmState | null;

  // lifecycle / data
  init(kind: WindowKind): Promise<void>;
  boot(): Promise<void>;
  retryBoot(): Promise<void>;
  applySnapshot(snap: AppSnapshot): void;
  refreshBootstrap(): Promise<void>;
  refreshSettingsBasics(): Promise<void>;
  refreshSkills(): Promise<void>;
  refreshVoice(): Promise<void>;
  refreshCatalog(): Promise<void>;
  refreshPreflight(): Promise<void>;
  loadMeetings(query?: string): Promise<void>;
  setSearchQuery(query: string): void;
  goNew(): void;
  goLive(): void;
  refreshJobs(): Promise<void>;
  openMeeting(meetingId: string, tab?: 'transcript' | 'summary'): Promise<void>;
  closeMeeting(): void;
  selectModel(model: Model): Promise<void>;
  setMeetingTab(tab: 'transcript' | 'summary'): void;
  refreshMeeting(): void;
  applyDocResult(doc: Doc): Promise<void>;
  restoreTranscript(versionId: string): Promise<{ ok: boolean; error?: Fault }>;
  startTranscription(model: Model, options?: { refresh?: boolean; toast?: string }): Promise<{ ok: boolean; job?: Job; error?: Fault }>;
  renameMeeting(title: string): Promise<{ ok: boolean; meeting?: Meeting; error?: Fault }>;
  deleteMeeting(meetingId: string): Promise<{ ok: boolean; error?: Fault }>;
  importAudio(): Promise<{ ok: boolean; cancelled?: boolean; error?: Fault; job?: Job }>;
  deleteEntry(entryId: string, options?: { live?: boolean; withUndo?: boolean }): Promise<{ ok: boolean; error?: Fault }>;
  editNote(entryId: string, text: string): Promise<{ ok: boolean; entry?: Entry; error?: Fault }>;
  addNote(meetingId: string, anchor: Anchor, text: string, toastText?: string): Promise<{ ok: boolean; entry?: Entry; error?: Fault }>;
  startRecording(title?: string): Promise<{ ok: boolean; error?: Fault }>;
  stopRecording(): Promise<{ ok: boolean; meeting?: Meeting; error?: Fault }>;
  acquireAnchor(): Promise<Anchor | null>;
  captureScreenshot(): Promise<{ ok: true; entry: Entry } | { ok: false; error: Fault }>;
  markHighlight(): Promise<{ ok: true; entry: Entry } | { ok: false; error: Fault }>;
  reconnectTrack(track: Track): Promise<{ ok: boolean; error?: Fault }>;
  loadLiveEntries(meetingId?: string): Promise<void>;
  playStart(track: Track, positionMs: number, stopMs?: number): Promise<Player | null>;
  playToggle(playing?: boolean): Promise<Player | null>;
  playSeek(positionMs: number): Promise<Player | null>;
  playTrack(track: Track): Promise<Player | null>;
  playTour(action: 'start' | 'next' | 'previous' | 'stop', entryIds?: string[]): Promise<Player | null>;
  archiveSync(): Promise<{ ok: boolean; cancelled?: boolean; error?: string }>;
  chooseArchiveFolder(): Promise<{ ok: boolean; cancelled?: boolean; error?: string }>;
  openArchiveNote(): Promise<void>;
  revealMeetingFolder(meetingId?: string): Promise<void>;
  revealEntry(kind: 'image' | 'entry', entryId: string): Promise<void>;
  copy(kind: 'title' | 'raw' | 'corrected' | 'minutes' | 'note', meetingId: string, targetId: string | undefined, toastText: string): Promise<void>;
  copyText(text: string, toastText: string): Promise<void>;
  openSettings(tab?: string): Promise<void>;
  openLibrary(tab?: string): Promise<void>;
  openGuideFromSettings(): Promise<void>;
  openGuide(step?: number): void;
  closeGuide(): void;
  markGuideShown(): void;
  setInspectorOpen(open: boolean): void;
  toggleInspector(): void;
  setSidebarCollapsed(collapsed: boolean): void;
  setSidebarWidth(width: number): void;
  setPreferences(preferences: Preferences | ExtendedPreferences | null): void;
  setAssets(assets: Asset[]): void;
  setTemplates(templates: Template[]): void;
  setProfiles(profiles: ProfileExt[]): void;
  setCatalog(catalog: Catalog | null): void;
  setArchive(archive: Archive | null): void;
  setHotkeyIssue(issue: string | null): void;
  setEnrollment(enrollment: import('@/api/contracts').Enrollment | null): void;
  startEnrollment(name: string): Promise<{ ok: boolean; error?: Fault }>;
  cancelEnrollment(): Promise<void>;
  forgetProfile(profileId: string): Promise<{ ok: boolean; error?: Fault }>;
  showToast(text: string, kind?: ToastState['kind'], options?: { undoLabel?: string; onUndo?: () => void | Promise<void> }): void;
  dismissToast(): void;
  showBanner(text: string, kind?: 'error' | 'warning' | 'info'): void;
  dismissBanner(): void;
  askConfirm(options: ConfirmOptions): Promise<boolean>;
  resolveConfirm(value: boolean): void;
}

/* ------------------------------ 模块级运行状态 ------------------------------ */

let initPromise: Promise<void> | null = null;
let appliedSeq = 0;
let bufferedEvents: EventEnvelope<unknown>[] = [];
let unlisten: (() => void) | null = null;
let meetingsSeq = 0;
let detailSeq = 0;
let toastSeq = 0;
let toastTimer: ReturnType<typeof setTimeout> | null = null;
let detailRefreshTimer: ReturnType<typeof setTimeout> | null = null;
let meetingsRefreshTimer: ReturnType<typeof setTimeout> | null = null;
let jobsRefreshTimer: ReturnType<typeof setTimeout> | null = null;
let sessionRefreshTimer: ReturnType<typeof setTimeout> | null = null;
let playRefreshTimer: ReturnType<typeof setTimeout> | null = null;
let liveRefreshTimer: ReturnType<typeof setTimeout> | null = null;
let bootstrapRefreshTimer: ReturnType<typeof setTimeout> | null = null;
let settingsRefreshTimer: ReturnType<typeof setTimeout> | null = null;
let skillsRefreshTimer: ReturnType<typeof setTimeout> | null = null;
let catalogRefreshTimer: ReturnType<typeof setTimeout> | null = null;
let voiceRefreshTimer: ReturnType<typeof setTimeout> | null = null;
let pollTimers: ReturnType<typeof setInterval>[] = [];
let enrollTimer: ReturnType<typeof setInterval> | null = null;
let enrollCancelRequested = false;
let inFlightDetailRefresh = false;
let detailRefreshAgain = false;

const GUIDE_SEEN_KEY = 'sj.guide.seen.v1';

function currentMeetingIdOf(state: Pick<AppStore, 'route' | 'session'>): string | null {
  if (state.route.name === 'transcript' || state.route.name === 'summary') return state.route.meetingId;
  return null;
}

function hasSeenGuideLocally(): boolean {
  try {
    return typeof localStorage !== 'undefined' && localStorage.getItem(GUIDE_SEEN_KEY) === '1';
  } catch {
    return false;
  }
}

function rememberGuideSeenLocally(): void {
  try {
    if (typeof localStorage !== 'undefined') localStorage.setItem(GUIDE_SEEN_KEY, '1');
  } catch {
    /* ignore */
  }
}

function isTerminal(stage: Job['stage']): boolean {
  return stage === 'complete' || stage === 'failed' || stage === 'cancelled';
}

function mergeJobs(existing: Job[], incoming: Job[]): Job[] {
  const map = new Map<string, Job>();
  for (const job of existing) map.set(job.id, job);
  for (const job of incoming) map.set(job.id, job);
  return Array.from(map.values()).sort((a, b) => {
    const ta = isTerminal(a.stage) ? 1 : 0;
    const tb = isTerminal(b.stage) ? 1 : 0;
    if (ta !== tb) return ta - tb;
    return (b.progress ?? 0) - (a.progress ?? 0);
  });
}

function mergeMinutes(active: MinutesExt | null | undefined, history: MinutesExt[]): MinutesExt[] {
  const map = new Map<string, MinutesExt>();
  for (const m of history) map.set(m.id, m);
  if (active) map.set(active.id, active);
  return Array.from(map.values()).sort((a, b) => b.revision - a.revision);
}

function isMainRecordingPhase(phase: Session['phase']): boolean {
  return phase === 'starting' || phase === 'recording' || phase === 'saving' || phase === 'recovering';
}

async function fetchAllSegments(versionId: string): Promise<{ ok: true; segments: Segment[] } | { ok: false; error: Fault }> {
  const items: Segment[] = [];
  let offset = 0;
  for (let page = 0; page < 40; page += 1) {
    const res = await invokePort('text.range', { versionId, offset, limit: 500 });
    if (!res.ok) return res;
    items.push(...res.data.items);
    if (res.data.nextOffset === null || res.data.nextOffset <= offset || res.data.items.length === 0) break;
    offset = res.data.nextOffset;
  }
  items.sort((a, b) => a.ordinal - b.ordinal || a.startMs - b.startMs);
  return { ok: true, segments: items };
}

function faultOf(message: string, code = 'LOCAL_ERROR'): Fault {
  return toFault({ code, message, retryable: false, retained: [] });
}

/* ------------------------------ Store 初始数据 ------------------------------ */

const initialData = () => ({
  windowKind: 'main' as WindowKind,
  initialized: false,
  booting: false,
  booted: false,
  bootError: null as string | null,
  snapshot: null as AppSnapshot | null,
  preferences: null as ExtendedPreferences | null,
  session: null as Session | null,
  recordingTitle: null as string | null,
  player: null as Player | null,
  jobs: [] as Job[],
  assets: [] as Asset[],
  preflight: null as PreflightView | null,
  hotkeyIssue: null as string | null,
  meetings: [] as Meeting[],
  meetingsTotal: 0,
  meetingsLoading: false,
  meetingsError: null as string | null,
  searchQuery: '',
  route: { name: 'home' } as MainRoute,
  detail: null as Detail | null,
  detailLoading: false,
  detailError: null as string | null,
  doc: null as Doc | null,
  segments: [] as Segment[],
  docHistory: [] as Doc[],
  minutes: null as MinutesExt | null,
  minutesHistory: [] as MinutesExt[],
  entries: [] as Entry[],
  viewedModel: null as Model | null,
  imageUrls: {} as Record<string, string>,
  imageErrors: {} as Record<string, string>,
  liveEntries: [] as Entry[],
  profiles: [] as ProfileExt[],
  catalog: null as Catalog | null,
  templates: [] as Template[],
  enrollment: null as import('@/api/contracts').Enrollment | null,
  enrollNotice: null as string | null,
  archive: null as Archive | null,
  archiveBusy: false,
  sidebarCollapsed: false,
  sidebarWidth: 250,
  inspectorOpen: false,
  guideStep: null as number | null,
  guidePending: false,
  hudCommand: null as { expanded: boolean; focusNote: boolean; seq: number } | null,
  externalTab: null as { tab: string; seq: number } | null,
  shutterFlashSeq: 0,
  minutesError: null as { meetingId: string; jobId: string; message: string; code?: string } | null,
  toast: null as ToastState | null,
  queuedToasts: [] as ToastState[],
  banner: null as { text: string; kind: 'error' | 'warning' | 'info' } | null,
  confirm: null as ConfirmState | null,
});

/* ------------------------------ 事件与节流 ------------------------------ */

function clearTimer(timer: ReturnType<typeof setTimeout> | null): null {
  if (timer) clearTimeout(timer);
  return null;
}

function scheduleMeetingsRefresh(delay = 60): void {
  meetingsRefreshTimer = clearTimer(meetingsRefreshTimer);
  meetingsRefreshTimer = setTimeout(() => {
    meetingsRefreshTimer = null;
    const st = useAppStore.getState();
    if (st.booted) void st.loadMeetings(st.searchQuery);
  }, delay);
}

function scheduleJobsRefresh(delay = 80): void {
  jobsRefreshTimer = clearTimer(jobsRefreshTimer);
  jobsRefreshTimer = setTimeout(() => {
    jobsRefreshTimer = null;
    const st = useAppStore.getState();
    if (st.booted && st.windowKind !== 'preferences' && st.windowKind !== 'library') void st.refreshJobs();
  }, delay);
}

async function softRefreshDetail(): Promise<void> {
  const st = useAppStore.getState();
  const meetingId = currentMeetingIdOf(st);
  if (!meetingId || !st.detail) return;
  if (inFlightDetailRefresh) {
    detailRefreshAgain = true;
    return;
  }
  inFlightDetailRefresh = true;
  try {
    const detailRes = await invokePort('meeting.open', { meetingId });
    if (!detailRes.ok) return;
    if (currentMeetingIdOf(useAppStore.getState()) !== meetingId) return;
    const detail = detailRes.data;
    const currentSt = useAppStore.getState();
    const model: Model = currentSt.viewedModel ?? detail.activeDoc?.model ?? currentSt.preferences?.model ?? 'senseVoice';
    const selRes = await invokePort('transcript.select', { meetingId, model });
    let doc: Doc | null = selRes.ok ? selRes.data : null;
    if (!doc && model === detail.activeDoc?.model) doc = detail.activeDoc;
    let segments: Segment[] = [];
    if (doc) {
      const segRes = await fetchAllSegments(doc.id);
      if (segRes.ok) segments = segRes.segments;
    }
    if (currentMeetingIdOf(useAppStore.getState()) !== meetingId) return;
    const [tlRes, histRes, minHistRes] = await Promise.all([
      invokePort('timeline.list', { meetingId }),
      doc ? invokePort('transcript.history', { meetingId, model }) : Promise.resolve(null),
      invokePort('minutes.history', { meetingId }),
    ]);
    if (currentMeetingIdOf(useAppStore.getState()) !== meetingId) return;
    const entries = tlRes.ok ? tlRes.data : detail.timeline;
    const docHistory = histRes && histRes.ok ? histRes.data : doc ? [doc] : [];
    const minutes = (detail.minutes as MinutesExt | null) ?? null;
    const minutesHistory = minHistRes.ok ? (minHistRes.data as MinutesExt[]) : minutes ? [minutes] : [];
    const latest = useAppStore.getState();
    useAppStore.setState({
      detail,
      doc,
      segments,
      viewedModel: doc?.model ?? model,
      entries,
      docHistory,
      minutes,
      minutesHistory: mergeMinutes(minutes, minutesHistory),
      jobs: mergeJobs(latest.jobs, detail.jobs),
    });
    if (!tlRes.ok) useAppStore.getState().showBanner(`时间轴读取失败：${tlRes.error.message}`, 'error');
    void loadImagesFor(meetingId, entries);
  } finally {
    inFlightDetailRefresh = false;
    if (detailRefreshAgain) {
      detailRefreshAgain = false;
      scheduleDetailRefresh(40);
    }
  }
}

function scheduleDetailRefresh(delay = 80): void {
  const st = useAppStore.getState();
  if (!st.detail || currentMeetingIdOf(st) === null) return;
  detailRefreshTimer = clearTimer(detailRefreshTimer);
  detailRefreshTimer = setTimeout(() => {
    detailRefreshTimer = null;
    void softRefreshDetail();
  }, delay);
}

function scheduleSessionRefresh(delay = 200): void {
  sessionRefreshTimer = clearTimer(sessionRefreshTimer);
  sessionRefreshTimer = setTimeout(() => {
    sessionRefreshTimer = null;
    const st = useAppStore.getState();
    if (st.windowKind !== 'main' && st.windowKind !== 'hud') return;
    void invokePort('record.status', {}).then((res) => {
      if (!res.ok) return;
      const session = res.data;
      const before = useAppStore.getState().session;
      if (session) {
        useAppStore.setState({ session });
      } else if (before) {
        useAppStore.setState({ session: null, liveEntries: [] });
      }
    });
  }, delay);
}

function schedulePlayRefresh(delay = 200): void {
  playRefreshTimer = clearTimer(playRefreshTimer);
  playRefreshTimer = setTimeout(() => {
    playRefreshTimer = null;
    void invokePort('play.status', {}).then((res) => {
      if (res.ok) useAppStore.setState({ player: res.data });
    });
  }, delay);
}

function scheduleLiveEntriesRefresh(meetingId?: string, delay = 80): void {
  liveRefreshTimer = clearTimer(liveRefreshTimer);
  liveRefreshTimer = setTimeout(() => {
    liveRefreshTimer = null;
    void useAppStore.getState().loadLiveEntries(meetingId);
  }, delay);
}

function scheduleBootstrapRefresh(delay = 120): void {
  bootstrapRefreshTimer = clearTimer(bootstrapRefreshTimer);
  bootstrapRefreshTimer = setTimeout(() => {
    bootstrapRefreshTimer = null;
    void useAppStore.getState().refreshBootstrap();
  }, delay);
}

function scheduleSettingsRefresh(delay = 120): void {
  settingsRefreshTimer = clearTimer(settingsRefreshTimer);
  settingsRefreshTimer = setTimeout(() => {
    settingsRefreshTimer = null;
    const st = useAppStore.getState();
    if (st.booted && st.windowKind !== 'hud' && st.windowKind !== 'lightbox') void st.refreshSettingsBasics();
  }, delay);
}

function scheduleSkillsRefresh(delay = 120): void {
  skillsRefreshTimer = clearTimer(skillsRefreshTimer);
  skillsRefreshTimer = setTimeout(() => {
    skillsRefreshTimer = null;
    const st = useAppStore.getState();
    if (st.booted && (st.windowKind === 'preferences' || st.windowKind === 'main')) void st.refreshSkills();
  }, delay);
}

function scheduleCatalogRefresh(delay = 100): void {
  catalogRefreshTimer = clearTimer(catalogRefreshTimer);
  catalogRefreshTimer = setTimeout(() => {
    catalogRefreshTimer = null;
    const st = useAppStore.getState();
    if (st.booted && st.windowKind === 'library') void st.refreshCatalog();
  }, delay);
}

function scheduleVoiceRefresh(delay = 100): void {
  voiceRefreshTimer = clearTimer(voiceRefreshTimer);
  voiceRefreshTimer = setTimeout(() => {
    voiceRefreshTimer = null;
    const st = useAppStore.getState();
    if (st.booted && (st.windowKind === 'library' || st.windowKind === 'main')) void st.refreshVoice();
  }, delay);
}

async function handleGap(event: EventEnvelope<unknown>): Promise<void> {
  const res = await invokePort('app.sync', { afterSeq: appliedSeq });
  if (res.ok) {
    useAppStore.getState().applySnapshot(res.data);
    appliedSeq = Math.max(appliedSeq, res.data.seq);
    if (event.seq > appliedSeq) {
      appliedSeq = event.seq;
      dispatchEvent(event);
    }
  } else {
    appliedSeq = event.seq;
    dispatchEvent(event);
  }
}

function onEvent(event: EventEnvelope<unknown>): void {
  const st = useAppStore.getState();
  if (!st.booted) {
    bufferedEvents.push(event);
    return;
  }
  if (event.seq <= appliedSeq) return;
  if (event.seq > appliedSeq + 1) {
    void handleGap(event);
    return;
  }
  appliedSeq = event.seq;
  dispatchEvent(event);
}

function dispatchEvent(event: EventEnvelope<unknown>): void {
  const st = useAppStore.getState();
  const kind = st.windowKind;
  const currentId = currentMeetingIdOf(st);
  const payload = event.payload as unknown;
  switch (event.type) {
    case 'record.level': {
      const p = payload as Session | null;
      if (p && typeof p === 'object' && typeof p.id === 'string' && typeof p.timeMs === 'number' && Array.isArray(p.streams)) {
        useAppStore.setState({ session: p });
      } else {
        scheduleSessionRefresh(120);
      }
      break;
    }
    case 'record.phase':
    case 'record.track':
    case 'record.recovering':
      scheduleSessionRefresh(80);
      break;
    case 'record.saved': {
      const p = payload as { meetingId?: string } | null;
      const savedId = p && typeof p === 'object' && p.meetingId ? p.meetingId : event.meetingId;
      useAppStore.setState({ session: null, liveEntries: [], recordingTitle: null });
      scheduleMeetingsRefresh(30);
      scheduleJobsRefresh(30);
      if (kind === 'main' && st.route.name === 'live' && savedId) {
        void st.openMeeting(savedId, 'transcript');
      }
      break;
    }
    case 'play.changed': {
      if (payload === null) {
        useAppStore.setState({ player: null });
        break;
      }
      const p = payload as Player | null;
      if (p && typeof p === 'object' && typeof p.positionMs === 'number' && typeof p.playing === 'boolean' && typeof p.id === 'string') {
        if (p.meetingId === currentId || kind === 'hud' || kind === 'preferences' || kind === 'library' || kind === 'lightbox') {
          useAppStore.setState({ player: p });
        }
      } else {
        schedulePlayRefresh(100);
      }
      break;
    }
    case 'timeline.changed': {
      const p = payload as { meetingId?: string } | null;
      const meetingId = p && typeof p === 'object' && p.meetingId ? p.meetingId : event.meetingId;
      scheduleLiveEntriesRefresh(meetingId);
      scheduleDetailRefresh(60);
      break;
    }
    case 'job.changed': {
      const job = payload as Job | null;
      if (job && typeof job === 'object' && typeof job.id === 'string' && typeof job.stage === 'string') {
        useAppStore.setState({ jobs: mergeJobs(st.jobs, [job]) });
        if (job.kind === 'minutes') {
          if (job.stage === 'failed') {
            useAppStore.setState({
              minutesError: {
                meetingId: job.meetingId,
                jobId: job.id,
                message: job.error?.message ?? '纪要生成失败，请重试。',
                code: job.error?.code,
              },
            });
          } else {
            const currentError = useAppStore.getState().minutesError;
            if (currentError && currentError.meetingId === job.meetingId && !['complete', 'cancelled'].includes(job.stage)) {
              useAppStore.setState({ minutesError: null });
            } else if (job.stage === 'complete') {
              const still = useAppStore.getState().minutesError;
              if (still && still.meetingId === job.meetingId && still.jobId === job.id) {
                useAppStore.setState({ minutesError: null });
              }
            }
          }
        }
        if (job.meetingId === currentId) scheduleDetailRefresh(isTerminal(job.stage) ? 30 : 100);
        if (job.kind === 'minutes' || job.kind === 'post_meeting' || job.kind === 'title' || job.kind === 'proof') {
          if (isTerminal(job.stage)) {
            scheduleMeetingsRefresh(60);
            if (job.meetingId === currentId) scheduleDetailRefresh(30);
          }
        }
      }
      scheduleJobsRefresh(120);
      break;
    }
    case 'meeting.changed': {
      const m = payload as Meeting | null;
      if (m && typeof m === 'object' && typeof m.id === 'string' && typeof m.title === 'string') {
        const meetings = st.meetings.some((x) => x.id === m.id)
          ? st.meetings.map((x) => (x.id === m.id ? m : x))
          : st.meetings;
        useAppStore.setState({ meetings });
        if (m.id === currentId) scheduleDetailRefresh(50);
      }
      scheduleMeetingsRefresh(60);
      break;
    }
    case 'meeting.removed': {
      const p = payload as { meetingId?: string } | null;
      const removedId = p && typeof p === 'object' && p.meetingId ? p.meetingId : event.meetingId;
      scheduleMeetingsRefresh(30);
      if (removedId && removedId === currentId) {
        void st.loadMeetings(st.searchQuery);
        void (async () => {
          const list = useAppStore.getState().meetings.filter((m) => m.id !== removedId);
          if (list.length > 0) await useAppStore.getState().openMeeting(list[0].id, 'transcript');
          else useAppStore.getState().closeMeeting();
        })();
      }
      break;
    }
    case 'transcript.changed':
    case 'speaker.changed':
    case 'minutes.changed':
      scheduleDetailRefresh(50);
      break;
    case 'settings.changed':
      scheduleSettingsRefresh(80);
      if (kind === 'main' || kind === 'preferences') {
        void useAppStore.getState().refreshPreflight();
      }
      break;
    case 'asset.progress': {
      const asset = payload as Asset | null;
      if (asset && typeof asset === 'object' && typeof asset.id === 'string') {
        const assets = st.assets.some((a) => a.id === asset.id)
          ? st.assets.map((a) => (a.id === asset.id ? asset : a))
          : [...st.assets, asset];
        useAppStore.setState({ assets });
      }
      scheduleSettingsRefresh(120);
      break;
    }
    case 'skill.changed':
      scheduleSkillsRefresh(80);
      break;
    case 'glossary.changed':
    case 'glossary.pending': {
      if (kind === 'library') {
        const cat = payload as Catalog | null;
        if (cat && typeof cat === 'object' && Array.isArray(cat.categories)) useAppStore.setState({ catalog: cat });
        else scheduleCatalogRefresh(80);
      }
      break;
    }
    case 'migration.changed': {
      // Mac 迁移只发 migration.changed（没有额外的 glossary.changed / voice.changed），
      // 其他已打开的窗口在这里补齐刷新：主窗刷新会议/任务/声纹，资料库刷新术语库/声纹。
      const p = payload as { phase?: string } | null;
      if (p && p.phase && p.phase !== 'done') break;
      if (kind === 'main') {
        scheduleMeetingsRefresh(40);
        scheduleJobsRefresh(40);
        scheduleVoiceRefresh(80);
        scheduleSkillsRefresh(60);
      } else if (kind === 'library') {
        scheduleCatalogRefresh(80);
        scheduleVoiceRefresh(80);
      } else if (kind === 'preferences') {
        // 自定义模板在设置窗也有缓存；导入后刷新，切到 Skill 页即可看到未激活的新模板。
        scheduleSkillsRefresh(60);
      }
      break;
    }
    case 'voice.changed':
      scheduleVoiceRefresh(80);
      break;
    case 'voice.progress': {
      const enr = payload as import('@/api/contracts').Enrollment | null;
      if (enr && typeof enr === 'object' && 'active' in enr) {
        useAppStore.setState({ enrollment: enr });
        if (!enr.active) scheduleVoiceRefresh(80);
      }
      break;
    }
    case 'archive.changed': {
      const a = payload as Archive | null;
      if (a && typeof a === 'object' && typeof a.status === 'string') useAppStore.setState({ archive: a });
      break;
    }
    case 'app.route': {
      const p = payload as { route?: Route } | null;
      const route = p && typeof p === 'object' ? p.route : undefined;
      if (!route) break;
      if (kind === 'main') {
        if (['home', 'live', 'transcript', 'summary', 'guide'].includes(route.name)) void applyAppRoute(route);
      } else if (kind === 'preferences' && route.name === 'settings') {
        useAppStore.setState({ externalTab: { tab: String(route.tab ?? 'general'), seq: (st.externalTab?.seq ?? 0) + 1 } });
      } else if (kind === 'library' && route.name === 'library') {
        useAppStore.setState({ externalTab: { tab: String(route.tab ?? 'voice'), seq: (st.externalTab?.seq ?? 0) + 1 } });
      }
      break;
    }
    case 'hud.state': {
      const p = payload as { expanded?: boolean; focusNote?: boolean } | null;
      if (p && typeof p === 'object') {
        useAppStore.setState({
          hudCommand: {
            expanded: Boolean(p.expanded),
            focusNote: Boolean(p.focusNote),
            seq: (st.hudCommand?.seq ?? 0) + 1,
          },
        });
      }
      break;
    }
    case 'shutter.flash':
      useAppStore.setState({ shutterFlashSeq: st.shutterFlashSeq + 1 });
      break;
    case 'app.ready':
      scheduleBootstrapRefresh(80);
      break;
    default:
      scheduleBootstrapRefresh(160);
      scheduleDetailRefresh(120);
      break;
  }
}

async function applyAppRoute(route: Route): Promise<void> {
  const st = useAppStore.getState();
  if (route.name === 'guide') {
    const step = Number(route.tab) || 1;
    useAppStore.setState({ guideStep: Math.max(1, Math.min(8, step)) });
    return;
  }
  if (route.name === 'home') {
    if (st.session && isMainRecordingPhase(st.session.phase)) useAppStore.setState({ route: { name: 'live' } });
    else useAppStore.setState({ route: { name: 'home' }, detailError: null });
    return;
  }
  if (route.name === 'live') {
    useAppStore.setState({ route: { name: 'live', ...(route.meetingId ? { meetingId: route.meetingId } : {}) } });
    return;
  }
  if (route.name === 'transcript' || route.name === 'summary') {
    if (route.meetingId) await st.openMeeting(route.meetingId, route.name);
    return;
  }
}

async function loadImagesFor(meetingId: string, entries: Entry[]): Promise<void> {
  const shots = entries.filter((e) => e.kind === 'screenshot');
  if (shots.length === 0) return;
  await Promise.all(
    shots.map(async (shot) => {
      const st = useAppStore.getState();
      if (st.imageUrls[shot.id]) return;
      const res = await invokePort('timeline.image', { meetingId, entryId: shot.id, size: 'thumb' });
      if (currentMeetingIdOf(useAppStore.getState()) !== meetingId) return;
      if (res.ok) {
        useAppStore.setState((state) => {
          const nextErrors = { ...state.imageErrors };
          delete nextErrors[shot.id];
          return { imageUrls: { ...state.imageUrls, [shot.id]: res.data.url }, imageErrors: nextErrors };
        });
      } else {
        useAppStore.setState((state) => ({ imageErrors: { ...state.imageErrors, [shot.id]: res.error.message } }));
      }
    }),
  );
}

/* ------------------------------ Store ------------------------------ */

export const useAppStore = create<AppStore>()((set, get) => ({
  ...initialData(),

  async init(kind) {
    if (initPromise) return initPromise;
    initPromise = (async () => {
      set({ windowKind: kind, initialized: true });
      try {
        unlisten = await subscribeEvents(onEvent);
      } catch {
        unlisten = null;
      }
      await get().boot();
      startPollers();
    })();
    return initPromise;
  },

  async boot() {
    set({ booting: true, bootError: null });
    const res = await invokePort('app.bootstrap', {});
    if (!res.ok) {
      set({ booting: false, booted: false, bootError: res.error.message });
      return;
    }
    const snap = res.data;
    appliedSeq = snap.seq;
    set({
      booting: false,
      booted: true,
      bootError: null,
      snapshot: snap,
      preferences: { ...(snap.preferences as ExtendedPreferences) },
      session: snap.session,
      player: snap.player,
      jobs: snap.jobs,
      assets: snap.assets,
      guidePending: snap.guide,
      ...((snap.preferences as ExtendedPreferences).hotkeyIssue !== undefined
        ? { hotkeyIssue: (snap.preferences as ExtendedPreferences).hotkeyIssue ?? null }
        : {}),
    });
    const kind = get().windowKind;

    if (kind === 'main') {
      await Promise.all([
        get().loadMeetings(''),
        get().refreshSettingsBasics(),
        get().refreshSkills(),
        get().refreshVoice(),
        get().refreshJobs(),
        get().refreshPreflight(),
      ]);
      const q = getQuery();
      const fixtureRoute = IS_FIXTURE ? q.get('route') : null;
      const fixtureMeeting = IS_FIXTURE ? q.get('meetingId') : null;
      const fixtureGuide = IS_FIXTURE ? q.get('guide') : null;
      if (IS_FIXTURE && q.get('inspector') === '1') set({ inspectorOpen: true });
      if (fixtureRoute === 'live' || (snap.session && isMainRecordingPhase(snap.session.phase) && fixtureRoute === null)) {
        set({ route: { name: 'live', ...(snap.session?.meetingId ? { meetingId: snap.session.meetingId } : {}) } });
        if (snap.session) void get().loadLiveEntries(snap.session.meetingId);
      } else if (fixtureRoute === 'transcript' || fixtureRoute === 'summary') {
        const id = fixtureMeeting || get().meetings[0]?.id;
        if (id) await get().openMeeting(id, fixtureRoute);
        else set({ route: { name: 'home' } });
      } else if (fixtureMeeting) {
        await get().openMeeting(fixtureMeeting, 'transcript');
      } else if (snap.session && isMainRecordingPhase(snap.session.phase)) {
        set({ route: { name: 'live', ...(snap.session.meetingId ? { meetingId: snap.session.meetingId } : {}) } });
        void get().loadLiveEntries(snap.session.meetingId);
      } else {
        set({ route: { name: 'home' } });
      }

      const guideParam = fixtureGuide;
      if (guideParam && /^\d+$/.test(guideParam)) {
        set({ guideStep: Math.max(1, Math.min(8, Number(guideParam))) });
      } else if (guideParam === '1') {
        set({ guideStep: 1 });
      } else if (snap.guide && !snap.session && !hasSeenGuideLocally() && get().route.name === 'home') {
        set({ guideStep: 1 });
        get().markGuideShown();
      }
    } else if (kind === 'preferences') {
      await Promise.all([get().refreshSettingsBasics(), get().refreshSkills(), get().refreshPreflight()]);
    } else if (kind === 'library') {
      await Promise.all([get().refreshVoice(), get().refreshCatalog()]);
      try {
        const res = await invokePort('voice.enroll', { action: 'status' });
        if (res.ok && res.data.active) {
          set({ enrollment: res.data });
          startEnrollPolling();
        }
      } catch {
        /* ignore */
      }
    } else if (kind === 'hud') {
      await get().loadMeetings('').catch(() => undefined);
      if (snap.session) await get().loadLiveEntries(snap.session.meetingId);
    } else if (kind === 'lightbox') {
      await get().refreshSettingsBasics().catch(() => undefined);
    }

    const pending = bufferedEvents;
    bufferedEvents = [];
    pending.sort((a, b) => a.seq - b.seq).forEach((ev) => {
      if (ev.seq > appliedSeq) {
        appliedSeq = ev.seq;
        dispatchEvent(ev);
      }
    });
  },

  async retryBoot() {
    initPromise = null;
    set({ booted: false, bootError: null, booting: true });
    await get().boot();
    startPollers();
  },

  applySnapshot(snap) {
    const prev = get();
    appliedSeq = Math.max(appliedSeq, snap.seq);
    set({
      snapshot: snap,
      preferences: { ...(snap.preferences as ExtendedPreferences) },
      session: snap.session,
      player: snap.player,
      jobs: mergeJobs(prev.jobs, snap.jobs),
      assets: snap.assets,
      guidePending: snap.guide,
      ...((snap.preferences as ExtendedPreferences).hotkeyIssue !== undefined
        ? { hotkeyIssue: (snap.preferences as ExtendedPreferences).hotkeyIssue ?? null }
        : {}),
    });
    if (snap.session && (prev.windowKind === 'main' || prev.windowKind === 'hud')) {
      const prevMeeting = prev.session?.meetingId;
      if (prevMeeting !== snap.session.meetingId) scheduleLiveEntriesRefresh(snap.session.meetingId, 0);
    }
    if (!snap.session) set({ liveEntries: prev.session ? [] : prev.liveEntries });
    if (prev.windowKind === 'main' && !snap.session && prev.route.name === 'live') {
      // 由 record.saved 或停止动作负责切换路由；此处只保证 LIVE 不会卡在已结束会话。
    }
  },

  async refreshBootstrap() {
    const res = await invokePort('app.bootstrap', {});
    if (res.ok) get().applySnapshot(res.data);
  },

  async refreshSettingsBasics() {
    const [prefRes, assetsRes] = await Promise.all([
      invokePort('settings.read', {}),
      invokePort('assets.scan', {}),
    ]);
    if (prefRes.ok) set({ preferences: { ...(prefRes.data as ExtendedPreferences) } });
    if (assetsRes.ok) set({ assets: assetsRes.data });
  },

  async refreshSkills() {
    const res = await invokePort('skill.list', {});
    if (res.ok) set({ templates: res.data });
  },

  async refreshVoice() {
    const res = await invokePort('voice.list', {});
    if (res.ok) set({ profiles: res.data as ProfileExt[] });
  },

  async refreshCatalog() {
    const res = await invokePort('glossary.list', {});
    if (res.ok) set({ catalog: res.data });
  },

  async refreshPreflight() {
    const res = await invokePort('record.preflight', {});
    if (!res.ok) return;
    const view = pickPreflight(res.data);
    const hasHotkeyCheck = res.data.some((c) => c.kind === 'hotkey' || c.kind === 'shortcut');
    set({ preflight: view, ...(hasHotkeyCheck ? { hotkeyIssue: view.hotkeyIssue } : {}) });
  },

  async loadMeetings(query) {
    const q = query ?? get().searchQuery;
    const seq = ++meetingsSeq;
    set({ searchQuery: q, meetingsLoading: true, meetingsError: null });
    const res = await invokePort('meeting.list', { query: q, offset: 0, limit: 100 });
    if (seq !== meetingsSeq) return;
    if (!res.ok) {
      set({ meetingsLoading: false, meetingsError: res.error.message });
      return;
    }
    set({ meetings: res.data.items, meetingsTotal: res.data.total, meetingsLoading: false, meetingsError: null });
  },

  setSearchQuery(query) {
    set({ searchQuery: query });
  },

  goNew() {
    const st = get();
    if (st.session && isMainRecordingPhase(st.session.phase)) {
      set({ route: { name: 'live', ...(st.session.meetingId ? { meetingId: st.session.meetingId } : {}) } });
      void get().loadLiveEntries(st.session.meetingId);
      return;
    }
    set({ route: { name: 'home' }, detailError: null });
  },

  goLive() {
    const st = get();
    set({ route: { name: 'live', ...(st.session?.meetingId ? { meetingId: st.session.meetingId } : {}) } });
    if (st.session) void get().loadLiveEntries(st.session.meetingId);
  },

  async refreshJobs() {
    const res = await invokePort('jobs.get', {});
    if (res.ok) {
      const detail = get().detail;
      set({ jobs: mergeJobs(detail?.jobs ?? [], res.data) });
    }
  },

  async openMeeting(meetingId, tab = 'transcript') {
    const seq = ++detailSeq;
    const route: MainRoute = { name: tab, meetingId };
    const oldPlayer = get().player;
    if (oldPlayer && oldPlayer.meetingId !== meetingId) {
      void invokePort('play.toggle', { playerId: oldPlayer.id, playing: false }).catch(() => undefined);
      set({ player: null });
    }
    set({
      route,
      detailLoading: true,
      detailError: null,
      detail: null,
      doc: null,
      segments: [],
      docHistory: [],
      minutes: null,
      minutesHistory: [],
      entries: [],
      viewedModel: null,
      imageUrls: {},
      imageErrors: {},
    });
    const detailRes = await invokePort('meeting.open', { meetingId });
    if (seq !== detailSeq) return;
    if (!detailRes.ok) {
      set({ detailLoading: false, detailError: detailRes.error.message, detail: null });
      return;
    }
    const detail = detailRes.data;
    const preferredModel: Model = detail.activeDoc?.model ?? get().preferences?.model ?? 'senseVoice';
    const [selRes, tlRes, minRes, minHistRes, histRes] = await Promise.all([
      invokePort('transcript.select', { meetingId, model: preferredModel }),
      invokePort('timeline.list', { meetingId }),
      invokePort('minutes.read', { meetingId }),
      invokePort('minutes.history', { meetingId }),
      invokePort('transcript.history', { meetingId, model: preferredModel }),
    ]);
    if (seq !== detailSeq) return;
    let doc: Doc | null = selRes.ok ? selRes.data : null;
    if (!doc && detail.activeDoc) doc = detail.activeDoc;
    let segments: Segment[] = [];
    let segFault: Fault | null = null;
    if (doc) {
      const segRes = await fetchAllSegments(doc.id);
      if (seq !== detailSeq) return;
      if (segRes.ok) segments = segRes.segments;
      else segFault = segRes.error;
    }
    const entries = tlRes.ok ? tlRes.data : detail.timeline;
    const minutes = (minRes.ok ? minRes.data : detail.minutes) as MinutesExt | null;
    const history = minHistRes.ok ? (minHistRes.data as MinutesExt[]) : minutes ? [minutes] : [];
    const docHistory = histRes.ok ? histRes.data : doc ? [doc] : [];
    set({
      detail,
      detailLoading: false,
      detailError: null,
      doc,
      segments,
      docHistory,
      viewedModel: doc?.model ?? preferredModel,
      minutes,
      minutesHistory: mergeMinutes(minutes, history),
      entries,
      jobs: mergeJobs(get().jobs, detail.jobs),
      imageUrls: {},
      imageErrors: {},
    });
    if (!tlRes.ok) get().showBanner(`时间轴读取失败：${tlRes.error.message}`, 'error');
    if (!minRes.ok) get().showBanner(`读取已保存的纪要失败：${minRes.error.message}`, 'error');
    if (segFault) get().showBanner(`读取逐字稿失败：${segFault.message}`, 'error');
    void loadImagesFor(meetingId, entries);
    if (get().windowKind === 'main' && get().session?.meetingId === meetingId) {
      void get().loadLiveEntries(meetingId);
    }
  },

  closeMeeting() {
    detailSeq += 1;
    set({
      route: { name: 'home' },
      detail: null,
      detailLoading: false,
      detailError: null,
      doc: null,
      segments: [],
      docHistory: [],
      minutes: null,
      minutesHistory: [],
      entries: [],
      viewedModel: null,
      imageUrls: {},
      imageErrors: {},
      banner: null,
    });
  },

  setMeetingTab(tab) {
    const st = get();
    if (st.route.name === 'transcript' || st.route.name === 'summary') {
      if (st.route.name !== tab) set({ route: { name: tab, meetingId: st.route.meetingId } });
    }
  },

  refreshMeeting() {
    scheduleDetailRefresh(0);
    void get().refreshJobs();
  },

  async selectModel(model) {
    const meetingId = currentMeetingIdOf(get());
    if (!meetingId) return;
    const st = get();
    const [selRes, histRes] = await Promise.all([
      invokePort('transcript.select', { meetingId, model }),
      invokePort('transcript.history', { meetingId, model }),
    ]);
    if (currentMeetingIdOf(get()) !== meetingId) return;
    if (!selRes.ok) {
      get().showToast(`切换模型失败：${selRes.error.message}`, 'error');
      return;
    }
    let doc = selRes.data;
    if (!doc && st.detail?.activeDoc?.model === model) doc = st.detail.activeDoc;
    let segments: Segment[] = [];
    if (doc) {
      const segRes = await fetchAllSegments(doc.id);
      if (segRes.ok) segments = segRes.segments;
      else get().showBanner(`读取逐字稿失败：${segRes.error.message}`, 'error');
    }
    set({
      viewedModel: model,
      doc,
      segments,
      docHistory: histRes.ok ? histRes.data : doc ? [doc] : [],
    });
  },

  async applyDocResult(doc) {
    const segRes = await fetchAllSegments(doc.id);
    set({
      doc,
      segments: segRes.ok ? segRes.segments : [],
      viewedModel: doc.model,
    });
    const histRes = await invokePort('transcript.history', { meetingId: doc.meetingId, model: doc.model });
    if (histRes.ok) set({ docHistory: histRes.data });
    scheduleDetailRefresh(80);
  },

  async restoreTranscript(versionId) {
    const meetingId = currentMeetingIdOf(get());
    if (!meetingId) return { ok: false, error: faultOf('找不到当前会议。') };
    const res = await invokePort('transcript.restore', { meetingId, versionId, confirm: true }, get().doc?.revision);
  if (!res.ok) {
    get().showToast(faultMessage(res.error), 'error');
    return { ok: false, error: res.error };
  }
    await get().applyDocResult(res.data);
    get().showToast('已恢复到上一版逐字稿', 'success');
    return { ok: true };
  },

  async startTranscription(model, options) {
    const meetingId = currentMeetingIdOf(get());
    if (!meetingId) return { ok: false, error: faultOf('找不到当前会议。') };
    let consentId: string | undefined;
    if (model === 'qwen') {
      const consent = await invokePort('consent.issue', {
        purpose: 'transcription',
        target: 'qwen',
        scope: '音轨发送至阿里云百炼',
      });
      if (!consent.ok) {
        get().showToast(consent.error.message, 'error');
        return { ok: false, error: consent.error };
      }
      if (consent.data === null) {
        const e = faultOf('未同意将音轨发送到阿里云百炼，未开始转写。', 'NO_CONSENT');
        get().showToast(e.message, 'error');
        return { ok: false, error: e };
      }
      consentId = consent.data;
    }
    if (model === 'fireRed') {
      const asset = get().assets.find((a) => a.id === 'fireRed');
      if (!asset || asset.state !== 'installed') {
        const e = faultOf('请先下载 FireRedASR2，或选择内置的 SenseVoice。', 'MODEL_MISSING');
        get().showToast(e.message, 'error');
        return { ok: false, error: e };
      }
    }
  const res = await invokePort('jobs.enqueue', {
    meetingId,
    model,
    mode: 'transcript',
    refresh: options?.refresh ?? true,
    ...(consentId ? { consentId } : {}),
  });
  if (!res.ok) {
    get().showToast(faultMessage(res.error), 'error');
    return { ok: false, error: res.error };
  }
    set({ jobs: mergeJobs(get().jobs, [res.data]) });
    if (options?.toast) get().showToast(options.toast, 'success');
    scheduleJobsRefresh(100);
    return { ok: true, job: res.data };
  },

  async renameMeeting(title) {
    const st = get();
    const meeting = st.detail?.meeting ?? st.meetings.find((m) => m.id === currentMeetingIdOf(st));
    if (!meeting) return { ok: false, error: faultOf('找不到这场会议。') };
    const res = await invokePort('meeting.rename', { meetingId: meeting.id, title }, meeting.revision);
    if (!res.ok) return { ok: false, error: res.error };
    const updated = res.data;
    const detail = get().detail;
    set({
      meetings: get().meetings.map((m) => (m.id === updated.id ? updated : m)),
      ...(detail && detail.meeting.id === updated.id ? { detail: { ...detail, meeting: updated } } : {}),
    });
    get().showToast(`已改名为「${updated.title}」`, 'success');
    return { ok: true, meeting: updated };
  },

  async deleteMeeting(meetingId) {
    const st = get();
    const meeting = st.meetings.find((m) => m.id === meetingId) ?? (st.detail?.meeting.id === meetingId ? st.detail.meeting : undefined);
    const res = await invokePort('meeting.trash', { meetingId, confirm: true }, meeting?.revision);
    if (!res.ok) {
      get().showToast(`无法删除录音：${res.error.message}`, 'error');
      return { ok: false, error: res.error };
    }
    const before = get().meetings;
    const wasCurrent = currentMeetingIdOf(get()) === meetingId;
    const idx = before.findIndex((m) => m.id === meetingId);
    const rest = before.filter((m) => m.id !== meetingId);
    set({ meetings: rest, meetingsTotal: Math.max(0, get().meetingsTotal - 1) });
    if (wasCurrent) {
      const next = rest[Math.min(Math.max(idx, 0), rest.length - 1)];
      if (next) await get().openMeeting(next.id, 'transcript');
      else get().closeMeeting();
    }
    await get().loadMeetings();
    get().showToast('已移到回收站', 'success');
    return { ok: true };
  },

  async importAudio() {
    const pick = await invokePort('dialog.pick', { purpose: 'audio' });
    if (!pick.ok) {
      get().showToast(`导入失败：${pick.error.message}`, 'error');
      return { ok: false, error: pick.error };
    }
    if (pick.data === null) return { ok: true, cancelled: true };
    const mode = get().preferences?.mode ?? 'transcript';
    const res = await invokePort('meeting.import', { fileGrant: pick.data, mode });
    if (!res.ok) {
      get().showToast(`导入失败：${res.error.message}`, 'error');
      return { ok: false, error: res.error };
    }
    await get().loadMeetings();
    await get().refreshJobs();
    if (res.data.meetingId) await get().openMeeting(res.data.meetingId, 'transcript');
    return { ok: true, job: res.data };
  },

  async deleteEntry(entryId, options) {
    const live = Boolean(options?.live);
    const st = get();
    const meetingId = live ? st.session?.meetingId : currentMeetingIdOf(st);
    if (!meetingId) return { ok: false, error: faultOf('找不到这场会议。') };
    const list = live ? st.liveEntries : st.entries;
    const entry = list.find((e) => e.id === entryId);
    if (!entry) return { ok: false, error: faultOf('这条时间轴记录已变更。') };
    const res = await invokePort('timeline.remove', { meetingId, entryId }, entry.revision);
    if (!res.ok) {
      get().showToast(`删除失败：${res.error.message}`, 'error');
      return { ok: false, error: res.error };
    }
    const kindLabel = entry.kind === 'screenshot' ? '截图' : entry.kind === 'note' ? '笔记' : '重点';
    if (live) {
      set({ liveEntries: get().liveEntries.filter((e) => e.id !== entryId) });
    } else {
      set({ entries: get().entries.filter((e) => e.id !== entryId) });
      scheduleDetailRefresh(60);
    }
    if (live || options?.withUndo === false) {
      get().showToast(`已删除${kindLabel} · 可在回收站找回`, 'info');
      return { ok: true };
    }
    get().showToast(`已删除${kindLabel} · ${formatClockLocal(entry.timeMs)}`, 'undo', {
      undoLabel: '撤销',
      onUndo: async () => {
        const undoRes = await invokePort('timeline.undo', { meetingId, token: res.data.token });
        if (undoRes.ok) {
          set({ entries: [...get().entries.filter((e) => e.id !== undoRes.data.id), undoRes.data] });
          scheduleDetailRefresh(40);
          get().showToast(`已恢复${kindLabel}`, 'success');
        } else {
          get().showToast(`撤销失败：${undoRes.error.message}`, 'error');
        }
      },
    });
    return { ok: true };
  },

  async editNote(entryId, text) {
    const meetingId = currentMeetingIdOf(get());
    if (!meetingId) return { ok: false, error: faultOf('找不到这场会议。') };
    const entry = get().entries.find((e) => e.id === entryId);
    if (!entry) return { ok: false, error: faultOf('这条记录已经不在了。') };
    const res = await invokePort('timeline.edit', { meetingId, entryId, text }, entry.revision);
    if (!res.ok) return { ok: false, error: res.error };
    set({ entries: get().entries.map((e) => (e.id === entryId ? res.data : e)) });
    get().showToast('已保存笔记', 'success');
    scheduleDetailRefresh(60);
    return { ok: true, entry: res.data };
  },

  async addNote(meetingId, anchor, text, toastText) {
    const res = await invokePort('timeline.note', { meetingId, anchor, text });
    if (!res.ok) return { ok: false, error: res.error };
    if (currentMeetingIdOf(get()) === meetingId) {
      set({ entries: [...get().entries, res.data] });
      scheduleDetailRefresh(40);
    }
    if (get().session?.meetingId === meetingId) scheduleLiveEntriesRefresh(meetingId, 40);
    get().showToast(toastText ?? `已记在 ${formatClockLocal(anchor.positionMs)}`, 'success');
    return { ok: true, entry: res.data };
  },

  async startRecording(title) {
    const clean = title?.trim() ?? '';
    const res = await invokePort('record.start', { ...(clean ? { title: clean } : {}) });
    if (!res.ok) {
      get().showToast(res.error.message, 'error');
      return { ok: false, error: res.error };
    }
    const session = res.data;
    set({
      session,
      recordingTitle: clean || '会议录音',
      route: { name: 'live', meetingId: session.meetingId },
      liveEntries: [],
      player: null,
    });
    scheduleLiveEntriesRefresh(session.meetingId, 0);
    return { ok: true };
  },

  async stopRecording() {
    const session = get().session;
    if (!session) return { ok: false, error: faultOf('录音尚未开始。') };
    const res = await invokePort('record.stop', { sessionId: session.id });
    if (!res.ok) {
      get().showToast(`保存失败：${res.error.message}`, 'error');
      return { ok: false, error: res.error };
    }
    const meeting = res.data;
    set({ session: null, liveEntries: [], recordingTitle: null });
    await get().loadMeetings();
    await get().refreshJobs();
    if (get().windowKind === 'main' && get().route.name === 'live') {
      await get().openMeeting(meeting.id, 'transcript');
    }
    return { ok: true, meeting };
  },

  async acquireAnchor() {
    const session = get().session;
    if (!session) return null;
    const res = await invokePort('record.anchor', { sessionId: session.id });
    if (res.ok) return res.data;
    return { meetingId: session.meetingId, sessionId: session.id, positionMs: session.timeMs };
  },

  async captureScreenshot() {
    const session = get().session;
    if (!session) return { ok: false, error: faultOf('录音尚未开始。') };
    const anchor = (await get().acquireAnchor()) ?? {
      meetingId: session.meetingId,
      sessionId: session.id,
      positionMs: session.timeMs,
    };
    // 空 displayId 表示由宿主取鼠标所在屏；后端若需要显式屏 id 请补端口。
    const res = await invokePort('timeline.capture', { sessionId: session.id, anchor, displayId: '' });
    if (!res.ok) return { ok: false, error: res.error };
    scheduleLiveEntriesRefresh(session.meetingId, 30);
    return { ok: true, entry: res.data };
  },

  async markHighlight() {
    const session = get().session;
    if (!session) return { ok: false, error: faultOf('录音尚未开始。') };
    const anchor = (await get().acquireAnchor()) ?? {
      meetingId: session.meetingId,
      sessionId: session.id,
      positionMs: session.timeMs,
    };
    const res = await invokePort('timeline.mark', { sessionId: session.id, anchor });
    if (!res.ok) return { ok: false, error: res.error };
    scheduleLiveEntriesRefresh(session.meetingId, 30);
    return { ok: true, entry: res.data };
  },

  async reconnectTrack(track) {
    const session = get().session;
    if (!session) return { ok: false, error: faultOf('录音尚未开始。') };
    const res = await invokePort('record.reconnect', { sessionId: session.id, track });
    if (!res.ok) {
      get().showToast(res.error.message, 'error');
      return { ok: false, error: res.error };
    }
    get().showToast(`正在重新接入${track === 'meeting' ? '飞书会议声音' : '麦克风'}`, 'info');
    return { ok: true };
  },

  async loadLiveEntries(meetingId) {
    const st = get();
    const id = meetingId ?? st.session?.meetingId;
    if (!id) {
      set({ liveEntries: [] });
      return;
    }
    const res = await invokePort('timeline.list', { meetingId: id });
    if (!res.ok) return;
    const latest = get();
    if (latest.route.name === 'live' || latest.session?.meetingId === id || latest.windowKind === 'hud') {
      set({ liveEntries: res.data });
      const shots = res.data.filter((e) => e.kind === 'screenshot');
      await Promise.all(
        shots.map(async (shot) => {
          if (get().imageUrls[shot.id]) return;
          const img = await invokePort('timeline.image', { meetingId: id, entryId: shot.id, size: 'thumb' });
          if (img.ok) {
            useAppStore.setState((state) => ({
              imageUrls: { ...state.imageUrls, [shot.id]: img.data.url },
            }));
          }
        }),
      );
    }
  },

  async playStart(track, positionMs, stopMs) {
    const meetingId = currentMeetingIdOf(get());
    if (!meetingId) return null;
    const res = await invokePort('play.start', {
      meetingId,
      track,
      positionMs: Math.max(0, Math.round(positionMs)),
      ...(stopMs !== undefined ? { stopMs: Math.max(0, Math.round(stopMs)) } : {}),
    });
    if (!res.ok) {
      get().showToast(res.error.message, 'error');
      return null;
    }
    set({ player: res.data });
    return res.data;
  },

  async playToggle(playing) {
    const player = get().player;
    if (!player) return null;
    const res = await invokePort('play.toggle', {
      playerId: player.id,
      playing: playing ?? !player.playing,
    });
    if (!res.ok) {
      get().showToast(res.error.message, 'error');
      return null;
    }
    set({ player: res.data });
    return res.data;
  },

  async playSeek(positionMs) {
    const player = get().player;
    if (!player) return null;
    const res = await invokePort('play.seek', {
      playerId: player.id,
      positionMs: Math.max(0, Math.round(positionMs)),
    });
    if (!res.ok) {
      get().showToast(res.error.message, 'error');
      return null;
    }
    set({ player: res.data });
    return res.data;
  },

  async playTrack(track) {
    const player = get().player;
    if (!player) return null;
    const res = await invokePort('play.track', { playerId: player.id, track });
    if (!res.ok) {
      get().showToast(res.error.message, 'error');
      return null;
    }
    set({ player: res.data });
    return res.data;
  },

  async playTour(action, entryIds) {
    const meetingId = currentMeetingIdOf(get());
    if (!meetingId) return null;
    const ids = entryIds ?? get().entries.filter((e) => e.kind === 'highlight').sort((a, b) => a.timeMs - b.timeMs).map((e) => e.id);
    const res = await invokePort('play.tour', { meetingId, entryIds: ids, action });
    if (!res.ok) {
      if (action !== 'stop') get().showToast(res.error.message, 'error');
      return null;
    }
    set({ player: res.data });
    return res.data;
  },

  async archiveSync() {
    const st = get();
    const meetingId = currentMeetingIdOf(st);
    const meeting = st.detail?.meeting;
    const doc = st.doc;
    if (!meetingId || !meeting || !doc) {
      const e = '没有可同步的逐字稿';
      get().showBanner(`归档未更新。${e}`, 'error');
      return { ok: false, error: e };
    }
    const configured = Boolean(st.preferences?.archiveDir);
    set({ archiveBusy: true });
    let res;
    try {
      if (!configured) {
        const pick = await invokePort('dialog.pick', { purpose: 'archive' });
        if (!pick.ok) {
          set({ archiveBusy: false });
          get().showBanner(`归档未更新。${pick.error.message}`, 'error');
          return { ok: false, error: pick.error.message };
        }
        if (pick.data === null) {
          set({ archiveBusy: false });
          return { ok: true, cancelled: true };
        }
        res = await invokePort('archive.folder', { folderGrant: pick.data, syncMeetingId: meetingId });
      } else {
        res = await invokePort('archive.sync', { meetingId, versionId: doc.id });
      }
    } finally {
      set({ archiveBusy: false });
    }
    if (!res.ok) {
      const msg = `归档未更新。${res.error.message}`;
      get().showBanner(msg, 'error');
      return { ok: false, error: msg };
    }
    const archive = res.data;
    set({ archive });
    const prefs = get().preferences;
    if (prefs && archive.directory && prefs.archiveDir !== archive.directory) {
      set({ preferences: { ...prefs, archiveDir: archive.directory } });
    }
    if (archive.status === 'synced' || archive.status === 'configured') {
      const file = archive.path ? lastPathSegment(archive.path) : `${meeting.title}.md`;
      get().showToast(`已归档「${file}」`, 'success');
      return { ok: true };
    }
    const reason = archive.reason ?? (archive.status === 'conflict' ? '归档笔记有手动修改，原文件已保留。' : 'Obsidian 同步失败。');
    get().showBanner(`归档未更新。${reason}`, 'error');
    return { ok: false, error: reason };
  },

  async chooseArchiveFolder() {
    const pick = await invokePort('dialog.pick', { purpose: 'archive' });
    if (!pick.ok) return { ok: false, error: pick.error.message };
    if (pick.data === null) return { ok: true, cancelled: true };
    set({ archiveBusy: true });
    const res = await invokePort('archive.folder', { folderGrant: pick.data });
    set({ archiveBusy: false });
    if (!res.ok) {
      get().showToast(`无法保存归档位置：${res.error.message}`, 'error');
      return { ok: false, error: res.error.message };
    }
    set({ archive: res.data });
    const prefs = get().preferences;
    if (prefs && res.data.directory) set({ preferences: { ...prefs, archiveDir: res.data.directory } });
    return { ok: true };
  },

  async openArchiveNote() {
    const meetingId = currentMeetingIdOf(get()) ?? undefined;
    const res = await invokePort('shell.reveal', { kind: 'archive', ...(meetingId ? { meetingId } : {}) });
    if (!res.ok) get().showToast(`无法打开归档笔记。${res.error.message}`, 'error');
  },

  async revealMeetingFolder(meetingId) {
    const id = meetingId ?? currentMeetingIdOf(get()) ?? undefined;
    const res = await invokePort('shell.reveal', { kind: 'meeting', ...(id ? { meetingId: id } : {}) });
    if (!res.ok) get().showToast(`无法打开录音目录：${res.error.message}`, 'error');
  },

  async revealEntry(kind, entryId) {
    const meetingId = currentMeetingIdOf(get()) ?? undefined;
    const res = await invokePort('shell.reveal', {
      kind,
      ...(meetingId ? { meetingId } : {}),
      entryId,
    });
    if (!res.ok) {
      get().showToast(kind === 'image' ? `无法打开截图。${res.error.message}` : `无法在资源管理器中显示。${res.error.message}`, 'error');
    }
  },

  async copy(kind, meetingId, targetId, toastText) {
    const res = await invokePort('clipboard.copy', {
      kind,
      meetingId,
      ...(targetId ? { targetId } : {}),
    });
    if (res.ok) get().showToast(toastText, 'success');
    else get().showToast(`复制失败：${res.error.message}`, 'error');
  },

  async copyText(text, toastText) {
    const res = await invokeExtension('clipboard.copyText', { text });
    if (res.ok) get().showToast(toastText, 'success');
    else get().showToast(`复制失败：${res.error.message}`, 'error');
  },

  async openSettings(tab) {
    const res = await invokePort('app.activate', { target: { name: 'settings', ...(tab ? { tab } : {}) } });
    if (!res.ok) get().showToast(res.error.message, 'error');
  },

  async openLibrary(tab) {
    const res = await invokePort('app.activate', { target: { name: 'library', ...(tab ? { tab } : {}) } });
    if (!res.ok) get().showToast(res.error.message, 'error');
  },

  async openGuideFromSettings() {
    const res = await invokePort('app.activate', { target: { name: 'guide', tab: '1' } });
    if (!res.ok) get().showToast(res.error.message, 'error');
  },

  openGuide(step = 1) {
    set({ guideStep: Math.max(1, Math.min(8, step)) });
  },

  closeGuide() {
    set({ guideStep: null });
    get().markGuideShown();
  },

  markGuideShown() {
    rememberGuideSeenLocally();
    set({ guidePending: false });
    void invokeExtension('guide.dismiss', { shown: true }).catch(() => undefined);
  },

  setInspectorOpen(open) {
    set({ inspectorOpen: open });
  },

  toggleInspector() {
    set({ inspectorOpen: !get().inspectorOpen });
  },

  setSidebarCollapsed(collapsed) {
    set({ sidebarCollapsed: collapsed });
  },

  setSidebarWidth(width) {
    set({ sidebarWidth: Math.max(220, Math.min(340, Math.round(width))) });
  },

  setPreferences(preferences) {
    set({ preferences: preferences ? { ...(preferences as ExtendedPreferences) } : null });
  },

  setAssets(assets) {
    set({ assets });
  },

  setTemplates(templates) {
    set({ templates });
  },

  setProfiles(profiles) {
    set({ profiles });
  },

  setCatalog(catalog) {
    set({ catalog });
  },

  setArchive(archive) {
    set({ archive });
  },

  setHotkeyIssue(issue) {
    set({ hotkeyIssue: issue });
  },

  setEnrollment(enrollment) {
    set({ enrollment });
  },

  async startEnrollment(name) {
    if (get().enrollment?.active) return { ok: true };
    const clean = name.trim();
    enrollCancelRequested = false;
    set({ enrollNotice: null });
    const consent = await invokePort('consent.issue', {
      purpose: 'voice',
      target: 'voiceprint',
      scope: '本地声纹与本人采样',
    });
    if (!consent.ok) {
      set({ enrollNotice: consent.error.message });
      return { ok: false, error: consent.error };
    }
    if (consent.data === null) {
      const e = faultOf('未同意录制声纹，已取消。', 'NO_CONSENT');
      set({ enrollNotice: e.message });
      return { ok: false, error: e };
    }
    const res = await invokePort('voice.enroll', { action: 'start', name: clean, consentId: consent.data });
    if (!res.ok) {
      set({ enrollNotice: res.error.message });
      return { ok: false, error: res.error };
    }
    set({ enrollment: res.data });
    startEnrollPolling();
    return { ok: true };
  },

  async cancelEnrollment() {
    enrollCancelRequested = true;
    stopEnrollPolling();
    const res = await invokePort('voice.enroll', { action: 'cancel' });
    if (res.ok) set({ enrollment: res.data, enrollNotice: '已取消声纹录制。' });
    else set({ enrollNotice: res.error.message });
  },

  async forgetProfile(profileId) {
    const res = await invokePort('voice.forget', { profileId, confirm: true });
    if (!res.ok) {
      get().showToast(`无法删除声纹：${res.error.message}`, 'error');
      return { ok: false, error: res.error };
    }
    await get().refreshVoice();
    get().showToast('已删除本机声纹', 'success');
    return { ok: true };
  },

  showToast(text, kind = 'success', options) {
    const toast: ToastState = {
      id: ++toastSeq,
      text,
      kind,
      ...(options?.undoLabel ? { undoLabel: options.undoLabel } : {}),
      ...(options?.onUndo ? { onUndo: options.onUndo } : {}),
    };
    const current = get().toast;
    // 撤销条优先于普通 Toast：撤销未结束前，新的普通提示排队。
    if (current && current.kind === 'undo' && kind !== 'undo') {
      set({ queuedToasts: [...get().queuedToasts, toast] });
      return;
    }
    toastTimer = clearTimer(toastTimer);
    set({ toast });
    scheduleToastDismiss(toast);
  },

  dismissToast() {
    toastTimer = clearTimer(toastTimer);
    advanceToast();
  },

  showBanner(text, kind = 'error') {
    set({ banner: { text, kind } });
  },

  dismissBanner() {
    set({ banner: null });
  },

  askConfirm(options) {
    return new Promise<boolean>((resolve) => {
      const existing = get().confirm;
      if (existing) existing.resolve(false);
      set({ confirm: { ...options, resolve } });
    });
  },

  resolveConfirm(value) {
    const current = get().confirm;
    if (!current) return;
    set({ confirm: null });
    current.resolve(value);
  },
}));

function formatClockLocal(ms: number): string {
  const total = Math.max(0, Math.floor((Number.isFinite(ms) ? ms : 0) / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const p = (n: number): string => (n < 10 ? `0${n}` : String(n));
  return h > 0 ? `${h}:${p(m)}:${p(s)}` : `${p(m)}:${p(s)}`;
}

function scheduleToastDismiss(toast: ToastState): void {
  const duration = toast.kind === 'undo' ? 8000 : toast.kind === 'error' ? 4000 : toast.kind === 'info' ? 3000 : 2200;
  toastTimer = setTimeout(() => {
    const current = useAppStore.getState().toast;
    if (!current || current.id !== toast.id) return;
    advanceToast();
  }, duration);
}

function advanceToast(): void {
  const queue = useAppStore.getState().queuedToasts;
  const next = queue[0] ?? null;
  useAppStore.setState({ toast: next, queuedToasts: next ? queue.slice(1) : [] });
  if (next) scheduleToastDismiss(next);
}

/* ------------------------------ 投票与轮询（事件之外的兜底） ------------------------------ */

function startPollers(): void {
  for (const timer of pollTimers) clearInterval(timer);
  pollTimers = [];
  const kind = useAppStore.getState().windowKind;
  if (kind === 'main' || kind === 'hud') {
    pollTimers.push(
      setInterval(() => {
        const st = useAppStore.getState();
        if (!st.session || !st.booted) return;
        void invokePort('record.status', {}).then((res) => {
          if (!res.ok) return;
          const cur = useAppStore.getState();
          if (res.data) {
            if (cur.session?.id === res.data.id) useAppStore.setState({ session: res.data });
          } else if (cur.session) {
            useAppStore.setState({ session: null, liveEntries: [] });
            scheduleMeetingsRefresh(100);
            scheduleJobsRefresh(100);
          }
        });
      }, 1000),
    );
  }
  if (kind === 'main') {
    pollTimers.push(
      setInterval(() => {
        const st = useAppStore.getState();
        if (!st.player?.playing || !st.booted) return;
        void invokePort('play.status', {}).then((res) => {
          if (res.ok && res.data) useAppStore.setState({ player: res.data });
        });
      }, 600),
    );
    pollTimers.push(
      setInterval(() => {
        const st = useAppStore.getState();
        if (!st.booted) return;
        const active = st.jobs.filter((j) => !isTerminal(j.stage));
        if (active.length === 0) return;
        const before = active.map((j) => `${j.id}:${j.stage}:${j.attempt}`).join('|');
        void useAppStore.getState().refreshJobs().then(() => {
          const afterJobs = useAppStore.getState().jobs.filter((j) => !isTerminal(j.stage));
          const after = afterJobs.map((j) => `${j.id}:${j.stage}:${j.attempt}`).join('|');
          if (before !== after) {
            scheduleDetailRefresh(80);
            scheduleMeetingsRefresh(100);
          }
        });
      }, 1500),
    );
  }
  if (kind === 'preferences' || kind === 'main') {
    pollTimers.push(
      setInterval(() => {
        const st = useAppStore.getState();
        if (!st.booted) return;
        if (!st.assets.some((a) => a.state === 'downloading' || a.state === 'verifying')) return;
        void invokePort('assets.scan', {}).then((res) => {
          if (res.ok) useAppStore.setState({ assets: res.data });
        });
      }, 900),
    );
  }
}

function startEnrollPolling(): void {
  stopEnrollPolling();
  enrollTimer = setInterval(() => {
    void (async () => {
      const res = await invokePort('voice.enroll', { action: 'status' });
      if (!res.ok) return;
      useAppStore.setState({ enrollment: res.data });
      if (!res.data.active) {
        stopEnrollPolling();
        const st = useAppStore.getState();
        if (enrollCancelRequested) {
          useAppStore.setState({ enrollNotice: '已取消声纹录制。' });
        } else if (res.data.error) {
          useAppStore.setState({ enrollNotice: res.data.error.message || '没有录到完整的声纹样本，请重试。' });
        } else {
          void st.refreshVoice();
          const latest = useAppStore.getState().profiles;
          const profile = latest[latest.length - 1];
          useAppStore.setState({
            enrollNotice: profile ? `已保存「${profile.name}」的声纹样本，待跨会议验证。` : '已保存声纹样本。',
          });
        }
      }
    })();
  }, 350);
}

function stopEnrollPolling(): void {
  if (enrollTimer) {
    clearInterval(enrollTimer);
    enrollTimer = null;
  }
}

/** 仅测试使用：清理模块级计时器与订阅，重置 store 数据（保留 actions）。 */
export function resetAppStoreForTests(): void {
  initPromise = null;
  appliedSeq = 0;
  bufferedEvents = [];
  if (unlisten) {
    try {
      unlisten();
    } catch {
      /* ignore */
    }
  }
  unlisten = null;
  for (const timer of pollTimers) clearInterval(timer);
  pollTimers = [];
  stopEnrollPolling();
  for (const timer of [toastTimer, detailRefreshTimer, meetingsRefreshTimer, jobsRefreshTimer, sessionRefreshTimer, playRefreshTimer, liveRefreshTimer, bootstrapRefreshTimer, settingsRefreshTimer, skillsRefreshTimer, catalogRefreshTimer, voiceRefreshTimer]) {
    if (timer) clearTimeout(timer);
  }
  toastTimer = null;
  detailRefreshTimer = null;
  meetingsRefreshTimer = null;
  jobsRefreshTimer = null;
  sessionRefreshTimer = null;
  playRefreshTimer = null;
  liveRefreshTimer = null;
  bootstrapRefreshTimer = null;
  settingsRefreshTimer = null;
  skillsRefreshTimer = null;
  catalogRefreshTimer = null;
  voiceRefreshTimer = null;
  inFlightDetailRefresh = false;
  detailRefreshAgain = false;
  enrollCancelRequested = false;
  useAppStore.setState(initialData());
}

/** 供测试与辅助模块使用的纯函数重导出（避免测试直接依赖内部实现）。 */
export const __storeTestHelpers = {
  mergeJobs,
  mergeMinutes,
  isMainRecordingPhase,
  currentMeetingIdOf,
};
