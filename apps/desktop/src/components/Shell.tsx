import { useEffect, useMemo, useRef, useState } from 'react';
import type { Meeting } from '@/api/contracts';
import { IS_FIXTURE } from '@/api/bridge';
import { formatClock, formatDuration, formatTime, groupMeetings } from '@/lib/format';
import { isEditableTarget } from '@/lib/escape';
import { useAppStore } from '@/store/app';
import { Icon, type IconName } from '@/components/icons';
import { IconButton, Menu, Spinner, cx } from '@/components/ui';
import { Composer } from '@/components/Composer';
import { Live } from '@/components/Live';
import { MeetingPage } from '@/components/meeting/MeetingPage';
import { Guide } from '@/components/Guide';

function isActiveJob(stage: string): boolean {
  return stage !== 'complete' && stage !== 'failed' && stage !== 'cancelled';
}

function meetingIcon(meeting: Meeting): IconName {
  if (meeting.status === 'active') return 'record';
  if (meeting.status === 'interrupted') return 'warning';
  if (meeting.source === 'feishu') return 'users';
  if (meeting.source === 'imported') return 'importAudio';
  if (meeting.source === 'tencent') return 'monitor';
  return 'mic';
}

function Sidebar(): JSX.Element {
  const meetings = useAppStore((s) => s.meetings);
  const meetingsTotal = useAppStore((s) => s.meetingsTotal);
  const meetingsLoading = useAppStore((s) => s.meetingsLoading);
  const meetingsError = useAppStore((s) => s.meetingsError);
  const jobs = useAppStore((s) => s.jobs);
  const route = useAppStore((s) => s.route);
  const session = useAppStore((s) => s.session);
  const searchQuery = useAppStore((s) => s.searchQuery);
  const sidebarCollapsed = useAppStore((s) => s.sidebarCollapsed);
  const sidebarWidth = useAppStore((s) => s.sidebarWidth);
  const openMeeting = useAppStore((s) => s.openMeeting);
  const loadMeetings = useAppStore((s) => s.loadMeetings);
  const goNew = useAppStore((s) => s.goNew);
  const goLive = useAppStore((s) => s.goLive);
  const importAudio = useAppStore((s) => s.importAudio);
  const openLibrary = useAppStore((s) => s.openLibrary);
  const openSettings = useAppStore((s) => s.openSettings);
  const copy = useAppStore((s) => s.copy);
  const askConfirm = useAppStore((s) => s.askConfirm);
  const deleteMeeting = useAppStore((s) => s.deleteMeeting);
  const setSidebarCollapsed = useAppStore((s) => s.setSidebarCollapsed);
  const setSidebarWidth = useAppStore((s) => s.setSidebarWidth);

  const [query, setQuery] = useState(searchQuery);
  const [collapsedGroups, setCollapsedGroups] = useState<Set<string>>(new Set());
  const [context, setContext] = useState<{ meeting: Meeting; rect: DOMRect } | null>(null);
  const [importing, setImporting] = useState(false);
  const searchRef = useRef<HTMLInputElement>(null);
  const dragRef = useRef<{ startX: number; startWidth: number } | null>(null);
  const routeName = route.name;
  const currentMeetingId = route.name === 'transcript' || route.name === 'summary' ? route.meetingId : null;
  const recordingActive = Boolean(session);
  const onNewSelected = routeName === 'home' || routeName === 'live';

  useEffect(() => {
    const timer = window.setTimeout(() => {
      if (query === useAppStore.getState().searchQuery) return;
      void loadMeetings(query);
    }, 240);
    return () => window.clearTimeout(timer);
  }, [query, loadMeetings]);

  useEffect(() => {
    if (sidebarCollapsed) return;
    if (routeName === 'home' || routeName === 'live') return;
    // 侧栏本身不抢焦点；搜索保持用户输入。
  }, [routeName, sidebarCollapsed]);

  const groups = useMemo(() => groupMeetings(meetings), [meetings]);

  const jobState = (meetingId: string): { active: boolean; failed: boolean } => {
    const list = jobs.filter((j) => j.meetingId === meetingId && (j.kind === 'post_meeting' || j.kind === 'import' || j.kind === 'minutes'));
    return {
      active: list.some((j) => isActiveJob(j.stage)),
      failed: list.some((j) => j.stage === 'failed'),
    };
  };

  const startResize = (event: React.PointerEvent<HTMLDivElement>) => {
    if (sidebarCollapsed) return;
    event.preventDefault();
    dragRef.current = { startX: event.clientX, startWidth: sidebarWidth };
    try {
      event.currentTarget.setPointerCapture(event.pointerId);
    } catch {
      /* ignore */
    }
    const onMove = (moveEvent: PointerEvent) => {
      const drag = dragRef.current;
      if (!drag) return;
      setSidebarWidth(drag.startWidth + (moveEvent.clientX - drag.startX));
    };
    const onUp = () => {
      dragRef.current = null;
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
    };
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
  };

  const doImport = async () => {
    if (importing) return;
    setImporting(true);
    await importAudio();
    setImporting(false);
  };

  const openContext = (meeting: Meeting, event: React.MouseEvent) => {
    event.preventDefault();
    const rect = {
      left: event.clientX,
      top: event.clientY,
      right: event.clientX,
      bottom: event.clientY,
      width: 0,
      height: 0,
      x: event.clientX,
      y: event.clientY,
      toJSON: () => ({}),
    } as DOMRect;
    setContext({ meeting, rect });
  };

  const deleteFromSidebar = async () => {
    if (!context) return;
    const meeting = context.meeting;
    setContext(null);
    const ok = await askConfirm({
      title: '删除录音？',
      message: `「${meeting.title}」的音频、逐字稿、纪要和时间轴资料会一并移到回收站。可在回收站中恢复；已归档到 Obsidian 的笔记会保留。`,
      confirmLabel: '移到回收站',
      cancelLabel: '取消',
      tone: 'danger',
      icon: 'trash',
      testId: 'sidebar-delete-dialog',
    });
    if (!ok) return;
    await deleteMeeting(meeting.id);
  };

  if (sidebarCollapsed) {
    return (
      <aside className="sidebar is-collapsed" data-sidebar="collapsed" aria-label="侧边栏">
        <div className="rail-top">
          <IconButton icon="sidebar" label="展开边栏" tip="展开边栏" shortcut="Ctrl+B" iconSize={19} tone="ghost" onClick={() => setSidebarCollapsed(false)} data-testid="sidebar-expand" />
        </div>
        <div className="rail-main">
          <button
            type="button"
            className={cx('rail-btn', onNewSelected && 'is-selected', recordingActive && 'is-recording')}
            data-tip={recordingActive ? `录音中 ${formatClock(session?.timeMs ?? 0)}` : '新录音'}
            aria-label={recordingActive ? '回到正在进行的录音' : '新录音'}
            onClick={() => (recordingActive ? goLive() : goNew())}
            data-testid="rail-new"
          >
            {recordingActive ? <span className="recording-dot" aria-hidden="true" /> : <Icon name="record" size={20} />}
          </button>
        </div>
        <div className="rail-bottom">
          <IconButton icon="importAudio" label="导入音频" tip="导入音频" iconSize={19} tone="ghost" busy={importing} disabled={recordingActive || importing} onClick={() => void doImport()} data-testid="rail-import" />
          <span className="tip-wrap" data-guide-anchor="library">
            <IconButton icon="book" label="资料库" tip="本机声纹与会议术语库" iconSize={19} tone="ghost" onClick={() => void openLibrary('voice')} data-testid="rail-library" />
          </span>
          <span className="tip-wrap" data-guide-anchor="settings">
            <IconButton icon="gear" label="设置" tip="设置" iconSize={19} tone="ghost" onClick={() => void openSettings('general')} data-testid="rail-settings" />
          </span>
        </div>
      </aside>
    );
  }

  return (
    <aside className="sidebar" data-sidebar={sidebarWidth} style={{ width: sidebarWidth }} aria-label="侧边栏">
      <div className="sidebar-top">
        <IconButton
          icon="sidebar"
          label="隐藏边栏"
          tip="隐藏边栏"
          shortcut="Ctrl+B"
          iconSize={18}
          tone="ghost"
          onClick={() => setSidebarCollapsed(true)}
          data-testid="sidebar-toggle"
        />
      </div>
      <div className="sidebar-search">
        <div className="search-box">
          <Icon name="search" size={15} />
          <input
            ref={searchRef}
            className="search-input"
            data-testid="sidebar-search"
            placeholder="搜索会议"
            aria-label="搜索会议"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing || event.keyCode === 229) return;
              if (event.key === 'Escape' && query) {
                event.preventDefault();
                event.stopPropagation();
                setQuery('');
                void loadMeetings('');
              } else if (event.key === 'Enter') {
                event.preventDefault();
                void loadMeetings(query);
              }
            }}
          />
          {query ? (
            <button
              type="button"
              className="search-clear"
              aria-label="清空搜索"
              data-testid="sidebar-search-clear"
              onClick={() => {
                setQuery('');
                void loadMeetings('');
              }}
            >
              <Icon name="x" size={13} />
            </button>
          ) : null}
        </div>
      </div>
      <button
        type="button"
        className={cx('new-record-row', onNewSelected && 'is-selected')}
        data-testid="new-recording"
        onClick={() => (recordingActive ? goLive() : goNew())}
      >
        {recordingActive ? (
          <>
            <span className="recording-dot" aria-hidden="true" />
            <span>录音中 {formatClock(session?.timeMs ?? 0)}</span>
          </>
        ) : (
          <>
            <Icon name="plus" size={16} />
            <span>新录音</span>
          </>
        )}
      </button>
      <div className="sidebar-history" data-testid="meeting-history">
        {meetingsError ? (
          <div className="sidebar-error" role="alert">
            <Icon name="warning" size={14} />
            <span>{meetingsError}</span>
            <button type="button" className="link-btn" onClick={() => void loadMeetings(query)}>
              重试
            </button>
          </div>
        ) : null}
        {meetingsLoading && meetings.length === 0 ? (
          <div className="sidebar-loading">
            <Spinner size={16} />
            <span>正在读取录音…</span>
          </div>
        ) : null}
        {!meetingsLoading && !meetingsError && meetings.length === 0 ? (
          <div className="sidebar-empty" data-testid="sidebar-empty">
            <Icon name="record" size={22} />
            <div>{query.trim() ? `没有找到匹配「${query.trim()}」的会议` : '还没有录音'}</div>
            {query.trim() ? (
              <button type="button" className="link-btn" onClick={() => { setQuery(''); void loadMeetings(''); }}>
                清空搜索
              </button>
            ) : (
              <button type="button" className="link-btn" onClick={goNew}>
                开始第一次录音
              </button>
            )}
          </div>
        ) : null}
        {groups.map((group) => {
          const collapsed = collapsedGroups.has(group.key);
          return (
            <section key={group.key} className="history-group" data-testid="history-group">
              <button
                type="button"
                className="group-head"
                aria-expanded={!collapsed}
                onClick={() =>
                  setCollapsedGroups((prev) => {
                    const next = new Set(prev);
                    if (next.has(group.key)) next.delete(group.key);
                    else next.add(group.key);
                    return next;
                  })
                }
              >
                <Icon name={collapsed ? 'chevronRight' : 'chevronDown'} size={12} />
                <span className="group-label">{group.label}</span>
                <span className="group-count">{group.items.length}</span>
              </button>
              {!collapsed
                ? group.items.map((meeting) => {
                    const selected = currentMeetingId === meeting.id;
                    const state = jobState(meeting.id);
                    const activeJob = jobs.find((j) => j.meetingId === meeting.id && (j.kind === 'post_meeting' || j.kind === 'import' || j.kind === 'minutes') && isActiveJob(j.stage));
                    return (
                      <button
                        key={meeting.id}
                        type="button"
                        className={cx('meeting-row', selected && 'is-selected')}
                        data-testid="meeting-row"
                        data-meeting-id={meeting.id}
                        aria-current={selected ? 'true' : undefined}
                        onClick={() => void openMeeting(meeting.id, 'transcript')}
                        onContextMenu={(event) => openContext(meeting, event)}
                        onDoubleClick={() => void openMeeting(meeting.id, 'transcript')}
                      >
                        <span className={cx('meeting-event-icon', selected && 'is-selected', meeting.status === 'interrupted' && 'is-warn')}>
                          <Icon name={meetingIcon(meeting)} size={15} />
                        </span>
                        <span className="meeting-row-main">
                          <span className="meeting-row-title" data-tip={meeting.title}>
                            {meeting.title}
                          </span>
                          <span className="meeting-row-meta">
                            <span>{formatTime(meeting.startedAt)}</span>
                            <span className="meta-dot">·</span>
                            <span>{formatDuration(meeting.durationMs)}</span>
                            {meeting.source === 'imported' ? (
                              <span className="row-tag" data-tip="从音频文件导入">
                                导入
                              </span>
                            ) : null}
                            {activeJob ? (
                              <span className="row-state" data-testid="row-processing" data-tip="正在会后整理">
                                <Spinner size={11} />
                                整理中
                              </span>
                            ) : state.failed ? (
                              <span className="row-state is-warn" data-testid="row-failed" data-tip="上次整理失败，打开会议查看原因">
                                <Icon name="refresh" size={11} />
                                失败
                              </span>
                            ) : meeting.status === 'interrupted' ? (
                              <span className="row-state is-warn" data-testid="row-interrupted" data-tip="录音曾异常结束，已恢复保存的部分">
                                <Icon name="history" size={11} />
                                已恢复
                              </span>
                            ) : null}
                          </span>
                        </span>
                        {selected ? <span className="meeting-row-active" aria-hidden="true" /> : null}
                      </button>
                    );
                  })
                : null}
            </section>
          );
        })}
        {meetingsLoading && meetings.length > 0 ? (
          <div className="sidebar-loading is-inline">
            <Spinner size={13} />
            <span>正在搜索…</span>
          </div>
        ) : null}
      </div>
      <div className="sidebar-foot">
        <button type="button" className="library-row" data-testid="library-row" data-tip="本机声纹与会议术语库" data-guide-anchor="library" onClick={() => void openLibrary('voice')}>
          <Icon name="books" size={17} />
          <span>录音库</span>
          <span className="library-count">{meetingsTotal}</span>
          <span className="library-unit">条</span>
        </button>
        <div className="sidebar-foot-actions">
          <IconButton
            icon="importAudio"
            label="导入音频"
            tip="导入音频文件"
            iconSize={18}
            tone="ghost"
            busy={importing}
            disabled={recordingActive || importing}
            onClick={() => void doImport()}
            data-testid="sidebar-import"
          />
          <span className="tip-wrap" data-guide-anchor="settings">
            <IconButton icon="gear" label="设置" tip="设置 · Ctrl+," iconSize={18} tone="ghost" onClick={() => void openSettings('general')} data-testid="sidebar-settings" />
          </span>
        </div>
      </div>

      <div className="sidebar-resizer" role="separator" aria-orientation="vertical" aria-label="调整侧边栏宽度" onPointerDown={startResize} onDoubleClick={() => setSidebarWidth(250)} />

      <Menu
        open={context !== null}
        onClose={() => setContext(null)}
        anchor={context?.rect ?? null}
        ariaLabel="会议操作"
        testId="meeting-context-menu"
        width={220}
        items={
          context
            ? [
                {
                  id: 'open',
                  label: '打开逐字稿',
                  icon: 'fileText',
                  onSelect: () => void openMeeting(context.meeting.id, 'transcript'),
                },
                {
                  id: 'copy-title',
                  label: '复制会议名称',
                  icon: 'copy',
                  onSelect: () => void copy('title', context.meeting.id, undefined, '已复制会议名称'),
                },
                {
                  id: 'delete',
                  label: '删除录音…',
                  icon: 'trash',
                  danger: true,
                  disabled: context.meeting.status === 'active' || context.meeting.status === 'saving' || Boolean(session && session.meetingId === context.meeting.id),
                  disabledReason: '录音中，无法删除。',
                  onSelect: () => void deleteFromSidebar(),
                },
              ]
            : []
        }
      />
    </aside>
  );
}

function MainWindowInner(): JSX.Element {
  const route = useAppStore((s) => s.route);
  const guideStep = useAppStore((s) => s.guideStep);
  const toggleRecordingRef = useRef(false);

  // 设置窗修改归档位置等偏好后，主窗重新获得焦点时再拉一次，避免顶栏沿用旧偏好。
  useEffect(() => {
    const onFocus = () => {
      void useAppStore.getState().refreshSettingsBasics();
    };
    window.addEventListener('focus', onFocus);
    return () => window.removeEventListener('focus', onFocus);
  }, []);

  // 主窗快捷键（输入框、模态、向导、输入法组字时不触发）。
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
      if (isEditableTarget(event.target)) return;
      if (typeof document !== 'undefined' && (document.body.hasAttribute('data-guide-open') || document.querySelector('[role="dialog"][aria-modal="true"]'))) return;
      const ctrl = event.ctrlKey || event.metaKey;
      const key = event.key.toLowerCase();
      const store = useAppStore.getState();
      if (ctrl && !event.shiftKey && !event.altKey && key === 'n') {
        event.preventDefault();
        store.goNew();
        return;
      }
      if (ctrl && !event.shiftKey && !event.altKey && key === 'o') {
        event.preventDefault();
        if (!store.session) void store.importAudio();
        return;
      }
      if (ctrl && !event.shiftKey && !event.altKey && key === ',') {
        event.preventDefault();
        void store.openSettings('general');
        return;
      }
      if (ctrl && event.shiftKey && !event.altKey && key === 'l') {
        event.preventDefault();
        void store.openLibrary('voice');
        return;
      }
      if (ctrl && !event.shiftKey && !event.altKey && key === 'b') {
        event.preventDefault();
        store.setSidebarCollapsed(!store.sidebarCollapsed);
        return;
      }
      // 仅 fixture 浏览器模式直接响应录音快捷键，便于无 Tauri 热键时验证；生产由宿主全局热键触发。
      if (IS_FIXTURE) {
        if (ctrl && event.shiftKey && !event.altKey && key === 'e') {
          event.preventDefault();
          if (toggleRecordingRef.current) return;
          toggleRecordingRef.current = true;
          void (async () => {
            const st = useAppStore.getState();
            if (st.session) await st.stopRecording();
            else await st.startRecording('');
            toggleRecordingRef.current = false;
          })();
          return;
        }
        if (ctrl && event.shiftKey && !event.altKey && key === 's') {
          event.preventDefault();
          if (store.session?.phase === 'recording') void store.captureScreenshot();
          return;
        }
        if (ctrl && !event.shiftKey && event.altKey && key === 'm') {
          event.preventDefault();
          if (store.session?.phase === 'recording') void store.markHighlight();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  return (
    <div className="main-root" data-window="main">
      <Sidebar />
      <main className="main-content">
        {route.name === 'home' ? (
          <Composer />
        ) : route.name === 'live' ? (
          <Live />
        ) : (
          <MeetingPage key={route.meetingId} />
        )}
      </main>
      {guideStep !== null ? <Guide /> : null}
    </div>
  );
}

export function MainWindow(): JSX.Element {
  return <MainWindowInner />;
}

export default MainWindow;
