import { useEffect, useRef, useState } from 'react';
import { invokePort } from '@/api/bridge';
import { assetDownloadFraction, assetMeta, assetSize, assetStatusText, findAsset, modelSourceMenuItems } from '@/lib/models';
import { formatPercent } from '@/lib/format';
import { useAppStore } from '@/store/app';
import { Icon } from './icons';
import { IconButton, Menu, Spinner, cx } from './ui';

export interface ModelDownloadRowProps {
  assetId: string;
  compact?: boolean;
  /** 下载完成后回调（用于“下载并使用”）。只会在本次下载完成时触发一次。 */
  onInstalled?: (assetId: string) => void;
  testIdPrefix?: string;
}

export function ModelDownloadRow({ assetId, compact = false, onInstalled, testIdPrefix = 'settings' }: ModelDownloadRowProps): JSX.Element {
  const assets = useAppStore((s) => s.assets);
  const setAssets = useAppStore((s) => s.setAssets);
  const copyText = useAppStore((s) => s.copyText);
  const showToast = useAppStore((s) => s.showToast);
  const asset = findAsset(assets, assetId);
  const meta = assetMeta(assetId);
  const linkRef = useRef<HTMLSpanElement>(null);
  const [menuOpen, setMenuOpen] = useState(false);
  const [busy, setBusy] = useState<'download' | 'cancel' | null>(null);
  const wantUse = useRef(false);
  const onInstalledRef = useRef(onInstalled);
  onInstalledRef.current = onInstalled;

  const state = asset?.state ?? 'missing';
  const fraction = assetDownloadFraction(asset);
  const otherBusy = assets.some((a) => a.id !== assetId && (a.state === 'downloading' || a.state === 'verifying'));
  const totalLabel = assetSize(asset, meta);
  const displayName = compact ? meta.name.split(' · ')[0] : meta.name;

  useEffect(() => {
    if (state === 'installed' && wantUse.current) {
      wantUse.current = false;
      onInstalledRef.current?.(assetId);
    }
  }, [state, assetId]);

  const applyAsset = (next: typeof asset) => {
    if (!next) return;
    setAssets(assets.map((a) => (a.id === next.id ? next : a)));
  };

  const run = async (action: 'download' | 'cancel' | 'retry') => {
    if (action === 'cancel') {
      setBusy('cancel');
      const res = await invokePort('assets.install', { assetId, action });
      setBusy(null);
      if (res.ok) applyAsset(res.data);
      else showToast(res.error.message, 'error');
      return;
    }
    setBusy('download');
    if (action === 'download') wantUse.current = Boolean(onInstalledRef.current);
    const res = await invokePort('assets.install', { assetId, action });
    setBusy(null);
    if (res.ok) {
      applyAsset(res.data);
      // 重新读取最新状态；事件/轮询会持续刷新进度。
      void invokePort('assets.scan', {}).then((scan) => {
        if (scan.ok) setAssets(scan.data);
      });
    } else {
      wantUse.current = false;
      showToast(res.error.message, 'error');
    }
  };

  const sourceItems = [
    { id: `${assetId}-heading`, heading: '模型下载地址' },
    ...modelSourceMenuItems(meta).map((item) => ({
      id: item.id,
      label: item.label,
      icon: 'copy' as const,
      onSelect: () => {
        void copyText(item.url, '已复制模型下载地址');
      },
    })),
  ];

  return (
    <div
      className={cx('model-row', compact && 'is-compact', state === 'failed' && 'is-failed', state === 'downloading' && 'is-downloading')}
      data-testid={`${testIdPrefix}-model-row-${assetId}`}
      data-state={state}
    >
      <div className="model-row-head">
        <div className="model-row-name">
          <span className="model-name" title={meta.name}>
            {displayName}
          </span>
          <span className="model-size">{totalLabel}</span>
        </div>
        <div className="model-row-actions">
          {state === 'downloading' || state === 'verifying' ? (
            <>
              {!compact ? (
                <span className="model-progress-label" data-testid={`model-progress-${assetId}`}>
                  {state === 'verifying' || fraction >= 0.999 ? '校验中' : formatPercent(fraction)}
                </span>
              ) : null}
              <div className={cx('model-progress', compact && 'is-compact')} aria-label={`${meta.name} 下载进度`}>
                <span style={{ width: `${Math.round(fraction * 100)}%` }} />
              </div>
              {!compact ? (
                <button
                  type="button"
                  className="text-link"
                  data-testid={`model-cancel-${assetId}`}
                  aria-disabled={state === 'verifying' || busy === 'cancel' || undefined}
                  data-tip={state === 'verifying' ? '正在校验，请稍候' : '取消下载'}
                  onClick={() => {
                    if (state === 'verifying' || busy === 'cancel') return;
                    void run('cancel');
                  }}
                >
                  {busy === 'cancel' ? '取消中…' : '取消下载'}
                </button>
              ) : (
                <IconButton
                  icon="x"
                  label={`取消下载 · ${meta.name}`}
                  tip={state === 'verifying' ? '正在校验，请稍候' : '取消下载'}
                  disabled={state === 'verifying' || busy === 'cancel'}
                  busy={busy === 'cancel'}
                  onClick={() => void run('cancel')}
                />
              )}
            </>
          ) : state === 'installed' ? (
            <span className="model-installed">
              <Icon name="checkCircle" size={16} />
              已安装
            </span>
          ) : compact ? (
            <IconButton
              icon="download"
              label={`下载并使用 · ${meta.name}`}
              tip={`下载并使用 · ${meta.name}`}
              tone="primary"
              busy={busy === 'download'}
              disabled={otherBusy}
              onClick={() => void run(state === 'failed' ? 'retry' : 'download')}
            />
          ) : (
            <button
              type="button"
              className={cx('model-download-btn', state === 'failed' && 'is-retry')}
              data-testid={`model-download-${assetId}`}
              aria-disabled={otherBusy || busy === 'download' || undefined}
              data-tip={otherBusy ? '另一个模型正在下载，请稍候' : undefined}
              onClick={() => {
                if (otherBusy || busy === 'download') return;
                void run(state === 'failed' ? 'retry' : 'download');
              }}
            >
              {busy === 'download' ? <Spinner size={14} /> : <Icon name={state === 'failed' ? 'refresh' : 'download'} size={16} />}
              {state === 'failed' ? '重试下载' : '下载并使用'}
            </button>
          )}
          <span ref={linkRef} className="model-link-wrap">
            <IconButton
              icon="link"
              label={`${meta.name}：复制模型下载地址`}
              tip="模型下载地址"
              disabled={sourceItems.length <= 1}
              onClick={() => setMenuOpen((v) => !v)}
            />
          </span>
        </div>
      </div>
      {state === 'failed' && asset?.reason ? (
        <div className="model-row-error" role="alert">
          <Icon name="warning" size={14} />
          <span>{asset.reason}</span>
        </div>
      ) : null}
      {state === 'cancelled' ? <div className="model-row-hint">下载已取消，可以重新下载。</div> : null}
      {state === 'installed' && meta.note ? <div className="model-row-note">{meta.note}</div> : null}
      {state === 'failed' && !asset?.reason ? <div className="model-row-hint">下载失败：{assetStatusText(asset)}</div> : null}
      <Menu
        open={menuOpen}
        onClose={() => setMenuOpen(false)}
        anchor={linkRef}
        items={sourceItems}
        ariaLabel="模型下载地址"
        testId={`${testIdPrefix}-model-sources-${assetId}`}
        width={360}
        align="end"
      />
    </div>
  );
}

export default ModelDownloadRow;
