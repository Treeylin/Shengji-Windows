import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { invokePort } from '@/api/bridge';
import type { Citation, Doc, Entry, Model, Segment, Track } from '@/api/contracts';
import type { SegmentExt, SegmentReview } from '@/api/extensions';
import { formatClock, formatDateTime, formatDuration, meetingSourceLabel, summaryTargetHost, trackLabel } from '@/lib/format';
import { failureBannerMessage, faultMessage, isNeedsConfirmation, needsConfirmationConfirmOptions } from '@/lib/fault';
import { resolveCitation } from '@/lib/evidence';
import { isEditableTarget } from '@/lib/escape';
import { reviewRange, sortEntries, buildTranscriptView, buildFilterCounts, computeTranscriptLayout, findActiveSegment } from '@/lib/transcript';
import { useAppStore } from '@/store/app';
import { Icon } from '@/components/icons';
import { Banner, Button, EmptyState, IconButton, Menu, Popup, Spinner, cx } from '@/components/ui';
import { Transcript, type EntryAction, type ReviewChoice } from './Transcript';
import { PlayerDock } from './PlayerDock';
import { Inspector } from './Inspector';
import { MinutesPage } from './MinutesPage';
import { SpeakerMenu, ManagePeople } from './SpeakerMenu';
import { EchoReviewDialog, ReplaceDialog, NoteEditDialog, TermConfirmDialog, EventNavigator, ImageViewer, type ReplaceRequestState, type ReplaceAppliedInfo, type TermConfirmRequest } from './Dialogs';
import type { Filter } from '@/lib/transcript';

interface PendingLocate {
  kind: 'segment' | 'entry';
  id: string;
  play?: { track: Track; positionMs: number; stopMs?: number };
  message?: string;
  flashMs: number;
}

interface ReplaceDialogState extends ReplaceRequestState {
  key: string;
}

interface ContextMenuState {
  rect: DOMRect;
  segment: SegmentExt;
  selection: string;
}

function pointRect(x: number, y: number): DOMRect {
  return { left: x, top: y, right: x, bottom: y, width: 0, height: 0, x, y, toJSON: () => ({}) } as DOMRect;
}

function isActiveJob(stage: string): boolean {
  return stage !== 'complete' && stage !== 'failed' && stage !== 'cancelled';
}

function prefersReducedMotion(): boolean {
  try {
    return typeof window !== 'undefined' && Boolean(window.matchMedia?.('(prefers-reduced-motion: reduce)').matches);
  } catch {
    return false;
  }
}

const SIDE_FILTER_FALLBACK: Filter = { kind: 'all' };

export function MeetingPage(): JSX.Element {
  const route = useAppStore((s) => s.route);
  const detail = useAppStore((s) => s.detail);
  const detailLoading = useAppStore((s) => s.detailLoading);
  const detailError = useAppStore((s) => s.detailError);
  const doc = useAppStore((s) => s.doc);
  const docHistory = useAppStore((s) => s.docHistory);
  const segments = useAppStore((s) => s.segments);
  const entries = useAppStore((s) => s.entries);
  const minutes = useAppStore((s) => s.minutes);
  const minutesHistory = useAppStore((s) => s.minutesHistory);
  const jobs = useAppStore((s) => s.jobs);
  const profiles = useAppStore((s) => s.profiles);
  const templates = useAppStore((s) => s.templates);
  const preferences = useAppStore((s) => s.preferences);
  const assets = useAppStore((s) => s.assets);
  const player = useAppStore((s) => s.player);
  const session = useAppStore((s) => s.session);
  const viewedModel = useAppStore((s) => s.viewedModel);
  const imageUrls = useAppStore((s) => s.imageUrls);
  const imageErrors = useAppStore((s) => s.imageErrors);
  const inspectorOpen = useAppStore((s) => s.inspectorOpen);
  const archive = useAppStore((s) => s.archive);
  const archiveBusy = useAppStore((s) => s.archiveBusy);
  const banner = useAppStore((s) => s.banner);

  const meeting = detail?.meeting ?? null;
  const meetingId = route.name === 'transcript' || route.name === 'summary' ? route.meetingId : null;
  const isSummary = route.name === 'summary';

  const [filter, setFilter] = useState<Filter>(SIDE_FILTER_FALLBACK);
  const [follow, setFollow] = useState(true);
  const [followPaused, setFollowPaused] = useState(false);
  const [activeTrack, setActiveTrack] = useState<Track>('microphone');
  const [tour, setTour] = useState<{ entryIds: string[]; index: number } | null>(null);
  const [moreOpen, setMoreOpen] = useState(false);
  const [filterOpen, setFilterOpen] = useState(false);
  const [navOpen, setNavOpen] = useState(false);
  const [navAnchor, setNavAnchor] = useState<string | null>(null);
  const [flash, setFlash] = useState<{ id: string; kind: 'segment' | 'entry' } | null>(null);
  const [pendingLocate, setPendingLocate] = useState<PendingLocate | null>(null);
  const [speakerMenu, setSpeakerMenu] = useState<{ segmentId: string; anchorRect: DOMRect } | null>(null);
  const [manageOpen, setManageOpen] = useState(false);
  const [replaceReq, setReplaceReq] = useState<ReplaceDialogState | null>(null);
  const [noteEdit, setNoteEdit] = useState<Entry | null>(null);
  const [termConfirm, setTermConfirm] = useState<TermConfirmRequest | null>(null);
  const [echoReviewOpen, setEchoReviewOpen] = useState(false);
  const [lightbox, setLightbox] = useState<{ entryId: string } | null>(null);
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);
  const [lastReplacement, setLastReplacement] = useState<{ versionId: string; editId: string; token: string; count: number } | null>(null);
  const [incidentOpen, setIncidentOpen] = useState(false);
  const [innerWidth, setInnerWidth] = useState(900);
  const [editingTitle, setEditingTitle] = useState(false);
  const [titleDraft, setTitleDraft] = useState('');
  const [titleError, setTitleError] = useState<string | null>(null);
  const [ownerExpanded, setOwnerExpanded] = useState(false);

  const scrollRef = useRef<HTMLDivElement>(null);
  const scrollMemory = useRef<Record<string, number>>({});
  const programmaticScrollUntil = useRef(0);
  const titleInputRef = useRef<HTMLInputElement>(null);
  const titleCancelRef = useRef(false);
  const moreAnchorRef = useRef<HTMLSpanElement>(null);
  const filterAnchorRef = useRef<HTMLButtonElement>(null);
  const navAnchorRef = useRef<HTMLButtonElement>(null);
  const incidentAnchorRef = useRef<HTMLButtonElement>(null);
  const tourAdvancingRef = useRef(0);
  const replacedKeyRef = useRef(0);
  const autoCollapsedForInspector = useRef(false);

  // 窄窗（<1020）打开检查器时自动把侧栏收成 52 轨；关闭且此前是自动收起时恢复。
  useEffect(() => {
    const st = useAppStore.getState();
    if (inspectorOpen) {
      if (typeof window !== 'undefined' && window.innerWidth < 1020 && !st.sidebarCollapsed) {
        autoCollapsedForInspector.current = true;
        st.setSidebarCollapsed(true);
      }
    } else if (autoCollapsedForInspector.current) {
      autoCollapsedForInspector.current = false;
      st.setSidebarCollapsed(false);
    }
  }, [inspectorOpen]);

  const currentView = useMemo(() => {
    if (!doc || segments.length === 0 || !meeting) return null;
    return buildTranscriptView({
      segments,
      speakers: doc.speakers,
      entries,
      filter,
      marginMode: false,
      durationMs: meeting.durationMs,
    });
  }, [doc, segments, entries, filter, meeting]);

  const activeSegment = useMemo(() => {
    if (!meeting || !player || player.meetingId !== meeting.id) return null;
    return findActiveSegment(segments, player.positionMs, player.track);
  }, [meeting, player, segments]);
  const activeSegmentId = activeSegment?.id ?? null;

  const counts = useMemo(
    () => buildFilterCounts({ segments, speakers: doc?.speakers ?? [], entries }),
    [segments, doc, entries],
  );

  const hasSegments = segments.length > 0 && Boolean(doc);
  const hasMarginEntries = entries.some((e) => e.kind === 'screenshot' || e.kind === 'note');
  const W0 = Math.max(0, innerWidth - 80);
  const layout = useMemo(
    () =>
      computeTranscriptLayout({
        W: W0,
        segmentCount: segments.length,
        inspectorOpen,
        hasMarginEntries,
        hasTranscript: Boolean(doc && segments.length > 0),
        filter: isSummary ? { kind: 'all' } : filter,
      }),
    [W0, segments.length, inspectorOpen, hasMarginEntries, doc, filter, isSummary],
  );

  const toolsCompact = W0 < 760;
  const processingJobs = meeting ? jobs.filter((j) => j.meetingId === meeting.id && isActiveJob(j.stage)) : [];
  const locked = processingJobs.length > 0;
  const titleJob = meeting ? jobs.find((j) => j.meetingId === meeting.id && j.kind === 'title' && isActiveJob(j.stage)) : undefined;
  const reidentifyBusy = Boolean(meeting && jobs.some((j) => j.meetingId === meeting.id && j.kind === 'reidentify' && isActiveJob(j.stage)));
  const recordingThis = Boolean(session && meeting && session.meetingId === meeting.id && session.phase !== 'saving');
  const editLocked = locked || recordingThis;
  const selectedModel: Model = viewedModel ?? doc?.model ?? preferences?.model ?? 'senseVoice';
  const transcription = preferences?.transcription;
  const transcriptionConfigured = Boolean(transcription?.hasKey && transcription?.baseUrl);
  const qwenConfigured = transcriptionConfigured;
  const fireRedInstalled = assets.find((a) => a.id === 'fireRed')?.state === 'installed';
  const previousDoc = useMemo(() => {
    if (!doc) return null;
    const model = viewedModel ?? doc.model;
    return (
      [...docHistory]
        .filter((d) => d.model === model && d.id !== doc.id)
        .sort((a, b) => b.revision - a.revision)[0] ?? null
    );
  }, [doc, docHistory, viewedModel]);
  const archiveConfigured = Boolean(preferences?.archiveDir);
  const archiveStatus = archiveConfigured ? archive?.status ?? 'pending' : 'unconfigured';
  const showOpenArchive = Boolean(archive && (archive.path || archive.status === 'synced'));
  const screenshots = useMemo(() => sortEntries(entries.filter((e) => e.kind === 'screenshot')), [entries]);
  const navEntries = useMemo(() => sortEntries(entries.filter((e) => e.kind === 'note' || e.kind === 'screenshot')), [entries]);
  const highlightEntries = useMemo(() => sortEntries(entries.filter((e) => e.kind === 'highlight')), [entries]);
  const navIndex = navAnchor ? navEntries.findIndex((e) => e.id === navAnchor) : -1;
  const navUpDisabled = navIndex === 0;
  const navDownDisabled = navEntries.length === 0 || navIndex === navEntries.length - 1;

  /* ------------------------------ 重置状态 ------------------------------ */

  useEffect(() => {
    setFilter(SIDE_FILTER_FALLBACK);
    setFollowPaused(false);
    setTour(null);
    setNavAnchor(null);
    setFlash(null);
    setPendingLocate(null);
    setSpeakerMenu(null);
    setManageOpen(false);
    setReplaceReq(null);
    setNoteEdit(null);
    setTermConfirm(null);
    setLightbox(null);
    setContextMenu(null);
    setMoreOpen(false);
    setFilterOpen(false);
    setNavOpen(false);
    setIncidentOpen(false);
    setLastReplacement(null);
    setEditingTitle(false);
    setTitleError(null);
    setOwnerExpanded(false);
    tourAdvancingRef.current = 0;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [meetingId, viewedModel]);

  useEffect(() => {
    if (!meeting) return;
    const preferred: Track = meeting.tracks.includes('meeting') ? 'meeting' : meeting.tracks[0] ?? 'microphone';
    setActiveTrack(preferred);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [meeting?.id]);

  useEffect(() => {
    if (!player || !meeting || player.meetingId !== meeting.id) return;
    setActiveTrack(player.track);
  }, [player?.track, player?.meetingId, meeting]);

  useEffect(() => {
    if (meeting && activeTrack && !meeting.tracks.includes(activeTrack)) {
      setActiveTrack(meeting.tracks.includes('meeting') ? 'meeting' : meeting.tracks[0] ?? 'microphone');
    }
  }, [meeting, activeTrack]);

  /* ------------------------------ 尺寸 / 滚动 ------------------------------ */

  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const update = () => {
      const w = el.clientWidth;
      if (w > 0) setInnerWidth(w);
    };
    update();
    let ro: ResizeObserver | null = null;
    if (typeof ResizeObserver !== 'undefined') {
      ro = new ResizeObserver(update);
      ro.observe(el);
    }
    window.addEventListener('resize', update);
    return () => {
      ro?.disconnect();
      window.removeEventListener('resize', update);
    };
  }, [meetingId, detail?.meeting.id, inspectorOpen]);

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const key = route.name;
    if (key === 'transcript' || key === 'summary') {
      el.scrollTop = scrollMemory.current[key] ?? 0;
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [route.name, meetingId]);

  const handleScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    scrollMemory.current[route.name] = el.scrollTop;
    if (Date.now() < programmaticScrollUntil.current) return;
    if (route.name === 'transcript' && player && player.meetingId === meetingId && player.playing) {
      setFollowPaused(true);
    }
  };

  const scrollToActive = useCallback(() => {
    const el = scrollRef.current;
    if (!el || !activeSegmentId) return;
    const target = el.querySelector<HTMLElement>(`[data-seg-id="${activeSegmentId.replace(/"/g, '\\"')}"]`);
    if (!target) return;
    const rect = target.getBoundingClientRect();
    const box = el.getBoundingClientRect();
    if (rect.top < box.top + 96 || rect.bottom > box.bottom - 180) {
      programmaticScrollUntil.current = Date.now() + 1200;
      target.scrollIntoView({ block: 'center', behavior: prefersReducedMotion() ? 'auto' : 'smooth' });
    }
  }, [activeSegmentId]);

  useEffect(() => {
    if (route.name !== 'transcript' || !follow || followPaused || !player?.playing) return;
    if (player.meetingId !== meetingId || !activeSegmentId) return;
    scrollToActive();
  }, [activeSegmentId, follow, followPaused, player?.playing, player?.meetingId, meetingId, route.name, scrollToActive]);

  /* ------------------------------ 定位（引用 / 事件导航） ------------------------------ */

  useEffect(() => {
    if (!pendingLocate || route.name !== 'transcript') return;
    let cancelled = false;
    const raf = requestAnimationFrame(() => {
      const timer = window.setTimeout(() => {
        if (cancelled) return;
        const el = scrollRef.current;
        const selector =
          pendingLocate.kind === 'segment'
            ? `[data-locate-seg="${pendingLocate.id.replace(/"/g, '\\"')}"]`
            : `[data-locate-entry="${pendingLocate.id.replace(/"/g, '\\"')}"]`;
        const target = el?.querySelector<HTMLElement>(selector) ?? document.querySelector<HTMLElement>(selector);
        if (target) {
          programmaticScrollUntil.current = Date.now() + 1200;
          target.scrollIntoView({ block: 'center', behavior: prefersReducedMotion() ? 'auto' : 'smooth' });
        }
        setFlash({ id: pendingLocate.id, kind: pendingLocate.kind });
        const ms = pendingLocate.flashMs || 1400;
        window.setTimeout(() => {
          setFlash((cur) => (cur && cur.id === pendingLocate.id ? null : cur));
        }, ms);
        if (pendingLocate.play) {
          setTour(null);
          setActiveTrack(pendingLocate.play.track);
          void useAppStore
            .getState()
            .playStart(pendingLocate.play.track, pendingLocate.play.positionMs, pendingLocate.play.stopMs);
        } else if (pendingLocate.message) {
          useAppStore.getState().showToast(pendingLocate.message, 'info');
        }
        setPendingLocate(null);
      }, 50);
      return () => window.clearTimeout(timer);
    });
    return () => {
      cancelled = true;
      cancelAnimationFrame(raf);
    };
  }, [pendingLocate, route.name]);

  /* ------------------------------ 重点巡听 ------------------------------ */

  useEffect(() => {
    if (!tour || !player || !meeting || player.meetingId !== meeting.id) return;
    if (player.playing) return;
    const entry = entries.find((e) => e.id === tour.entryIds[tour.index]);
    if (!entry) {
      setTour(null);
      return;
    }
    const range = reviewRange(entry, meeting.durationMs);
    if (player.positionMs < range.endMs - 300) return;
    if (Date.now() < tourAdvancingRef.current) return;
    tourAdvancingRef.current = Date.now() + 500;
    if (tour.index + 1 < tour.entryIds.length) {
      const next = tour.index + 1;
      setTour({ entryIds: tour.entryIds, index: next });
      void useAppStore.getState().playTour('next', tour.entryIds);
    } else {
      setTour(null);
      void useAppStore.getState().playTour('stop', tour.entryIds);
      useAppStore.getState().showToast('重点回听完毕', 'success');
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tour, player?.playing, player?.positionMs, player?.meetingId, meeting, entries]);

  /* ------------------------------ 标题编辑 ------------------------------ */

  useEffect(() => {
    if (!editingTitle) return;
    const timer = window.setTimeout(() => {
      titleInputRef.current?.focus();
      titleInputRef.current?.select();
    }, 0);
    return () => window.clearTimeout(timer);
  }, [editingTitle]);

  const titleLocked = recordingThis || Boolean(titleJob);
  const titleLockReason = recordingThis ? '请在录音保存后修改名称' : titleJob ? 'AI 正在命名' : '修改会议名称';

  const startTitleEdit = () => {
    if (!meeting || titleLocked) return;
    titleCancelRef.current = false;
    setTitleDraft(meeting.title);
    setTitleError(null);
    setEditingTitle(true);
  };

  const commitTitle = async (): Promise<void> => {
    if (!meeting || !editingTitle) return;
    if (titleCancelRef.current) {
      titleCancelRef.current = false;
      return;
    }
    const raw = titleDraft;
    if (/\r|\n/.test(raw)) {
      setTitleError('会议名称只能使用一行文字。');
      return;
    }
    const clean = raw.trim();
    if (!clean) {
      setTitleError('会议名称不能为空。');
      return;
    }
    if (clean.length > 80) {
      setTitleError('会议名称最多 80 个字。');
      return;
    }
    if (clean === meeting.title) {
      setEditingTitle(false);
      setTitleError(null);
      return;
    }
    const res = await useAppStore.getState().renameMeeting(clean);
    if (!res.ok) {
      setTitleError(res.error?.message ?? '会议名称保存失败，请重试。');
      return;
    }
    setEditingTitle(false);
    setTitleError(null);
  };

  /* ------------------------------ 播放 / 记录操作 ------------------------------ */

  const endTourForManual = () => {
    if (tour) setTour(null);
  };

  const playSegment = (segment: Segment) => {
    endTourForManual();
    void useAppStore.getState().playStart(segment.track as Track, segment.startMs);
  };

  const pickTrackForTime = (timeMs: number): Track => {
    const covering = segments.find((s) => !s.hiddenEcho && s.startMs <= timeMs && timeMs < s.endMs);
    if (covering && meeting?.tracks.includes(covering.track)) return covering.track;
    if (meeting?.tracks.includes(activeTrack)) return activeTrack;
    return meeting?.tracks[0] ?? 'microphone';
  };

  const playEntryFrom = (entry: Entry) => {
    endTourForManual();
    void useAppStore.getState().playStart(pickTrackForTime(entry.timeMs), entry.timeMs);
  };

  const playHighlightEntry = (entry: Entry) => {
    if (!meeting) return;
    endTourForManual();
    const range = reviewRange(entry, meeting.durationMs);
    void useAppStore.getState().playStart(activeTrack, range.startMs, range.endMs);
  };

  const toggleTour = () => {
    if (!meeting) return;
    if (tour) {
      setTour(null);
      if (player && player.meetingId === meeting.id) void useAppStore.getState().playTour('stop');
      return;
    }
    const ids = highlightEntries.map((e) => e.id);
    if (ids.length === 0) return;
    setTour({ entryIds: ids, index: 0 });
    void useAppStore.getState().playTour('start', ids).then((p) => {
      if (!p) setTour(null);
    });
  };

  const jumpToEntry = (entry: Entry): void => {
    if (!meeting) return;
    const exists = entries.some((e) => e.id === entry.id);
    if (!exists) {
      useAppStore.getState().showToast('这条时间轴记录已变更，无法定位。', 'error');
      return;
    }
    setNavAnchor(entry.id);
    if (isSummary) useAppStore.getState().setMeetingTab('transcript');
    const visible = currentView?.visibleEntryIds.has(entry.id) ?? true;
    if (!visible) {
      setFilter(SIDE_FILTER_FALLBACK);
      useAppStore.getState().showToast('已解除当前筛选以定位', 'info');
    }
    setNavOpen(false);
    setPendingLocate({ kind: 'entry', id: entry.id, flashMs: 1800 });
  };

  const stepNav = (dir: -1 | 1): void => {
    if (navEntries.length === 0) return;
    const targetIndex = navIndex < 0 ? (dir < 0 ? navEntries.length - 1 : 0) : navIndex + dir;
    if (targetIndex < 0 || targetIndex >= navEntries.length) return;
    jumpToEntry(navEntries[targetIndex]);
  };

  const handleEvidenceJump = (citation: Citation): void => {
    if (!meeting || !doc) {
      useAppStore.getState().showToast('这条引用与当前逐字稿不一致，请核对原话。', 'error');
      return;
    }
    const resolved = resolveCitation(citation, {
      segments,
      entries,
      meetingTracks: meeting.tracks,
      activeTrack,
    });
    if (!resolved.ok) {
      useAppStore.getState().showToast(resolved.message, 'error');
      return;
    }
    const target = resolved.target;
    const isEntry = target.kind !== 'T';
    const targetId = isEntry ? target.targetId : target.targetId;
    const visible = currentView
      ? isEntry
        ? currentView.visibleEntryIds.has(targetId)
        : currentView.visibleSegmentIds.has(targetId)
      : true;
    if (!visible) {
      setFilter(SIDE_FILTER_FALLBACK);
      useAppStore.getState().showToast('已解除当前筛选以定位', 'info');
    }
    if (isEntry) setNavAnchor(targetId);
    if (isSummary) useAppStore.getState().setMeetingTab('transcript');
    if (target.track) setActiveTrack(target.track);
    setPendingLocate({
      kind: isEntry ? 'entry' : 'segment',
      id: targetId,
      ...(target.playable && target.track
        ? { play: { track: target.track, positionMs: target.positionMs } }
        : {}),
      ...(target.message ? { message: target.message } : {}),
      flashMs: 1400,
    });
  };

  const deleteEntryAction = async (entry: Entry): Promise<void> => {
    const res = await useAppStore.getState().deleteEntry(entry.id);
    if (res.ok && navAnchor === entry.id) setNavAnchor(null);
  };

  const deleteFromLightbox = async (entry: Entry): Promise<void> => {
    const shots = screenshots;
    const idx = shots.findIndex((e) => e.id === entry.id);
    const neighbor = shots.length > 1 ? shots[idx + 1] ?? shots[idx - 1] ?? null : null;
    const res = await useAppStore.getState().deleteEntry(entry.id);
    if (!res.ok) return;
    if (navAnchor === entry.id) setNavAnchor(null);
    if (neighbor) setLightbox({ entryId: neighbor.id });
    else setLightbox(null);
  };

  const onEntryAction = (action: EntryAction, entry: Entry): void => {
    if (!meeting) return;
    switch (action) {
      case 'play':
        playEntryFrom(entry);
        break;
      case 'highlight':
        playHighlightEntry(entry);
        break;
      case 'lightbox':
        setLightbox({ entryId: entry.id });
        break;
      case 'edit':
        setNoteEdit(entry);
        break;
      case 'delete':
        void deleteEntryAction(entry);
        break;
      case 'copy':
        void useAppStore.getState().copy('note', meeting.id, entry.id, '已复制笔记');
        break;
      default:
        break;
    }
  };

  /* ------------------------------ 替换 / 校对 ------------------------------ */

  const openReplaceFull = (search?: string): void => {
    const st = useAppStore.getState();
    if (!st.doc || st.doc.meetingId !== meetingId || !hasSegments) return;
    if (editLocked) return;
    const selected = search ?? '';
    replacedKeyRef.current += 1;
    setReplaceReq({
      key: `replace-${replacedKeyRef.current}`,
      scope: 'full',
      search: selected,
      versionId: st.doc.id,
      baseRevision: st.doc.revision,
      meetingId: st.doc.meetingId,
    });
  };

  const openReplaceSegment = (segmentId: string, search: string): void => {
    const st = useAppStore.getState();
    if (!st.doc || editLocked) return;
    replacedKeyRef.current += 1;
    setReplaceReq({
      key: `replace-${replacedKeyRef.current}`,
      scope: 'segment',
      segmentId,
      search,
      versionId: st.doc.id,
      baseRevision: st.doc.revision,
      meetingId: st.doc.meetingId,
    });
  };

  const onReplaceApplied = (newDoc: Doc, info: ReplaceAppliedInfo): void => {
    setReplaceReq(null);
    if (!meeting) return;
    setLastReplacement({ versionId: newDoc.id, editId: info.editId, token: info.token, count: info.count });
    void useAppStore.getState().applyDocResult(newDoc);
    useAppStore.getState().refreshMeeting();
    useAppStore.getState().showToast(`已替换 ${info.count} 处`, 'success');
  };

  const undoReplacement = async (): Promise<void> => {
    if (!lastReplacement || !doc) return;
    const state = useAppStore.getState();
    const res = await invokePort(
      'text.undo',
      { versionId: lastReplacement.versionId, editId: lastReplacement.editId },
      doc.id === lastReplacement.versionId ? doc.revision : undefined,
    );
    if (!res.ok) {
      if (res.error.code === 'NOT_FOUND') setLastReplacement(null);
      state.showToast(res.error.message, 'error');
      return;
    }
    setLastReplacement(null);
    await state.applyDocResult(res.data);
    state.refreshMeeting();
    state.showToast('已撤销上次替换', 'success');
  };

  const proofAction = async (): Promise<void> => {
    if (!doc || editLocked) return;
    const res = await invokePort('text.proof', { versionId: doc.id });
    if (!res.ok) {
      useAppStore.getState().showToast(res.error.message, 'error');
      return;
    }
    useAppStore.getState().showToast('正在按术语库校对…', 'info');
    await useAppStore.getState().refreshJobs();
  };

  const reidentifyAction = async (): Promise<void> => {
    if (!meeting || !doc || editLocked || reidentifyBusy) return;
    const res = await invokePort('speaker.reidentify', { meetingId: meeting.id, versionId: doc.id });
    if (!res.ok) {
      useAppStore.getState().showToast(res.error.message, 'error');
      return;
    }
    useAppStore.getState().showToast('正在重新识别说话人…', 'info');
    await useAppStore.getState().refreshJobs();
  };

  /* ------------------------------ 转写 / 恢复 / AI 命名 ------------------------------ */

  const canTranscribeModel = (model: Model): boolean => {
    if (!meeting || editLocked || meeting.tracks.length === 0) return false;
    if (model === 'fireRed' && !fireRedInstalled) return false;
    if (model === 'qwen' && !qwenConfigured) return false;
    return true;
  };

  const transcribeReasonFor = (model: Model): string | undefined => {
    if (!meeting || meeting.tracks.length === 0) return '这场录音没有可转写的音轨。';
    if (editLocked) return '转写或整理完成后才能操作。';
    if (model === 'fireRed' && !fireRedInstalled) return '请先下载 FireRedASR2，或选择内置的 SenseVoice。';
    if (model === 'qwen' && !qwenConfigured) return '请在「转写与纪要」填写百炼工作空间专属 HTTPS 地址与 API Key，或切回本机转写。';
    return undefined;
  };

  const transcribeAction = async (model: Model): Promise<void> => {
    if (!canTranscribeModel(model)) return;
    if (model === 'qwen' && selectedModel !== 'qwen') {
      await useAppStore.getState().selectModel('qwen');
    }
    const res = await useAppStore.getState().startTranscription(model);
    if (res.ok) {
      setFilter(SIDE_FILTER_FALLBACK);
      await useAppStore.getState().refreshJobs();
    }
  };

  const restoreAction = async (target: Doc): Promise<void> => {
    if (!meeting || editLocked) return;
    const ok = await useAppStore.getState().askConfirm({
      title: '恢复上一版逐字稿？',
      message: '当前版本会保留为历史版本；恢复后本场逐字稿将切换到上一版。建议先复制当前逐字稿。',
      confirmLabel: '恢复上一版',
      cancelLabel: '取消',
      icon: 'question',
      testId: 'restore-transcript-dialog',
    });
    if (!ok) return;
    const res = await useAppStore.getState().restoreTranscript(target.id);
    if (res.ok) {
      setLastReplacement(null);
      setNavAnchor(null);
      setFilter(SIDE_FILTER_FALLBACK);
    }
  };

  const aiTitleAction = async (): Promise<void> => {
    if (!meeting || editLocked || recordingThis || titleJob) return;
    if (!doc || segments.length === 0) return;
    if (meeting.manualTitle) {
      const ok = await useAppStore.getState().askConfirm({
        title: 'AI 重命名？',
        message: `根据逐字稿生成日期和主题，当前名称「${meeting.title}」会被替换。`,
        confirmLabel: 'AI 重命名',
        cancelLabel: '取消',
        icon: 'sparkles' as never,
        testId: 'ai-title-dialog',
      });
      if (!ok) return;
    }
    const res = await invokePort('meeting.title', { meetingId: meeting.id, allowOverwrite: true }, meeting.revision);
    if (!res.ok) {
      useAppStore.getState().showToast(res.error.message, 'error');
      return;
    }
    await useAppStore.getState().refreshJobs();
  };

  const deleteMeetingAction = async (): Promise<void> => {
    if (!meeting) return;
    const canDelete = !recordingThis && !locked && meeting.status !== 'saving';
    if (!canDelete) return;
    const ok = await useAppStore.getState().askConfirm({
      title: '删除录音？',
      message: `「${meeting.title}」的音频、逐字稿、纪要和时间轴资料会一并移到回收站。可在回收站中恢复；已归档到 Obsidian 的笔记会保留。`,
      confirmLabel: '移到回收站',
      cancelLabel: '取消',
      tone: 'danger',
      icon: 'trash',
      testId: 'delete-meeting-dialog',
    });
    if (!ok) return;
    await useAppStore.getState().deleteMeeting(meeting.id);
  };

  const archiveAction = async (): Promise<void> => {
    if (archiveBusy) return;
    const disabled = !hasSegments || editLocked || recordingThis;
    if (disabled) {
      useAppStore.getState().showToast(archiveDisabledReason ?? '暂时无法归档。', 'info');
      return;
    }
    await useAppStore.getState().archiveSync();
  };

  /* ------------------------------ 说话人 / 核对 ------------------------------ */

  const openSpeakerMenu = (segment: SegmentExt, rect: DOMRect): void => {
    if (editLocked) {
      useAppStore.getState().showToast('转写或整理完成后才能调整说话人。', 'info');
      return;
    }
    setSpeakerMenu({ segmentId: segment.id, anchorRect: rect });
  };

  const onOpenContextMenu = (segment: SegmentExt, event: React.MouseEvent, selection: string): void => {
    setContextMenu({ rect: pointRect(event.clientX, event.clientY), segment, selection });
  };

  const onReview = async (segment: SegmentExt, review: SegmentReview, choice: ReviewChoice, text?: string): Promise<void> => {
    if (!doc || !meeting) return;
    if (choice === 'amount') {
      openReplaceSegment(segment.id, review.original);
      return;
    }
    if (editLocked) return;
    const count = segments.filter((s) => s.display.includes(review.original)).length;
    const payload = {
      versionId: doc.id,
      segmentId: segment.id,
      reviewId: review.id,
      choice,
      ...(choice !== 'reject' && text ? { text } : {}),
    };
    const res = await invokePort('text.review', payload, doc.revision);
    if (!res.ok) {
      useAppStore.getState().showToast(res.error.message, 'error');
      return;
    }
    await useAppStore.getState().applyDocResult(res.data);
    useAppStore.getState().refreshMeeting();
    const message =
      choice === 'reject'
        ? `已确认本场 ${count} 段，保留原文（仅本场，不写入共享术语库）`
        : `已更新本场 ${count} 段，并保存到术语库`;
    useAppStore.getState().showToast(message, 'success');
  };

  const applyTermConfirm = async (text: string): Promise<{ ok: boolean; error?: string }> => {
    if (!termConfirm || !doc || editLocked) return { ok: false, error: '当前无法修改逐字稿。' };
    const choice = text.trim() === termConfirm.original ? 'reject' : 'manual';
    const count = segments.filter((s) => s.display.includes(termConfirm.original)).length;
    const res = await invokePort(
      'text.review',
      {
        versionId: doc.id,
        segmentId: termConfirm.segmentId,
        reviewId: termConfirm.reviewId,
        choice,
        ...(choice === 'manual' ? { text } : {}),
      },
      doc.revision,
    );
    if (!res.ok) return { ok: false, error: res.error.message };
    await useAppStore.getState().applyDocResult(res.data);
    useAppStore.getState().refreshMeeting();
    useAppStore.getState().showToast(
      choice === 'reject' ? `已确认本场 ${count} 段，保留原文（仅本场，不写入共享术语库）` : `已更新本场 ${count} 段，并保存到术语库`,
      'success',
    );
    return { ok: true };
  };

  const restoreEcho = async (segment: SegmentExt): Promise<void> => {
    if (!doc || !meeting || editLocked) return;
    const res = await invokePort(
      'transcript.echo',
      { meetingId: meeting.id, versionId: doc.id, segmentId: segment.id, restore: true },
      doc.revision,
    );
    if (!res.ok) {
      useAppStore.getState().showToast(res.error.message, 'error');
      return;
    }
    await useAppStore.getState().applyDocResult(res.data);
    useAppStore.getState().refreshMeeting();
    useAppStore.getState().showToast('已恢复到逐字稿', 'success');
  };

  const selectModelAction = async (model: Model): Promise<void> => {
    if (model === selectedModel || editLocked) return;
    endTourForManual();
    setPendingLocate(null);
    setFlash(null);
    setNavAnchor(null);
    await useAppStore.getState().selectModel(model);
  };

  /* ------------------------------ 快捷键 / 草稿 ------------------------------ */

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (!(event.ctrlKey || event.metaKey) || event.shiftKey || event.altKey) return;
      if (isEditableTarget(event.target)) return;
      if (typeof document !== 'undefined' && (document.body.hasAttribute('data-guide-open') || document.querySelector('[role="dialog"][aria-modal="true"]'))) {
        return;
      }
      const key = event.key.toLowerCase();
      if (key === 'h') {
        event.preventDefault();
        openReplaceFull();
      } else if (key === 'i') {
        event.preventDefault();
        useAppStore.getState().toggleInspector();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  });

  /* ------------------------------ 派生 UI 数据 ------------------------------ */

  const filterTitleText = (() => {
    switch (filter.kind) {
      case 'all':
        return '全部';
      case 'echoes':
        return '已隐藏的回声';
      case 'unconfirmed':
        return '待确认';
      case 'highlights':
        return '重点';
      case 'annotations':
        return '截图与笔记';
      case 'speaker':
        return doc?.speakers.find((s) => s.id === filter.speakerId)?.name ?? '说话人';
      case 'track':
        return trackLabel(filter.track);
      default:
        return '全部';
    }
  })();

  const applyFilter = (next: Filter): void => {
    setFilter(next);
    setNavAnchor(null);
    if (isSummary) useAppStore.getState().setMeetingTab('transcript');
    setFilterOpen(false);
  };

  const filterMenuItems = [
    { id: 'all', label: '全部', icon: 'list' as const, checked: filter.kind === 'all', onSelect: () => applyFilter(SIDE_FILTER_FALLBACK) },
    ...(counts.hiddenEchoes > 0
      ? [
          {
            id: 'echoes',
            label: '已隐藏的回声',
            icon: 'volume' as const,
            checked: filter.kind === 'echoes',
            onSelect: () => applyFilter({ kind: 'echoes' }),
          },
        ]
      : []),
    ...(counts.needsReview > 0
      ? [
          {
            id: 'unconfirmed',
            label: `待确认（${counts.needsReview}）`,
            icon: 'circleQuestion' as const,
            checked: filter.kind === 'unconfirmed',
            onSelect: () => applyFilter({ kind: 'unconfirmed' }),
          },
        ]
      : []),
    ...(counts.highlights > 0
      ? [
          {
            id: 'highlights',
            label: `重点（${counts.highlights}）`,
            icon: 'starFilled' as const,
            checked: filter.kind === 'highlights',
            onSelect: () => applyFilter({ kind: 'highlights' }),
          },
        ]
      : []),
    ...(counts.annotations > 0
      ? [
          {
            id: 'annotations',
            label: `截图、笔记与重点（${counts.annotations}）`,
            icon: 'image' as const,
            checked: filter.kind === 'annotations',
            onSelect: () => applyFilter({ kind: 'annotations' }),
          },
        ]
      : []),
    ...(doc?.speakers.some((s) => (counts.speakerCounts.get(s.id) ?? 0) > 0)
      ? [
          { id: 'speaker-heading', heading: '说话人' },
          ...doc!.speakers
            .filter((s) => (counts.speakerCounts.get(s.id) ?? 0) > 0)
            .map((s) => ({
              id: `speaker-${s.id}`,
              label: s.name,
              icon: 'user' as const,
              checked: filter.kind === 'speaker' && filter.speakerId === s.id,
              onSelect: () => applyFilter({ kind: 'speaker', speakerId: s.id }),
            })),
        ]
      : []),
    ...(meeting && meeting.tracks.length > 1
      ? [
          { id: 'track-heading', heading: '音轨' },
          ...meeting.tracks.map((track) => ({
            id: `track-${track}`,
            label: trackLabel(track),
            icon: 'wave' as const,
            checked: filter.kind === 'track' && filter.track === track,
            onSelect: () => applyFilter({ kind: 'track', track }),
          })),
        ]
      : []),
  ];

  const noteCount = navEntries.filter((e) => e.kind === 'note').length;
  const shotCount = navEntries.filter((e) => e.kind === 'screenshot').length;
  const navTitle = [noteCount > 0 ? `${noteCount} 笔记` : null, shotCount > 0 ? `${shotCount} 截图` : null].filter(Boolean).join(' · ');
  const navChipLabel = navIndex >= 0 ? `${navIndex + 1}/${navEntries.length} · ${navTitle}` : navTitle;
  const followActive = follow && !followPaused;
  const tourActive = Boolean(tour);

  const moreItems = (() => {
    if (!meeting) return [];
    const transcriptCopyDisabled = !hasSegments;
    const transcriptCopyReason = transcriptCopyDisabled ? '还没有逐字稿' : undefined;
    const findReplaceDisabled = !hasSegments || editLocked;
    const findReplaceReason = !hasSegments ? '还没有逐字稿' : editLocked ? '转写或整理完成后才能操作' : undefined;
    const proofDisabled = !hasSegments || editLocked;
    const qwenDocHere = doc?.model === 'qwen';
    const localModelLabel = selectedModel === 'qwen' ? '' : doc?.model === selectedModel ? '重新转写' : '开始转写';
    const aiTitleDisabled = !hasSegments || editLocked || recordingThis;
    const aiTitleReason = !hasSegments ? '转写后才能 AI 重命名' : recordingThis ? '录音保存后再改' : editLocked ? '转写或整理完成后才能重新命名' : undefined;
    const canDelete = !recordingThis && !locked && meeting.status !== 'saving';
    const deleteReason = recordingThis ? '录音中，无法删除。' : !canDelete ? '请在录音保存或整理完成后删除。' : undefined;
    const items: import('@/components/ui').MenuItem[] = [
      { id: 'heading-copy', heading: '复制' },
      {
        id: 'copy-transcript',
        label: '复制逐字稿',
        icon: 'copy',
        disabled: transcriptCopyDisabled,
        disabledReason: transcriptCopyReason,
        onSelect: () => void useAppStore.getState().copy('corrected', meeting.id, undefined, '已复制逐字稿'),
      },
      {
        id: 'copy-raw',
        label: '复制原始逐字稿',
        icon: 'copy',
        disabled: transcriptCopyDisabled,
        disabledReason: transcriptCopyReason,
        onSelect: () => void useAppStore.getState().copy('raw', meeting.id, undefined, '已复制原始逐字稿'),
      },
      { id: 'sep-a', separator: true },
      { id: 'heading-proof', heading: '校对' },
      {
        id: 'find-replace',
        label: '查找替换…',
        icon: 'search',
        shortcut: 'Ctrl+H',
        disabled: findReplaceDisabled,
        disabledReason: findReplaceReason,
        onSelect: () => openReplaceFull(),
      },
      {
        id: 'glossary-proof',
        label: '按术语库重新校对',
        icon: 'bookOpen',
        disabled: proofDisabled,
        disabledReason: proofDisabled ? (hasSegments ? '转写或整理完成后才能操作' : '还没有逐字稿') : undefined,
        onSelect: () => void proofAction(),
      },
      ...(lastReplacement
        ? [
            {
              id: 'undo-replace',
              label: '撤销上次批量替换',
              icon: 'undo' as const,
              disabled: editLocked,
              disabledReason: editLocked ? '转写或整理完成后才能操作' : undefined,
              onSelect: () => void undoReplacement(),
            },
          ]
        : []),
      { id: 'sep-b', separator: true },
      { id: 'heading-redo', heading: '重做' },
      ...(selectedModel === 'qwen'
        ? [
            {
              id: 'transcribe-current',
              label: qwenDocHere ? '重新校对 Qwen 逐字稿' : '用 Qwen 云端转写',
              icon: 'cloud' as const,
              disabled: !canTranscribeModel('qwen'),
              disabledReason: transcribeReasonFor('qwen'),
              onSelect: () => void transcribeAction('qwen'),
            },
          ]
        : [
            {
              id: 'transcribe-current',
              label: localModelLabel,
              icon: 'refresh' as const,
              disabled: !canTranscribeModel(selectedModel),
              disabledReason: transcribeReasonFor(selectedModel),
              onSelect: () => void transcribeAction(selectedModel),
            },
            {
              id: 'transcribe-qwen',
              label: qwenDocHere ? '重新校对 Qwen 逐字稿' : '用 Qwen 云端转写',
              icon: 'cloud' as const,
              disabled: !canTranscribeModel('qwen'),
              disabledReason: transcribeReasonFor('qwen'),
              onSelect: () => void transcribeAction('qwen'),
            },
          ]),
      {
        id: 'reidentify',
        label: '重新识别说话人',
        icon: 'personWave',
        disabled: !hasSegments || editLocked,
        disabledReason: !hasSegments ? '转写后才能重新识别说话人' : editLocked ? '转写或整理完成后才能操作' : undefined,
        onSelect: () => void reidentifyAction(),
      },
      ...(previousDoc
        ? [
            {
              id: 'restore-transcript',
              label: '恢复上一版逐字稿',
              icon: 'history' as const,
              disabled: editLocked,
              disabledReason: editLocked ? '转写或整理完成后才能操作' : undefined,
              onSelect: () => void restoreAction(previousDoc),
            },
          ]
        : []),
      {
        id: 'ai-title',
        label: 'AI 重命名',
        icon: 'sparkles',
        disabled: aiTitleDisabled,
        disabledReason: aiTitleReason,
        onSelect: () => void aiTitleAction(),
      },
      { id: 'sep-c', separator: true },
      { id: 'heading-file', heading: '文件' },
      ...(showOpenArchive
        ? [
            {
              id: 'open-archive',
              label: '打开归档笔记',
              icon: 'fileText' as const,
              onSelect: () => void useAppStore.getState().openArchiveNote(),
            },
          ]
        : []),
      {
        id: 'open-folder',
        label: '打开本场录音目录',
        icon: 'folderOpen',
        onSelect: () => void useAppStore.getState().revealMeetingFolder(meeting.id),
      },
      { id: 'sep-d', separator: true },
      {
        id: 'delete-meeting',
        label: '删除录音',
        icon: 'trash',
        danger: true,
        disabled: !canDelete,
        disabledReason: deleteReason,
        onSelect: () => void deleteMeetingAction(),
      },
    ];
    return items;
  })();

  /* ------------------------------ 渲染辅助 ------------------------------ */

  const recordingPill =
    session ? (
      <button
        type="button"
        className="recording-return"
        data-testid="recording-return"
        data-tip="回到正在进行的录音"
        onClick={() => useAppStore.getState().goLive()}
      >
        <span className="recording-dot" aria-hidden="true" />
        <span>{session.phase === 'saving' ? '正在保存' : `录音中 ${formatClock(session.timeMs)}`}</span>
      </button>
    ) : null;

  const archiveDisabledReason = !hasSegments
    ? '还没有可归档的逐字稿'
    : recordingThis
      ? '录音完成后才能归档'
      : editLocked
        ? '转写或整理完成后才能归档'
        : undefined;
  // 顶栏按钮是“把当前会议归档到已选文件夹”，不是去设置文件夹。
  // 未选择文件夹时点它会先选文件夹，选定后直接写入归档；已选择时立即同步。
  const archiveFolderName = (preferences?.archiveDir ?? '').split(/[\\/]/).filter(Boolean).pop() ?? '';
  const archiveTip = archiveDisabledReason ?? (archiveConfigured ? `归档到 ${archiveFolderName || '已选文件夹'}` : '选择归档文件夹并归档');
  const archiveLabel = archiveConfigured ? '立即更新归档' : '归档';

  const titleArea = meeting ? (
    <div className="meeting-head">
      <div className="meeting-title-row">
        {editingTitle ? (
          <div className="title-edit-wrap">
            <input
              ref={titleInputRef}
              className="title-input"
              data-testid="title-input"
              aria-label="会议名称"
              value={titleDraft}
              onChange={(event) => setTitleDraft(event.target.value)}
              onBlur={() => void commitTitle()}
              onKeyDown={(event) => {
                if (event.nativeEvent.isComposing || event.keyCode === 229) return;
                if (event.key === 'Enter') {
                  event.preventDefault();
                  void commitTitle();
                } else if (event.key === 'Escape') {
                  event.preventDefault();
                  event.stopPropagation();
                  titleCancelRef.current = true;
                  setEditingTitle(false);
                  setTitleError(null);
                }
              }}
            />
          </div>
        ) : (
          <h1 className="meeting-title" data-testid="meeting-title" onDoubleClick={startTitleEdit} title={meeting.title}>
            {meeting.title}
          </h1>
        )}
        <span className="title-actions">
          <IconButton
            icon="copy"
            label="复制会议名称"
            tip="复制会议名称"
            iconSize={14}
            tone="ghost"
            onClick={() => void useAppStore.getState().copy('title', meeting.id, undefined, '已复制会议名称')}
            data-testid="copy-title"
          />
          <IconButton
            icon="pencil"
            label={titleLocked ? titleLockReason : '修改会议名称'}
            tip={titleLocked ? titleLockReason : '修改会议名称'}
            iconSize={14}
            tone="ghost"
            disabled={titleLocked}
            onClick={startTitleEdit}
            data-testid="edit-title"
          />
        </span>
        {titleJob ? (
          <span className="title-ai-hint" data-testid="title-ai-hint">
            <Spinner size={12} />
            AI 正在命名
          </span>
        ) : null}
      </div>
      {titleError ? (
        <div className="inline-error title-error" role="alert" data-testid="title-error">
          <Icon name="warning" size={14} />
          {titleError}
        </div>
      ) : null}
      <div className="meeting-meta" data-testid="meeting-meta">
        <span className="meta-item" data-tip={formatDateTime(meeting.startedAt, { year: true })}>
          <Icon name="clock" size={14} />
          {formatDateTime(meeting.startedAt)}
        </span>
        <span className="meta-item">
          <Icon name="history" size={14} />
          {formatDuration(meeting.durationMs)}
        </span>
        <span className="meta-item">
          <Icon name={meeting.source === 'feishu' ? 'users' : meeting.source === 'imported' ? 'importAudio' : meeting.source === 'tencent' ? 'monitor' : 'mic'} size={14} />
          {meetingSourceLabel(meeting.source)}
        </span>
        {screenshots.length > 0 ? (
          <span className="meta-item">
            <Icon name="camera" size={14} />
            {screenshots.length} 张截图
          </span>
        ) : null}
        {entries.filter((e) => e.kind === 'note').length > 0 ? (
          <span className="meta-item">
            <Icon name="note" size={14} />
            {entries.filter((e) => e.kind === 'note').length} 条笔记
          </span>
        ) : null}
        {highlightEntries.length > 0 ? (
          <span className="meta-item">
            <Icon name="star" size={14} />
            {highlightEntries.length} 个重点
          </span>
        ) : null}
        {(detail?.incidents.length ?? 0) > 0 ? (
          <button
            ref={incidentAnchorRef}
            type="button"
            className="meta-item meta-button"
            data-testid="incidents-button"
            data-tip="查看收音中断的时间点"
            onClick={() => setIncidentOpen((v) => !v)}
          >
            <Icon name="warning" size={14} />
            {detail?.incidents.length} 次中断
          </button>
        ) : null}
      </div>
      {meeting.status === 'interrupted' ? (
        <div className="recovered-note" data-testid="recovered-note">
          <Icon name="warning" size={15} />
          <span>这场录音曾异常结束，已恢复保存下来的部分，可以正常回听和转写。</span>
        </div>
      ) : null}
    </div>
  ) : null;

  const tabsRow = meeting ? (
    <div className="tab-row" data-testid="meeting-tabs">
      <div className="tabs" role="tablist" aria-label="会议详情页签">
        <button
          type="button"
          role="tab"
          aria-selected={!isSummary}
          className={cx('tab', !isSummary && 'is-selected')}
          data-testid="transcript-tab"
          data-tip="带时间点的逐字稿"
          onClick={() => {
            setMoreOpen(false);
            setFilterOpen(false);
            setNavOpen(false);
            useAppStore.getState().setMeetingTab('transcript');
          }}
        >
          逐字稿
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={isSummary}
          className={cx('tab', isSummary && 'is-selected')}
          data-testid="summary-tab"
          data-tip="AI 整理的会议纪要"
          onClick={() => {
            setMoreOpen(false);
            setFilterOpen(false);
            setNavOpen(false);
            useAppStore.getState().setMeetingTab('summary');
          }}
        >
          {processingJobs.some((j) => j.kind === 'minutes' || (j.kind === 'post_meeting' && (j.stage === 'analyzing' || j.stage === 'naming'))) ? (
            <Spinner size={12} />
          ) : (
            <Icon name="sparkles" size={14} />
          )}
          AI 纪要
        </button>
      </div>
      {hasSegments || entries.length > 0 ? (
        <div className="tools" data-testid="transcript-tools">
          {counts.highlights > 0 ? (
            <>
              <button
                type="button"
                className={cx('tool-pill', filter.kind === 'highlights' && 'is-active')}
                data-testid="highlight-pill"
                data-tip="只看重点标记前后的内容"
                onClick={() => applyFilter(filter.kind === 'highlights' ? SIDE_FILTER_FALLBACK : { kind: 'highlights' })}
              >
                <Icon name="starFilled" size={13} />
                {counts.highlights} 个重点
              </button>
              <button
                type="button"
                className={cx('tool-btn', tourActive && 'is-active')}
                data-testid="tour-toggle"
                data-tip="依次回听每个重点标记前 8 秒到后 12 秒"
                onClick={toggleTour}
              >
                <Icon name={tourActive ? 'wave' : 'play'} size={14} />
                {toolsCompact && !tourActive ? null : <span>{tourActive && tour ? `重点 ${tour.index + 1}/${tour.entryIds.length}` : '只听重点'}</span>}
              </button>
            </>
          ) : null}
          {counts.needsReview > 0 ? (
            <button
              type="button"
              className={cx('tool-pill', filter.kind === 'unconfirmed' && 'is-active')}
              data-testid="review-pill"
              data-tip="只看说话人、术语或金额待确认的段落"
              onClick={() => applyFilter(filter.kind === 'unconfirmed' ? SIDE_FILTER_FALLBACK : { kind: 'unconfirmed' })}
            >
              <Icon name="circleQuestion" size={13} />
              {counts.needsReview} 段待确认
            </button>
          ) : null}
          {navEntries.length > 0 ? (
            <span className="tool-nav">
              <IconButton
                icon="chevronUp"
                label={navUpDisabled ? '已经是第一条' : '上一条笔记或截图'}
                tip={navUpDisabled ? '已经是第一条' : '上一条笔记或截图'}
                iconSize={14}
                tone="ghost"
                disabled={navUpDisabled}
                onClick={() => stepNav(-1)}
                data-testid="event-nav-prev"
              />
              <button
                ref={navAnchorRef}
                type="button"
                className="tool-nav-chip"
                data-testid="event-nav-open"
                data-tip={navEntries.length > 0 ? '查看全部笔记和截图，点一条跳过去' : '没有笔记或截图'}
                onClick={() => setNavOpen((v) => !v)}
              >
                <Icon name="image" size={14} />
                <span>{navChipLabel}</span>
              </button>
              <IconButton
                icon="chevronDown"
                label={navDownDisabled ? '已经是最后一条' : '下一条笔记或截图'}
                tip={navDownDisabled ? '已经是最后一条' : '下一条笔记或截图'}
                iconSize={14}
                tone="ghost"
                disabled={navDownDisabled}
                onClick={() => stepNav(1)}
                data-testid="event-nav-next"
              />
            </span>
          ) : null}
          {hasSegments ? (
            <>
              <button
                ref={filterAnchorRef}
                type="button"
                className={cx('tool-btn filter-btn', filter.kind !== 'all' && 'is-active')}
                data-testid="filter-menu"
                data-tip="按说话人、音轨或标记筛选"
                aria-expanded={filterOpen}
                onClick={() => setFilterOpen((v) => !v)}
              >
                <Icon name="filter" size={14} />
                <span>{filterTitleText}</span>
                <Icon name="chevronDown" size={11} />
              </button>
              <button
                type="button"
                className={cx('tool-btn follow-toggle', followActive && 'is-active')}
                data-testid="follow-toggle"
                aria-pressed={follow}
                data-tip="播放时自动滚动到正在播放的段落"
                onClick={() => {
                  if (follow && followPaused) {
                    setFollowPaused(false);
                    window.setTimeout(() => scrollToActive(), 0);
                  } else if (follow) {
                    setFollow(false);
                    setFollowPaused(false);
                  } else {
                    setFollow(true);
                    setFollowPaused(false);
                    window.setTimeout(() => scrollToActive(), 0);
                  }
                }}
              >
                <Icon name="follow" size={14} />
                <span>跟随</span>
              </button>
            </>
          ) : null}
        </div>
      ) : null}
    </div>
  ) : null;

  const transcriptContent = (() => {
    if (!meeting) return null;
    if (isSummary) {
      return (
        <MinutesPage
          meeting={meeting}
          doc={doc}
          segments={segments}
          entries={entries}
          minutes={minutes}
          minutesHistory={minutesHistory}
          jobs={jobs}
          templates={templates}
          preferences={preferences}
          assets={assets}
          ownerExpanded={ownerExpanded}
          onOwnerExpandedChange={setOwnerExpanded}
          onJump={handleEvidenceJump}
          onJumpError={(message) => useAppStore.getState().showToast(message, 'error')}
          onGoTranscript={() => useAppStore.getState().setMeetingTab('transcript')}
        />
      );
    }
    if (hasSegments && doc) {
      const generating = processingJobs.length > 0;
      return (
        <>
          {generating ? <ProgressCard meetingId={meeting.id} jobs={processingJobs} onCancel={async (job) => {
            if (job.stage === 'committing') return;
            const port = job.kind === 'minutes' ? 'minutes.cancel' : 'jobs.cancel';
            const res = await invokePort(port, { jobId: job.id, attempt: job.attempt });
            if (!res.ok) useAppStore.getState().showToast(res.error.message, 'error');
            else await useAppStore.getState().refreshJobs();
          }} /> : null}
          <div className={cx('transcript-wrap', generating && 'is-processing')}>
            <Transcript
              meeting={meeting}
              doc={doc}
              segments={segments as SegmentExt[]}
              entries={entries}
              filter={filter}
              layout={layout}
              activeSegmentId={activeSegmentId}
              activeTrack={activeTrack}
              flash={flash}
              imageUrls={imageUrls}
              imageErrors={imageErrors}
              locked={editLocked}
              onPlaySegment={playSegment}
              onOpenSpeaker={openSpeakerMenu}
              onOpenContextMenu={onOpenContextMenu}
              onEntryAction={onEntryAction}
              onReview={(seg, review, choice, text) => void onReview(seg, review, choice, text)}
              onManualTerm={(seg, review) => setTermConfirm({ segmentId: seg.id, reviewId: review.id, original: review.original, candidates: review.candidates ?? [], initial: '' })}
              onRestoreEcho={(seg) => void restoreEcho(seg)}
              onResetFilter={() => setFilter(SIDE_FILTER_FALLBACK)}
            />
          </div>
        </>
      );
    }
    return (
      <NoTranscriptState
        meetingId={meeting.id}
        jobs={jobs}
        entries={entries}
        doc={doc}
        selectedModel={selectedModel}
        transcriptionConfigured={transcriptionConfigured}
        fireRedInstalled={fireRedInstalled}
        processingJobs={processingJobs}
        onSelectModel={(m) => void selectModelAction(m)}
        onTranscribe={(m) => void transcribeAction(m)}
        onOpenSettings={() => void useAppStore.getState().openSettings('transcription')}
        onEntryAction={onEntryAction}
        imageUrls={imageUrls}
        imageErrors={imageErrors}
        flash={flash}
      />
    );
  })();

  if (!meetingId) return <div className="meeting-root" />;

  if (detailLoading && !meeting) {
    return (
      <div className="meeting-root" data-testid="meeting-page">
        <div className="topbar" />
        <div className="meeting-center-state">
          <Spinner size={24} />
          <span>正在加载这场会议…</span>
        </div>
      </div>
    );
  }

  if (detailError && !meeting) {
    return (
      <div className="meeting-root" data-testid="meeting-page">
        <div className="topbar" />
        <div className="meeting-center-state">
          <EmptyState
            icon="warning"
            title="加载失败"
            description={`${detailError} 原录音和已有内容没有丢失，请重试。`}
            action={
              <Button variant="primary" icon="refresh" onClick={() => void useAppStore.getState().openMeeting(meetingId, isSummary ? 'summary' : 'transcript')} data-testid="meeting-retry">
                重试
              </Button>
            }
          />
        </div>
      </div>
    );
  }

  if (!meeting) return <div className="meeting-root" />;

  const incidentItems = detail?.incidents ?? [];

  // 右侧菜单（收起为悬浮窄栏 / 展开为检查器）统一承载归档、更多、检查器切换三个按钮。
  const rightMenuActions = (
    <div className="right-menu-actions">
      <span className="topbar-action-wrap">
        <IconButton
          icon="panelRight"
          label={inspectorOpen ? '收起说话人面板' : '展开说话人面板'}
          tip={inspectorOpen ? '收起说话人面板' : '说话人与本场转写'}
          shortcut="Ctrl+I"
          tone="ghost"
          active={inspectorOpen}
          onClick={() => useAppStore.getState().toggleInspector()}
          data-testid="inspector-toggle"
        />
      </span>
      <span data-status={archiveStatus} className="archive-btn-wrap">
        <IconButton
          icon="archive"
          label={archiveLabel}
          tip={archiveTip}
          tone="ghost"
          busy={archiveBusy}
          onClick={() => void archiveAction()}
          data-testid="archive-button"
          data-status={archiveStatus}
        />
      </span>
      <span ref={moreAnchorRef} className="topbar-action-wrap">
        <IconButton
          icon="more"
          label="更多操作"
          tip="更多操作"
          tone="ghost"
          active={moreOpen}
          onClick={() => setMoreOpen((v) => !v)}
          data-testid="more-menu"
        />
        <Menu
          open={moreOpen}
          onClose={() => setMoreOpen(false)}
          anchor={moreAnchorRef}
          items={moreItems}
          ariaLabel="更多操作"
          testId="more-menu-list"
          width={300}
          align="end"
        />
      </span>
    </div>
  );

  return (
    <div className="meeting-root is-menu" data-testid="meeting-page">
      <div className="meeting-shell">
      <div className="topbar">
        <div className="topbar-left">
          {recordingPill}
        </div>
      </div>

      {banner ? (
        <div className="detail-banner-host">
          <Banner text={banner.text} kind={banner.kind} onClose={() => useAppStore.getState().dismissBanner()} />
        </div>
      ) : null}

      <div className="meeting-body">
        <div className="meeting-main">
          <div className="detail-scroll" ref={scrollRef} onScroll={handleScroll} data-testid="detail-scroll">
            <div className="meeting-inner" style={layout.reserveSpace ? { paddingRight: layout.reserveSpace } : undefined}>
              <div
                className={cx('meeting-column', layout.centered && 'is-centered')}
                style={{
                  width: layout.rowWidth > 0 ? layout.rowWidth : undefined,
                  maxWidth: '100%',
                  marginLeft: layout.centered ? 'auto' : 0,
                  marginRight: layout.centered ? 'auto' : 0,
                }}
              >
                {titleArea}
                {tabsRow}
                <div className={cx('meeting-tab-content', isSummary && 'is-summary')}>{transcriptContent}</div>
              </div>
            </div>
          </div>
          <PlayerDock
            meeting={meeting}
            entries={entries}
            incidents={incidentItems}
            activeTrack={activeTrack}
            onTrackSelect={(track) => {
              setActiveTrack(track);
            }}
          />
        </div>
      </div>
      </div>
        {inspectorOpen ? (
          <Inspector
            header={<span aria-hidden="true" />}
            meeting={meeting}
            doc={doc}
            segments={segments as SegmentExt[]}
            profiles={profiles}
            assets={assets}
            selectedModel={selectedModel}
            transcriptionConfigured={transcriptionConfigured}
            locked={editLocked}
            recordingThis={recordingThis}
            previousDoc={previousDoc}
            hasReplacementUndo={Boolean(lastReplacement)}
            onSelectModel={(m) => void selectModelAction(m)}
            onTranscribe={() => void transcribeAction(selectedModel)}
            onRestorePrevious={() => {
              if (previousDoc) void restoreAction(previousDoc);
            }}
            onOpenReplace={() => openReplaceFull(selectionTextSafe())}
            onProof={() => void proofAction()}
            onUndoReplacement={() => void undoReplacement()}
            onOpenSettings={() => void useAppStore.getState().openSettings('transcription')}
            onOpenManage={() => {
              if (editLocked) {
                useAppStore.getState().showToast('转写或整理完成后才能调整说话人。', 'info');
                return;
              }
              setManageOpen(true);
            }}
            onOpenEchoReview={() => setEchoReviewOpen(true)}
          />
        ) : null}
        <aside className="inspector-rail" data-testid="right-rail" aria-label="右侧操作">
          <div className="right-floating-menu" data-testid="right-floating-menu">
            {rightMenuActions}
          </div>
        </aside>

      {/* 浮层与模态 */}
      <Menu
        open={contextMenu !== null}
        onClose={() => setContextMenu(null)}
        anchor={contextMenu?.rect ?? null}
        ariaLabel="句子操作"
        testId="sentence-context-menu"
        width={240}
        items={
          contextMenu
            ? contextMenu.selection.trim()
              ? [
                  {
                    id: 'find-replace',
                    label: '查找与替换…',
                    icon: 'search',
                    onSelect: () => openReplaceFull(contextMenu.selection),
                  },
                ]
              : [
                  {
                    id: 'play',
                    label: `从 ${formatClock(contextMenu.segment.startMs)} 回听`,
                    icon: 'play',
                    onSelect: () => playSegment(contextMenu.segment),
                  },
                  {
                    id: 'copy-sentence',
                    label: '复制这句',
                    icon: 'copy',
                    onSelect: () => void useAppStore.getState().copy('corrected', meeting.id, contextMenu.segment.id, '已复制这句'),
                  },
                  {
                    id: 'change-speaker',
                    label: '更改这句的说话人…',
                    icon: 'users',
                    onSelect: () => openSpeakerMenu(contextMenu.segment, pointRect(contextMenu.rect.left, contextMenu.rect.top)),
                  },
                ]
            : []
        }
      />

      <Menu
        open={filterOpen}
        onClose={() => setFilterOpen(false)}
        anchor={filterAnchorRef}
        ariaLabel="筛选"
        testId="filter-menu-list"
        width={268}
        align="end"
        items={filterMenuItems as import('@/components/ui').MenuItem[]}
      />

      <EventNavigator
        open={navOpen}
        anchor={navAnchorRef}
        entries={navEntries}
        currentId={navAnchor}
        imageUrls={imageUrls}
        imageErrors={imageErrors}
        onClose={() => setNavOpen(false)}
        onSelect={(entry) => jumpToEntry(entry)}
        onDelete={(entry) => void deleteEntryAction(entry)}
      />

      {incidentItems.length > 0 ? (
        <PopupIncidents
          open={incidentOpen}
          anchor={incidentAnchorRef}
          incidents={incidentItems}
          onClose={() => setIncidentOpen(false)}
          onPlay={(track, startMs) => {
            setIncidentOpen(false);
            endTourForManual();
            void useAppStore.getState().playStart(track, Math.max(0, startMs - 2000));
          }}
        />
      ) : null}

      <SpeakerMenu
        open={speakerMenu !== null}
        anchor={speakerMenu?.anchorRect ?? null}
        segment={speakerMenu ? segments.find((s) => s.id === speakerMenu.segmentId) ?? null : null}
        doc={doc}
        segments={segments}
        profiles={profiles}
        locked={editLocked}
        onClose={() => setSpeakerMenu(null)}
        onManage={() => setManageOpen(true)}
      />

      <ManagePeople open={manageOpen} doc={doc} segments={segments} profiles={profiles} onClose={() => setManageOpen(false)} />

      {replaceReq ? (
        <ReplaceDialog
          key={replaceReq.key}
          request={replaceReq}
          segments={segments}
          onClose={() => setReplaceReq(null)}
          onApplied={onReplaceApplied}
        />
      ) : null}

      <NoteEditDialog entry={noteEdit} onClose={() => setNoteEdit(null)} />

      <TermConfirmDialog request={termConfirm} onClose={() => setTermConfirm(null)} onApply={applyTermConfirm} />

      {echoReviewOpen && doc ? (
        <EchoReviewDialog
          open
          meetingId={meeting.id}
          versionId={doc.id}
          segments={segments}
          onClose={() => setEchoReviewOpen(false)}
          onResolved={(nextDoc) => {
            void useAppStore.getState().applyDocResult(nextDoc);
            useAppStore.getState().refreshMeeting();
          }}
        />
      ) : null}

      <ImageViewer
        open={lightbox !== null}
        meetingId={meeting.id}
        screenshots={screenshots}
        currentId={lightbox?.entryId ?? null}
        imageUrls={imageUrls}
        onClose={() => setLightbox(null)}
        onNavigate={(entryId) => setLightbox({ entryId })}
        onPlay={(timeMs) => {
          setLightbox(null);
          endTourForManual();
          void useAppStore.getState().playStart(pickTrackForTime(timeMs), timeMs);
        }}
        onDelete={(entry) => void deleteFromLightbox(entry)}
        onReveal={(kind, entryId) => void useAppStore.getState().revealEntry(kind, entryId)}
      />
    </div>
  );
}

function selectionTextSafe(): string {
  try {
    return typeof window !== 'undefined' ? window.getSelection()?.toString() ?? '' : '';
  } catch {
    return '';
  }
}

/* ------------------------------ 进度卡 ------------------------------ */

function ProgressCard({
  meetingId,
  jobs,
  onCancel,
}: {
  meetingId: string;
  jobs: import('@/api/contracts').Job[];
  onCancel: (job: import('@/api/contracts').Job) => Promise<void>;
}): JSX.Element | null {
  const [cancelling, setCancelling] = useState(false);
  const job = jobs.find((j) => j.kind === 'post_meeting' || j.kind === 'import') ?? jobs[0];
  if (!job) return null;
  const steps = [
    { stage: 'transcribing', title: job.model === 'qwen' ? '云端转写' : '转写' },
    { stage: 'localSpeakers', title: '分人与声纹' },
    { stage: 'normalizing', title: '校对术语' },
    ...(job.mode === 'transcriptAndSummary' ? [{ stage: 'analyzing', title: '生成纪要' }] : []),
  ];
  const order: Record<string, number> = {
    queued: -1,
    transcribing: 0,
    localSpeakers: 1,
    normalizing: 2,
    naming: 2.5,
    analyzing: 3,
    committing: 3.5,
  };
  const current = order[job.stage] ?? -1;
  const stepState = (index: number): 'done' | 'active' | 'waiting' => {
    if (current > index) return 'done';
    if (current === index) return 'active';
    return 'waiting';
  };
  const headline =
    job.stage === 'queued'
      ? '已加入会后整理，等前面的录音处理完就开始'
      : job.stage === 'transcribing'
        ? job.model === 'qwen'
          ? '正在用 Qwen 云端转写…'
          : '正在本机转写…'
        : job.stage === 'localSpeakers'
          ? '正在识别说话人…'
          : job.stage === 'normalizing'
            ? '正在按术语库校对…'
            : job.stage === 'naming'
              ? '正在生成标题…'
              : job.stage === 'analyzing'
                ? '正在生成纪要…'
                : job.stage === 'committing'
                  ? '正在保存结果…'
                  : job.stage === 'cancelling'
                    ? '正在取消…'
                    : '正在整理…';
  const detail =
    job.stage === 'queued'
      ? '整理会按顺序进行；可以切到别的录音，完成后会通知你。'
      : job.stage === 'transcribing'
        ? job.model === 'qwen'
          ? '录音将发送到阿里云百炼。取消后，已提交的云端任务仍可能运行并计费。'
          : `使用 ${job.model === 'fireRed' ? 'FireRedASR2' : 'SenseVoice'}，不需要联网。期间可以继续回听，也可以先看别的会议。`
        : job.stage === 'localSpeakers'
          ? '文字已经转好，正在区分谁说的话并去掉回声，完成后逐字稿会出现在这里。'
          : job.stage === 'normalizing'
            ? '正在按术语库校对专有名词和金额，马上就好。'
            : job.stage === 'analyzing'
              ? '逐字稿已就绪，正在生成纪要。'
              : job.stage === 'committing'
                ? '正在写入结果，请稍候；这一阶段不会取消。'
                : '';
  const canCancel = job.canCancel && job.stage !== 'committing' && job.stage !== 'cancelling';
  const cancellingNow = cancelling || job.stage === 'cancelling';
  return (
    <div className="progress-card" data-testid="post-meeting-progress" role="status" aria-busy="true">
      <div className="progress-card-head">
        <span className="progress-card-title">
          <Spinner size={15} />
          {headline}
        </span>
        <span className="spacer" />
        <button
          type="button"
          className="link-btn"
          data-testid="progress-cancel"
          data-tip="取消本场转写，保留原录音、笔记和已有逐字稿"
          aria-disabled={!canCancel || cancellingNow || undefined}
          onClick={() => {
            if (!canCancel || cancellingNow) return;
            setCancelling(true);
            void onCancel(job).finally(() => setCancelling(false));
          }}
        >
          {cancellingNow ? '正在取消…' : '取消转写'}
        </button>
      </div>
      {detail ? <div className="progress-card-detail">{detail}</div> : null}
      <div className="progress-steps">
        {steps.map((step, index) => {
          const state = stepState(index);
          return (
            <span key={step.stage} className={cx('progress-step', `is-${state}`)}>
              {state === 'done' ? <Icon name="checkCircle" size={13} /> : state === 'active' ? <Spinner size={12} /> : <span className="step-dot" />}
              {step.title}
            </span>
          );
        })}
      </div>
      <div className="progress-bar-row">
        <div className="progress-track">
          <span style={{ width: `${Math.round((typeof job.progress === 'number' ? job.progress : 0) * 100)}%` }} />
        </div>
        <span className="progress-percent">{typeof job.progress === 'number' ? `${Math.round(job.progress * 100)}%` : ''}</span>
      </div>
      <span className="sr-only">{meetingId}</span>
    </div>
  );
}

/* ------------------------------ 无稿状态 ------------------------------ */

export function NoTranscriptState({
  meetingId,
  jobs,
  entries,
  doc,
  selectedModel,
  transcriptionConfigured,
  fireRedInstalled,
  processingJobs,
  onSelectModel,
  onTranscribe,
  onOpenSettings,
  onEntryAction,
  imageUrls,
  imageErrors,
  flash,
}: {
  meetingId: string;
  jobs: import('@/api/contracts').Job[];
  entries: Entry[];
  doc: Doc | null;
  selectedModel: Model;
  transcriptionConfigured: boolean;
  fireRedInstalled: boolean;
  processingJobs: import('@/api/contracts').Job[];
  onSelectModel: (model: Model) => void;
  onTranscribe: (model: Model) => void;
  onOpenSettings: () => void;
  onEntryAction: (action: EntryAction, entry: Entry) => void;
  imageUrls: Record<string, string>;
  imageErrors: Record<string, string>;
  flash: { id: string; kind: 'segment' | 'entry' } | null;
}): JSX.Element {
  const [cancelling, setCancelling] = useState(false);
  const [retrying, setRetrying] = useState(false);
  const askConfirm = useAppStore((s) => s.askConfirm);
  const job = processingJobs[0] ?? jobs.find((j) => j.meetingId === meetingId && (j.kind === 'post_meeting' || j.kind === 'import') && (j.stage === 'failed' || j.stage === 'cancelled'));
  const activeJob = processingJobs[0] ?? null;
  const failed = !activeJob && job && job.stage === 'failed' ? job : null;
  const cancelled = !activeJob && job && job.stage === 'cancelled' ? job : null;
  const localMissing = selectedModel === 'fireRed' && !fireRedInstalled;
  const qwenMissing = selectedModel === 'qwen' && !transcriptionConfigured;
  const noSpeech = failed?.error?.code === 'NO_SPEECH';
  const needsConfirm = isNeedsConfirmation(failed?.error);
  const notes = entries.filter((e) => e.kind === 'note');
  const shots = entries.filter((e) => e.kind === 'screenshot');
  const highlights = entries.filter((e) => e.kind === 'highlight');
  const entryList = sortEntries(entries);

  const cancel = async (target: import('@/api/contracts').Job) => {
    if (target.stage === 'committing' || target.stage === 'cancelling') return;
    setCancelling(true);
    const res = await invokePort(target.kind === 'minutes' ? 'minutes.cancel' : 'jobs.cancel', { jobId: target.id, attempt: target.attempt });
    setCancelling(false);
    if (!res.ok) useAppStore.getState().showToast(res.error.message, 'error');
    else await useAppStore.getState().refreshJobs();
  };

  const retryJob = async (target: import('@/api/contracts').Job) => {
    setRetrying(true);
    if (needsConfirm) {
      const ok = await askConfirm(needsConfirmationConfirmOptions('重试'));
      if (!ok) {
        setRetrying(false);
        return;
      }
    }
    const state = useAppStore.getState();
    const summary = state.preferences?.summary;
    const summaryRemote = Boolean(summary && summary.preset !== 'local');
    const transcriptQwen = target.model === 'qwen';
    const summaryNeed =
      (target.kind === 'post_meeting' || target.kind === 'import') &&
      target.mode === 'transcriptAndSummary' &&
      summaryRemote;
    let consentId: string | undefined;
    if (transcriptQwen || summaryNeed) {
      const consent = await invokePort(
        'consent.issue',
        transcriptQwen
          ? { purpose: 'transcription', target: 'qwen', scope: '音轨发送至阿里云百炼' }
          : { purpose: 'summary', target: summaryTargetHost(summary!), scope: '云纪要外发' },
      );
      if (!consent.ok || consent.data === null) {
        setRetrying(false);
        state.showToast(
          consent.ok
            ? transcriptQwen
              ? '未同意将音轨发送到阿里云百炼，未继续转写。'
              : '未同意将资料发送到云纪要服务，未继续重试。'
            : faultMessage(consent.error),
          'error',
        );
        return;
      }
      consentId = consent.data;
    }
    const res = await invokePort('jobs.retry', { jobId: target.id, ...(consentId ? { consentId } : {}) });
    setRetrying(false);
    if (!res.ok) state.showToast(faultMessage(res.error), 'error');
    else await state.refreshJobs();
  };

  const reTranscribe = async () => {
    if (needsConfirm) {
      const ok = await askConfirm(needsConfirmationConfirmOptions('重新转写'));
      if (!ok) return;
    }
    onTranscribe(selectedModel);
  };

  return (
    <div className="no-transcript" data-testid="no-transcript">
      {activeJob ? (
        <ProgressCard meetingId={meetingId} jobs={[activeJob]} onCancel={cancel} />
      ) : (
        <>
          {failed ? (
            <div className="no-transcript-failure" data-testid="transcript-failure">
              <Banner
                text={
                  noSpeech
                    ? '未检测到可转写的语音。录音里可能只有环境声。可以换一个转写模型再试。'
                    : failureBannerMessage(failed.error)
                }
                kind="error"
                testId="transcript-failure-banner"
              />
              <div className="no-transcript-failure-actions">
                <Button variant="secondary" size="sm" icon="refresh" busy={retrying} onClick={() => void retryJob(failed)} data-testid="transcript-retry">
                  {needsConfirm ? '确认后重试' : '从失败的步骤继续'}
                </Button>
                <Button variant="secondary" size="sm" icon="refresh" onClick={() => void reTranscribe()} data-testid="transcript-re-transcribe">
                  重新转写
                </Button>
              </div>
            </div>
          ) : cancelled ? (
            <div className="no-transcript-cancelled" data-testid="transcript-cancelled">
              <EmptyState
                compact
                icon="fileText"
                title="已取消转写"
                description="录音和笔记已保留。可以随时重新转写。"
                action={
                  <Button
                    variant="primary"
                    size="sm"
                    icon={selectedModel === 'qwen' ? 'cloud' : 'refresh'}
                    onClick={() => onTranscribe(selectedModel)}
                    data-testid="transcript-continue"
                  >
                    {selectedModel === 'qwen' ? '继续云端转写' : '重新转写'}
                  </Button>
                }
              />
            </div>
          ) : (
            <div className="no-transcript-empty" data-testid="transcript-empty-state">
              <EmptyState
                icon="fileText"
                title={noSpeech ? '未检测到可转写的语音' : '还没有逐字稿'}
                description={
                  noSpeech
                    ? '录音里可能只有环境声。可以换一个转写模型再试。'
                    : '转写后可以在这里回听、校对说话人，并在 AI 纪要里整理结论和待办。'
                }
                action={
                  <div className="no-transcript-actions">
                    <select
                      className="model-select"
                      aria-label="转写模型"
                      data-testid="empty-model-select"
                      value={selectedModel}
                      onChange={(event) => onSelectModel(event.target.value as Model)}
                    >
                      <option value="senseVoice">SenseVoice · 离线多语种</option>
                      <option value="fireRed">FireRedASR2 · 普通话</option>
                      <option value="qwen">Qwen 3.1 · 百炼云端</option>
                    </select>
                    {localMissing ? (
                      <Button variant="secondary" icon="download" onClick={onOpenSettings}>
                        下载 FireRedASR2
                      </Button>
                    ) : qwenMissing ? (
                      <Button variant="secondary" icon="key" onClick={onOpenSettings}>
                        配置云端转写
                      </Button>
                    ) : (
                      <Button
                        variant="primary"
                        icon={selectedModel === 'qwen' ? 'cloud' : 'refresh'}
                        onClick={() => onTranscribe(selectedModel)}
                        data-testid="empty-start-transcribe"
                      >
                        {selectedModel === 'qwen' ? (doc?.model === 'qwen' ? '重新校对 Qwen 逐字稿' : '用 Qwen 云端转写') : doc?.model === selectedModel ? '重新转写' : '开始转写'}
                      </Button>
                    )}
                  </div>
                }
              />
            </div>
          )}
        </>
      )}
      {!activeJob && entryList.length > 0 ? (
        <div className="no-transcript-entries" data-testid="no-transcript-entries">
          <div className="no-transcript-entries-title">
            录音中的记录
            {highlights.length > 0 ? (
              <span className="no-transcript-entries-hint">共 {entryList.length} 条记录 · {notes.length} 条笔记 · {shots.length} 张截图 · {highlights.length} 个重点</span>
            ) : null}
          </div>
          <div className="no-transcript-entry-list">
            {entryList.map((entry) => (
              <div key={entry.id} className={cx('no-transcript-entry', flash?.kind === 'entry' && flash.id === entry.id && 'is-flashing')} data-locate-entry={entry.id}>
                <button type="button" className="entry-time-btn" onClick={() => onEntryAction('play', entry)} data-tip={`从 ${formatClock(entry.timeMs)} 回听`}>
                  {formatClock(entry.timeMs)}
                </button>
                <div className="no-transcript-entry-card">
                  <Icon name={entry.kind === 'screenshot' ? 'camera' : entry.kind === 'note' ? 'note' : 'starFilled'} size={14} />
                  <span className="no-transcript-entry-kind">{entry.kind === 'screenshot' ? '截图' : entry.kind === 'note' ? '笔记' : '重点'}</span>
                  {entry.kind === 'note' ? <span className="no-transcript-entry-text">{entry.text}</span> : null}
                  {entry.kind === 'screenshot' ? (
                    imageUrls[entry.id] ? (
                      <img className="no-transcript-entry-thumb" src={imageUrls[entry.id]} alt="截图" />
                    ) : (
                      <span className="no-transcript-entry-missing">{imageErrors[entry.id] ? '无法读取截图' : '正在读取截图…'}</span>
                    )
                  ) : null}
                  <span className="spacer" />
                  {entry.kind === 'note' ? (
                    <IconButton icon="pencil" label="编辑笔记…" tip="编辑笔记…" iconSize={13} tone="ghost" onClick={() => onEntryAction('edit', entry)} />
                  ) : null}
                  {entry.kind === 'screenshot' ? (
                    <IconButton icon="image" label="查看大图" tip="查看大图" iconSize={13} tone="ghost" onClick={() => onEntryAction('lightbox', entry)} />
                  ) : null}
                  <IconButton
                    icon="trash"
                    label={`删除${entry.kind === 'screenshot' ? '截图' : entry.kind === 'note' ? '笔记' : '重点'}`}
                    tip={`删除${entry.kind === 'screenshot' ? '截图' : entry.kind === 'note' ? '笔记' : '重点'}`}
                    iconSize={13}
                    tone="ghost"
                    onClick={() => onEntryAction('delete', entry)}
                  />
                </div>
              </div>
            ))}
          </div>
        </div>
      ) : null}
      <span className="sr-only">{cancelling ? '取消中' : ''}</span>
    </div>
  );
}

/* ------------------------------ 收音中断弹层 ------------------------------ */

function PopupIncidents({
  open,
  anchor,
  incidents,
  onClose,
  onPlay,
}: {
  open: boolean;
  anchor: React.RefObject<HTMLButtonElement>;
  incidents: import('@/api/contracts').Incident[];
  onClose: () => void;
  onPlay: (track: Track, startMs: number) => void;
}): JSX.Element {
  return (
    <Popup open={open} onClose={onClose} anchor={anchor} ariaLabel="收音中断" testId="incidents-popover" width={320} align="end" initialFocus="container">
      <div className="incidents-popover">
        <div className="incidents-title">收音中断</div>
        {incidents.map((incident) => {
          const dur = incident.endMs !== undefined ? Math.max(0, incident.endMs - incident.startMs) : 0;
          return (
            <button
              key={incident.id}
              type="button"
              className="incident-row"
              data-testid="incident-row"
              data-tip="从中断前 2 秒回听"
              onClick={() => onPlay(incident.track, incident.startMs)}
            >
              <span className="incident-time">{formatClock(incident.startMs)}</span>
              <span className="incident-main">
                <span className="incident-reason">{incident.reason || '收音中断'}</span>
                <span className="incident-meta">
                  {incident.track === 'meeting' ? '会议声音' : '内置麦克风'} · {Math.max(1, Math.round(dur / 1000))} 秒
                </span>
              </span>
              <Icon name="play" size={11} />
            </button>
          );
        })}
      </div>
    </Popup>
  );
}

export default MeetingPage;
