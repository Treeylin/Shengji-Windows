import { useEffect, useMemo, useRef, useState } from 'react';
import { invokePort } from '@/api/bridge';
import type { Batch, Catalog, Term } from '@/api/contracts';
import type { ProfileExt } from '@/api/extensions';
import { useAppStore } from '@/store/app';
import { Icon } from '@/components/icons';
import { Button, IconButton, Menu, Modal, Segmented, Spinner, cx } from '@/components/ui';

type LibraryTab = 'voice' | 'glossary';

const BUILTIN_CATEGORIES = ['人名', '行业专业术语', '常见语'];
const SAMPLE_TEXT = '今天下午三点，我们开新品设计评审会。请许宁确认这批样机的寄送时间，周五之前寄出。夜间模式的亮度降低百分之五十，屏幕看起来更舒服。';

function normalizeTab(raw: string | null | undefined): LibraryTab {
  const value = (raw ?? '').toLowerCase();
  if (value === 'glossary' || value === 'terms' || value === 'term') return 'glossary';
  return 'voice';
}

function initialTab(): LibraryTab {
  try {
    return normalizeTab(new URLSearchParams(window.location.search).get('tab'));
  } catch {
    return 'voice';
  }
}

function splitList(text: string): string[] {
  return Array.from(
    new Set(
      text
        .split(/[\n,，、;；]+/)
        .map((s) => s.trim())
        .filter(Boolean),
    ),
  );
}

function policyText(policy: Term['policy']): string {
  if (policy === 'automatic') return '自动替换：逐字稿里出现时直接用标准词';
  if (policy === 'conservative') return '保守：只提示确认，不自动替换';
  return '待确认：出现时提示确认后再统一';
}

function termMatches(term: Term, query: string): boolean {
  const q = query.toLowerCase();
  return [term.standard, term.note, ...term.variants, ...term.aliases, ...term.confirmedAliases].some((value) =>
    value.toLowerCase().includes(q),
  );
}

/* ============================== 本机声纹 ============================== */

function VoiceTab(): JSX.Element {
  const profiles = useAppStore((s) => s.profiles);
  const enrollment = useAppStore((s) => s.enrollment);
  const enrollNotice = useAppStore((s) => s.enrollNotice);
  const startEnrollment = useAppStore((s) => s.startEnrollment);
  const cancelEnrollment = useAppStore((s) => s.cancelEnrollment);
  const forgetProfile = useAppStore((s) => s.forgetProfile);
  const askConfirm = useAppStore((s) => s.askConfirm);
  const [name, setName] = useState('我');
  const [nameError, setNameError] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  const [cancelling, setCancelling] = useState(false);

  const active = Boolean(enrollment?.active);
  const elapsed = enrollment?.elapsedMs ?? 0;
  const percent = Math.min(100, Math.round((elapsed / 15000) * 100));
  const remaining = Math.max(0, Math.ceil((15000 - elapsed) / 1000));
  const selfProfile = profiles.find((p) => p.isSelf);
  const buttonLabel = active ? '正在录制…' : selfProfile || profiles.length > 0 ? '补录 15 秒' : '录制 15 秒';

  useEffect(() => {
    if (selfProfile && !active && name === '我') {
      // 已有本人声纹时沿用称呼，避免误建第二份。
      setName(selfProfile.name);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selfProfile?.id]);

  const start = async () => {
    if (active || starting) return;
    const clean = name.trim();
    if (!clean || clean.length > 50 || /[\r\n]/.test(clean)) {
      setNameError('请填写 1–50 字的称呼，使用一行。');
      return;
    }
    setNameError(null);
    setStarting(true);
    await startEnrollment(clean);
    setStarting(false);
  };

  const cancel = async () => {
    if (!active || cancelling) return;
    setCancelling(true);
    await cancelEnrollment();
    setCancelling(false);
  };

  const forget = async (profile: ProfileExt) => {
    const ok = await askConfirm({
      title: '忘记这个声音？',
      message: `「${profile.name}」的本机声纹样本会被删除；已转写的逐字稿和会议纪要不受影响。`,
      confirmLabel: '忘记这个声音',
      cancelLabel: '取消',
      tone: 'danger',
      icon: 'trash',
      testId: 'forget-voice-dialog',
    });
    if (!ok) return;
    await forgetProfile(profile.id);
  };

  return (
    <div className="voice-tab" data-testid="library-voice">
      <div className="voice-record-card">
        <div className="voice-head">
          <div>
            <h2 className="library-section-title">我的声纹</h2>
            <p className="library-section-desc">只保存在这台电脑，用来在逐字稿里认出「我」。录音和样本不会离开本机。</p>
          </div>
          {profileCountBadge(profiles)}
        </div>
        <div className="voice-name-row">
          <label className="form-label" htmlFor="voice-name">
            称呼
          </label>
          <input
            id="voice-name"
            className="text-input voice-name-input"
            data-testid="voice-name"
            value={name}
            maxLength={50}
            disabled={active}
            placeholder="我"
            onChange={(event) => {
              setName(event.target.value);
              setNameError(null);
            }}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing || event.keyCode === 229) return;
              if (event.key === 'Enter') {
                event.preventDefault();
                void start();
              }
            }}
          />
          <Button
            variant="primary"
            icon={active ? undefined : 'record'}
            busy={starting || active}
            disabled={active || starting}
            onClick={() => void start()}
            data-testid="voice-record"
          >
            {buttonLabel}
          </Button>
        </div>
        {nameError ? (
          <div className="field-error" role="alert" data-testid="voice-name-error">
            {nameError}
          </div>
        ) : null}
        <div className={cx('voice-reading', active && 'is-active')}>
          <div className="voice-reading-label">
            {active ? (
              <>
                <Spinner size={13} />
                {elapsed >= 13500 ? '正在本机提取声纹。' : `正在采样… 还剩约 ${remaining} 秒`}
              </>
            ) : (
              <>
                <Icon name="wave" size={14} />
                朗读下面这段文字
              </>
            )}
          </div>
          <p className="voice-reading-text">「{SAMPLE_TEXT}」</p>
          <div className="voice-reading-hint">保持自然语速，不需要刻意读慢。完成后会在本机提取声纹，不上传音频。</div>
          {active ? (
            <>
              <div className="voice-progress" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent} aria-label="声纹录制进度">
                <span style={{ width: `${percent}%` }} />
              </div>
              <div className="voice-progress-foot">
                <span>{(elapsed / 1000).toFixed(1)} / 15.0 秒</span>
                <Button variant="secondary" size="sm" busy={cancelling} onClick={() => void cancel()} data-testid="voice-cancel">
                  取消录制
                </Button>
              </div>
            </>
          ) : null}
        </div>
        {enrollNotice ? (
          <div className="voice-notice" role="status" data-testid="voice-notice">
            <Icon name="info" size={14} />
            <span>{enrollNotice}</span>
          </div>
        ) : null}
      </div>

      <div className="voice-list-section">
        <div className="voice-list-head">
          <h2 className="library-section-title">已记住的声音</h2>
          <span className="voice-list-count">{profiles.length} 个</span>
        </div>
        {profiles.length === 0 ? (
          <div className="voice-empty" data-testid="voice-empty">
            <Icon name="personWave" size={26} />
            <p>尚未记住任何声音。你也可以在逐字稿里确认其他说话人后选择「记住声音」。</p>
          </div>
        ) : (
          <div className="voice-list" data-testid="voice-list">
            {profiles.map((profile, index) => (
              <div key={profile.id} className="voice-row" data-testid={`voice-row-${profile.id}`}>
                <span className={cx('voice-avatar', `tone-${index % 5}`)}>{profile.name.slice(0, 1) || '声'}</span>
                <div className="voice-row-main">
                  <div className="voice-row-name">
                    <span>{profile.name}</span>
                    {profile.isSelf ? <span className="voice-tag is-self">本人</span> : null}
                    <span className={cx('voice-tag', profile.verified ? 'is-verified' : 'is-pending')}>
                      {profile.verified ? '已跨会验证' : '待验证'}
                    </span>
                  </div>
                  <div className="voice-row-meta">
                    {profile.sampleCount} 个样本
                    {typeof profile.recordingCount === 'number' ? ` · ${profile.recordingCount} 场录音` : ''}
                    {profile.verified ? '' : ' · 在不同会议里再确认一次后会更有把握'}
                  </div>
                </div>
                <Button variant="ghost" size="sm" icon="trash" onClick={() => void forget(profile)} data-testid={`voice-forget-${profile.id}`}>
                  忘记…
                </Button>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

function profileCountBadge(profiles: ProfileExt[]): JSX.Element | null {
  if (profiles.length === 0) return null;
  return <span className="voice-total">已记住 {profiles.length} 个声音</span>;
}

/* ============================== 术语编辑模态 ============================== */

function TermEditorModal({
  term,
  catalog,
  defaultCategory,
  onClose,
  onSaved,
}: {
  term: Term | null;
  catalog: Catalog;
  defaultCategory: string;
  onClose: () => void;
  onSaved: (catalog: Catalog, message: string) => void;
}): JSX.Element {
  const [standard, setStandard] = useState(term?.standard ?? '');
  const [variants, setVariants] = useState((term?.variants ?? []).join('\n'));
  const [aliases, setAliases] = useState((term?.aliases ?? []).join('\n'));
  const [confirmedAliases, setConfirmedAliases] = useState((term?.confirmedAliases ?? []).join('\n'));
  const [category, setCategory] = useState(term?.category ?? defaultCategory ?? catalog.categories[0] ?? '');
  const [cats, setCats] = useState<string[]>(catalog.categories);
  const [policy, setPolicy] = useState<Term['policy']>(term?.policy ?? 'review');
  const [note, setNote] = useState(term?.note ?? '');
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [addingCategory, setAddingCategory] = useState(false);
  const [newCategory, setNewCategory] = useState('');
  const [categoryError, setCategoryError] = useState<string | null>(null);
  const standardRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    setCats(catalog.categories);
  }, [catalog.categories]);

  const addCategory = async () => {
    const name = newCategory.trim();
    if (!name || name.length > 12 || /[\r\n]/.test(name)) {
      setCategoryError('分类名称请输入 1–12 个字，使用一行。');
      return;
    }
    if (cats.includes(name)) {
      setCategoryError('已有同名分类。');
      return;
    }
    if (cats.length >= 6) {
      setCategoryError('最多可显示 6 个分类。');
      return;
    }
    const current = useAppStore.getState().catalog;
    if (!current) return;
    const res = await invokePort('glossary.category', { action: 'add', name }, current.revision);
    if (!res.ok) {
      setCategoryError(res.error.message);
      return;
    }
    useAppStore.setState({ catalog: res.data });
    setCats(res.data.categories);
    setCategory(name);
    setNewCategory('');
    setAddingCategory(false);
    setCategoryError(null);
  };

  const save = async () => {
    if (saving) return;
    const cleanStandard = standard.trim();
    if (!cleanStandard || cleanStandard.length > 100 || /[\r\n]/.test(cleanStandard)) {
      setError('请填写 1–100 字的标准术语。');
      return;
    }
    if (!category) {
      setError('请选择一个分类。');
      return;
    }
    const v = splitList(variants);
    const a = splitList(aliases);
    const c = splitList(confirmedAliases);
    if ([...v, ...a, ...c].some((x) => x.length > 100 || /[\r\n]/.test(x))) {
      setError('误写和别名每项最多 100 字。');
      return;
    }
    if (Array.from(note).length > 2000) {
      setError('备注最多 2000 字。');
      return;
    }
    const current = useAppStore.getState().catalog;
    if (!current) return;
    setSaving(true);
    setError(null);
    const res = await invokePort(
      'glossary.save',
      {
        action: 'save',
        item: {
          ...(term?.id ? { id: term.id } : {}),
          category,
          standard: cleanStandard,
          variants: v.filter((x) => x !== cleanStandard),
          aliases: a.filter((x) => x !== cleanStandard),
          confirmedAliases: c.filter((x) => x !== cleanStandard),
          policy,
          note: note.trim(),
        } satisfies Term,
      },
      current.revision,
    );
    setSaving(false);
    if (!res.ok) {
      setError(res.error.message);
      return;
    }
    useAppStore.setState({ catalog: res.data });
    onSaved(res.data, term ? '已保存术语修改。' : '已添加术语。');
  };

  return (
    <Modal
      open
      onClose={onClose}
      title={term ? '编辑术语' : '新增术语'}
      icon="bookOpen"
      width={560}
      testId="term-editor-dialog"
      ariaLabel={term ? '编辑术语' : '新增术语'}
      initialFocusRef={standardRef as React.RefObject<HTMLElement>}
      footer={
        <>
          <Button variant="secondary" onClick={onClose} data-testid="term-cancel">
            取消
          </Button>
          <Button variant="primary" busy={saving} onClick={() => void save()} data-testid="term-save">
            保存
          </Button>
        </>
      }
    >
      <div className="term-editor">
        <div className="form-row">
          <label className="form-label" htmlFor="term-standard">
            标准词
          </label>
          <input
            id="term-standard"
            ref={standardRef}
            className="text-input"
            data-testid="term-standard-input"
            placeholder="例如：飞书妙记"
            value={standard}
            maxLength={100}
            onChange={(event) => { setStandard(event.target.value); setError(null); }}
          />
        </div>
        <div className="form-row">
          <label className="form-label" htmlFor="term-category">
            分类
          </label>
          <div className="term-category-row">
            <select
              id="term-category"
              className="text-input"
              data-testid="term-category-select"
              value={category}
              onChange={(event) => setCategory(event.target.value)}
            >
              {cats.map((name) => (
                <option key={name} value={name}>
                  {name}
                </option>
              ))}
            </select>
            {!addingCategory ? (
              <button type="button" className="link-btn" onClick={() => { setAddingCategory(true); setCategoryError(null); }} data-testid="term-add-category">
                + 新建分类
              </button>
            ) : (
              <div className="term-add-category-row">
                <input
                  className="text-input"
                  data-testid="term-new-category"
                  placeholder="1–12 字"
                  maxLength={12}
                  value={newCategory}
                  onChange={(event) => { setNewCategory(event.target.value); setCategoryError(null); }}
                  onKeyDown={(event) => {
                    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
                    if (event.key === 'Enter') {
                      event.preventDefault();
                      void addCategory();
                    }
                  }}
                />
                <Button variant="secondary" size="sm" onClick={() => void addCategory()} data-testid="term-new-category-add">
                  添加
                </Button>
                <button type="button" className="link-btn" onClick={() => { setAddingCategory(false); setNewCategory(''); setCategoryError(null); }}>
                  取消
                </button>
              </div>
            )}
          </div>
          {categoryError ? (
            <div className="field-error" role="alert" data-testid="term-category-error">
              {categoryError}
            </div>
          ) : null}
        </div>
        <div className="form-row">
          <label className="form-label" htmlFor="term-variants">
            常见误写
          </label>
          <textarea
            id="term-variants"
            className="text-input"
            data-testid="term-variants-input"
            rows={2}
            placeholder="每行一个，或用逗号分隔。例如：飞书秒记 / 非书妙记"
            value={variants}
            onChange={(event) => { setVariants(event.target.value); setError(null); }}
          />
          <div className="form-hint">逐字稿里出现这些写法时，按下面的策略处理。</div>
        </div>
        <div className="form-row">
          <label className="form-label" htmlFor="term-aliases">
            别名
          </label>
          <textarea
            id="term-aliases"
            className="text-input"
            data-testid="term-aliases-input"
            rows={2}
            placeholder="每行一个。待确认的别名会在术语行里提示你确认。"
            value={aliases}
            onChange={(event) => { setAliases(event.target.value); setError(null); }}
          />
        </div>
        <div className="form-row">
          <label className="form-label" htmlFor="term-confirmed">
            已确认别名
          </label>
          <textarea
            id="term-confirmed"
            className="text-input"
            data-testid="term-confirmed-input"
            rows={2}
            placeholder="每行一个。已确认别名会按自动策略一起使用。"
            value={confirmedAliases}
            onChange={(event) => { setConfirmedAliases(event.target.value); setError(null); }}
          />
        </div>
        <div className="form-row">
          <div className="form-label">处理策略</div>
          <Segmented
            ariaLabel="处理策略"
            value={policy}
            onChange={(next) => setPolicy(next)}
            options={[
              { value: 'review', label: '待确认' },
              { value: 'automatic', label: '自动替换' },
              { value: 'conservative', label: '保守' },
            ]}
          />
          <div className="form-hint">{policyText(policy)}。</div>
        </div>
        <div className="form-row">
          <label className="form-label" htmlFor="term-note">
            备注
          </label>
          <textarea
            id="term-note"
            className="text-input"
            data-testid="term-note-input"
            rows={3}
            placeholder="这条术语的说明或来源（可选）"
            value={note}
            onChange={(event) => { setNote(event.target.value); setError(null); }}
          />
        </div>
        {error ? (
          <div className="inline-error" role="alert" data-testid="term-editor-error">
            <Icon name="warning" size={14} />
            {error}
          </div>
        ) : null}
      </div>
    </Modal>
  );
}

/* ============================== 批次确认模态 ============================== */

function BatchReviewModal({
  batch,
  fromLocalImport,
  onClose,
  onDone,
}: {
  batch: Batch;
  fromLocalImport: boolean;
  onClose: () => void;
  onDone: (catalog: Catalog, feedback: string) => void;
}): JSX.Element {
  const [busy, setBusy] = useState<'apply' | 'ignore' | null>(null);
  const [error, setError] = useState<string | null>(null);
  const catalog = useAppStore((s) => s.catalog);
  const currentRevision = catalog?.revision ?? 0;

  const review = async (apply: boolean) => {
    if (busy) return;
    setBusy(apply ? 'apply' : 'ignore');
    setError(null);
    const beforeTerms = (useAppStore.getState().catalog?.terms ?? []).filter((t) => t.standard).length;
    const res = await invokePort('glossary.review', { batchId: batch.id, apply }, currentRevision || undefined);
    setBusy(null);
    if (!res.ok) {
      setError(res.error.message);
      return;
    }
    const added = Math.max(0, res.data.terms.length - beforeTerms);
    onDone(res.data, apply ? `已处理 ${batch.count} 条，新增 ${added} 条。` : `已忽略 ${batch.count} 条导入。`);
  };

  return (
    <Modal
      open
      onClose={onClose}
      title={fromLocalImport ? '确认导入术语' : '确认 MCP 导入'}
                icon={fromLocalImport ? 'importFile' : 'cloud'}
      width={560}
      maxHeight={540}
      testId="batch-review-dialog"
      ariaLabel={fromLocalImport ? '确认导入术语' : '确认 MCP 导入'}
      footer={
        <>
          <Button variant="ghost" onClick={onClose} disabled={busy !== null} data-testid="batch-later">
            稍后
          </Button>
          <span className="spacer" />
          <Button variant="secondary" busy={busy === 'ignore'} disabled={busy !== null} onClick={() => void review(false)} data-testid="batch-ignore">
            忽略此批
          </Button>
          <Button variant="primary" busy={busy === 'apply'} disabled={busy !== null} onClick={() => void review(true)} data-testid="batch-apply">
            导入术语
          </Button>
        </>
      }
    >
      <div className="batch-review">
        <p className="modal-text">
          {fromLocalImport
            ? `这批共 ${batch.count} 条术语。确认后写入本机术语库，之后校对时会按各自的策略处理。`
            : `外部 AI 通过 MCP 提交了 ${batch.count} 条术语。确认后写入本机术语库；不会自动批准。`}
        </p>
        {batch.conflicts.length > 0 ? (
          <div className="batch-conflicts" role="status" data-testid="batch-conflicts">
            <Icon name="warning" size={15} />
            <span>已有同名术语：{batch.conflicts.join('、')}。导入后会合并误写、别名和备注，不会新建重复条目。</span>
          </div>
        ) : null}
        <div className="batch-entries" data-testid="batch-entries">
          {batch.entries.map((entry, index) => (
            <div key={`${entry.standard}-${index}`} className="batch-entry">
              <div className="batch-entry-head">
                <span className="batch-entry-standard">{entry.standard}</span>
                <span className="term-chip">{entry.category}</span>
                <span className="batch-entry-policy">{policyText(entry.policy)}</span>
              </div>
              {entry.variants.length > 0 ? <div className="batch-entry-line">误写：{entry.variants.join('、')}</div> : null}
              {entry.aliases.length > 0 ? <div className="batch-entry-line">别名：{entry.aliases.join('、')}</div> : null}
              {entry.confirmedAliases.length > 0 ? <div className="batch-entry-line">已确认别名：{entry.confirmedAliases.join('、')}</div> : null}
              {entry.note ? <div className="batch-entry-line batch-entry-note">{entry.note}</div> : null}
            </div>
          ))}
        </div>
        {error ? (
          <div className="inline-error" role="alert" data-testid="batch-error">
            <Icon name="warning" size={14} />
            {error}
          </div>
        ) : null}
      </div>
    </Modal>
  );
}

/* ============================== 会议术语库 ============================== */

function GlossaryTab(): JSX.Element {
  const catalog = useAppStore((s) => s.catalog);
  const refreshCatalog = useAppStore((s) => s.refreshCatalog);
  const copyText = useAppStore((s) => s.copyText);
  const showToast = useAppStore((s) => s.showToast);
  const askConfirm = useAppStore((s) => s.askConfirm);

  const [selectedCategory, setSelectedCategory] = useState<string>('');
  const [query, setQuery] = useState('');
  const [editor, setEditor] = useState<{ term: Term | null } | null>(null);
  const [reviewingBatchId, setReviewingBatchId] = useState<string | null>(null);
  const [mcpOpen, setMcpOpen] = useState(false);
  const [mcpCode, setMcpCode] = useState('');
  const [mcpLoading, setMcpLoading] = useState(false);
  const [feedback, setFeedback] = useState<string | null>(null);
  const [importBusy, setImportBusy] = useState(false);
  const [addingCategory, setAddingCategory] = useState(false);
  const [newCategory, setNewCategory] = useState('');
  const [categoryError, setCategoryError] = useState<string | null>(null);
  const [termMenu, setTermMenu] = useState<{ term: Term; rect: DOMRect } | null>(null);
  const feedbackTimer = useRef<number | null>(null);
  const localBatchIds = useRef<Set<string>>(new Set());

  useEffect(() => {
    if (!catalog) return;
    if (!selectedCategory || !catalog.categories.includes(selectedCategory)) {
      setSelectedCategory(catalog.categories[0] ?? '');
    }
  }, [catalog, selectedCategory]);

  useEffect(() => {
    const batch = reviewingBatchId ? catalog?.pending.find((b) => b.id === reviewingBatchId) ?? null : null;
    if (reviewingBatchId && !batch) setReviewingBatchId(null);
  }, [catalog, reviewingBatchId]);

  useEffect(() => {
    return () => {
      if (feedbackTimer.current) window.clearTimeout(feedbackTimer.current);
    };
  }, []);

  const showFeedback = (text: string) => {
    if (feedbackTimer.current) window.clearTimeout(feedbackTimer.current);
    setFeedback(text);
    feedbackTimer.current = window.setTimeout(() => {
      setFeedback(null);
      feedbackTimer.current = null;
    }, 6000);
  };

  const categoryCounts = useMemo(() => {
    const map = new Map<string, number>();
    for (const term of catalog?.terms ?? []) map.set(term.category, (map.get(term.category) ?? 0) + 1);
    return map;
  }, [catalog]);

  if (!catalog) {
    return (
      <div className="glossary-loading">
        <Spinner size={20} />
        <span>正在读取术语库…</span>
      </div>
    );
  }

  const q = query.trim();
  const visibleTerms = q
    ? catalog.terms.filter((t) => termMatches(t, q))
    : catalog.terms.filter((t) => t.category === selectedCategory);
  const pendingCount = catalog.pending.length;
  const pendingEntries = catalog.pending.reduce((sum, b) => sum + b.count, 0);
  const selectedCustom = Boolean(selectedCategory) && !BUILTIN_CATEGORIES.includes(selectedCategory);
  const selectedCount = categoryCounts.get(selectedCategory) ?? 0;
  const canDeleteCategory = selectedCustom && selectedCount === 0;
  const batch = reviewingBatchId ? catalog.pending.find((b) => b.id === reviewingBatchId) ?? null : null;

  const addCategory = async () => {
    const name = newCategory.trim();
    if (!name || name.length > 12 || /[\r\n]/.test(name)) {
      setCategoryError('分类名称请输入 1–12 个字，使用一行。');
      return;
    }
    if (catalog.categories.includes(name)) {
      setCategoryError('已有同名分类。');
      return;
    }
    if (catalog.categories.length >= 6) {
      setCategoryError('最多可显示 6 个分类。');
      return;
    }
    const res = await invokePort('glossary.category', { action: 'add', name }, catalog.revision);
    if (!res.ok) {
      setCategoryError(res.error.message);
      return;
    }
    useAppStore.setState({ catalog: res.data });
    setSelectedCategory(name);
    setAddingCategory(false);
    setNewCategory('');
    setCategoryError(null);
    setQuery('');
    showFeedback(`已新增分类「${name}」。`);
  };

  const deleteCategory = async () => {
    if (!canDeleteCategory || !selectedCategory) return;
    const name = selectedCategory;
    const ok = await askConfirm({
      title: '删除空分类？',
      message: `「${name}」会从分类列表移除。分类下没有术语，不影响已有内容。`,
      confirmLabel: '删除分类',
      cancelLabel: '取消',
      tone: 'danger',
      icon: 'trash',
      testId: 'delete-category-dialog',
    });
    if (!ok) return;
    const res = await invokePort('glossary.category', { action: 'remove', name, confirm: true }, catalog.revision);
    if (!res.ok) {
      showToast(res.error.message, 'error');
      return;
    }
    useAppStore.setState({ catalog: res.data });
    setSelectedCategory(res.data.categories[0] ?? '');
    showFeedback(`已删除分类「${name}」。`);
  };

  const removeTerm = async (term: Term) => {
    if (!term.id) return;
    setTermMenu(null);
    const ok = await askConfirm({
      title: '删除术语？',
      message: `「${term.standard}」会从本机术语库移除，已生成的逐字稿和纪要不受影响。`,
      confirmLabel: '删除术语',
      cancelLabel: '取消',
      tone: 'danger',
      icon: 'trash',
      testId: 'delete-term-dialog',
    });
    if (!ok) return;
    const current = useAppStore.getState().catalog;
    if (!current) return;
    const res = await invokePort('glossary.save', { action: 'remove', item: term, confirm: true }, current.revision);
    if (!res.ok) {
      showToast(res.error.message, 'error');
      return;
    }
    useAppStore.setState({ catalog: res.data });
    showFeedback(`已删除术语「${term.standard}」。`);
  };

  const learnAlias = async (term: Term, alias: string, confirmed: boolean) => {
    if (!term.id) return;
    const res = await invokePort('glossary.learn', { termId: term.id, alias, confirmed });
    if (!res.ok) {
      showToast(res.error.message, 'error');
      return;
    }
    useAppStore.setState({ catalog: res.data });
    showFeedback(confirmed ? `已确认别名「${alias}」。` : `已忽略别名「${alias}」。`);
  };

  const importFile = async () => {
    if (importBusy) return;
    setImportBusy(true);
    const pick = await invokePort('dialog.pick', { purpose: 'glossary' });
    if (!pick.ok) {
      setImportBusy(false);
      showToast(pick.error.message, 'error');
      return;
    }
    if (!pick.data) {
      setImportBusy(false);
      return;
    }
    const staged = await invokePort('glossary.stage', { fileGrant: pick.data });
    setImportBusy(false);
    if (!staged.ok) {
      showToast(staged.error.message, 'error');
      return;
    }
    localBatchIds.current.add(staged.data.id);
    await refreshCatalog();
    setSelectedCategory(staged.data.entries[0]?.category ?? selectedCategory);
    setQuery('');
    setReviewingBatchId(staged.data.id);
  };

  const openMcp = async () => {
    setMcpLoading(true);
    const res = await invokePort('mcp.config', { mode: 'glossary' });
    setMcpLoading(false);
    if (!res.ok) {
      showToast(res.error.message, 'error');
      return;
    }
    setMcpCode(res.data);
    setMcpOpen(true);
  };

  const copyMcp = async () => {
    await copyText(mcpCode, '已复制 MCP 配置');
  };

  const openTermMenu = (term: Term, rect: DOMRect) => {
    setTermMenu({ term, rect });
  };

  return (
    <div className="glossary-tab" data-testid="library-glossary">
      <div className="glossary-top">
        <div className="category-row">
          {catalog.categories.map((name) => (
            <button
              key={name}
              type="button"
              className={cx('category-tab', !q && selectedCategory === name && 'is-active')}
              data-testid={`category-tab-${name}`}
              onClick={() => {
                setSelectedCategory(name);
                setQuery('');
                setCategoryError(null);
              }}
            >
              {name}
              <span className="category-count">{categoryCounts.get(name) ?? 0}</span>
            </button>
          ))}
          {addingCategory ? (
            <div className="category-add-row">
              <input
                className="text-input category-add-input"
                data-testid="new-category-input"
                placeholder="1–12 字"
                maxLength={12}
                autoFocus
                value={newCategory}
                onChange={(event) => { setNewCategory(event.target.value); setCategoryError(null); }}
                onKeyDown={(event) => {
                  if (event.nativeEvent.isComposing || event.keyCode === 229) return;
                  if (event.key === 'Enter') {
                    event.preventDefault();
                    void addCategory();
                  } else if (event.key === 'Escape') {
                    setAddingCategory(false);
                    setNewCategory('');
                    setCategoryError(null);
                  }
                }}
              />
              <Button variant="secondary" size="sm" onClick={() => void addCategory()} data-testid="new-category-add">
                添加
              </Button>
              <button type="button" className="link-btn" onClick={() => { setAddingCategory(false); setNewCategory(''); setCategoryError(null); }}>
                取消
              </button>
            </div>
          ) : (
            <>
              <button
                type="button"
                className="category-add-btn"
                data-testid="category-add"
                data-tip={catalog.categories.length >= 6 ? '最多可显示 6 个分类' : '新增分类（1–12 字）'}
                aria-disabled={catalog.categories.length >= 6 || undefined}
                onClick={() => {
                  if (catalog.categories.length >= 6) {
                    setCategoryError('最多可显示 6 个分类。');
                    return;
                  }
                  setAddingCategory(true);
                  setCategoryError(null);
                }}
              >
                <Icon name="plus" size={13} />
                新增分类
              </button>
              {canDeleteCategory ? (
                <IconButton
                  icon="trash"
                  label={`删除空分类「${selectedCategory}」`}
                  tip="删除空分类"
                  iconSize={13}
                  tone="ghost"
                  onClick={() => void deleteCategory()}
                  data-testid="category-delete"
                />
              ) : null}
            </>
          )}
        </div>
        {categoryError ? (
          <div className="field-error" role="alert" data-testid="category-error">
            {categoryError}
          </div>
        ) : null}
        <div className="glossary-search-row">
          <div className="search-box glossary-search">
            <Icon name="search" size={15} />
            <input
              className="search-input"
              data-testid="glossary-search"
              placeholder="搜索标准词、误写、别名或备注"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              aria-label="搜索术语"
            />
            {query ? (
              <button type="button" className="search-clear" aria-label="清空搜索" onClick={() => setQuery('')}>
                <Icon name="x" size={13} />
              </button>
            ) : null}
          </div>
          <div className="glossary-actions">
            <Button variant="primary" size="sm" icon="plus" onClick={() => setEditor({ term: null })} data-testid="term-new">
              新增术语
            </Button>
              <Button variant="secondary" size="sm" icon="importFile" busy={importBusy} onClick={() => void importFile()} data-testid="glossary-import">
              导入文件…
            </Button>
            <Button variant="secondary" size="sm" icon="cloud" busy={mcpLoading} onClick={() => void openMcp()} data-testid="glossary-mcp">
              MCP 接入…
            </Button>
          </div>
        </div>
        {pendingCount > 0 ? (
          <div className="pending-banner" data-testid="pending-banner" role="status">
            <Icon name="cloud" size={15} />
            <span>
              {pendingCount} 批 MCP 导入待确认
              <span className="pending-sub">（共 {pendingEntries} 条）</span>
            </span>
            <button
              type="button"
              className="link-btn"
              data-testid="pending-open"
              onClick={() => {
                const next = catalog.pending[0];
                if (localBatchIds.current.has(next.id)) localBatchIds.current.delete(next.id);
                setReviewingBatchId(next.id);
              }}
            >
              查看下一批…
            </button>
          </div>
        ) : null}
      </div>

      <div className="term-list" data-testid="term-list">
        {visibleTerms.length === 0 ? (
          q ? (
            <div className="term-empty" data-testid="term-empty-search">
              <Icon name="search" size={24} />
              <div className="term-empty-title">全部分类里都没有匹配的术语</div>
              <div className="term-empty-desc">换个关键词，或清空搜索后按分类查看。</div>
              <Button variant="secondary" size="sm" onClick={() => setQuery('')} data-testid="term-empty-clear">
                清空搜索
              </Button>
            </div>
          ) : (
            <div className="term-empty" data-testid="term-empty">
              <Icon name="bookOpen" size={24} />
              <div className="term-empty-title">此分类暂无术语</div>
              <div className="term-empty-desc">添加术语后，逐字稿校对时会按这里的标准词和策略统一写法。</div>
              <Button variant="primary" size="sm" icon="plus" onClick={() => setEditor({ term: null })} data-testid="term-empty-add">
                新增术语
              </Button>
            </div>
          )
        ) : (
          visibleTerms.map((term) => {
            const pendingAliases = term.aliases.filter((a) => !term.confirmedAliases.includes(a));
            return (
              <div
                key={term.id ?? term.standard}
                className="term-row"
                data-testid="term-row"
                data-standard={term.standard}
                onContextMenu={(event) => {
                  event.preventDefault();
                  openTermMenu(term, pointRect(event.clientX, event.clientY));
                }}
              >
                <div className="term-row-main">
                  <div className="term-row-head">
                    <button type="button" className="term-standard" onClick={() => setEditor({ term })} data-testid="term-standard">
                      {term.standard}
                    </button>
                    {(q || term.category !== selectedCategory) && <span className="term-chip">{term.category}</span>}
                    <span className={cx('term-policy', `is-${term.policy}`)} title={policyText(term.policy)}>
                      {term.policy === 'automatic' ? '自动替换' : term.policy === 'conservative' ? '保守' : '待确认'}
                    </span>
                  </div>
                  {term.note ? <div className="term-note">{term.note}</div> : null}
                  {term.variants.length > 0 ? (
                    <div className="term-line">
                      <span className="term-line-label">误写</span>
                      <span>{term.variants.join('、')}</span>
                    </div>
                  ) : null}
                  {term.confirmedAliases.length > 0 ? (
                    <div className="term-line">
                      <span className="term-line-label">已确认别名</span>
                      <span>{term.confirmedAliases.join('、')}</span>
                    </div>
                  ) : null}
                  {pendingAliases.length > 0 ? (
                    <div className="term-line">
                      <span className="term-line-label">待确认别名</span>
                      {pendingAliases.map((alias) => (
                        <span key={alias} className="term-alias-item">
                          <span>{alias}</span>
                          <button type="button" className="term-alias-confirm" onClick={() => void learnAlias(term, alias, true)} data-testid={`alias-confirm-${alias}`}>
                            确认
                          </button>
                          <button type="button" className="term-alias-ignore" onClick={() => void learnAlias(term, alias, false)} data-testid={`alias-ignore-${alias}`}>
                            忽略
                          </button>
                        </span>
                      ))}
                    </div>
                  ) : null}
                  <div className="term-policy-text">{policyText(term.policy)}</div>
                </div>
                <div className="term-row-actions">
                  <IconButton icon="pencil" label={`编辑 ${term.standard}`} tip="编辑术语" iconSize={14} tone="ghost" onClick={() => setEditor({ term })} data-testid="term-edit" />
                  <IconButton icon="trash" label={`删除 ${term.standard}`} tip="删除术语" iconSize={14} tone="ghost" onClick={() => void removeTerm(term)} data-testid="term-delete" />
                  <IconButton
                    icon="more"
                    label={`更多操作：${term.standard}`}
                    tip="更多操作"
                    iconSize={14}
                    tone="ghost"
                    onClick={(event) => openTermMenu(term, event.currentTarget.getBoundingClientRect())}
                    data-testid="term-more"
                  />
                </div>
              </div>
            );
          })
        )}
      </div>

      <div className="glossary-foot">
        <span className="glossary-count" data-testid="glossary-count">
          {q
            ? `全部分类中找到 ${visibleTerms.length} 条 · 共 ${catalog.terms.length} 条本机术语`
            : `${selectedCategory || '分类'} ${visibleTerms.length} 条 · 共 ${catalog.terms.length} 条本机术语`}
        </span>
        <span className="spacer" />
        {feedback ? (
          <span className="glossary-feedback" role="status" data-testid="glossary-feedback">
            {feedback}
          </span>
        ) : (
          <span className="glossary-tip">右键术语可快速编辑或删除</span>
        )}
      </div>

      <Menu
        open={termMenu !== null}
        onClose={() => setTermMenu(null)}
        anchor={termMenu?.rect ?? null}
        ariaLabel="术语操作"
        testId="term-menu"
        width={200}
        items={
          termMenu
            ? [
                {
                  id: 'edit',
                  label: '编辑术语…',
                  icon: 'pencil',
                  onSelect: () => setEditor({ term: termMenu.term }),
                },
                {
                  id: 'delete',
                  label: '删除术语',
                  icon: 'trash',
                  danger: true,
                  onSelect: () => void removeTerm(termMenu.term),
                },
              ]
            : []
        }
      />

      {editor ? (
        <TermEditorModal
          term={editor.term}
          catalog={catalog}
          defaultCategory={selectedCategory}
          onClose={() => setEditor(null)}
          onSaved={(_next, message) => {
            setEditor(null);
            setQuery('');
            showFeedback(message);
          }}
        />
      ) : null}

      {batch ? (
        <BatchReviewModal
          batch={batch}
          fromLocalImport={localBatchIds.current.has(batch.id)}
          onClose={() => setReviewingBatchId(null)}
          onDone={(nextCatalog, message) => {
            useAppStore.setState({ catalog: nextCatalog });
            const firstCategory = batch.entries[0]?.category;
            if (firstCategory && nextCatalog.categories.includes(firstCategory)) setSelectedCategory(firstCategory);
            setReviewingBatchId(null);
            showFeedback(message);
          }}
        />
      ) : null}

      <Modal
        open={mcpOpen}
        onClose={() => setMcpOpen(false)}
        title="MCP 接入"
        icon="cloud"
        width={560}
        testId="mcp-dialog"
        ariaLabel="MCP 接入"
        footer={
          <>
            <Button variant="secondary" onClick={() => setMcpOpen(false)} data-testid="mcp-done">
              完成
            </Button>
            <Button variant="primary" icon="copy" onClick={() => void copyMcp()} data-testid="mcp-copy">
              复制 MCP 配置
            </Button>
          </>
        }
      >
        <div className="mcp-dialog">
          <p className="modal-text">把下面的配置粘贴到你的 AI 客户端（例如支持 MCP 的编辑器或桌面助手）里，即可让它读取和提交会议术语。该模式只开放术语库，不暴露其他会议内容。</p>
          <pre className="mcp-code" data-testid="mcp-code">
            {mcpCode}
          </pre>
          <div className="settings-note">MCP 导入的术语不会自动写入，会先出现在「待确认」里，由你选择导入或忽略。</div>
        </div>
      </Modal>
    </div>
  );
}

function pointRect(x: number, y: number): DOMRect {
  return { left: x, top: y, right: x, bottom: y, width: 0, height: 0, x, y, toJSON: () => ({}) } as DOMRect;
}

/* ============================== 资料库窗壳 ============================== */

export function Library(): JSX.Element {
  const [tab, setTab] = useState<LibraryTab>(initialTab);
  const [visited, setVisited] = useState<Set<LibraryTab>>(() => new Set([initialTab()]));
  const externalTab = useAppStore((s) => s.externalTab);
  const catalog = useAppStore((s) => s.catalog);

  useEffect(() => {
    if (!externalTab) return;
    const next = normalizeTab(externalTab.tab);
    setTab(next);
    setVisited((prev) => {
      if (prev.has(next)) return prev;
      const copy = new Set(prev);
      copy.add(next);
      return copy;
    });
  }, [externalTab]);

  const select = (next: LibraryTab) => {
    setTab(next);
    setVisited((prev) => {
      if (prev.has(next)) return prev;
      const copy = new Set(prev);
      copy.add(next);
      return copy;
    });
  };

  return (
    <div className="library-root" data-testid="library-window">
      <div className="library-tabs" role="tablist" aria-label="资料库">
        <button
          type="button"
          role="tab"
          aria-selected={tab === 'voice'}
          className={cx('library-tab', tab === 'voice' && 'is-active')}
          data-testid="library-tab-voice"
          onClick={() => select('voice')}
        >
          <Icon name="personWave" size={18} />
          本机声纹
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={tab === 'glossary'}
          className={cx('library-tab', tab === 'glossary' && 'is-active')}
          data-testid="library-tab-glossary"
          onClick={() => select('glossary')}
        >
          <Icon name="bookOpen" size={18} />
          会议术语库
          {catalog && catalog.pending.length > 0 ? <span className="library-tab-dot" aria-label={`${catalog.pending.length} 批待确认`} /> : null}
        </button>
      </div>
      <div className="library-content" data-testid={`library-panel-${tab}`}>
        {tab === 'voice' || visited.has('voice') ? (
          <div className="library-panel" hidden={tab !== 'voice'} aria-hidden={tab !== 'voice'}>
            <VoiceTab />
          </div>
        ) : null}
        {tab === 'glossary' || visited.has('glossary') ? (
          <div className="library-panel is-glossary" hidden={tab !== 'glossary'} aria-hidden={tab !== 'glossary'}>
            <GlossaryTab />
          </div>
        ) : null}
      </div>
    </div>
  );
}

export default Library;
