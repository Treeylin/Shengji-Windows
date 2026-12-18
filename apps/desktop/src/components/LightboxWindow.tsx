import { useEffect, useMemo, useState } from 'react';
import { closeOwnWindow, getQuery } from '@/api/bridge';
import type { Entry, Track } from '@/api/contracts';
import { sortEntries } from '@/lib/transcript';
import { useAppStore } from '@/store/app';
import { Button, EmptyState, Spinner } from '@/components/ui';
import { ImageViewer } from '@/components/meeting/Dialogs';

/**
 * 独立灯箱窗口（?win=lightbox&meetingId=...&entryId=...）。
 * 主窗内的灯箱是覆盖层；宿主也可以用独立窗口承载同一套查看器。
 */
export function LightboxWindow(): JSX.Element {
  const detail = useAppStore((s) => s.detail);
  const entries = useAppStore((s) => s.entries);
  const imageUrls = useAppStore((s) => s.imageUrls);
  const segments = useAppStore((s) => s.segments);
  const [meetingId] = useState(() => getQuery().get('meetingId') ?? '');
  const [initialEntryId] = useState(() => getQuery().get('entryId') ?? getQuery().get('image') ?? null);
  const [currentId, setCurrentId] = useState<string | null>(initialEntryId);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!meetingId) {
      setError('缺少会议信息，无法打开截图。');
      setLoading(false);
      return;
    }
    void (async () => {
      await useAppStore.getState().openMeeting(meetingId, 'transcript');
      const st = useAppStore.getState();
      if (st.detailError) {
        setError(st.detailError);
        setLoading(false);
        return;
      }
      const shots = sortEntries(st.entries.filter((e) => e.kind === 'screenshot'));
      const wanted = initialEntryId && shots.some((s) => s.id === initialEntryId) ? initialEntryId : shots[0]?.id ?? null;
      setCurrentId(wanted);
      setLoading(false);
      if (!wanted) setError('这场会议还没有截图。');
    })();
  }, [meetingId, initialEntryId]);

  const screenshots = useMemo(() => sortEntries(entries.filter((e) => e.kind === 'screenshot')), [entries]);

  const close = () => {
    void closeOwnWindow();
  };

  const pickTrack = (timeMs: number): Track => {
    const tracks = detail?.meeting.tracks ?? [];
    const covering = segments.find((s) => !s.hiddenEcho && s.startMs <= timeMs && timeMs < s.endMs);
    if (covering && tracks.includes(covering.track)) return covering.track;
    if (tracks.includes('meeting')) return 'meeting';
    return tracks[0] ?? 'microphone';
  };

  const handleDelete = async (entry: Entry): Promise<void> => {
    const index = screenshots.findIndex((s) => s.id === entry.id);
    const neighbor = screenshots.length > 1 ? screenshots[index + 1] ?? screenshots[index - 1] ?? null : null;
    const res = await useAppStore.getState().deleteEntry(entry.id);
    if (!res.ok) return;
    if (neighbor) setCurrentId(neighbor.id);
    else close();
  };

  if (loading) {
    return (
      <div className="lightbox-window-state" data-testid="lightbox-loading">
        <Spinner size={24} />
        <span>正在读取截图…</span>
      </div>
    );
  }

  if (error || !currentId) {
    return (
      <div className="lightbox-window-state" data-testid="lightbox-error">
        <EmptyState
          icon="imageOff"
          title="无法打开截图"
          description={error ?? '找不到这张截图，可能已被删除。'}
          action={
            <Button variant="secondary" icon="x" onClick={close}>
              关闭
            </Button>
          }
        />
      </div>
    );
  }

  return (
    <ImageViewer
      open
      meetingId={meetingId}
      screenshots={screenshots}
      currentId={currentId}
      imageUrls={imageUrls}
      onClose={close}
      onNavigate={(entryId) => setCurrentId(entryId)}
      onPlay={(timeMs) => {
        void useAppStore.getState().playStart(pickTrack(timeMs), timeMs);
        close();
      }}
      onDelete={(entry) => void handleDelete(entry)}
      onReveal={(kind, entryId) => void useAppStore.getState().revealEntry(kind, entryId)}
    />
  );
}

export default LightboxWindow;
