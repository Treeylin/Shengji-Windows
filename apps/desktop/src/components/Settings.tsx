import { forwardRef, useCallback, useEffect, useImperativeHandle, useRef, useState } from 'react';
import { invokePort } from '@/api/bridge';
import type { Check, Fault, Migration, MigrationLibrary, MigrationOptions, MigrationVoiceprintsSummary, Provider, Template } from '@/api/contracts';
import { DEFAULT_HOTKEYS, captureCombo } from '@/lib/hotkey';
import {
  canSaveSkill,
  deriveSkillState,
  isSkillDirty,
  nextSkillSelection,
  uniqueSkillName,
  validateSkillDraft,
} from '@/lib/skillState';
import { permissionStateWord, permissionTabDescription } from '@/lib/preflight';
import { useAppStore } from '@/store/app';
import { Icon } from '@/components/icons';
import { Button, IconButton, KeyCaps, Modal, Spinner, Switch, cx } from '@/components/ui';
import { ModelDownloadRow } from '@/components/ModelRow';

type SettingsTab = 'general' | 'transcription' | 'skill' | 'archive' | 'permissions';

const TABS: { id: SettingsTab; label: string; icon: 'gear' | 'wave' | 'book' | 'archive' | 'shield' }[] = [
  { id: 'general', label: '通用', icon: 'gear' },
  { id: 'transcription', label: '转写与纪要', icon: 'wave' },
  { id: 'skill', label: '纪要 Skill', icon: 'book' },
  { id: 'archive', label: '归档与集成', icon: 'archive' },
  { id: 'permissions', label: '权限', icon: 'shield' },
];

function normalizeTab(raw: string | null | undefined): SettingsTab {
  const value = (raw ?? '').toLowerCase();
  if (value === 'asr' || value === 'transcription' || value === 'summary' || value === 'models') return 'transcription';
  if (value === 'skill' || value === 'skills') return 'skill';
  if (value === 'archive' || value === 'integrations') return 'archive';
  if (value === 'permissions' || value === 'permission') return 'permissions';
  return 'general';
}

function initialTab(): SettingsTab {
  try {
    const q = new URLSearchParams(window.location.search);
    return normalizeTab(q.get('tab'));
  } catch {
    return 'general';
  }
}

function tailPath(path: string | undefined): string {
  const parts = (path ?? '').split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? '';
}

const SUMMARY_PRESETS: {
  value: Provider['preset'];
  label: string;
  baseUrl?: string;
  model?: string;
  sendsImages?: boolean;
  keyLink?: string;
  keyLinkLabel?: string;
  note?: string;
}[] = [
  { value: 'local', label: '本机离线 · Qwen3-VL' },
  {
    value: 'bailianFlash',
    label: '阿里云百炼 · 千问 3.8 Flash',
    baseUrl: 'https://dashscope.aliyuncs.com/compatible-mode/v1',
    model: 'qwen3.8-flash',
    sendsImages: true,
    keyLink: 'https://bailian.console.aliyun.com/?tab=model#/api-key',
    keyLinkLabel: '获取百炼 API Key',
  },
  {
    value: 'bailianPlus',
    label: '阿里云百炼 · 千问 3.7 Plus',
    baseUrl: 'https://dashscope.aliyuncs.com/compatible-mode/v1',
    model: 'qwen3.7-plus',
    sendsImages: true,
    keyLink: 'https://bailian.console.aliyun.com/?tab=model#/api-key',
    keyLinkLabel: '获取百炼 API Key',
  },
  {
    value: 'deepSeekFlash',
    label: 'DeepSeek · Flash',
    baseUrl: 'https://api.deepseek.com/v1',
    model: 'deepseek-chat',
    sendsImages: true,
    keyLink: 'https://platform.deepseek.com/api_keys',
    keyLinkLabel: '获取 DeepSeek API Key',
  },
  {
    value: 'deepSeekPro',
    label: 'DeepSeek · V4 Pro',
    baseUrl: 'https://api.deepseek.com/v1',
    model: 'deepseek-reasoner',
    sendsImages: false,
    keyLink: 'https://platform.deepseek.com/api_keys',
    keyLinkLabel: '获取 DeepSeek API Key',
    note: 'DeepSeek V4 Pro 不支持发送截图原图，纪要将只依据逐字稿和笔记。',
  },
  { value: 'other', label: '其他 · 自定义接口' },
];

/* ============================== 通用 ============================== */

function GeneralTab(): JSX.Element {
  const preferences = useAppStore((s) => s.preferences);
  const hotkeyIssue = useAppStore((s) => s.hotkeyIssue);
  const setPreferences = useAppStore((s) => s.setPreferences);
  const refreshPreflight = useAppStore((s) => s.refreshPreflight);
  const showToast = useAppStore((s) => s.showToast);
  const openGuideFromSettings = useAppStore((s) => s.openGuideFromSettings);
  const [mode, setMode] = useState(preferences?.mode ?? 'transcript');
  const [modeBusy, setModeBusy] = useState(false);
  const [hotkeyOpen, setHotkeyOpen] = useState(false);
  const [pendingCombo, setPendingCombo] = useState<string | null>(null);
  const [hotkeyError, setHotkeyError] = useState<string | null>(null);
  const [hotkeySaving, setHotkeySaving] = useState(false);

  useEffect(() => {
    setMode(preferences?.mode ?? 'transcript');
  }, [preferences?.mode]);

  const currentCombo = preferences?.hotkeys.record ?? DEFAULT_HOTKEYS.record;
  const markCombo = preferences?.hotkeys.mark ?? DEFAULT_HOTKEYS.mark;

  useEffect(() => {
    if (!hotkeyOpen) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Escape' || event.key === 'Tab') return;
      event.preventDefault();
      event.stopPropagation();
      const result = captureCombo(event);
      if (result.modifierOnly) return;
      if (!result.valid || !result.combo) {
        setHotkeyError(result.message ?? '请用修饰键加字母或数字。按 Esc 取消。');
        return;
      }
      setPendingCombo(result.combo);
      setHotkeyError(null);
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [hotkeyOpen]);

  useEffect(() => {
    if (!hotkeyOpen) {
      setPendingCombo(null);
      setHotkeyError(null);
      setHotkeySaving(false);
    }
  }, [hotkeyOpen]);

  const changeMode = async (next: typeof mode) => {
    if (!preferences || next === preferences.mode || modeBusy) return;
    setMode(next);
    setModeBusy(true);
    const res = await invokePort('settings.update', { mode: next }, preferences.revision);
    setModeBusy(false);
    if (!res.ok) {
      setMode(preferences.mode);
      showToast(res.error.message, 'error');
      return;
    }
    setPreferences(res.data);
    showToast('已保存', 'success');
  };

  const openLibraryFolder = async () => {
    const res = await invokePort('shell.reveal', { kind: 'library' });
    if (!res.ok) showToast(res.error.message, 'error');
  };

  const saveHotkey = async () => {
    if (!preferences || !pendingCombo || pendingCombo === currentCombo || hotkeySaving) return;
    setHotkeySaving(true);
    setHotkeyError(null);
    const res = await invokePort('settings.hotkey', { action: 'record', combo: pendingCombo }, preferences.revision);
    setHotkeySaving(false);
    if (!res.ok) {
      setHotkeyError(res.error.message || '这个组合键无法注册，请换一个。');
      void refreshPreflight();
      return;
    }
    setPreferences(res.data);
    setPendingCombo(res.data.hotkeys.record ?? pendingCombo);
    showToast('快捷键已保存', 'success');
    void refreshPreflight();
  };

  if (!preferences) return <Spinner size={20} />;

  return (
    <div className="settings-panel-inner" data-testid="settings-general">
      <section className="settings-card">
        <h2 className="settings-card-title">录音与整理</h2>
        <div className="settings-row">
          <div className="settings-row-main">
            <div className="settings-row-label">录完后</div>
            <div className="settings-row-desc">结束后自动做什么。默认先转写；也可以同时生成 AI 纪要。</div>
          </div>
          <select
            className="settings-select"
            aria-label="录完后"
            data-testid="settings-mode"
            value={mode}
            disabled={modeBusy}
            onChange={(event) => void changeMode(event.target.value as typeof mode)}
          >
            <option value="transcript">仅转写逐字稿</option>
            <option value="transcriptAndSummary">转写并整理纪要</option>
          </select>
        </div>
        <div className="settings-sep" />
        <div className="settings-row">
          <div className="settings-row-main">
            <div className="settings-row-label">录音库位置</div>
            <div className="settings-row-desc" data-tip={preferences.libraryDir ? `完整路径：${preferences.libraryDir}` : '使用默认位置'}>
              {tailPath(preferences.libraryDir) || '录音库'}
              {preferences.libraryDir ? <span className="settings-path-full">{preferences.libraryDir}</span> : null}
            </div>
          </div>
          <Button variant="secondary" size="sm" icon="folderOpen" onClick={() => void openLibraryFolder()} data-testid="settings-open-library">
            打开
          </Button>
        </div>
      </section>

      <section className="settings-card">
        <h2 className="settings-card-title">快捷键</h2>
        <div className="settings-row">
          <div className="settings-row-main">
            <div className="settings-row-label">开始 / 结束录音</div>
            <div className="settings-row-desc">在任何应用里都能用。至少包含 Ctrl 或 Alt，加一个字母或数字。</div>
          </div>
          <div className="settings-key-row">
            <KeyCaps combo={currentCombo} />
            <IconButton icon="pencil" label="修改开始/结束录音快捷键" tip="修改快捷键" iconSize={15} tone="ghost" onClick={() => { setPendingCombo(null); setHotkeyError(null); setHotkeyOpen(true); }} data-testid="settings-edit-hotkey" />
          </div>
        </div>
        <div className="settings-sep" />
        <div className="settings-row">
          <div className="settings-row-main">
            <div className="settings-row-label">标记重点、截图、记一笔</div>
            <div className="settings-row-desc">录音时使用</div>
          </div>
          <div className="settings-key-row">
            <KeyCaps combo={markCombo} />
          </div>
        </div>
        {hotkeyIssue ? (
          <div className="settings-warning" role="alert" data-testid="settings-hotkey-warning">
            <Icon name="warning" size={15} />
            <span>{hotkeyIssue}</span>
            <button type="button" className="link-btn" onClick={() => { setPendingCombo(null); setHotkeyError(null); setHotkeyOpen(true); }}>
              修改快捷键
            </button>
          </div>
        ) : null}
      </section>

      <section className="settings-card">
        <h2 className="settings-card-title">功能向导</h2>
        <div className="settings-row">
          <div className="settings-row-main">
            <div className="settings-row-label">再看一遍 8 步功能向导</div>
            <div className="settings-row-desc">只展示示例，不会写入真实设置或开始录音。</div>
          </div>
          <Button variant="secondary" size="sm" icon="sparkles" onClick={() => void openGuideFromSettings()} data-testid="settings-open-guide">
            打开向导
          </Button>
        </div>
      </section>

      <div className="settings-version">声迹 1.0.0 (66)</div>

      <Modal
        open={hotkeyOpen}
        onClose={() => setHotkeyOpen(false)}
        title="修改开始 / 结束录音快捷键"
        icon="key"
        width={440}
        testId="hotkey-modal"
        ariaLabel="修改开始 / 结束录音快捷键"
        footer={
          <>
            <Button variant="ghost" onClick={() => { setPendingCombo(DEFAULT_HOTKEYS.record); setHotkeyError(null); }} data-testid="hotkey-default">
              恢复默认
            </Button>
            <span className="spacer" />
            <Button variant="secondary" onClick={() => setHotkeyOpen(false)} data-testid="hotkey-cancel">
              取消
            </Button>
            <Button
              variant="primary"
              disabled={!pendingCombo || pendingCombo === currentCombo}
              busy={hotkeySaving}
              onClick={() => void saveHotkey()}
              data-testid="hotkey-save"
            >
              保存
            </Button>
          </>
        }
      >
        <div className="hotkey-modal-body">
          <div className="hotkey-capture" data-testid="hotkey-capture">
            {pendingCombo ? <KeyCaps combo={pendingCombo} size="lg" /> : <span className="hotkey-wait">请按下新的组合键…</span>}
          </div>
          <div className="hotkey-hint">请按下新的组合键。按 Esc 取消。至少包含 Ctrl 或 Alt，加一个字母或数字。</div>
          <div className="hotkey-current">
            <span>当前</span>
            <KeyCaps combo={currentCombo} />
            <span className="hotkey-arrow">→</span>
            <span>待保存</span>
            {pendingCombo ? <KeyCaps combo={pendingCombo} /> : <span className="hotkey-pending-empty">尚未输入</span>}
          </div>
          {hotkeyError ? (
            <div className="inline-error" role="alert" data-testid="hotkey-error">
              <Icon name="warning" size={14} />
              {hotkeyError}
            </div>
          ) : null}
          <div className="hotkey-note">保存前会先尝试注册；如果被系统或其他应用占用，当前快捷键保持不变。</div>
        </div>
      </Modal>
    </div>
  );
}

/* ============================== 转写与纪要 ============================== */

function TranscriptionTab(): JSX.Element {
  const preferences = useAppStore((s) => s.preferences);
  const assets = useAppStore((s) => s.assets);
  const setPreferences = useAppStore((s) => s.setPreferences);
  const refreshPreflight = useAppStore((s) => s.refreshPreflight);
  const showToast = useAppStore((s) => s.showToast);
  const refreshSettingsBasics = useAppStore((s) => s.refreshSettingsBasics);

  const transcription = preferences?.transcription;
  const [tqBase, setTqBase] = useState(transcription?.baseUrl ?? '');
  const [tqSecret, setTqSecret] = useState('');
  const [tqError, setTqError] = useState<string | null>(null);
  const [tqBusy, setTqBusy] = useState(false);
  const [tqClearBusy, setTqClearBusy] = useState(false);
  const [modelBusy, setModelBusy] = useState<string | null>(null);

  const initialPreset = preferences?.summary.preset ?? 'local';
  const [preset, setPreset] = useState<Provider['preset']>(initialPreset);
  const [baseUrl, setBaseUrl] = useState(preferences?.summary.baseUrl ?? '');
  const [model, setModel] = useState(preferences?.summary.model ?? 'Qwen3-VL');
  const [sendsImages, setSendsImages] = useState(preferences?.summary.sendsImages ?? false);
  const [summarySecret, setSummarySecret] = useState('');
  const [summaryError, setSummaryError] = useState<string | null>(null);
  const [summaryBusy, setSummaryBusy] = useState(false);
  const [summaryClearBusy, setSummaryClearBusy] = useState(false);

  useEffect(() => {
    if (!preferences) return;
    setTqBase(preferences.transcription?.baseUrl ?? '');
  }, [preferences?.transcription?.baseUrl]);

  useEffect(() => {
    if (!preferences) return;
    setPreset(preferences.summary.preset);
    setBaseUrl(preferences.summary.baseUrl);
    setModel(preferences.summary.model);
    setSendsImages(preferences.summary.sendsImages);
  }, [preferences?.summary.preset, preferences?.summary.baseUrl, preferences?.summary.model, preferences?.summary.sendsImages]);

  if (!preferences) return <Spinner size={20} />;

  const fireRedInstalled = assets.find((a) => a.id === 'fireRed')?.state === 'installed';
  const presetMeta = SUMMARY_PRESETS.find((p) => p.value === preset);
  const isCloudSummary = preset !== 'local';
  const deepSeekPro = preset === 'deepSeekPro';
  const tqHasKey = Boolean(preferences.transcription?.hasKey);
  const tqBaseUnchanged = tqBase.trim() === (preferences.transcription?.baseUrl ?? '');
  const tqKeepExisting = tqHasKey && tqBaseUnchanged;

  const setDefaultLocal = async (nextModel: 'senseVoice' | 'fireRed') => {
    if (modelBusy) return;
    setModelBusy(nextModel);
    setTqSecret('');
    setTqError(null);
    const res = await invokePort('settings.models', { model: nextModel }, preferences.revision);
    setModelBusy(null);
    if (!res.ok) {
      setTqError(res.error.message);
      showToast(res.error.message, 'error');
      return;
    }
    setPreferences(res.data);
    showToast(nextModel === 'fireRed' ? '已切换到 FireRedASR2 转写' : '已切换到 SenseVoice 转写', 'success');
    void refreshPreflight();
  };

  const chooseCloud = async () => {
    if (modelBusy || tqBusy) return;
    if (!tqHasKey || !tqKeepExisting) {
      setTqError('请先填写并保存百炼工作空间地址与 API Key。');
      document.getElementById('tq-base')?.focus();
      return;
    }
    setTqError(null);
    const consent = await invokePort('consent.issue', {
      purpose: 'transcription',
      target: 'qwen',
      scope: '音轨发送至阿里云百炼',
    });
    if (!consent.ok || consent.data === null) {
      setTqError('未同意将音轨发送到阿里云百炼，默认转写模型保持不变。');
      return;
    }
    setModelBusy('qwen');
    const res = await invokePort('settings.models', { model: 'qwen', consentId: consent.data }, preferences.revision);
    setModelBusy(null);
    if (!res.ok) {
      setTqError(res.error.message);
      return;
    }
    setPreferences(res.data);
    showToast('已切换到云端转写', 'success');
    void refreshPreflight();
  };

  const saveTranscription = async () => {
    if (tqBusy) return;
    const cleanBase = tqBase.trim();
    if (!cleanBase) {
      setTqError('请先填写工作空间地址和 API Key。');
      return;
    }
    const validWorkspace = /^https:\/\/[a-z0-9-]+\.(cn-beijing|ap-southeast-1)\.maas\.aliyuncs\.com\/?$/i.test(cleanBase);
    if (!validWorkspace) {
      setTqError('请填写百炼工作空间专属 HTTPS 地址，例如 https://工作空间ID.cn-beijing.maas.aliyuncs.com。');
      return;
    }
    if (!tqSecret.trim() && !tqKeepExisting) {
      setTqError('请先填写工作空间地址和 API Key。');
      return;
    }
    setTqBusy(true);
    setTqError(null);
    const keyAction = tqSecret.trim() ? 'replace' : 'retain';
    const saveRes = await invokePort(
      'provider.save',
      {
        config: { preset: 'qwen', baseUrl: cleanBase, model: 'qwen-audio-3.1-asr-flash-filetrans', sendsImages: false } as unknown as Provider,
        keyAction,
        ...(tqSecret.trim() ? { secret: tqSecret.trim() } : {}),
        purpose: 'transcription',
      },
      preferences.revision,
    );
    if (!saveRes.ok) {
      setTqBusy(false);
      setTqError(saveRes.error.message);
      return;
    }
    setPreferences(saveRes.data);
    setTqSecret('');
    let latest = saveRes.data;
    if (latest.model !== 'qwen') {
      const consent = await invokePort('consent.issue', { purpose: 'transcription', target: 'qwen', scope: '音轨发送至阿里云百炼' });
      if (!consent.ok || consent.data === null) {
        setTqBusy(false);
        setTqError('转写配置已保存；未同意将音轨发送到阿里云百炼，默认转写模型保持不变。');
        showToast('已保存转写配置，默认模型未切换', 'info');
        void refreshPreflight();
        return;
      }
      const modelRes = await invokePort('settings.models', { model: 'qwen', consentId: consent.data }, latest.revision);
      if (!modelRes.ok) {
        setTqBusy(false);
        setTqError(modelRes.error.message);
        void refreshSettingsBasics();
        return;
      }
      latest = modelRes.data;
      setPreferences(modelRes.data);
    }
    setTqBusy(false);
    showToast('已保存并使用云端转写', 'success');
    void refreshPreflight();
    void refreshSettingsBasics();
  };

  const clearTranscriptionKey = async () => {
    if (tqClearBusy || !tqHasKey) return;
    const ok = await useAppStore.getState().askConfirm({
      title: '清除转写密钥？',
      message: '清除后，转写到云端将不可用，默认转写模型会切回 SenseVoice。已生成的逐字稿不受影响。',
      confirmLabel: '清除密钥',
      cancelLabel: '取消',
      tone: 'danger',
      icon: 'trash',
      testId: 'clear-transcription-key-dialog',
    });
    if (!ok) return;
    setTqClearBusy(true);
    setTqError(null);
    const res = await invokePort(
      'provider.save',
      {
        config: {
          preset: 'qwen' as unknown as Provider['preset'],
          baseUrl: preferences.transcription?.baseUrl ?? '',
          model: preferences.transcription?.model ?? 'qwen-audio-3.1-asr-flash-filetrans',
          sendsImages: false,
        },
        keyAction: 'clear',
        purpose: 'transcription',
      },
      preferences.revision,
    );
    setTqClearBusy(false);
    if (!res.ok) {
      setTqError(res.error.message);
      return;
    }
    setTqSecret('');
    let latest = res.data;
    if (latest.model === 'qwen') {
      const modelRes = await invokePort('settings.models', { model: 'senseVoice' }, latest.revision);
      if (modelRes.ok) latest = modelRes.data;
    }
    setPreferences(latest);
    showToast('已清除转写密钥', 'success');
    void refreshPreflight();
  };

  const changePreset = (next: Provider['preset']) => {
    setPreset(next);
    setSummaryError(null);
    setSummarySecret('');
    const meta = SUMMARY_PRESETS.find((p) => p.value === next);
    if (next === 'local') {
      setBaseUrl('');
      setModel('Qwen3-VL');
      setSendsImages(false);
    } else if (next === 'other') {
      if (!baseUrl) setBaseUrl('');
      if (!model || model === 'Qwen3-VL') setModel('');
      setSendsImages(false);
    } else if (meta) {
      setBaseUrl(meta.baseUrl ?? '');
      setModel(meta.model ?? '');
      setSendsImages(Boolean(meta.sendsImages));
    }
  };

  const saveSummary = async () => {
    if (summaryBusy || !preferences) return;
    let config: Provider;
    let keyAction: 'retain' | 'replace' | 'clear' = 'retain';
    if (preset === 'local') {
      config = { preset: 'local', baseUrl: '', model: 'Qwen3-VL', sendsImages: false };
      keyAction = 'retain';
    } else {
      const cleanBase = baseUrl.trim();
      const cleanModel = model.trim();
      if (!cleanModel) {
        setSummaryError('请填写模型名称。');
        return;
      }
      const validUrl = /^https:\/\//i.test(cleanBase) || /^http:\/\/(localhost|127\.0\.0\.1)(:\d+)?(\/|$)/i.test(cleanBase);
      if (!validUrl) {
        setSummaryError('请填写有效的 HTTPS API 地址，或本机 HTTP 地址。');
        return;
      }
      const sameAddress = preferences.summary.preset === preset && cleanBase === preferences.summary.baseUrl;
      const keepExisting = preferences.hasKey && sameAddress;
      if (!summarySecret.trim() && !keepExisting) {
        setSummaryError('请先填写该 API 地址的 Key。');
        return;
      }
      keyAction = summarySecret.trim() ? 'replace' : 'retain';
      config = { preset, baseUrl: cleanBase, model: cleanModel, sendsImages: deepSeekPro ? false : sendsImages };
    }
    setSummaryBusy(true);
    setSummaryError(null);
    const res = await invokePort(
      'provider.save',
      {
        config,
        keyAction,
        ...(summarySecret.trim() ? { secret: summarySecret.trim() } : {}),
      },
      preferences.revision,
    );
    setSummaryBusy(false);
    if (!res.ok) {
      setSummaryError(res.error.message);
      return;
    }
    setPreferences(res.data);
    setSummarySecret('');
    setPreset(res.data.summary.preset);
    setBaseUrl(res.data.summary.baseUrl);
    setModel(res.data.summary.model);
    setSendsImages(res.data.summary.sendsImages);
    showToast('已保存纪要配置', 'success');
    void refreshSettingsBasics();
  };

  const clearSummaryKey = async () => {
    if (summaryClearBusy || !preferences.hasKey) return;
    const ok = await useAppStore.getState().askConfirm({
      title: '清除纪要密钥？',
      message: '清除后，云端纪要需要重新填写 API Key 才能生成；本机 Qwen3-VL 不受影响。',
      confirmLabel: '清除密钥',
      cancelLabel: '取消',
      tone: 'danger',
      icon: 'trash',
      testId: 'clear-summary-key-dialog',
    });
    if (!ok) return;
    setSummaryClearBusy(true);
    setSummaryError(null);
    const res = await invokePort(
      'provider.save',
      { config: preferences.summary, keyAction: 'clear' },
      preferences.revision,
    );
    setSummaryClearBusy(false);
    if (!res.ok) {
      setSummaryError(res.error.message);
      return;
    }
    setPreferences(res.data);
    setSummarySecret('');
    showToast('已清除纪要密钥', 'success');
    void refreshSettingsBasics();
  };

  const resetSummaryForm = () => {
    if (!preferences) return;
    setPreset(preferences.summary.preset);
    setBaseUrl(preferences.summary.baseUrl);
    setModel(preferences.summary.model);
    setSendsImages(preferences.summary.sendsImages);
    setSummarySecret('');
    setSummaryError(null);
  };

  return (
    <div className="settings-panel-inner" data-testid="settings-transcription">
      <section className="settings-card">
        <h2 className="settings-card-title">录音转写</h2>
        <div className="settings-subhead">本机离线</div>
        <div className="model-row">
          <div className="model-row-head">
            <div className="model-row-name">
              <input
                type="radio"
                className="model-radio"
                name="transcription-model"
                checked={preferences.model === 'senseVoice'}
                disabled={Boolean(modelBusy)}
                onChange={() => void setDefaultLocal('senseVoice')}
                data-testid="transcription-model-sensevoice"
                aria-label="使用 SenseVoice 转写"
              />
              <span className="model-name">SenseVoice · 离线多语种</span>
              <span className="model-size">内置</span>
            </div>
            <div className="model-row-actions">
              {preferences.model === 'senseVoice' ? (
                <span className="model-installed">
                  <Icon name="checkCircle" size={16} />
                  使用中
                </span>
              ) : null}
            </div>
          </div>
        </div>
        <div className="model-row">
          <div className="model-row-head">
            <div className="model-row-name">
              <input
                type="radio"
                className="model-radio"
                name="transcription-model"
                checked={preferences.model === 'fireRed'}
                disabled={!fireRedInstalled || Boolean(modelBusy)}
                onChange={() => void setDefaultLocal('fireRed')}
                data-testid="transcription-model-firered"
                aria-label="使用 FireRedASR2 转写"
              />
              <span className="model-name">FireRedASR2 · 普通话</span>
              <span className="model-size">约 1.23 GB</span>
            </div>
            <div className="model-row-actions">
              {preferences.model === 'fireRed' ? (
                <span className="model-installed">
                  <Icon name="checkCircle" size={16} />
                  使用中
                </span>
              ) : null}
            </div>
          </div>
        </div>
        {!fireRedInstalled ? (
          <div className="settings-model-download">
            <div className="settings-row-desc">FireRedASR2 对普通话识别更稳，约 1.23 GB。下载后自动选中并切换为默认转写模型。</div>
            <ModelDownloadRow
              assetId="fireRed"
              testIdPrefix="settings"
              onInstalled={() => {
                void (async () => {
                  const st = useAppStore.getState();
                  if (st.preferences) {
                    const res = await invokePort('settings.models', { model: 'fireRed' }, st.preferences.revision);
                    if (res.ok) {
                      st.setPreferences(res.data);
                      showToast('已切换到 FireRedASR2 转写', 'success');
                    }
                  }
                })();
              }}
            />
          </div>
        ) : null}
        <div className="settings-row-desc settings-indent">
          {preferences.model === 'qwen'
            ? '当前默认：Qwen 3.1 百炼云端转写；音轨会发送到百炼，可能产生费用。'
            : preferences.model === 'fireRed'
            ? '当前默认：FireRedASR2，普通话更稳；首次使用需要下载模型。'
            : '当前默认：SenseVoice，已内置，离线可用。切换只影响之后的录音，已生成的逐字稿不变。'}
        </div>

        <div className="settings-subhead settings-subhead-cloud">云端 API</div>
        <div className="settings-cloud-row">
          <div className="settings-cloud-name">
            <input
              type="radio"
              className="model-radio"
              name="transcription-model"
              checked={preferences.model === 'qwen'}
              disabled={Boolean(modelBusy) || tqBusy}
              onChange={() => void chooseCloud()}
              data-testid="transcription-model-qwen"
              aria-label="使用 Qwen 3.1 百炼云端转写"
            />
            <Icon name="cloud" size={16} />
            <span>Qwen 3.1 · 百炼云端转写</span>
            {tqHasKey ? <span className="settings-configured-badge">已配置</span> : null}
            {preferences.model === 'qwen' ? (
              <span className="model-installed">
                <Icon name="checkCircle" size={16} />
                使用中
              </span>
            ) : null}
          </div>
          <a className="link-btn" href="https://bailian.console.aliyun.com/?tab=model#/api-key" target="_blank" rel="noreferrer noopener" data-tip="打开阿里云百炼控制台获取 API Key">
            获取百炼 API Key
          </a>
        </div>
        <div className="settings-field">
          <label className="form-label" htmlFor="tq-base">
            工作空间地址
          </label>
          <input
            id="tq-base"
            className="text-input"
            data-testid="transcription-base-url"
            placeholder="https://工作空间ID.cn-beijing.maas.aliyuncs.com"
            value={tqBase}
            onChange={(event) => { setTqBase(event.target.value); setTqError(null); }}
            autoComplete="off"
            spellCheck={false}
          />
        </div>
        <div className="settings-field">
          <label className="form-label" htmlFor="tq-key">
            API Key
          </label>
          <input
            id="tq-key"
            className="text-input"
            type="password"
            data-testid="transcription-api-key"
            placeholder={tqKeepExisting ? '已配置，留空沿用' : '输入百炼 API Key'}
            value={tqSecret}
            onChange={(event) => { setTqSecret(event.target.value); setTqError(null); }}
            autoComplete="new-password"
            spellCheck={false}
          />
        </div>
        <div className="settings-row-desc settings-indent">音轨会发送到百炼，可能产生费用。说话人和术语在本机处理。</div>
        {tqError ? (
          <div className="inline-error" role="alert" data-testid="transcription-error">
            <Icon name="warning" size={14} />
            {tqError}
          </div>
        ) : null}
        <div className="settings-actions-row">
          {tqHasKey ? (
            <Button variant="ghost" size="sm" busy={tqClearBusy} onClick={() => void clearTranscriptionKey()} data-testid="transcription-clear-key">
              清除转写密钥
            </Button>
          ) : null}
          <span className="spacer" />
          <Button variant="primary" size="sm" busy={tqBusy} onClick={() => void saveTranscription()} data-testid="transcription-save">
            保存并使用转写配置
          </Button>
        </div>
      </section>

      <section className="settings-card">
        <h2 className="settings-card-title">AI 纪要</h2>
        <div className="settings-row">
          <div className="settings-row-main">
            <div className="settings-row-label">纪要来源</div>
            <div className="settings-row-desc">本机离线不联网、不需要 API Key；云端接口按所选服务计费。</div>
          </div>
          <select
            className="settings-select"
            aria-label="纪要来源"
            data-testid="summary-preset"
            value={preset}
            onChange={(event) => changePreset(event.target.value as Provider['preset'])}
          >
            {SUMMARY_PRESETS.map((p) => (
              <option key={p.value} value={p.value}>
                {p.label}
              </option>
            ))}
          </select>
        </div>

        {isCloudSummary ? (
          <>
            <div className="settings-field">
              <label className="form-label" htmlFor="summary-base">
                API 地址
              </label>
              <input
                id="summary-base"
                className="text-input"
                data-testid="summary-base-url"
                placeholder="https://api.example.com/v1"
                value={baseUrl}
                onChange={(event) => { setBaseUrl(event.target.value); setSummaryError(null); }}
                autoComplete="off"
                spellCheck={false}
              />
            </div>
            <div className="settings-field">
              <label className="form-label" htmlFor="summary-model">
                模型 ID
              </label>
              <input
                id="summary-model"
                className="text-input"
                data-testid="summary-model"
                placeholder="输入模型名称"
                value={model}
                onChange={(event) => { setModel(event.target.value); setSummaryError(null); }}
                autoComplete="off"
                spellCheck={false}
              />
            </div>
            <div className="settings-field">
              <label className="form-label" htmlFor="summary-key">
                API Key
              </label>
              <input
                id="summary-key"
                className="text-input"
                type="password"
                data-testid="summary-api-key"
                placeholder={preferences.hasKey && preferences.summary.baseUrl === baseUrl.trim() && preferences.summary.preset === preset ? '已配置，留空沿用' : '输入该服务的 API Key'}
                value={summarySecret}
                onChange={(event) => { setSummarySecret(event.target.value); setSummaryError(null); }}
                autoComplete="new-password"
                spellCheck={false}
              />
            </div>
            <div className="settings-row">
              <div className="settings-row-main">
                <div className="settings-row-label">允许发送截图原图</div>
                <div className="settings-row-desc">
                  {deepSeekPro ? 'DeepSeek V4 Pro 不支持发送截图原图，只使用逐字稿和笔记。' : '关闭后只发送逐字稿、笔记和截图识别出的文字，不发送图片。'}
                </div>
              </div>
              <Switch
                checked={deepSeekPro ? false : sendsImages}
                onChange={(next) => setSendsImages(next)}
                label="允许发送截图原图"
                disabled={deepSeekPro}
                testId="summary-send-images"
              />
            </div>
            <div className="settings-row-desc settings-indent">
              截图原图会离开本机发送到所选的云纪要服务，请确认可以外发。说话人和术语仍在本机处理。
            </div>
            <div className="settings-link-row">
              {presetMeta?.keyLink ? (
                <a className="link-btn" href={presetMeta.keyLink} target="_blank" rel="noreferrer noopener" data-testid="summary-key-link">
                  {presetMeta.keyLinkLabel ?? '获取 API Key'}
                </a>
              ) : (
                <span className="settings-row-desc">自定义接口请填写兼容 OpenAI Chat Completions 的 HTTPS 地址与模型 ID。</span>
              )}
            </div>
            {presetMeta?.note ? <div className="settings-note">{presetMeta.note}</div> : null}
          </>
        ) : (
          <div className="settings-local-summary">
            <div className="settings-row-desc">本机离线生成，不发送任何资料。需要安装以下两个模型：</div>
            <div className="settings-local-model">
              <div className="settings-local-model-name">Qwen3-VL · 纪要生成</div>
              <div className="settings-row-desc">整理逐字稿、截图和笔记，生成带时间引用和待确认标记的纪要。</div>
              <ModelDownloadRow assetId="qwen3vl" testIdPrefix="settings" />
            </div>
            <div className="settings-local-model">
              <div className="settings-local-model-name">截图理解 · 视觉辅助</div>
              <div className="settings-row-desc">识别截图里的文字和画面，让纪要能引用屏幕内容。不需要引用截图时可以不安装。</div>
              <ModelDownloadRow assetId="vision" testIdPrefix="settings" />
            </div>
          </div>
        )}

        {summaryError ? (
          <div className="inline-error" role="alert" data-testid="summary-error">
            <Icon name="warning" size={14} />
            {summaryError}
          </div>
        ) : null}
        <div className="settings-actions-row">
          {preferences.hasKey ? (
            <Button variant="ghost" size="sm" busy={summaryClearBusy} onClick={() => void clearSummaryKey()} data-testid="summary-clear-key">
              清除纪要密钥
            </Button>
          ) : null}
          <span className="spacer" />
          {!isCloudSummary ? (
            <Button variant="secondary" size="sm" onClick={resetSummaryForm} data-testid="summary-reset">
              重置
            </Button>
          ) : null}
          <Button variant="primary" size="sm" busy={summaryBusy} onClick={() => void saveSummary()} data-testid="summary-save">
            保存并使用纪要配置
          </Button>
        </div>
      </section>
    </div>
  );
}

/* ============================== 纪要 Skill ============================== */

export interface SkillTabHandle {
  confirmLeave: () => Promise<boolean>;
}

function SkillTabInner({ active }: { active: boolean }, ref: React.Ref<SkillTabHandle>): JSX.Element {
  const templates = useAppStore((s) => s.templates);
  const preferences = useAppStore((s) => s.preferences);
  const refreshSkills = useAppStore((s) => s.refreshSkills);
  const askConfirm = useAppStore((s) => s.askConfirm);
  const showToast = useAppStore((s) => s.showToast);

  const activeId = preferences?.activeSkillId ?? templates.find((t) => t.active)?.id ?? null;
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [editingNew, setEditingNew] = useState(false);
  const [draftName, setDraftName] = useState('');
  const [draftBody, setDraftBody] = useState('');
  const [saveError, setSaveError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [dirtyOpen, setDirtyOpen] = useState(false);
  const [showValidation, setShowValidation] = useState(false);
  const pendingActionRef = useRef<(() => void) | null>(null);
  const pendingResolveRef = useRef<((ok: boolean) => void) | null>(null);
  const initializedRef = useRef(false);

  const selected = templates.find((t) => t.id === selectedId) ?? null;
  const draft = { name: draftName, body: draftBody };
  const dirty = isSkillDirty({ editingNew, draft, templates, selectedId });
  const canSave = canSaveSkill({ draft, editingNew, templates, selectedId, saving });
  const validation = validateSkillDraft(draft);
  const state = deriveSkillState({
    editingNew,
    draft,
    templates,
    selectedId,
    saveError,
    deleteConfirm: false,
  });
  const stateText =
    state === 'current-clean'
      ? '当前使用中'
      : state === 'selected-clean'
        ? '未设为当前'
        : state === 'new'
          ? '新建 Skill'
          : state === 'dirty'
            ? '有未保存修改'
            : state === 'save-failed'
              ? '保存失败，修改仍保留'
              : '';

  const loadTemplate = useCallback((template: Template | null) => {
    setDraftName(template?.name ?? '');
    setDraftBody(template?.body ?? '');
    setSelectedId(template?.id ?? null);
    setEditingNew(false);
    setSaveError(null);
    setShowValidation(false);
    setNotice(null);
  }, []);

  useEffect(() => {
    if (initializedRef.current) return;
    if (templates.length === 0) return;
    initializedRef.current = true;
    const initial = templates.find((t) => t.active) ?? templates.find((t) => t.id === activeId) ?? templates[0];
    loadTemplate(initial);
  }, [templates, activeId, loadTemplate]);

  useEffect(() => {
    if (editingNew) return;
    if (!selectedId) return;
    const current = templates.find((t) => t.id === selectedId);
    if (!current) {
      const fallback = templates.find((t) => t.active) ?? templates[0] ?? null;
      if (fallback) loadTemplate(fallback);
      return;
    }
    if (
      !isSkillDirty({
        editingNew: false,
        draft: { name: draftName, body: draftBody },
        templates,
        selectedId,
      }) &&
      (draftName !== current.name || draftBody !== current.body)
    ) {
      setDraftName(current.name);
      setDraftBody(current.body);
    }
  }, [templates, selectedId, editingNew, draftName, draftBody, loadTemplate]);

  useEffect(() => {
    if (!active || !dirty) return;
    const onBeforeUnload = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = '';
    };
    window.addEventListener('beforeunload', onBeforeUnload);
    return () => window.removeEventListener('beforeunload', onBeforeUnload);
  }, [active, dirty]);

  const resetDraft = useCallback(() => {
    if (editingNew) {
      const fallback = templates.find((t) => t.active) ?? templates.find((t) => t.id === activeId) ?? templates[0] ?? null;
      loadTemplate(fallback);
    } else {
      loadTemplate(selected);
    }
    setNotice(null);
  }, [activeId, editingNew, loadTemplate, selected, templates]);

  const saveCurrent = useCallback(async (): Promise<boolean> => {
    const check = validateSkillDraft({ name: draftName, body: draftBody });
    if (!check.ok) {
      setShowValidation(true);
      setSaveError(null);
      return false;
    }
    setSaving(true);
    setSaveError(null);
    setNotice(null);
    const res = await invokePort('skill.save', {
      ...(editingNew || !selectedId ? {} : { templateId: selectedId }),
      name: draftName.trim(),
      body: draftBody,
    });
    setSaving(false);
    if (!res.ok) {
      setSaveError(res.error.message || '保存失败，修改仍保留。');
      return false;
    }
    await refreshSkills();
    setSelectedId(res.data.id);
    setEditingNew(false);
    setDraftName(res.data.name);
    setDraftBody(res.data.body);
    setSaveError(null);
    setShowValidation(false);
    showToast('已保存 Skill', 'success');
    return true;
  }, [draftBody, draftName, editingNew, refreshSkills, selectedId, showToast]);

  const guardDirty = useCallback(
    (action: () => void) => {
      if (!dirty) {
        action();
        return;
      }
      pendingResolveRef.current = null;
      pendingActionRef.current = action;
      setDirtyOpen(true);
    },
    [dirty],
  );

  const resolveDirty = useCallback(
    (kind: 'cancel' | 'discard' | 'save') => {
      if (kind === 'cancel') {
        setDirtyOpen(false);
        pendingActionRef.current = null;
        if (pendingResolveRef.current) {
          pendingResolveRef.current(false);
          pendingResolveRef.current = null;
        }
        return;
      }
      if (kind === 'discard') {
        setDirtyOpen(false);
        if (pendingResolveRef.current) {
          resetDraft();
          const resolve = pendingResolveRef.current;
          pendingResolveRef.current = null;
          pendingActionRef.current = null;
          resolve(true);
          return;
        }
        const action = pendingActionRef.current;
        pendingActionRef.current = null;
        resetDraft();
        action?.();
        return;
      }
      void saveCurrent().then((ok) => {
        if (!ok) {
          setDirtyOpen(false);
          if (pendingResolveRef.current) {
            pendingResolveRef.current(false);
            pendingResolveRef.current = null;
          }
          pendingActionRef.current = null;
          return;
        }
        setDirtyOpen(false);
        if (pendingResolveRef.current) {
          const resolve = pendingResolveRef.current;
          pendingResolveRef.current = null;
          pendingActionRef.current = null;
          resolve(true);
          return;
        }
        const action = pendingActionRef.current;
        pendingActionRef.current = null;
        action?.();
      });
    },
    [resetDraft, saveCurrent],
  );

  useImperativeHandle(
    ref,
    () => ({
      confirmLeave: () => {
        if (!dirty) return Promise.resolve(true);
        return new Promise<boolean>((resolve) => {
          pendingActionRef.current = null;
          pendingResolveRef.current = resolve;
          setDirtyOpen(true);
        });
      },
    }),
    [dirty],
  );

  const selectSkill = (id: string) => {
    if (editingNew ? false : id === selectedId) return;
    guardDirty(() => {
      setEditingNew(false);
      setSelectedId(id);
      const target = templates.find((t) => t.id === id) ?? null;
      setDraftName(target?.name ?? '');
      setDraftBody(target?.body ?? '');
      setSaveError(null);
      setShowValidation(false);
      setNotice(null);
    });
  };

  const newSkill = () => {
    guardDirty(() => {
      setEditingNew(true);
      setSelectedId(null);
      setDraftName('');
      setDraftBody('');
      setSaveError(null);
      setShowValidation(false);
      setNotice(null);
    });
  };

  const importSkill = () => {
    guardDirty(() => {
      void (async () => {
        setNotice(null);
        const pick = await invokePort('dialog.pick', { purpose: 'skill' });
        if (!pick.ok) {
          setNotice(pick.error.message);
          return;
        }
        if (!pick.data) return;
        const imported = await invokePort('skill.import', { fileGrant: pick.data });
        if (!imported.ok) {
          setNotice(imported.error.message);
          return;
        }
        setEditingNew(true);
        setSelectedId(null);
        setDraftName(uniqueSkillName(templates.map((t) => t.name), imported.data.name));
        setDraftBody(imported.data.body);
        setSaveError(null);
        setShowValidation(false);
        setNotice('已导入为草稿。保存后生效；重名会自动加序号。');
      })();
    });
  };

  const activateSelected = async () => {
    if (!selected || selected.active || dirty || editingNew) return;
    const res = await invokePort('skill.activate', { templateId: selected.id });
    if (!res.ok) {
      showToast(res.error.message, 'error');
      return;
    }
    await refreshSkills();
    showToast('已设为当前 Skill', 'success');
  };

  const removeSelected = async () => {
    if (!selected || selected.active || dirty || editingNew) return;
    const ok = await askConfirm({
      title: '删除 Skill？',
      message: `「${selected.name}」会从本机移除，已生成的纪要和归档不受影响。`,
      confirmLabel: '删除',
      cancelLabel: '取消',
      tone: 'danger',
      icon: 'trash',
      testId: 'delete-skill-dialog',
    });
    if (!ok) return;
    const nextId = nextSkillSelection(templates, selected.id, activeId);
    const res = await invokePort('skill.remove', { templateId: selected.id, confirm: true });
    if (!res.ok) {
      setSaveError(res.error.message);
      return;
    }
    await refreshSkills();
    const next = templates.find((t) => t.id === nextId) ?? null;
    if (next) loadTemplate(next);
    else {
      setSelectedId(null);
      setEditingNew(true);
      setDraftName('');
      setDraftBody('');
    }
    showToast('已删除 Skill', 'success');
  };

  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (!(event.ctrlKey || event.metaKey) || event.shiftKey || event.altKey) return;
      if (event.key.toLowerCase() !== 's') return;
      event.preventDefault();
      if (canSave) void saveCurrent();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [active, canSave, saveCurrent]);

  const nameError = showValidation || (draftName.length > 0 && !validation.ok) ? validation.nameError : undefined;
  const bodyError = showValidation ? validation.bodyError : undefined;

  return (
    <div className="settings-panel-inner skill-panel" data-testid="settings-skill">
      <div className="skill-layout">
        <aside className="skill-sidebar">
          <div className="skill-sidebar-head">
            <span>我的 Skill</span>
            <span className="skill-sidebar-actions">
              <IconButton icon="plus" label="新建 Skill" tip="新建 Skill" iconSize={14} tone="ghost" onClick={newSkill} data-testid="skill-new-icon" />
              <IconButton icon="importFile" label="导入 Skill" tip="导入 Skill" iconSize={14} tone="ghost" onClick={importSkill} data-testid="skill-import-icon" />
            </span>
          </div>
          <div className="skill-list" role="listbox" aria-label="Skill 列表" data-testid="settings-skill-list">
            {templates.map((template) => (
              <button
                key={template.id}
                type="button"
                role="option"
                aria-selected={!editingNew && selectedId === template.id}
                className={cx('skill-item', !editingNew && selectedId === template.id && 'is-selected')}
                data-testid={`skill-item-${template.id}`}
                onClick={() => selectSkill(template.id)}
              >
                <span className="skill-item-name">{template.name}</span>
                {template.active ? <Icon name="check" size={13} className="skill-item-check" /> : null}
              </button>
            ))}
          </div>
        </aside>
        <section className="skill-editor">
          {editingNew || selected ? (
            <>
              <div className="skill-editor-head">
                <input
                  className="text-input skill-name-input"
                  data-testid="skill-name"
                  aria-label="Skill 名称"
                  placeholder="Skill 名称（1–60 字）"
                  value={draftName}
                  maxLength={60}
                  onChange={(event) => { setDraftName(event.target.value); setSaveError(null); setShowValidation(true); }}
                />
                {editingNew || state === 'dirty' || state === 'save-failed' || state === 'new' ? (
                  <div className="skill-editor-actions">
                    <Button variant="ghost" size="sm" onClick={resetDraft} disabled={saving} data-testid="skill-cancel-edit">
                      取消修改
                    </Button>
                    <Button variant="primary" size="sm" disabled={!canSave} busy={saving} onClick={() => void saveCurrent()} data-testid="skill-save">
                      保存
                    </Button>
                  </div>
                ) : selected && state === 'selected-clean' ? (
                  <div className="skill-editor-actions">
                    <Button variant="primary" size="sm" icon="check" onClick={() => void activateSelected()} data-testid="skill-activate">
                      设为当前
                    </Button>
                    <Button variant="ghost" size="sm" icon="trash" onClick={() => void removeSelected()} data-testid="skill-delete">
                      删除
                    </Button>
                  </div>
                ) : (
                  <div className="skill-editor-actions">
                    <span className="skill-current-badge">
                      <Icon name="checkCircle" size={14} />
                      当前使用中
                    </span>
                  </div>
                )}
              </div>
              {nameError ? (
                <div className="field-error" role="alert" data-testid="skill-name-error">
                  {nameError}
                </div>
              ) : null}
              <textarea
                className="skill-body-input"
                data-testid="skill-body"
                aria-label="Skill 正文"
                placeholder="写下希望 AI 纪要遵循的规则、结构和语气。支持 Markdown。"
                value={draftBody}
                onChange={(event) => { setDraftBody(event.target.value); setSaveError(null); setShowValidation(true); }}
              />
              {bodyError ? (
                <div className="field-error" role="alert" data-testid="skill-body-error">
                  {bodyError}
                </div>
              ) : null}
              {saveError ? (
                <div className="inline-error" role="alert" data-testid="skill-error">
                  <Icon name="warning" size={14} />
                  {saveError}
                </div>
              ) : null}
              {notice ? (
                <div className="settings-note" role="status" data-testid="skill-notice">
                  {notice}
                </div>
              ) : null}
              <div className="skill-editor-foot">
                <span className="skill-status" data-testid="skill-status">
                  {stateText}
                </span>
                <span className="skill-foot-hint">保存在本机；新建或修改后需要保存才会生效。Ctrl+S 保存。</span>
              </div>
            </>
          ) : (
            <div className="skill-empty">
              <div className="skill-empty-title">还没有 Skill</div>
              <div className="settings-row-desc">新建一个，或导入文本 Skill 文件，再设为当前。</div>
              <Button variant="primary" size="sm" icon="plus" onClick={newSkill} data-testid="skill-empty-new">
                新建 Skill
              </Button>
            </div>
          )}
        </section>
      </div>

      <Modal
        open={dirtyOpen}
        onClose={() => resolveDirty('cancel')}
        title="保存对 Skill 的修改？"
        icon="circleQuestion"
        width={420}
        testId="skill-dirty-dialog"
        ariaLabel="保存对 Skill 的修改"
        footer={
          <>
            <Button variant="ghost" onClick={() => resolveDirty('cancel')} data-testid="skill-dirty-cancel">
              取消
            </Button>
            <span className="spacer" />
            <Button variant="secondary" onClick={() => resolveDirty('discard')} data-testid="skill-dirty-discard">
              不保存
            </Button>
            <Button variant="primary" onClick={() => resolveDirty('save')} data-testid="skill-dirty-save">
              保存
            </Button>
          </>
        }
      >
        <p className="modal-text">当前 Skill 有未保存的修改。保存后再继续，还是丢弃这些修改？</p>
        <p className="modal-text modal-text-secondary">不保存会恢复到上次保存的内容。</p>
      </Modal>
    </div>
  );
}

const SkillTab = forwardRef<SkillTabHandle, { active: boolean }>(SkillTabInner);

/* ============================== 归档与集成 ============================== */

const DEFAULT_MIGRATION_OPTIONS: MigrationOptions = {
  includeGlossary: true,
  includeInbox: false,
  includeVoiceprints: false,
  voiceConsent: false,
};

// V1.1：Mac 库级迁移入口先隐藏，后端 migration.* 与测试保留；等这块功能完善后再恢复。
const MAC_MIGRATION_V1_1_ENABLED = false;

const MIGRATION_DROP_REASON_LABELS: Record<string, string> = {
  source_not_imported: '来源会议未导入',
  echo_segment: '回声片段',
  frame_out_of_range: '帧区间越界',
  speaker_not_confirmed: '说话人未确认',
  missing_source: '缺少来源',
  vector_invalid: '向量无效',
  source_meeting_mismatch: '来源会议不一致',
  source_model_not_imported: '来源逐字稿未导入',
  speaker_name_mismatch: '说话人姓名变化',
  no_matching_segment: '无对应发言',
};

function migrationLibraryHasImportable(library?: MigrationLibrary): boolean {
  if (!library) return false;
  const { glossary, voiceprints, summarySettings } = library;
  const glossaryWork =
    glossary.present && (glossary.importable > 0 || glossary.importableCategories > 0 || glossary.importableBatches > 0);
  const voiceWork =
    voiceprints.present &&
    voiceprints.included &&
    voiceprints.compatible === true &&
    (voiceprints.importableProfiles > 0 || voiceprints.importableSamples > 0);
  const skillWork = summarySettings.present && (summarySettings.plannedSkills ?? []).some((skill) => skill.action === 'import');
  return glossaryWork || voiceWork || skillWork;
}

function migrationLibraryHasCreated(library?: MigrationLibrary): boolean {
  if (!library) return false;
  const { glossary, voiceprints, summarySettings } = library;
  return (
    glossary.created + glossary.updated + glossary.createdCategories + glossary.createdBatches > 0 ||
    voiceprints.createdProfiles + voiceprints.createdSamples + voiceprints.consents > 0 ||
    (summarySettings.createdSkills?.length ?? 0) > 0
  );
}

function migrationDroppedSummary(samples: MigrationVoiceprintsSummary['droppedSamples']): string {
  const counts = new Map<string, number>();
  for (const sample of samples) {
    const label = MIGRATION_DROP_REASON_LABELS[sample.reason] ?? sample.reason;
    counts.set(label, (counts.get(label) ?? 0) + 1);
  }
  return [...counts.entries()].map(([label, count]) => `${label} ${count}`).join('、');
}

function migrationOwnerNote(voiceprints: MigrationVoiceprintsSummary, phase: 'preview' | 'done'): string {
  const owners = voiceprints.ownerProfiles.map((profile) => profile.name).join('、');
  const created = voiceprints.createdProfiles;
  const skipped = voiceprints.skippedProfiles;
  const importable = voiceprints.importableProfiles;
  if (phase === 'done') {
    if (created > 0 && skipped === 0) {
      return `本机本人档案：${owners}。Mac 的本机本人身份不沿用，已作为普通档案导入；建议在 Windows 重新登记本机声纹。`;
    }
    if (created > 0) {
      return `本机本人档案：${owners}。本次既有档案已导入、也有档案被跳过；Mac 的本机本人身份不沿用，未导入的本人档案建议在 Windows 重新登记本机声纹。`;
    }
    return `本机本人档案：${owners}。本次未导入该档案（无可用样本/不兼容等），Mac 的本人身份不沿用；建议在 Windows 重新登记本机声纹。`;
  }
  if (importable > 0 && skipped === 0) {
    return `本机本人档案：${owners}。Mac 的本机本人身份不沿用，将作为普通档案导入；建议在 Windows 重新登记本机声纹。`;
  }
  if (importable > 0) {
    return `本机本人档案：${owners}。本次部分档案可导入、部分会被跳过；Mac 的本机本人身份不沿用，未导入的本人档案建议在 Windows 重新登记本机声纹。`;
  }
  return `本机本人档案：${owners}。本次不会导入该档案（无可用样本/不兼容等），Mac 的本人身份不沿用；建议在 Windows 重新登记本机声纹。`;
}

function MigrationLibraryView({ library, phase }: { library?: MigrationLibrary; phase: 'preview' | 'done' }): JSX.Element | null {
  if (!library) return null;
  const { glossary: g, voiceprints: v, summarySettings: s, issues } = library;
  if (!g.present && !v.present && !s.present) {
    return (
      <div className="migration-library-empty" data-testid="migration-library-empty">
        <Icon name="info" size={14} />
        <span>未发现 Mac 库级文件（术语库 / 待审批 / 声纹 / 模板）；本次只导入会议。</span>
      </div>
    );
  }
  const done = phase === 'done';
  const plannedImport = (s.plannedSkills ?? []).filter((skill) => skill.action === 'import');
  const plannedBuiltin = (s.plannedSkills ?? []).filter((skill) => skill.action === 'skip_builtin');
  const createdSkills = s.createdSkills ?? [];
  const detailCount = g.conflicts.length + (v.compatible === false ? 0 : v.conflicts.length) + issues.length;
  const showGlossary = g.present || g.included || g.includeInbox;
  const showVoiceprints = v.present || v.included;

  return (
    <div className="migration-library" data-testid="migration-library">
      {showGlossary ? (
        <div className="migration-lib-section" data-testid="migration-lib-glossary">
          <div className="migration-lib-head">
            <span className="migration-lib-title">
              <Icon name="book" size={14} />
              术语库
            </span>
            {!g.present ? <span className="migration-badge">未发现</span> : null}
            {g.present && !g.included ? <span className="migration-badge">未勾选导入</span> : null}
            {g.present && !g.includeInbox && g.inbox > 0 ? <span className="migration-badge">Inbox 未勾选</span> : null}
          </div>
          {!g.present ? (
            <div className="migration-lib-line migration-muted">未发现术语库文件；不会导入术语、分类或 Inbox。</div>
          ) : done ? (
            <>
              {g.included ? (
                <div className="migration-lib-line">
                  术语：新增 {g.created} 条、更新 {g.updated} 条、跳过 {g.skipped} 条；分类：新增 {g.createdCategories} 个、跳过 {g.skippedCategories} 个。
                </div>
              ) : (
                <div className="migration-lib-line">未勾选导入术语库与分类。</div>
              )}
              <div className="migration-lib-line">
                {g.includeInbox
                  ? `Inbox：新增待审批批次 ${g.createdBatches} 个、跳过 ${g.skippedBatches} 个（导入后仍为待审批，不会自动应用）。`
                  : `Inbox：未勾选导入（源内待审批 ${g.inbox} 条，未创建批次）。`}
              </div>
            </>
          ) : (
            <>
              <div className="migration-lib-line">
                共 {g.entries} 条术语，可导入 {g.importable} 条；分类 {g.categories} 个（可导入 {g.importableCategories} 个）。
              </div>
              <div className="migration-lib-line">
                {g.includeInbox
                  ? `Inbox 待审批 ${g.inbox} 条，本次可导入 ${g.importableBatches} 批（导入后仍为待审批，不会自动应用）。`
                  : `Inbox 待审批 ${g.inbox} 条，未勾选导入（不会创建批次）。`}
              </div>
            </>
          )}
        </div>
      ) : null}

      {showVoiceprints ? (
        <div className="migration-lib-section" data-testid="migration-lib-voiceprints">
          <div className="migration-lib-head">
            <span className="migration-lib-title">
              <Icon name="wave" size={14} />
              声纹档案
            </span>
            {!v.present ? <span className="migration-badge">未发现</span> : null}
            {v.present && !v.included ? <span className="migration-badge">未勾选导入</span> : null}
            {v.compatible === false ? <span className="migration-badge is-warning">不兼容，跳过</span> : null}
          </div>
          {!v.present ? (
            <div className="migration-lib-line migration-muted">未发现声纹档案；本次不会导入声纹。</div>
          ) : (
            <>
              <div className="migration-lib-line">
                源内档案 {v.profiles} 个、样本 {v.samples} 个。
              </div>
              {v.compatible === false ? (
                <div className="migration-warning" data-testid="migration-voice-warning">
                  <Icon name="warning" size={14} />
                  <div>
                    <div>
                      {v.included
                        ? '声纹库与当前 Windows 模型不兼容，本次不会导入声纹；会议、术语库与模板仍可导入。'
                        : '检测到声纹库与当前 Windows 模型不兼容；即使勾选也不会导入，会议、术语库与模板不受影响。'}
                    </div>
                    {v.conflicts.length > 0 ? (
                      <ul className="migration-warning-list">
                        {v.conflicts.map((conflict, index) => (
                          <li key={`${conflict}-${index}`}>{conflict}</li>
                        ))}
                      </ul>
                    ) : null}
                  </div>
                </div>
              ) : !v.included ? (
                <div className="migration-lib-line migration-muted">
                  {done ? '未勾选导入声纹档案。' : '勾选后评估兼容性与可导入数量；默认不导入声纹。'}
                </div>
              ) : v.compatible === true ? (
                done ? (
                  <div className="migration-lib-line">
                    {v.imported
                      ? `已导入 ${v.createdProfiles} 个档案、${v.createdSamples} 个样本；跳过档案 ${v.skippedProfiles} 个、样本 ${v.skippedSamples} 个；验证档案 ${v.verifiedProfiles} 个；同意记录 ${v.consents} 条。`
                      : '声纹未导入。'}
                  </div>
                ) : (
                  <div className="migration-lib-line">
                    可导入 {v.importableProfiles} 个档案、{v.importableSamples} 个样本；确认前需勾选上方同意项。
                  </div>
                )
              ) : (
                <div className="migration-lib-line migration-muted">声纹兼容性尚未评估，本次不导入声纹。</div>
              )}
            </>
          )}
          {v.ownerProfiles.length > 0 ? (
            <div className="migration-note" data-testid="migration-voice-owner">
              <Icon name="info" size={14} />
              <span>{migrationOwnerNote(v, phase)}</span>
            </div>
          ) : null}
          {v.droppedSamples.length > 0 ? (
            <div className="migration-note" data-testid="migration-voice-dropped">
              <Icon name="info" size={14} />
              <span>丢弃样本 {v.droppedSamples.length} 个：{migrationDroppedSummary(v.droppedSamples)}。</span>
            </div>
          ) : null}
          {v.droppedSamples.length > 0 ? (
            <details className="migration-subdetails">
              <summary>查看丢弃样本明细（{v.droppedSamples.length}）</summary>
              <ul className="migration-detail-list">
                {v.droppedSamples.map((sample, index) => (
                  <li key={`${sample.profileId}-${sample.meetingID}-${sample.startFrame}-${index}`}>
                    {sample.profileName} · {sample.track === 'meeting' ? '会议声音' : '内置麦克风'} · 帧 {sample.startFrame}–{sample.endFrame}：
                    {sample.message}（{sample.reason}）
                  </li>
                ))}
              </ul>
            </details>
          ) : null}
        </div>
      ) : null}

      {s.present ? (
        <div className="migration-lib-section" data-testid="migration-lib-skills">
          <div className="migration-lib-head">
            <span className="migration-lib-title">
              <Icon name="book" size={14} />
              纪要模板（Skill）
            </span>
            <span className="migration-badge">默认未激活</span>
          </div>
          {done ? (
            <>
              <div className="migration-lib-line">
                {createdSkills.length > 0
                  ? `已导入 ${createdSkills.length} 个模板（未激活）：${createdSkills.map((skill) => skill.name).join('、')}。`
                  : s.imported
                    ? '未新增模板（已有模板保持不变）。'
                    : '模板未导入。'}
              </div>
              <div className="migration-lib-line migration-muted">
                模板导入为未激活项；当前模板不会被自动切换。{s.hasConnection ? ' Mac 的连接配置与密钥不会导入。' : ''}
              </div>
            </>
          ) : (
            <>
              <div className="migration-lib-line">
                自定义模板 {s.customSkills ?? 0} 个{plannedImport.length > 0 ? `，可导入 ${plannedImport.length} 个` : '，本次没有可导入的新模板'}
                {plannedBuiltin.length > 0 ? `（内置同款 ${plannedBuiltin.length} 个将跳过）` : ''}。
              </div>
              {s.reason ? (
                <div className="migration-lib-line migration-muted">{s.reason}</div>
              ) : s.hasConnection ? (
                <div className="migration-lib-line migration-muted">Mac 的模型连接配置与密钥不会导入。</div>
              ) : null}
            </>
          )}
        </div>
      ) : null}

      {detailCount > 0 ? (
        <details className="migration-details" data-testid="migration-library-details">
          <summary>冲突与提示（{detailCount}）</summary>
          {g.conflicts.length > 0 ? (
            <>
              <div className="migration-detail-label">术语库冲突（不会导入）</div>
              <ul className="migration-detail-list">
                {g.conflicts.map((conflict, index) => (
                  <li key={`${conflict}-${index}`}>{conflict}</li>
                ))}
              </ul>
            </>
          ) : null}
          {v.compatible !== false && v.conflicts.length > 0 ? (
            <>
              <div className="migration-detail-label">声纹冲突（不会导入）</div>
              <ul className="migration-detail-list">
                {v.conflicts.map((conflict, index) => (
                  <li key={`${conflict}-${index}`}>{conflict}</li>
                ))}
              </ul>
            </>
          ) : null}
          {issues.length > 0 ? (
            <>
              <div className="migration-detail-label">其他提示</div>
              <ul className="migration-detail-list">
                {issues.map((issue, index) => (
                  <li key={`${issue.code}-${index}`}>
                    {issue.message}
                    {issue.path ? `（${issue.path}）` : ''}
                  </li>
                ))}
              </ul>
            </>
          ) : null}
        </details>
      ) : null}
    </div>
  );
}

export function ArchiveTab(): JSX.Element {
  const preferences = useAppStore((s) => s.preferences);
  const setPreferences = useAppStore((s) => s.setPreferences);
  const refreshSettingsBasics = useAppStore((s) => s.refreshSettingsBasics);
  const copyText = useAppStore((s) => s.copyText);
  const showToast = useAppStore((s) => s.showToast);
  const loadMeetings = useAppStore((s) => s.loadMeetings);
  const refreshJobs = useAppStore((s) => s.refreshJobs);
  const meetings = useAppStore((s) => s.meetings);
  const refreshCatalog = useAppStore((s) => s.refreshCatalog);
  const refreshVoice = useAppStore((s) => s.refreshVoice);
  const [busy, setBusy] = useState<'choose' | 'open' | 'readonly' | 'write' | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [migrationBusy, setMigrationBusy] = useState<'pick' | 'preview' | 'import' | null>(null);
  const migrationBusyRef = useRef(false);
  const [migrationGrant, setMigrationGrant] = useState<string | null>(null);
  const [migrationPreview, setMigrationPreview] = useState<Migration | null>(null);
  const [migrationDone, setMigrationDone] = useState<Migration | null>(null);
  const [migrationError, setMigrationError] = useState<string | null>(null);
  const [migrationRetryable, setMigrationRetryable] = useState(false);
  const [migrationOptions, setMigrationOptions] = useState<MigrationOptions>({ ...DEFAULT_MIGRATION_OPTIONS });
  const [diagBusy, setDiagBusy] = useState(false);
  const diagBusyRef = useRef(false);
  const [diagError, setDiagError] = useState<string | null>(null);
  const [diagNotice, setDiagNotice] = useState<string | null>(null);

  if (!preferences) return <Spinner size={20} />;
  const archiveDir = preferences.archiveDir ?? '';
  const archiveName = tailPath(archiveDir) || '未选择';
  const meetingTitleById = new Map(meetings.map((meeting) => [meeting.id, meeting.title]));

  const chooseFolder = async () => {
    if (busy) return;
    setBusy('choose');
    setError(null);
    const pick = await invokePort('dialog.pick', { purpose: 'archive' });
    if (!pick.ok) {
      setBusy(null);
      setError(pick.error.message);
      return;
    }
    if (!pick.data) {
      setBusy(null);
      return;
    }
    const res = await invokePort('archive.folder', { folderGrant: pick.data });
    setBusy(null);
    if (!res.ok) {
      setError(res.error.message);
      return;
    }
    const prefRes = await invokePort('settings.read', {});
    if (prefRes.ok) setPreferences(prefRes.data);
    else await refreshSettingsBasics();
    showToast('已设置归档位置', 'success');
  };

  const openArchive = async () => {
    if (!archiveDir) {
      setError('还没有设置归档位置。先选择归档文件夹。');
      return;
    }
    setBusy('open');
    setError(null);
    const res = await invokePort('shell.reveal', { kind: 'archive' });
    setBusy(null);
    if (!res.ok) setError(res.error.message);
  };

  const copyMcp = async (mode: 'readonly' | 'write') => {
    if (busy) return;
    setBusy(mode);
    setError(null);
    const res = await invokePort('mcp.config', { mode });
    setBusy(null);
    if (!res.ok) {
      setError(res.error.message);
      return;
    }
    await copyText(res.data, mode === 'readonly' ? '已复制只读 MCP 配置' : '已复制读写 MCP 配置');
  };

  /* ---------------- 从 Mac 迁移 ---------------- */

  const migrationErrorText = (fault: Fault): string => {
    if (fault.code === 'STALE_REVISION') return '预检已过期、库级选项变化或导出文件夹内容发生变化，请重新选择 Mac 导出文件夹并预检后再导入。';
    if (fault.code === 'NOT_FOUND') return '找不到预检记录，可能已过期或已确认导入。请重新选择 Mac 导出文件夹。';
    if (fault.code === 'WRONG_SCOPE') return '预检记录与所选文件夹不一致，请重新选择 Mac 导出文件夹。';
    if (fault.code === 'NO_CONSENT') return '导入声纹前需要勾选并确认同意；勾选同意后可直接再次确认，无需重新预检。';
    return fault.message || '导入没有完成，请重试。';
  };
  const migrationMustReselect = (fault: Fault): boolean =>
    fault.code === 'STALE_REVISION' || fault.code === 'NOT_FOUND' || fault.code === 'WRONG_SCOPE';
  const migrationSummary = (migration: Migration): string =>
    `将导入 ${migration.created.length} 场 · 跳过 ${migration.skipped.length} 场 · 冲突 ${migration.conflicts.length} 项`;

  const requestMigrationPreview = async (grant: string, options: MigrationOptions): Promise<void> => {
    // 由调用方持有 migrationBusyRef；这里负责请求、错误处理与释放。
    setMigrationPreview(null);
    setMigrationDone(null);
    setMigrationRetryable(false);
    setMigrationError(null);
    setMigrationBusy('preview');
    try {
      const res = await invokePort('migration.run', {
        folderGrant: grant,
        preview: true,
        includeGlossary: options.includeGlossary,
        includeInbox: options.includeInbox,
        includeVoiceprints: options.includeVoiceprints,
      });
      if (!res.ok) {
        setMigrationError(migrationErrorText(res.error));
        if (migrationMustReselect(res.error)) {
          setMigrationGrant(null);
          setMigrationRetryable(false);
        } else {
          setMigrationRetryable(true);
        }
        return;
      }
      setMigrationPreview(res.data);
      setMigrationError(null);
    } finally {
      migrationBusyRef.current = false;
      setMigrationBusy(null);
    }
  };

  const pickMigrationFolder = async () => {
    if (migrationBusyRef.current) return;
    migrationBusyRef.current = true;
    setMigrationBusy('pick');
    try {
      const pick = await invokePort('dialog.pick', { purpose: 'migration' });
      if (!pick.ok) {
        setMigrationError(pick.error.message || '无法选择 Mac 导出文件夹，请重试。');
        return;
      }
      if (!pick.data) return; // 取消：不改变现有提示、不预检、不写库。
      setMigrationGrant(pick.data);
      await requestMigrationPreview(pick.data, migrationOptions);
    } finally {
      migrationBusyRef.current = false;
      setMigrationBusy(null);
    }
  };

  const retryMigrationPreview = async () => {
    if (!migrationGrant || migrationBusyRef.current) return;
    migrationBusyRef.current = true;
    await requestMigrationPreview(migrationGrant, migrationOptions);
  };

  const updateMigrationOptions = (
    patch: Partial<Pick<MigrationOptions, 'includeGlossary' | 'includeInbox' | 'includeVoiceprints'>>,
  ) => {
    if (migrationBusyRef.current) return;
    const next: MigrationOptions = { ...migrationOptions, ...patch };
    if (patch.includeVoiceprints === false) next.voiceConsent = false;
    setMigrationOptions(next);
    setMigrationError(null);
    if (migrationGrant) {
      migrationBusyRef.current = true;
      void requestMigrationPreview(migrationGrant, next);
    }
  };

  const updateVoiceConsent = (next: boolean) => {
    if (migrationBusyRef.current) return;
    setMigrationOptions((prev) => ({ ...prev, voiceConsent: next }));
    if (next) setMigrationError(null);
  };

  const confirmMigration = async () => {
    if (!migrationPreview || !migrationGrant || migrationBusyRef.current) return;
    if (migrationOptions.includeVoiceprints && !migrationOptions.voiceConsent) {
      setMigrationError('导入声纹前需要先勾选并确认同意；勾选同意后可直接再次确认，无需重新预检。');
      return;
    }
    migrationBusyRef.current = true;
    setMigrationBusy('import');
    setMigrationError(null);
    try {
      const res = await invokePort('migration.run', {
        folderGrant: migrationGrant,
        preview: false,
        token: migrationPreview.token,
        includeGlossary: migrationOptions.includeGlossary,
        includeInbox: migrationOptions.includeInbox,
        includeVoiceprints: migrationOptions.includeVoiceprints,
        voiceConsent: migrationOptions.voiceConsent,
      });
      if (!res.ok) {
        setMigrationError(migrationErrorText(res.error));
        if (migrationMustReselect(res.error)) {
          setMigrationPreview(null);
          setMigrationGrant(null);
          setMigrationRetryable(false);
        }
        return;
      }
      const done = res.data;
      setMigrationDone(done);
      setMigrationPreview(null);
      setMigrationRetryable(false);
      const st = useAppStore.getState();
      const refreshTasks: Promise<void>[] = [loadMeetings(), refreshJobs()];
      if (st.catalog) refreshTasks.push(refreshCatalog());
      if (st.profiles.length > 0) refreshTasks.push(refreshVoice());
      await Promise.all(refreshTasks);
      const libraryCreated = migrationLibraryHasCreated(done.library);
      showToast(
        done.created.length > 0
          ? libraryCreated
            ? `已导入 ${done.created.length} 场会议及库级数据`
            : `已导入 ${done.created.length} 场会议`
          : libraryCreated
            ? '库级数据已导入'
            : '导入完成',
        'success',
      );
    } finally {
      migrationBusyRef.current = false;
      setMigrationBusy(null);
    }
  };

  const openImportedMeeting = async (meetingId: string) => {
    const res = await invokePort('app.activate', { target: { name: 'transcript', meetingId } });
    if (!res.ok) showToast(res.error.message, 'error');
  };
  /* ---------------- 导出诊断包 ---------------- */

  const exportDiagnostics = async () => {
    if (diagBusyRef.current) return;
    diagBusyRef.current = true;
    setDiagBusy(true);
    try {
      const pick = await invokePort('dialog.pick', { purpose: 'diagnostics' });
      if (!pick.ok) {
        setDiagError(pick.error.message || '无法选择诊断包导出文件夹，请重试。');
        setDiagNotice(null);
        return;
      }
      if (!pick.data) return; // 取消：无副作用。
      const res = await invokePort('diagnostics.export', { folderGrant: pick.data });
      if (!res.ok) {
        setDiagError(res.error.message || '诊断包导出失败，请重试。');
        setDiagNotice(null);
        return;
      }
      setDiagError(null);
      setDiagNotice('诊断包已导出到所选文件夹');
      showToast('诊断包已导出到所选文件夹', 'success');
    } finally {
      diagBusyRef.current = false;
      setDiagBusy(false);
    }
  };

  const migrationChooseLabel =
    migrationBusy === 'pick'
      ? '正在选择…'
      : migrationBusy === 'preview'
        ? '正在预检…'
        : migrationPreview || migrationDone || migrationRetryable
          ? '重新选择 Mac 导出文件夹…'
          : '选择 Mac 导出文件夹…';
  const migrationBusyAny = migrationBusy !== null;
  const migrationLibraryWork = migrationPreview ? migrationLibraryHasImportable(migrationPreview.library) : false;
  const migrationPreviewCanConfirm = migrationPreview
    ? migrationPreview.created.length > 0 || migrationLibraryWork
    : false;
  const migrationVoiceConsentMissing = migrationOptions.includeVoiceprints && !migrationOptions.voiceConsent;
  const migrationConfirmLabel =
    migrationPreview && migrationPreview.created.length > 0
      ? `确认导入 ${migrationPreview.created.length} 场`
      : '确认导入库级数据';

  const conflictsBlock = (migration: Migration): JSX.Element | null =>
    migration.conflicts.length > 0 ? (
      <div className="migration-conflicts" data-testid="migration-conflicts">
        <span className="migration-conflicts-label">会议冲突（不会导入；可先在 Mac 端处理，或重新选择导出文件夹）：</span>
        <ul className="migration-conflict-list">
          {migration.conflicts.map((id) => (
            <li key={id} className="migration-id">
              {id}
            </li>
          ))}
        </ul>
      </div>
    ) : null;

  return (
    <div className="settings-panel-inner" data-testid="settings-archive">
      <section className="settings-card">
        <h2 className="settings-card-title">Obsidian 归档</h2>
        <div className="settings-row">
          <div className="settings-row-main">
            <div className="settings-row-label">归档文件夹</div>
            <div className="settings-row-desc" data-tip={archiveDir ? `完整路径：${archiveDir}` : '还没有选择归档文件夹'} data-testid="archive-folder">
              {archiveDir ? (
                <>
                  <span className="archive-folder-name">{archiveName}</span>
                  <span className="settings-path-full">{archiveDir}</span>
                </>
              ) : (
                '未选择'
              )}
            </div>
          </div>
          <div className="settings-btn-group">
            <Button variant="secondary" size="sm" icon="folderOpen" busy={busy === 'open'} disabled={!archiveDir || busy !== null} disabledReason={!archiveDir ? '先选择归档文件夹' : undefined} onClick={() => void openArchive()} data-testid="archive-open">
              打开
            </Button>
            <Button variant="secondary" size="sm" icon="folder" busy={busy === 'choose'} disabled={busy !== null} onClick={() => void chooseFolder()} data-testid="archive-choose">
              {archiveDir ? '更改…' : '选择…'}
            </Button>
          </div>
        </div>
        <div className="settings-row-desc settings-indent">
          每场会议归档为一篇 Markdown 笔记，含逐字稿和纪要；已同步的会议在归档后可随时从会议页重新打开笔记。归档文件夹里已有的笔记不会被删除。
        </div>
        {error ? (
          <div className="inline-error" role="alert" data-testid="archive-error">
            <Icon name="warning" size={14} />
            {error}
          </div>
        ) : null}
      </section>

      {MAC_MIGRATION_V1_1_ENABLED ? (
            <section className="settings-card" data-testid="migration-card">
        <h2 className="settings-card-title">从 Mac 声迹导入</h2>
        <div className="settings-row-desc settings-indent settings-top-desc">
          从 Mac 声迹导出的文件夹以只读副本导入。预检只扫描、不写库；再次导入时已存在的会议会跳过，不会重复复制。可一并导入 Mac 的术语库、待审批次、声纹档案和纪要模板。
        </div>

        <div className="migration-options" data-testid="migration-options">
          <div className="migration-options-title">库级导入内容</div>
          <div className="migration-option-list">
            <label className={cx('check-row migration-option', migrationBusyAny && 'is-disabled')}>
              <input
                type="checkbox"
                checked={migrationOptions.includeGlossary}
                disabled={migrationBusyAny}
                onChange={(event) => updateMigrationOptions({ includeGlossary: event.target.checked })}
                data-testid="migration-option-glossary"
              />
              <span>导入术语库（Glossary）</span>
            </label>
            <label className={cx('check-row migration-option', migrationBusyAny && 'is-disabled')}>
              <input
                type="checkbox"
                checked={migrationOptions.includeInbox}
                disabled={migrationBusyAny}
                onChange={(event) => updateMigrationOptions({ includeInbox: event.target.checked })}
                data-testid="migration-option-inbox"
              />
              <span>同时导入待审批次（Inbox）</span>
            </label>
            <label className={cx('check-row migration-option', migrationBusyAny && 'is-disabled')}>
              <input
                type="checkbox"
                checked={migrationOptions.includeVoiceprints}
                disabled={migrationBusyAny}
                onChange={(event) => updateMigrationOptions({ includeVoiceprints: event.target.checked })}
                data-testid="migration-option-voiceprints"
              />
              <span>导入声纹档案（Voiceprints）</span>
            </label>
          </div>
          {migrationOptions.includeVoiceprints ? (
            <div className="migration-consent" data-testid="migration-consent">
              <label className={cx('check-row migration-option', migrationBusyAny && 'is-disabled')}>
                <input
                  type="checkbox"
                  checked={migrationOptions.voiceConsent}
                  disabled={migrationBusyAny}
                  onChange={(event) => updateVoiceConsent(event.target.checked)}
                  data-testid="migration-voice-consent"
                />
                <span>我确认已获得档案本人同意，将在本机保存其声纹样本</span>
              </label>
              <div className="migration-option-note">
                Mac 的本机本人身份不会沿用；导入后需在 Windows 重新登记本机声纹。样本仅来自本次新导入会议中已确认说话人的有效片段。
              </div>
            </div>
          ) : null}
          <div className="migration-option-note">切换前三项会重新预检并生成新令牌；切换同意项不需要重新预检。模板默认导入为未激活项，不自动切换当前模板。</div>
        </div>

        <div className="settings-actions-row migration-actions">
          <Button
            variant="secondary"
            size="sm"
            icon="folderOpen"
            busy={migrationBusy === 'pick' || migrationBusy === 'preview'}
            disabled={migrationBusyAny}
            onClick={() => void pickMigrationFolder()}
            data-testid="migration-pick"
          >
            {migrationChooseLabel}
          </Button>
          {migrationRetryable && migrationGrant && !migrationPreview && !migrationDone ? (
            <Button
              variant="secondary"
              size="sm"
              icon="refresh"
              busy={migrationBusy === 'preview'}
              disabled={migrationBusyAny}
              onClick={() => void retryMigrationPreview()}
              data-testid="migration-retry-preview"
            >
              重试预检
            </Button>
          ) : null}
        </div>
        {migrationError ? (
          <div className="inline-error" role="alert" data-testid="migration-error">
            <Icon name="warning" size={14} />
            <span>{migrationError}</span>
          </div>
        ) : null}
        {migrationPreview ? (
          <div className="migration-panel" data-testid="migration-preview">
            <div className="migration-summary" data-testid="migration-preview-summary">
              {migrationSummary(migrationPreview)}
            </div>
            <MigrationLibraryView library={migrationPreview.library} phase="preview" />
            {conflictsBlock(migrationPreview)}
            {migrationPreview.created.length === 0 && migrationLibraryWork ? (
              <div className="migration-hint">本次没有新增会议；确认后只导入库级数据。</div>
            ) : null}
            {!migrationPreviewCanConfirm ? (
              <div className="migration-hint">没有可导入的新会议或库级数据；请重新选择导出文件夹，或先在 Mac 端处理冲突。</div>
            ) : null}
            {migrationVoiceConsentMissing ? (
              <div className="migration-hint" data-testid="migration-consent-hint">
                导入声纹前请先勾选并确认同意；同意后可直接确认，无需重新预检。
              </div>
            ) : null}
            <div className="settings-actions-row">
              <Button
                variant="primary"
                size="sm"
                icon="importFile"
                busy={migrationBusy === 'import'}
                disabled={migrationBusyAny || !migrationPreviewCanConfirm || migrationVoiceConsentMissing}
                onClick={() => void confirmMigration()}
                data-testid="migration-confirm"
              >
                {migrationBusy === 'import' ? '正在导入…' : migrationConfirmLabel}
              </Button>
            </div>
          </div>
        ) : null}
        {migrationDone ? (
          <div className="migration-panel" data-testid="migration-done">
            <div className="migration-summary is-done" data-testid="migration-done-summary">
              <Icon name="checkCircle" size={15} />
              <span>
                导入完成：新增 {migrationDone.created.length} 场 · 跳过 {migrationDone.skipped.length} 场 · 冲突 {migrationDone.conflicts.length} 项
              </span>
            </div>
            <MigrationLibraryView library={migrationDone.library} phase="done" />
            {conflictsBlock(migrationDone)}
            {migrationDone.created.length > 0 ? (
              <div className="migration-created" data-testid="migration-created">
                <div className="migration-hint">已刷新录音库；会议不会自动打开，可点击打开：</div>
                {migrationDone.created.map((id, index) => {
                  const title = meetingTitleById.get(id);
                  return (
                    <div key={id} className="migration-created-row" data-testid="migration-created-row" data-meeting-id={id}>
                      <span className="migration-created-name" title={title ?? id}>
                        {title ?? `已导入会议 ${index + 1}`}
                      </span>
                      <button
                        type="button"
                        className="link-btn"
                        data-testid={`migration-open-${id}`}
                        onClick={() => void openImportedMeeting(id)}
                      >
                        打开会议 →
                      </button>
                    </div>
                  );
                })}
              </div>
            ) : (
              <div className="migration-hint" data-testid="migration-done-no-meetings">
                {migrationLibraryHasCreated(migrationDone.library)
                  ? '本次没有新增会议；库级数据已导入，可在资料库中查看。'
                  : '本次没有新增会议或库级数据。'}
              </div>
            )}
          </div>
        ) : null}
      </section>
      ) : null}
<section className="settings-card">
        <h2 className="settings-card-title">连接外部 AI</h2>
        <div className="settings-row-desc settings-indent settings-top-desc">
          把声迹的录音资料接到你自己的 AI 客户端或自动化里。MCP 配置只包含本机可执行文件路径与模式，不包含 API Key。
        </div>
        <div className="mcp-row">
          <div className="mcp-row-main">
            <div className="mcp-row-title">
              <Icon name="eye" size={16} />
              只读 MCP 配置
            </div>
            <div className="settings-row-desc">外部 AI 只能读取会议、逐字稿和纪要，不能修改。</div>
          </div>
          <Button variant="secondary" size="sm" icon="copy" busy={busy === 'readonly'} disabled={busy !== null} onClick={() => void copyMcp('readonly')} data-testid="mcp-copy-readonly">
            复制配置
          </Button>
        </div>
        <div className="settings-sep" />
        <div className="mcp-row">
          <div className="mcp-row-main">
            <div className="mcp-row-title">
              <Icon name="pencil" size={16} />
              读写 MCP 配置
            </div>
            <div className="settings-row-desc">外部 AI 可以读取资料，并写回确认后的术语和纪要修改。请只交给你信任的客户端。</div>
          </div>
          <Button variant="secondary" size="sm" icon="copy" busy={busy === 'write'} disabled={busy !== null} onClick={() => void copyMcp('write')} data-testid="mcp-copy-write">
            复制配置
          </Button>
        </div>
      </section>

      <section className="settings-card" data-testid="diagnostics-card">
        <h2 className="settings-card-title">故障诊断</h2>
        <div className="settings-row-desc settings-indent settings-top-desc">
          导出诊断包用于排查问题。诊断包只包含版本、错误码、阶段和匿名计数；不包含录音、截图、逐字稿、路径、姓名或密钥。
        </div>
        <div className="settings-actions-row">
          <Button
            variant="secondary"
            size="sm"
            icon="download"
            busy={diagBusy}
            disabled={diagBusy}
            onClick={() => void exportDiagnostics()}
            data-testid="diagnostics-export"
          >
            {diagBusy ? '正在导出…' : '导出诊断包…'}
          </Button>
        </div>
        {diagError ? (
          <div className="inline-error" role="alert" data-testid="diagnostics-error">
            <Icon name="warning" size={14} />
            <span>{diagError}</span>
          </div>
        ) : null}
        {diagNotice ? (
          <div className="migration-notice" role="status" data-testid="diagnostics-notice">
            <Icon name="checkCircle" size={14} />
            <span>{diagNotice}</span>
          </div>
        ) : null}
      </section>
    </div>
  );
}
/* ============================== 权限 ============================== */

function PermissionsTab(): JSX.Element {
  const preflight = useAppStore((s) => s.preflight);
  const refreshPreflight = useAppStore((s) => s.refreshPreflight);
  const showToast = useAppStore((s) => s.showToast);
  const [mic, setMic] = useState<Check | null>(preflight?.microphone ?? null);
  const [screenshot, setScreenshot] = useState<Check | null>(preflight?.screenshot ?? null);
  const [meetingAudio, setMeetingAudio] = useState<Check | null>(preflight?.meetingAudio ?? null);
  const [checking, setChecking] = useState(false);
  const [testingShot, setTestingShot] = useState(false);
  const [openingMic, setOpeningMic] = useState(false);
  const [openingSound, setOpeningSound] = useState(false);

  useEffect(() => {
    if (!preflight) return;
    setMic(preflight.microphone);
    setScreenshot(preflight.screenshot);
    setMeetingAudio(preflight.meetingAudio);
  }, [preflight]);

  const checkAll = async () => {
    if (checking) return;
    setChecking(true);
    const [m, s, a] = await Promise.all([
      invokePort('settings.permissions', { capability: 'microphone', action: 'check' }),
      invokePort('settings.permissions', { capability: 'screenshot', action: 'check' }),
      invokePort('settings.permissions', { capability: 'meetingAudio', action: 'check' }),
    ]);
    setChecking(false);
    if (m.ok) setMic(m.data);
    if (s.ok) setScreenshot(s.data);
    if (a.ok) setMeetingAudio(a.data);
    const failed = [m, s, a].find((r) => !r.ok);
    if (failed && !failed.ok) showToast(failed.error.message, 'error');
    void refreshPreflight();
  };

  const openMicSettings = async () => {
    if (openingMic) return;
    setOpeningMic(true);
    const res = await invokePort('settings.permissions', { capability: 'microphone', action: 'open' });
    setOpeningMic(false);
    if (!res.ok) {
      showToast(res.error.message, 'error');
      return;
    }
    setMic(res.data);
    showToast('已打开 Windows 麦克风设置', 'info');
    void refreshPreflight();
  };

  const testScreenshot = async () => {
    if (testingShot) return;
    setTestingShot(true);
    const res = await invokePort('settings.permissions', { capability: 'screenshot', action: 'test' });
    setTestingShot(false);
    if (!res.ok) {
      showToast(res.error.message, 'error');
      return;
    }
    setScreenshot(res.data);
    showToast(res.data.state === 'ready' ? '整屏截图可用，测试图未保存。' : res.data.message || '整屏截图不可用。', res.data.state === 'ready' ? 'success' : 'error');
    void refreshPreflight();
  };

  const openSoundSettings = async () => {
    if (openingSound) return;
    setOpeningSound(true);
    const res = await invokePort('settings.permissions', { capability: 'meetingAudio', action: 'open' });
    setOpeningSound(false);
    if (!res.ok) {
      showToast(res.error.message, 'error');
      return;
    }
    setMeetingAudio(res.data);
    showToast('已打开 Windows 声音设置', 'info');
    void refreshPreflight();
  };

  const stateChip = (capability: 'microphone' | 'screenshot' | 'meetingAudio', check: Check | null): JSX.Element => {
    const word = permissionStateWord(check, { screenshot: capability === 'screenshot' });
    const cls = word === '可用' ? 'is-ok' : word === '未确认' ? 'is-wait' : 'is-bad';
    return <span className={cx('permission-chip', cls)}>{word}</span>;
  };

  return (
    <div className="settings-panel-inner" data-testid="settings-permissions">
      <section className="settings-card">
        <div className="permissions-head">
          <h2 className="settings-card-title">权限与设备</h2>
          <Button variant="secondary" size="sm" icon="refresh" busy={checking} onClick={() => void checkAll()} data-testid="permissions-recheck">
            重新检查
          </Button>
        </div>
        <div className="settings-row-desc settings-indent settings-top-desc">
          Windows 不会在安装时统一询问所有权限。第一次录音时系统会请求麦克风；截图使用系统的屏幕捕获能力；会议声音通过系统声音回环获取。
        </div>

        <div className="permission-row" data-testid="permission-mic">
          <div className="permission-main">
            <div className="permission-headline">
              <span className="permission-icon">
                <Icon name="mic" size={18} />
              </span>
              <span className="permission-name">麦克风</span>
              {stateChip('microphone', mic)}
            </div>
            <div className="settings-row-desc">{permissionTabDescription('microphone', mic)}</div>
            <div className="permission-actions">
              <Button variant="secondary" size="sm" icon="key" busy={openingMic} onClick={() => void openMicSettings()} data-testid="permission-mic-open">
                授权麦克风
              </Button>
              <button type="button" className="link-btn" onClick={() => void openMicSettings()} data-testid="permission-mic-windows">
                打开 Windows 设置 · 麦克风
              </button>
            </div>
          </div>
        </div>

        <div className="settings-sep" />
        <div className="permission-row" data-testid="permission-screenshot">
          <div className="permission-main">
            <div className="permission-headline">
              <span className="permission-icon">
                <Icon name="camera" size={18} />
              </span>
              <span className="permission-name">屏幕录制（截图）</span>
              {stateChip('screenshot', screenshot)}
            </div>
            <div className="settings-row-desc">{permissionTabDescription('screenshot', screenshot)}</div>
            <div className="permission-actions">
              <Button variant="secondary" size="sm" icon="camera" busy={testingShot} onClick={() => void testScreenshot()} data-testid="permission-screenshot-test">
                测试整屏截图
              </Button>
              <span className="permission-note">测试只验证能否截屏，不会保存测试图片。</span>
            </div>
          </div>
        </div>

        <div className="settings-sep" />
        <div className="permission-row" data-testid="permission-audio">
          <div className="permission-main">
            <div className="permission-headline">
              <span className="permission-icon">
                <Icon name="volume" size={18} />
              </span>
              <span className="permission-name">系统录音（会议声音）</span>
              {stateChip('meetingAudio', meetingAudio)}
            </div>
            <div className="settings-row-desc">{permissionTabDescription('meetingAudio', meetingAudio)}</div>
            <div className="permission-actions">
              <Button variant="secondary" size="sm" icon="volume" busy={openingSound} onClick={() => void openSoundSettings()} data-testid="permission-audio-open">
                打开声音设置
              </Button>
              <button type="button" className="link-btn" onClick={() => void checkAll()} data-testid="permission-audio-recheck">
                重新检测
              </button>
            </div>
          </div>
        </div>
      </section>

      <section className="settings-card">
        <h2 className="settings-card-title">说明</h2>
        <ul className="settings-bullets">
          <li>麦克风：首次录音时请求权限；如果之前拒绝过，需要到 Windows「隐私和安全性 → 麦克风」中允许声迹使用。</li>
          <li>截图：使用系统屏幕捕获，不需要单独授权；截图会随录音一起保存到本场会议。测试模式不保存图片。</li>
          <li>会议声音：检测到飞书会议进程时自动接入；未检测到会议时仍可先录现场声音，入会后可自动重连。</li>
        </ul>
      </section>
    </div>
  );
}

/* ============================== 设置窗壳 ============================== */

export function Settings(): JSX.Element {
  const preferences = useAppStore((s) => s.preferences);
  const externalTab = useAppStore((s) => s.externalTab);
  const [tab, setTab] = useState<SettingsTab>(initialTab);
  const [visited, setVisited] = useState<Set<SettingsTab>>(() => new Set([initialTab()]));
  const skillRef = useRef<SkillTabHandle>(null);

  useEffect(() => {
    setTab(initialTab());
  }, []);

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

  const changeTab = async (next: SettingsTab) => {
    if (next === tab) return;
    if (tab === 'skill' && skillRef.current) {
      const ok = await skillRef.current.confirmLeave();
      if (!ok) return;
    }
    setTab(next);
    setVisited((prev) => {
      if (prev.has(next)) return prev;
      const copy = new Set(prev);
      copy.add(next);
      return copy;
    });
  };

  const panel = (id: SettingsTab, node: JSX.Element): JSX.Element => (
    <div key={id} className="settings-panel" hidden={tab !== id} aria-hidden={tab !== id}>
      {node}
    </div>
  );

  return (
    <div className="settings-root" data-testid="settings-window">
      <div className="settings-tabs" role="tablist" aria-label="设置">
        {TABS.map((item) => (
          <button
            key={item.id}
            type="button"
            role="tab"
            aria-selected={tab === item.id}
            className={cx('settings-tab', tab === item.id && 'is-active')}
            data-testid={`settings-tab-${item.id}`}
            onClick={() => void changeTab(item.id)}
          >
            <Icon name={item.icon} size={20} />
            <span>{item.label}</span>
          </button>
        ))}
      </div>
      <div className="settings-content" data-testid={`settings-panel-${tab}`}>
        {preferences ? (
          <>
            {panel('general', <GeneralTab />)}
            {visited.has('transcription') || tab === 'transcription' ? panel('transcription', <TranscriptionTab />) : null}
            {visited.has('skill') || tab === 'skill' ? panel('skill', <SkillTab ref={skillRef} active={tab === 'skill'} />) : null}
            {visited.has('archive') || tab === 'archive' ? panel('archive', <ArchiveTab />) : null}
            {visited.has('permissions') || tab === 'permissions' ? panel('permissions', <PermissionsTab />) : null}
          </>
        ) : (
          <div className="settings-loading">
            <Spinner size={22} />
            <span>正在读取设置…</span>
          </div>
        )}
      </div>
    </div>
  );
}

export default Settings;
