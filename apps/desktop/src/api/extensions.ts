// 前端与后端在 contracts.ts 之外约定的扩展字段/端口。
// 说明：
// - provider.save 支持可选 purpose（默认 summary）；purpose:'transcription' 用于云端转写
//   （config 固定为 preset:'qwen'、baseUrl 为工作空间地址、model 为 qwen-audio-3.1-asr-flash-filetrans）。
// - settings.read / app.bootstrap 的 Preferences 可额外返回 transcription / libraryDir / hotkeyIssue。
// - guide.dismiss、clipboard.copyText 是前端提出的补充端口，后端未实现时调用会失败，调用方按降级处理。
//   详见交付说明中的“需要后端配合的端口与语义假设”。
import type {
  Ack,
  Asset,
  Fault,
  Minutes,
  Ports,
  Preferences,
  Profile,
  Provider,
  Segment,
  Template,
} from './contracts';

export interface CloudTranscriptionConfig {
  preset: string;
  baseUrl: string;
  model: string;
  hasKey: boolean;
}

export type ExtendedPreferences = Preferences & {
  transcription?: CloudTranscriptionConfig;
  libraryDir?: string;
  hotkeyIssue?: string;
};

export interface ProviderSaveInput {
  config: Provider;
  keyAction: 'retain' | 'replace' | 'clear';
  secret?: string;
  consentId?: string;
  purpose?: 'summary' | 'transcription';
}

export interface SegmentReview {
  id: string;
  kind: 'term' | 'amount';
  original: string;
  candidates?: string[];
  context?: string;
}

export type SegmentExt = Segment & {
  /** 待确认项的明细（术语候选/金额原文）。后端未返回时仅按 needsReview 做保守展示。 */
  reviews?: SegmentReview[];
  /** 后端如提供轮次起始标记，优先于前端推断。 */
  startsTurn?: boolean;
};

export type MinutesExt = Minutes & {
  /** 后端尚未在 contracts.ts 中列出，但 DB 有 generated_at；缺失时界面省略生成时间。 */
  createdAt?: string;
  generatedAt?: string;
  staleReason?: string;
};

export type ProfileExt = Profile & {
  recordingCount?: number;
  isSelf?: boolean;
};

export type TemplateExt = Template;

export type AssetExt = Asset;

export type ExtensionPorts = {
  'provider.save': { input: ProviderSaveInput; output: Preferences };
  'guide.dismiss': { input: { shown: boolean }; output: Ack };
  'clipboard.copyText': { input: { text: string }; output: Ack };
};

export type AllPorts = Omit<Ports, 'provider.save'> & ExtensionPorts;

export type WindowKind = 'main' | 'hud' | 'preferences' | 'library' | 'lightbox' | 'shutter';

export interface FaultInput {
  code?: string;
  message?: string;
  retryable?: boolean;
  retained?: string[];
  action?: string;
  traceId?: string;
}

export function toFault(input: FaultInput | unknown, fallbackMessage = '操作未完成，请重试。'): Fault {
  const raw = (input ?? {}) as Record<string, unknown>;
  const message = typeof raw.message === 'string' && raw.message.trim() ? raw.message : fallbackMessage;
  return {
    code: typeof raw.code === 'string' ? raw.code : 'UNKNOWN',
    message,
    retryable: typeof raw.retryable === 'boolean' ? raw.retryable : false,
    retained: Array.isArray(raw.retained) ? raw.retained.filter((x): x is string => typeof x === 'string') : [],
    ...(typeof raw.action === 'string' ? { action: raw.action } : {}),
    traceId: typeof raw.traceId === 'string' ? raw.traceId : 'local',
  };
}
