import { useEffect, useRef, useState } from 'react';
import { invokePort } from '@/api/bridge';
import { isAssetInstalled } from '@/lib/models';
import { modeLabel } from '@/lib/format';
import {
  canStartRecording,
  isAllReady,
  meetingAudioDescription,
  microphoneDescription,
  pickPreflight,
  screenshotDescription,
  type PreflightView,
} from '@/lib/preflight';
import { useAppStore } from '@/store/app';
import { Icon } from '@/components/icons';
import { Button, KeyCaps, Spinner, cx } from '@/components/ui';

function isActiveJob(stage: string): boolean {
  return stage !== 'complete' && stage !== 'failed' && stage !== 'cancelled';
}

function checkIcon(state: 'ready' | 'waiting' | 'blocked' | 'error' | undefined): JSX.Element {
  if (state === 'ready') return <Icon name="checkCircle" size={15} className="check-ok" />;
  if (state === 'blocked' || state === 'error') return <Icon name="warning" size={15} className="check-warn" />;
  return <Icon name="circleDashed" size={14} className="check-wait" />;
}

function AudioCheck(): JSX.Element {
  const preflight = useAppStore((s) => s.preflight);
  const refreshPreflight = useAppStore((s) => s.refreshPreflight);
  const [expandedOverride, setExpandedOverride] = useState<boolean | null>(null);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<PreflightView | null>(null);
  const [testError, setTestError] = useState<string | null>(null);
  const timerRef = useRef<number | null>(null);
  const allReady = preflight ? isAllReady(preflight) : false;
  const expanded = expandedOverride ?? !allReady;
  const canTest = canStartRecording(preflight).ok;

  useEffect(() => {
    void refreshPreflight();
    const onFocus = () => {
      void refreshPreflight();
    };
    window.addEventListener('focus', onFocus);
    return () => {
      window.removeEventListener('focus', onFocus);
      if (timerRef.current) window.clearTimeout(timerRef.current);
    };
  }, [refreshPreflight]);

  const clearTimers = () => {
    if (timerRef.current) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  };

  const runTest = async () => {
    if (testing || !canTest) return;
    clearTimers();
    setTestResult(null);
    setTestError(null);
    setTesting(true);
    const res = await invokePort('record.test', {});
    setTesting(false);
    if (!res.ok) {
      setTestError(res.error.message);
      timerRef.current = window.setTimeout(() => {
        setTestError(null);
        timerRef.current = null;
      }, 4000);
      return;
    }
    setTestResult(pickPreflight(res.data));
    timerRef.current = window.setTimeout(() => {
      setTestResult(null);
      timerRef.current = null;
    }, 3000);
  };

  const testRows = testing ? (
    <div className="preflight-test" data-testid="preflight-test" role="status">
      <div className="preflight-test-row">
        <Spinner size={13} />
        <span>内置麦克风</span>
        <span className="preflight-test-msg">正在试收音…</span>
      </div>
      <div className="preflight-test-row">
        <Spinner size={13} />
        <span>会议声音</span>
        <span className="preflight-test-msg">正在试收音…</span>
      </div>
      <div className="preflight-test-hint">真实采集约 3 秒，确认麦克风和会议声音都能录进来。试收音不会保存录音。</div>
    </div>
  ) : testResult ? (
    <div className="preflight-test" data-testid="preflight-test-result">
      <div className="preflight-test-row">
        {checkIcon(testResult.microphone?.state)}
        <span>内置麦克风</span>
        <span className="preflight-test-msg">{testResult.microphone?.message ?? '试收音已收到声音。'}</span>
      </div>
      <div className="preflight-test-row">
        {checkIcon(testResult.meetingAudio?.state)}
        <span>会议声音</span>
        <span className="preflight-test-msg">{testResult.meetingAudio?.message ?? '线路已连接，试收音期间暂无声音。'}</span>
      </div>
    </div>
  ) : testError ? (
    <div className="preflight-test" role="alert" data-testid="preflight-test-error">
      <div className="preflight-test-row">
        <Icon name="warning" size={14} className="check-warn" />
        <span>{testError}</span>
      </div>
    </div>
  ) : null;

  return (
    <section className={cx('preflight-card', !expanded && 'is-collapsed')} data-testid="preflight-card" aria-label="开录前检查">
      {allReady && !expanded ? (
        <div className="preflight-summary">
          <Icon name="checkCircle" size={16} className="check-ok" />
          <span className="preflight-summary-text">
            麦克风可用；{meetingAudioDescription(preflight?.meetingAudio ?? null)}
          </span>
          <button type="button" className="link-btn" data-testid="preflight-expand" onClick={() => setExpandedOverride(true)}>
            详情
          </button>
          <Button variant="secondary" size="sm" busy={testing} disabled={!canTest} onClick={() => void runTest()} data-testid="preflight-test-btn">
            试收音
          </Button>
        </div>
      ) : (
        <>
          <div className="preflight-head">
            <span className="preflight-title">开录前检查</span>
            <div className="preflight-head-actions">
              {allReady ? (
                <button type="button" className="link-btn" data-testid="preflight-collapse" onClick={() => setExpandedOverride(false)}>
                  收起
                </button>
              ) : null}
              <Button
                variant="secondary"
                size="sm"
                busy={testing}
                disabled={!canTest}
                disabledReason={!canTest ? '麦克风不可用，暂时无法试收音。' : undefined}
                onClick={() => void runTest()}
                data-testid="preflight-test-btn"
              >
                {testing ? '试收音 3 秒…' : '试收音'}
              </Button>
            </div>
          </div>
          <div className="preflight-rows">
            <div className="preflight-row" data-testid="preflight-mic">
              <span className="preflight-row-icon">
                <Icon name="mic" size={16} />
              </span>
              <span className="preflight-row-name">麦克风</span>
              {checkIcon(preflight?.microphone?.state)}
              <span className="preflight-row-msg">{microphoneDescription(preflight?.microphone ?? null)}</span>
            </div>
            <div className="preflight-row" data-testid="preflight-meeting">
              <span className="preflight-row-icon">
                <Icon name="volume" size={16} />
              </span>
              <span className="preflight-row-name">飞书声音</span>
              {checkIcon(preflight?.meetingAudio?.state)}
              <span className="preflight-row-msg">{meetingAudioDescription(preflight?.meetingAudio ?? null)}</span>
            </div>
            <div className="preflight-row" data-testid="preflight-screenshot">
              <span className="preflight-row-icon">
                <Icon name="camera" size={16} />
              </span>
              <span className="preflight-row-name">截图权限</span>
              {checkIcon(preflight?.screenshot?.state)}
              <span className="preflight-row-msg">{screenshotDescription(preflight?.screenshot ?? null)}</span>
            </div>
          </div>
          {testRows}
        </>
      )}
      {allReady && !expanded && testRows}
    </section>
  );
}

export function Composer(): JSX.Element {
  const preferences = useAppStore((s) => s.preferences);
  const preflight = useAppStore((s) => s.preflight);
  const hotkeyIssue = useAppStore((s) => s.hotkeyIssue);
  const jobs = useAppStore((s) => s.jobs);
  const session = useAppStore((s) => s.session);
  const assets = useAppStore((s) => s.assets);
  const startRecording = useAppStore((s) => s.startRecording);
  const importAudio = useAppStore((s) => s.importAudio);
  const openSettings = useAppStore((s) => s.openSettings);

  const [title, setTitle] = useState('');
  const [starting, setStarting] = useState(false);
  const [importing, setImporting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [importError, setImportError] = useState<string | null>(null);
  const titleRef = useRef<HTMLInputElement>(null);

  const transcribing = jobs.some(
    (j) =>
      isActiveJob(j.stage) &&
      (j.stage === 'transcribing' || j.stage === 'localSpeakers' || j.stage === 'normalizing' || (j.stage === 'queued' && (j.kind === 'post_meeting' || j.kind === 'import'))),
  );
  const micCheck = canStartRecording(preflight);
  const recordingActive = Boolean(session);
  const testing = false;
  const startDisabled = starting || testing || transcribing || recordingActive || !micCheck.ok;
  const startReason = starting
    ? '正在启动录音…'
    : recordingActive
      ? '有录音正在进行，请先结束当前录音。'
      : transcribing
        ? '正在转写，完成后才能开始新录音'
        : !micCheck.ok
          ? micCheck.reason
          : undefined;
  const recordCombo = preferences?.hotkeys.record ?? 'Ctrl+Shift+E';
  const conflict = preflight?.hotkeyIssue ?? hotkeyIssue;
  const mode = preferences?.mode ?? 'transcript';
  const provider = preferences?.summary;
  const namingAvailable =
    provider?.preset === 'local' ? isAssetInstalled(assets, 'qwen3vl') : Boolean(preferences?.hasKey);
  const titlePlaceholder = namingAvailable ? '会议名称（留空由 AI 命名）' : '会议名称（可选）';
  const importDisabled = importing || transcribing || recordingActive || starting;

  useEffect(() => {
    titleRef.current?.focus();
  }, []);

  const start = async () => {
    if (startDisabled || starting) return;
    setError(null);
    setStarting(true);
    const res = await startRecording(title);
    setStarting(false);
    if (!res.ok) setError(res.error?.message ?? '无法开始录音，请重试。');
  };

  const doImport = async () => {
    if (importDisabled) return;
    setImportError(null);
    setImporting(true);
    const res = await importAudio();
    setImporting(false);
    if (!res.ok && !res.cancelled) setImportError(res.error?.message ?? '导入失败，请重试。');
  };

  return (
    <div className="page composer-page" data-testid="composer">
      <div className="composer-column">
        <h1 className="page-title">新录音</h1>
        <AudioCheck />
        <input
          ref={titleRef}
          className="composer-title-input"
          data-testid="meeting-title-input"
          aria-label="会议名称"
          placeholder={titlePlaceholder}
          value={title}
          maxLength={120}
          onChange={(event) => setTitle(event.target.value)}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing || event.keyCode === 229) return;
            if (event.key === 'Enter') {
              event.preventDefault();
              void start();
            }
          }}
        />
        <div className="record-cta-wrap">
          <button
            type="button"
            className={cx('record-cta', startDisabled && 'is-disabled', starting && 'is-busy')}
            data-testid="start-recording"
            data-guide-anchor="record-start"
            aria-disabled={startDisabled || undefined}
            aria-busy={starting || undefined}
            data-tip={startReason}
            onClick={() => {
              if (startDisabled) return;
              void start();
            }}
          >
            {starting ? <Spinner size={18} /> : <span className="record-cta-dot" aria-hidden="true" />}
            <span>{starting ? '正在启动…' : '开始录音'}</span>
          </button>
          <div className="composer-hint">麦克风全程收音，飞书会议声音自动接入。</div>
          {transcribing ? (
            <div className="composer-notice" data-testid="composer-transcribing" role="status">
              <Spinner size={13} />
              正在转写，完成后才能开始新录音
            </div>
          ) : null}
          {error ? (
            <div className="composer-error" role="alert" data-testid="composer-error">
              <Icon name="warning" size={14} />
              {error}
            </div>
          ) : null}
        </div>
        <div className="hotkey-row">
          <span>在任何应用里按</span>
          <KeyCaps combo={recordCombo} />
          <span>开始或结束</span>
          <button type="button" className="link-btn" data-testid="composer-change-hotkey" onClick={() => void openSettings('general')}>
            修改
          </button>
        </div>
        {conflict ? (
          <div className="hotkey-warning" role="alert" data-testid="hotkey-warning">
            <Icon name="warning" size={14} />
            <span>{conflict}</span>
            <button type="button" className="link-btn" onClick={() => void openSettings('general')}>
              修改快捷键
            </button>
          </div>
        ) : null}
        <hr className="composer-sep" />
        <div className="composer-row">
          <span className="composer-row-label">
            <Icon name="wave" size={16} />
            录完后
          </span>
          <span className="composer-row-value">
            {modeLabel(mode)}
            <button type="button" className="link-btn" data-testid="composer-change-mode" onClick={() => void openSettings('general')}>
              修改
            </button>
          </span>
        </div>
        <div className="composer-row">
          <span className="composer-row-label">
            <Icon name="importAudio" size={16} />
            已有录音文件？
          </span>
          <span className="composer-row-value">
            <Button
              variant="secondary"
              icon="importAudio"
              size="sm"
              busy={importing}
              disabled={importDisabled}
              disabledReason={recordingActive ? '录音完成后才能导入音频。' : transcribing ? '正在转写，完成后才能导入音频。' : undefined}
              onClick={() => void doImport()}
              data-testid="import-audio"
            >
              {importing ? '正在导入…' : '导入音频'}
            </Button>
          </span>
        </div>
        {importError ? (
          <div className="composer-error" role="alert" data-testid="import-error">
            <Icon name="warning" size={14} />
            {importError}
          </div>
        ) : null}
        {startReason && !transcribing && !recordingActive && !starting ? (
          <div className="composer-reason" data-testid="composer-reason">
            {startReason}
          </div>
        ) : null}
      </div>
    </div>
  );
}

export default Composer;
