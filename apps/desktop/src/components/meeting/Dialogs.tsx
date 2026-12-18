import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { invokePort } from '@/api/bridge';
import type { Doc, Entry, Preview, Segment, TrackReview } from '@/api/contracts';
import { clamp, formatClock } from '@/lib/format';
import { useEscape } from '@/lib/escape';
import { sortEntries } from '@/lib/transcript';
import { useAppStore } from '@/store/app';
import { Icon } from '@/components/icons';
import { Button, IconButton, Menu, Modal, Popup, Segmented, Spinner, cx } from '@/components/ui';

/* ============================== 查找与替换 ============================== */

export interface ReplaceRequestState {
  scope: 'full' | 'segment';
  segmentId?: string;
  search?: string;
  versionId: string;
  baseRevision: number;
  meetingId: string;
}

export interface ReplaceAppliedInfo {
  token: string;
  editId: string;
  count: number;
}

export function ReplaceDialog({
  request,
  segments,
  onClose,
  onApplied,
}: {
  request: ReplaceRequestState;
  segments: Segment[];
  onClose: () => void;
  onApplied: (doc: Doc, info: ReplaceAppliedInfo) => void;
}): JSX.Element {
  const [search, setSearch] = useState(request.search ?? '');
  const [replacement, setReplacement] = useState('');
  const [caseSensitive, setCaseSensitive] = useState(true);
  const [wholeWords, setWholeWords] = useState(true);
  const [preview, setPreview] = useState<Preview | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [previewing, setPreviewing] = useState(false);
  const [applyError, setApplyError] = useState<string | null>(null);
  const [applying, setApplying] = useState(false);
  const replacementRef = useRef<HTMLInputElement>(null);
  const seqRef = useRef(0);
  const isSegment = request.scope === 'segment';

  useEffect(() => {
    const seq = ++seqRef.current;
    setApplyError(null);
    if (!search) {
      setPreview(null);
      setPreviewError(null);
      setPreviewing(false);
      return;
    }
    if (isSegment && !replacement.trim()) {
      // 本段替换为空禁止确认，但仍展示匹配预览（不提交）。
    }
    setPreviewing(true);
    const timer = window.setTimeout(() => {
      void invokePort('text.preview', {
        versionId: request.versionId,
        search,
        replacement,
        caseSensitive,
        wholeWords,
        ...(request.segmentId ? { segmentId: request.segmentId } : {}),
      }).then((res) => {
        if (seq !== seqRef.current) return;
        setPreviewing(false);
        if (!res.ok) {
          setPreview(null);
          setPreviewError(
            res.error.code === 'WRONG_SCOPE' || res.error.code === 'NOT_FOUND' || res.error.code === 'STALE_REVISION'
              ? '当前会议或转写模型已变化，请重新打开查找与替换。'
              : res.error.message,
          );
          return;
        }
        setPreviewError(null);
        setPreview(res.data);
      });
    }, 220);
    return () => window.clearTimeout(timer);
  }, [search, replacement, caseSensitive, wholeWords, request.versionId, request.segmentId, isSegment]);

  const segmentById = useMemo(() => new Map(segments.map((s) => [s.id, s])), [segments]);
  const canConfirm = Boolean(
    preview && preview.count > 0 && !previewing && !applying && search.length > 0 && (!isSegment || replacement.trim().length > 0),
  );
  const extra = preview ? Math.max(0, preview.segmentCount - preview.preview.length) : 0;

  const apply = async () => {
    if (!canConfirm || !preview || applying) return;
    setApplying(true);
    setApplyError(null);
    const res = await invokePort(
      'text.apply',
      { versionId: request.versionId, token: preview.token, confirm: true },
      request.baseRevision,
    );
    setApplying(false);
    if (!res.ok) {
      if (res.error.code === 'STALE_REVISION') setApplyError('逐字稿已经变化，请重新预览后替换。');
      else if (res.error.code === 'WRONG_SCOPE' || res.error.code === 'NOT_FOUND') setApplyError('当前会议或转写模型已变化，请重新打开查找与替换。');
      else setApplyError(res.error.message);
      return;
    }
    const doc = res.data as Doc & { editId?: string };
    onApplied(doc, { token: preview.token, editId: doc.editId ?? preview.token, count: preview.count });
  };

  return (
    <Modal
      open
      onClose={onClose}
      title={isSegment ? '修正本段术语' : '查找与替换'}
      width={570}
      testId="replace-dialog"
      ariaLabel={isSegment ? '修正本段术语' : '查找与替换'}
      initialFocusRef={replacementRef as React.RefObject<HTMLElement>}
      footer={
        <>
          <Button variant="secondary" onClick={onClose} data-testid="replace-cancel">
            取消
          </Button>
          <Button variant="primary" disabled={!canConfirm} busy={applying} onClick={() => void apply()} data-testid="replace-confirm">
            {isSegment ? '确认替换本段' : '全部替换'}
          </Button>
        </>
      }
    >
      <p className="replace-desc">
        {isSegment ? '此次修正只应用到本段。原始转写保留。' : '应用到这场会议的整份逐字稿。原始转写保留。'}
      </p>
      <div className="form-row">
        <label className="form-label" htmlFor="replace-search">
          查找
        </label>
        <input
          id="replace-search"
          className="text-input"
          data-testid="replace-search"
          placeholder="输入要查找的文字"
          value={search}
          onChange={(event) => setSearch(event.target.value)}
          autoComplete="off"
        />
      </div>
      <div className="form-row">
        <label className="form-label" htmlFor="replace-replacement">
          替换为
        </label>
        <input
          id="replace-replacement"
          ref={replacementRef}
          className="text-input"
          data-testid="replace-replacement"
          placeholder="留空则移除匹配文字"
          value={replacement}
          onChange={(event) => setReplacement(event.target.value)}
          autoComplete="off"
        />
      </div>
      <div className="replace-checks">
        <label className="check-row">
          <input type="checkbox" checked={caseSensitive} onChange={(event) => setCaseSensitive(event.target.checked)} data-testid="replace-case" />
          <span>区分大小写</span>
        </label>
        <label className="check-row">
          <input type="checkbox" checked={wholeWords} onChange={(event) => setWholeWords(event.target.checked)} data-testid="replace-whole" />
          <span>只匹配完整英文词</span>
        </label>
      </div>
      <hr className="sep" />
      <div className="replace-preview" data-testid="replace-preview">
        {!search ? (
          <p className="replace-placeholder">输入文字后预览替换结果。</p>
        ) : previewError ? (
          <p className="inline-error" role="alert">
            <Icon name="warning" size={14} />
            {previewError}
          </p>
        ) : isSegment && !replacement.trim() && preview && preview.count > 0 ? (
          <p className="replace-placeholder">本段替换不能为空。要修正这段文字，请输入替换内容。</p>
        ) : previewing && !preview ? (
          <p className="replace-placeholder">
            <Spinner size={14} /> 正在预览…
          </p>
        ) : preview && preview.count === 0 ? (
          <p className="replace-placeholder">没有需要替换的文字。</p>
        ) : preview ? (
          <>
            <div className="replace-count" data-testid="replace-count">
              {previewing ? <Spinner size={12} /> : null}
              将在 {preview.segmentCount} 段中替换 {preview.count} 处
            </div>
            <div className="replace-list" data-testid="replace-list">
              {preview.preview.map((item) => {
                const seg = segmentById.get(item.id);
                return (
                  <div key={item.id} className="replace-item" data-testid="replace-preview-item">
                    <span className="replace-time">{seg ? formatClock(seg.startMs) : '--:--'}</span>
                    <div className="replace-texts">
                      <div className="replace-before">{item.before}</div>
                      <div className="replace-after">
                        {item.after ? (
                          item.after
                        ) : (
                          <span className="replace-cleared">（此段文字将清空）</span>
                        )}
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
            {extra > 0 ? <div className="replace-more">另有 {extra} 段，全部替换时一并更新。</div> : null}
          </>
        ) : (
          <p className="replace-placeholder">输入文字后预览替换结果。</p>
        )}
      </div>
      {applyError ? (
        <div className="inline-error" role="alert" data-testid="replace-error">
          <Icon name="warning" size={14} />
          {applyError}
        </div>
      ) : null}
    </Modal>
  );
}

/* ============================== 编辑笔记 ============================== */

export function NoteEditDialog({ entry, onClose }: { entry: Entry | null; onClose: () => void }): JSX.Element | null {
  const editNote = useAppStore((s) => s.editNote);
  const [text, setText] = useState(entry?.text ?? '');
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const inputRef = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    if (!entry) return;
    setText(entry.text ?? '');
    setError(null);
    setSaving(false);
  }, [entry?.id, entry?.text]);

  if (!entry) return null;
  const original = entry.text ?? '';
  const clean = text.trim();
  const unchanged = clean === original.trim();
  const canSave = Boolean(clean) && !unchanged && !saving;

  const save = async () => {
    if (!canSave) return;
    setSaving(true);
    setError(null);
    const res = await editNote(entry.id, text);
    setSaving(false);
    if (res.ok) onClose();
    else setError(res.error?.message ?? '保存失败，已保留输入。');
  };

  return (
    <Modal
      open
      onClose={onClose}
      title="编辑笔记"
      icon="note"
      width={420}
      testId="note-edit-dialog"
      ariaLabel="编辑笔记"
      initialFocusRef={inputRef as React.RefObject<HTMLElement>}
      footer={
        <>
          <Button variant="secondary" onClick={onClose} data-testid="note-edit-cancel">
            取消
          </Button>
          <Button variant="primary" disabled={!canSave} busy={saving} onClick={() => void save()} data-testid="note-edit-save">
            保存
          </Button>
        </>
      }
    >
      <div className="note-edit-meta">
        <span className="note-edit-time">
          <Icon name="clock" size={14} />
          {formatClock(entry.timeMs)}
        </span>
        <span>时间点不变</span>
      </div>
      <textarea
        ref={inputRef}
        className="note-edit-input"
        data-testid="note-edit-input"
        rows={5}
        value={text}
        placeholder="请输入笔记内容"
        aria-label="笔记内容"
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing || event.keyCode === 229) return;
          if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
            event.preventDefault();
            void save();
          }
        }}
      />
      <div className="form-hint">Ctrl+Enter 保存 · Esc 取消</div>
      {error ? (
        <div className="inline-error" role="alert" data-testid="note-edit-error">
          <Icon name="warning" size={14} />
          {error}
        </div>
      ) : null}
    </Modal>
  );
}

/* ============================== 确认术语 ============================== */

export interface TermConfirmRequest {
  segmentId: string;
  reviewId: string;
  original: string;
  candidates: string[];
  initial?: string;
}

export function TermConfirmDialog({
  request,
  onClose,
  onApply,
}: {
  request: TermConfirmRequest | null;
  onClose: () => void;
  onApply: (text: string) => Promise<{ ok: boolean; error?: string }>;
}): JSX.Element | null {
  const [text, setText] = useState(request?.initial ?? '');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!request) return;
    setText(request.initial ?? '');
    setError(null);
    setBusy(false);
  }, [request?.reviewId, request?.original, request?.initial]);

  if (!request) return null;
  const clean = text.trim();
  const submit = async () => {
    if (!clean || busy) return;
    setBusy(true);
    setError(null);
    const res = await onApply(clean);
    setBusy(false);
    if (res.ok) onClose();
    else setError(res.error ?? '操作未完成，请重试。');
  };

  return (
    <Modal
      open
      onClose={onClose}
      title="确认术语"
      icon="circleQuestion"
      width={420}
      testId="term-confirm-dialog"
      ariaLabel="确认术语"
      initialFocusRef={inputRef as React.RefObject<HTMLElement>}
      footer={
        <>
          <Button variant="secondary" onClick={onClose} data-testid="term-confirm-cancel">
            取消
          </Button>
          <Button variant="primary" disabled={!clean || busy} busy={busy} onClick={() => void submit()} data-testid="term-confirm-submit">
            确认并应用到本场
          </Button>
        </>
      }
    >
      <p className="term-desc">将「{request.original}」在本场逐字稿中的相同写法统一，并保存到术语库。</p>
      {request.candidates.length > 0 ? (
        <div className="term-candidates">
          <span className="term-candidates-label">候选：</span>
          {request.candidates.map((candidate) => (
            <button
              key={candidate}
              type="button"
              className={cx('candidate-chip', clean === candidate && 'is-selected')}
              onClick={() => setText(candidate)}
            >
              {candidate}
            </button>
          ))}
        </div>
      ) : null}
      <label className="form-label" htmlFor="term-standard">
        标准写法
      </label>
      <input
        id="term-standard"
        ref={inputRef}
        className="text-input"
        data-testid="term-confirm-input"
        placeholder="输入标准写法"
        value={text}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing || event.keyCode === 229) return;
          if (event.key === 'Enter') {
            event.preventDefault();
            event.stopPropagation();
            void submit();
          }
        }}
      />
      {error ? (
        <div className="inline-error" role="alert" data-testid="term-confirm-error">
          <Icon name="warning" size={14} />
          {error}
        </div>
      ) : null}
    </Modal>
  );
}

/* ============================== 笔记与截图导航 ============================== */

export function EventNavigator({
  open,
  anchor,
  entries,
  currentId,
  imageUrls,
  imageErrors,
  onClose,
  onSelect,
  onDelete,
}: {
  open: boolean;
  anchor: HTMLElement | DOMRect | { current: HTMLElement | null } | null;
  entries: Entry[];
  currentId: string | null;
  imageUrls: Record<string, string>;
  imageErrors: Record<string, string>;
  onClose: () => void;
  onSelect: (entry: Entry) => void;
  onDelete: (entry: Entry) => void;
}): JSX.Element | null {
  const [kind, setKind] = useState<'all' | 'note' | 'screenshot'>('all');
  useEffect(() => {
    if (open) setKind('all');
  }, [open]);
  const sorted = useMemo(() => sortEntries(entries), [entries]);
  const notes = sorted.filter((e) => e.kind === 'note');
  const shots = sorted.filter((e) => e.kind === 'screenshot');
  const filtered = kind === 'note' ? notes : kind === 'screenshot' ? shots : sorted;
  if (!open) return null;
  return (
    <Popup
      open={open}
      onClose={onClose}
      anchor={anchor}
      ariaLabel="笔记与截图"
      testId="event-navigator"
      width={340}
      align="end"
      className="event-nav"
      initialFocus="container"
    >
      <div className="event-nav-head">
        <div>
          <div className="event-nav-title">笔记与截图</div>
          <div className="event-nav-sub">
            {notes.length} 条笔记 · {shots.length} 张截图
          </div>
        </div>
      </div>
      <div className="event-nav-seg">
        <Segmented
          ariaLabel="类型"
          size="sm"
          value={kind}
          onChange={setKind}
          options={[
            { value: 'all', label: '全部' },
            { value: 'note', label: '笔记' },
            { value: 'screenshot', label: '截图' },
          ]}
        />
      </div>
      <div className="event-nav-list" role="list">
        {filtered.length === 0 ? (
          <div className="event-nav-empty">没有符合筛选条件的内容</div>
        ) : (
          filtered.map((entry) => {
            const isNote = entry.kind === 'note';
            return (
              <div
                key={entry.id}
                className={cx('event-nav-row', currentId === entry.id && 'is-current')}
                role="listitem"
                data-testid="event-nav-row"
                data-entry-id={entry.id}
                onClick={() => onSelect(entry)}
              >
                <span className="event-nav-time">{formatClock(entry.timeMs)}</span>
                {isNote ? (
                  <span className="event-nav-note-icon">
                    <Icon name="note" size={16} />
                  </span>
                ) : imageUrls[entry.id] ? (
                  <img className="event-nav-thumb" src={imageUrls[entry.id]} alt="截图" />
                ) : (
                  <span className="event-nav-thumb event-nav-thumb-empty">
                    <Icon name="imageOff" size={16} />
                  </span>
                )}
                <span className="event-nav-text">
                  {isNote ? entry.text : entry.kind === 'screenshot' ? '截图' : '重点'}
                </span>
                <span className="event-nav-row-action">
                  <IconButton
                    icon="trash"
                    label={`删除${isNote ? '笔记' : '截图'}`}
                    tip={`删除${isNote ? '笔记' : '截图'}`}
                    iconSize={14}
                    onClick={(event) => {
                      event.stopPropagation();
                      onDelete(entry);
                    }}
                  />
                </span>
              </div>
            );
          })
        )}
      </div>
      <div className="event-nav-foot">
        <span data-tip="右键记录卡也可以删除">点一行跳过去</span>
        <span>{imageErrors && filtered.some((e) => imageErrors[e.id]) ? '有截图无法读取' : ''}</span>
      </div>
    </Popup>
  );
}

/* ============================== 图片灯箱 ============================== */

export interface ImageViewerProps {
  open: boolean;
  meetingId: string;
  screenshots: Entry[];
  currentId: string | null;
  imageUrls: Record<string, string>;
  onClose: () => void;
  onNavigate: (entryId: string) => void;
  onPlay: (timeMs: number) => void;
  onDelete: (entry: Entry) => void;
  onReveal: (kind: 'image' | 'entry', entryId: string) => void;
}

export function ImageViewer({
  open,
  meetingId,
  screenshots,
  currentId,
  imageUrls,
  onClose,
  onNavigate,
  onPlay,
  onDelete,
  onReveal,
}: ImageViewerProps): JSX.Element | null {
  const shots = useMemo(() => sortEntries(screenshots), [screenshots]);
  const index = shots.findIndex((s) => s.id === currentId);
  const current = index >= 0 ? shots[index] : null;
  const [zoom, setZoom] = useState(1);
  const [offset, setOffset] = useState({ x: 0, y: 0 });
  const [dragging, setDragging] = useState(false);
  const [fullUrl, setFullUrl] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState(false);
  const cacheRef = useRef<Map<string, string>>(new Map());
  const imgWrapRef = useRef<HTMLDivElement>(null);
  const overlayRef = useRef<HTMLDivElement>(null);
  const previousFocus = useRef<Element | null>(null);
  const dragRef = useRef<{ x: number; y: number; ox: number; oy: number } | null>(null);
  const currentIdRef = useRef(currentId);
  currentIdRef.current = currentId;

  useEscape(onClose, open);

  // 打开时保存焦点、锁定 body 样式、恢复焦点。
  useEffect(() => {
    if (!open) return;
    previousFocus.current = document.activeElement;
    document.body.classList.add('lightbox-open');
    const timer = window.setTimeout(() => overlayRef.current?.focus({ preventScroll: true }), 0);
    return () => {
      window.clearTimeout(timer);
      document.body.classList.remove('lightbox-open');
      const prev = previousFocus.current;
      if (prev instanceof HTMLElement && prev.isConnected) {
        window.setTimeout(() => {
          if (prev.isConnected) prev.focus({ preventScroll: true });
        }, 0);
      }
    };
  }, [open]);

  // 切换图片时复位缩放与偏移。
  useEffect(() => {
    setZoom(1);
    setOffset({ x: 0, y: 0 });
    setDragging(false);
    setLoadError(false);
    if (!current) {
      setFullUrl(null);
      setLoading(false);
      return;
    }
    const entryId = current.id;
    const cached = cacheRef.current.get(entryId);
    if (cached) {
      setFullUrl(cached);
      setLoading(false);
      return;
    }
    setFullUrl(imageUrls[entryId] ?? null);
    setLoading(true);
    let cancelled = false;
    void invokePort('timeline.image', { meetingId, entryId, size: 'full' }).then((res) => {
      if (cancelled) return;
      setLoading(false);
      if (res.ok) {
        cacheRef.current.set(entryId, res.data.url);
        if (currentIdRef.current === entryId) setFullUrl(res.data.url);
      } else if (!imageUrls[entryId]) {
        setLoadError(true);
      }
    });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [current?.id, meetingId]);

  const resetZoom = useCallback(() => {
    setZoom(1);
    setOffset({ x: 0, y: 0 });
  }, []);
  const setZoomClamped = useCallback(
    (next: number) => {
      const value = clamp(Math.round(next * 100) / 100, 0.5, 8);
      setZoom(value);
      if (value <= 1) setOffset({ x: 0, y: 0 });
    },
    [],
  );
  const deleteCurrent = useCallback(() => {
    if (current) onDelete(current);
  }, [current, onDelete]);
  const goPrev = useCallback(() => {
    if (index > 0) onNavigate(shots[index - 1].id);
  }, [index, onNavigate, shots]);
  const goNext = useCallback(() => {
    if (index >= 0 && index < shots.length - 1) onNavigate(shots[index + 1].id);
  }, [index, onNavigate, shots]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      if (event.ctrlKey || event.metaKey || event.altKey) return;
      if (event.key === 'ArrowLeft') {
        event.preventDefault();
        goPrev();
      } else if (event.key === 'ArrowRight') {
        event.preventDefault();
        goNext();
      } else if (event.key === 'Delete' || event.key === 'Backspace') {
        event.preventDefault();
        deleteCurrent();
      } else if (event.key === '+' || event.key === '=') {
        event.preventDefault();
        setZoom((z) => {
          const next = clamp(z * 1.25, 0.5, 8);
          if (next <= 1) setOffset({ x: 0, y: 0 });
          return next;
        });
      } else if (event.key === '-' || event.key === '_') {
        event.preventDefault();
        setZoom((z) => {
          const next = clamp(z / 1.25, 0.5, 8);
          if (next <= 1) setOffset({ x: 0, y: 0 });
          return next;
        });
      } else if (event.key === '0') {
        event.preventDefault();
        resetZoom();
      }
    };
    document.addEventListener('keydown', onKeyDown);
    return () => document.removeEventListener('keydown', onKeyDown);
  }, [open, goPrev, goNext, deleteCurrent, resetZoom]);

  // 焦点锁定在灯箱内。
  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Tab') return;
      const root = overlayRef.current;
      if (!root) return;
      const nodes = Array.from(root.querySelectorAll<HTMLElement>('button:not([disabled]):not([aria-disabled="true"])')).filter((n) => n.getClientRects().length > 0);
      if (nodes.length === 0) return;
      const first = nodes[0];
      const last = nodes[nodes.length - 1];
      const active = document.activeElement;
      if (event.shiftKey) {
        if (active === first || !root.contains(active)) {
          event.preventDefault();
          last.focus();
        }
      } else if (active === last || !root.contains(active)) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener('keydown', onKeyDown, true);
    return () => document.removeEventListener('keydown', onKeyDown, true);
  }, [open]);

  if (!open || !current) return null;

  const canvas = imgWrapRef.current;
  const pan = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!dragRef.current || zoom <= 1) return;
    const rect = canvas?.getBoundingClientRect();
    const maxX = rect ? (rect.width * (zoom - 1)) / 2 : 400;
    const maxY = rect ? (rect.height * (zoom - 1)) / 2 : 300;
    const dx = event.clientX - dragRef.current.x;
    const dy = event.clientY - dragRef.current.y;
    setOffset({
      x: clamp(dragRef.current.ox + dx, -maxX, maxX),
      y: clamp(dragRef.current.oy + dy, -maxY, maxY),
    });
  };

  const overlay = (
    <div
      ref={overlayRef}
      className="lightbox"
      role="dialog"
      aria-modal="true"
      aria-label={`截图 ${index + 1}/${shots.length} · ${formatClock(current.timeMs)}`}
      data-testid="image-viewer"
      tabIndex={-1}
      onContextMenu={(event) => event.preventDefault()}
    >
      <div className="lightbox-top">
        <div className="lightbox-caption">
          截图 {index + 1}/{shots.length} · {formatClock(current.timeMs)}
        </div>
        <div className="lightbox-actions">
          <IconButton icon="minus" label="缩小" tip="缩小" tone="ghost" onClick={() => setZoomClamped(zoom / 1.25)} data-testid="lightbox-zoom-out" />
          <button
            type="button"
            className="lightbox-zoom-label"
            data-testid="lightbox-zoom-reset"
            data-tip="适合窗口 · 按 0 复位"
            aria-label={`当前比例 ${Math.round(zoom * 100)}%，点击适合窗口`}
            onClick={resetZoom}
          >
            {Math.round(zoom * 100)}%
          </button>
          <IconButton icon="plus" label="放大" tip="放大" tone="ghost" onClick={() => setZoomClamped(zoom * 1.25)} data-testid="lightbox-zoom-in" />
          <span className="lightbox-sep" aria-hidden="true" />
          <IconButton
            icon="play"
            label="从截图时间回听"
            tip="从截图时间回听"
            tone="ghost"
            onClick={() => onPlay(current.timeMs)}
            data-testid="lightbox-play"
          />
          <IconButton
            icon="external"
            label="在默认图片查看器中打开"
            tip="在默认图片查看器中打开"
            tone="ghost"
            onClick={() => onReveal('image', current.id)}
            data-testid="lightbox-reveal-image"
          />
          <IconButton
            icon="folderOpen"
            label="在资源管理器中显示"
            tip="在资源管理器中显示"
            tone="ghost"
            onClick={() => onReveal('entry', current.id)}
            data-testid="lightbox-reveal-entry"
          />
          <IconButton icon="trash" label="删除这张截图" tip="删除这张截图" tone="danger" onClick={deleteCurrent} data-testid="lightbox-delete" />
          <IconButton icon="x" label="关闭" tip="关闭" tone="ghost" onClick={onClose} data-testid="lightbox-close" />
        </div>
      </div>
      <div className="lightbox-stage">
        {index > 0 ? (
          <button type="button" className="lightbox-nav lightbox-nav-prev" aria-label="上一张" data-tip="上一张" data-testid="lightbox-prev" onClick={goPrev}>
            <Icon name="chevronLeft" size={22} />
          </button>
        ) : null}
        <div
          ref={imgWrapRef}
          className={cx('lightbox-image-wrap', zoom > 1 && 'is-zoomed', dragging && 'is-dragging')}
          style={{ transform: `translate(${offset.x}px, ${offset.y}px) scale(${zoom})` }}
          onDoubleClick={() => (zoom > 1 ? resetZoom() : setZoomClamped(2))}
          onPointerDown={(event) => {
            if (zoom <= 1 || event.button !== 0) return;
            event.preventDefault();
            try {
              event.currentTarget.setPointerCapture(event.pointerId);
            } catch {
              /* ignore */
            }
            dragRef.current = { x: event.clientX, y: event.clientY, ox: offset.x, oy: offset.y };
            setDragging(true);
          }}
          onPointerMove={pan}
          onPointerUp={(event) => {
            dragRef.current = null;
            setDragging(false);
            try {
              event.currentTarget.releasePointerCapture(event.pointerId);
            } catch {
              /* ignore */
            }
          }}
          onPointerCancel={() => {
            dragRef.current = null;
            setDragging(false);
          }}
        >
          {loadError && !fullUrl ? (
            <div className="lightbox-error" role="alert">
              <Icon name="imageOff" size={40} />
              <span>无法读取截图</span>
            </div>
          ) : (
            <>
              {loading ? (
                <div className="lightbox-loading">
                  <Spinner size={22} />
                </div>
              ) : null}
              <img
                className="lightbox-image"
                data-testid="lightbox-image"
                src={fullUrl ?? undefined}
                alt={`截图 ${formatClock(current.timeMs)}`}
                draggable={false}
                onLoad={() => setLoading(false)}
                onError={() => {
                  setLoading(false);
                  setLoadError(true);
                }}
              />
            </>
          )}
        </div>
        {index >= 0 && index < shots.length - 1 ? (
          <button type="button" className="lightbox-nav lightbox-nav-next" aria-label="下一张" data-tip="下一张" data-testid="lightbox-next" onClick={goNext}>
            <Icon name="chevronRight" size={22} />
          </button>
        ) : null}
      </div>
      {shots.length > 1 ? (
        <div className="lightbox-filmstrip" role="list" aria-label="截图列表">
          {shots.map((shot, shotIndex) => (
            <button
              key={shot.id}
              type="button"
              role="listitem"
              className={cx('lightbox-film', shot.id === current.id && 'is-current')}
              aria-label={`第 ${shotIndex + 1} 张截图 ${formatClock(shot.timeMs)}`}
              data-testid="lightbox-film-item"
              onClick={() => onNavigate(shot.id)}
            >
              {imageUrls[shot.id] ? (
                <img src={imageUrls[shot.id]} alt="" draggable={false} />
              ) : (
                <span className="lightbox-film-empty">
                  <Icon name="image" size={18} />
                </span>
              )}
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );

  return createPortal(overlay, document.body);
}

/* ============================== 双轨复核 ============================== */

export function EchoReviewDialog({
  open,
  meetingId,
  versionId,
  segments,
  onClose,
  onResolved,
}: {
  open: boolean;
  meetingId: string;
  versionId: string;
  segments: Segment[];
  onClose: () => void;
  onResolved: (doc: Doc) => void;
}): JSX.Element | null {
  const [pairs, setPairs] = useState<TrackReview[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const load = useCallback(async () => {
    setError(null);
    const res = await invokePort('transcript.echoPairs', { meetingId, versionId });
    if (!res.ok) {
      setPairs(null);
      setError(res.error.message);
      return;
    }
    setPairs(res.data);
  }, [meetingId, versionId]);

  useEffect(() => {
    if (!open) return;
    setPairs(null);
    setError(null);
    setBusy(null);
    void load();
  }, [open, load]);

  if (!open) return null;

  const resolve = async (pair: TrackReview, fold: boolean) => {
    if (busy) return;
    setBusy(`${pair.id}:${fold}`);
    setError(null);
    const res = await invokePort('transcript.echoResolve', {
      meetingId,
      versionId,
      id: pair.id,
      remote: pair.remote,
      fold,
      keepMic: pair.keepMic,
    });
    setBusy(null);
    if (!res.ok) {
      setError(res.error.message);
      return;
    }
    onResolved(res.data);
    await load();
  };

  const play = (track: 'microphone' | 'meeting', positionMs: number) => {
    void useAppStore.getState().playStart(track, positionMs);
  };

  return (
    <Modal
      open
      onClose={onClose}
      title="双轨复核"
      icon="wave"
      width={620}
      testId="echo-review-dialog"
      ariaLabel="双轨复核"
      footer={
        <Button variant="secondary" onClick={onClose} data-testid="echo-review-close">
          关闭
        </Button>
      }
    >
      <p className="echo-review-intro">
        先分别回听两条音轨。时间相近不代表内容相同；有插话时请保留两条，原始录音不会被裁剪。
      </p>
      {error ? (
        <div className="inline-error" role="alert" data-testid="echo-review-error">
          {error}
        </div>
      ) : null}
      {pairs === null && !error ? (
        <div className="echo-review-loading">
          <Spinner /> <span>正在比对双轨发言…</span>
        </div>
      ) : null}
      {pairs !== null && pairs.length === 0 ? (
        <p className="echo-review-empty" data-testid="echo-review-empty">
          没有发现需要复核的双轨发言。
        </p>
      ) : null}
      {pairs && pairs.length > 0 ? (
        <div className="echo-review-list">
          {(pairs ?? []).map((pair) => {
            const mic = segments[pair.id];
            const remote = segments[pair.remote];
            if (!mic || !remote) return null;
            const rowKey = `${pair.id}-${pair.remote}`;
            return (
              <div className="echo-review-row" key={rowKey} data-testid={`echo-review-row-${rowKey}`}>
                <div className="echo-review-meta">
                  相近发言 · 约 {Math.abs(pair.delay).toFixed(2)} 秒时差
                </div>
                <div className="echo-review-track">
                  <div className="echo-review-track-head">
                    <span>麦克风 · {formatClock(mic.startMs)}</span>
                    <button
                      type="button"
                      className="link-button"
                      onClick={() => play('microphone', mic.startMs)}
                      data-testid={`echo-review-play-mic-${rowKey}`}
                    >
                      回听
                    </button>
                  </div>
                  <p className="echo-review-text">{mic.raw}</p>
                </div>
                <div className="echo-review-track">
                  <div className="echo-review-track-head">
                    <span>会议声音 · {formatClock(remote.startMs)}</span>
                    <button
                      type="button"
                      className="link-button"
                      onClick={() => play('meeting', remote.startMs)}
                      data-testid={`echo-review-play-remote-${rowKey}`}
                    >
                      回听
                    </button>
                  </div>
                  <p className="echo-review-text">{remote.raw}</p>
                </div>
                <div className="echo-review-actions">
                  <Button
                    variant="secondary"
                    size="sm"
                    disabled={busy !== null}
                    busy={busy === `${pair.id}:false`}
                    onClick={() => void resolve(pair, false)}
                    data-testid={`echo-review-keep-${rowKey}`}
                  >
                    保留两条
                  </Button>
                  <Button
                    variant="secondary"
                    size="sm"
                    disabled={busy !== null}
                    busy={busy === `${pair.id}:true`}
                    onClick={() => void resolve(pair, true)}
                    data-testid={`echo-review-fold-${rowKey}`}
                  >
                    确认重复，收起一行
                  </Button>
                </div>
              </div>
            );
          })}
        </div>
      ) : null}
    </Modal>
  );
}

export { Menu };
