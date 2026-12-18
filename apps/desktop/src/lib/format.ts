import type { Entry, Meeting, Mode, Model, Provider, Track } from '@/api/contracts';

export function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

export function clamp(n: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, n));
}

/** 播放/进度/句内时间：mm:ss；≥1 小时为 h:mm:ss。 */
export function formatClock(ms: number): string {
  const total = Math.max(0, Math.floor((Number.isFinite(ms) ? ms : 0) / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return h > 0 ? `${h}:${pad2(m)}:${pad2(s)}` : `${pad2(m)}:${pad2(s)}`;
}

/** 轮次头：HH:MM:SS。 */
export function formatTimestamp(ms: number): string {
  const total = Math.max(0, Math.floor((Number.isFinite(ms) ? ms : 0) / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return `${pad2(h)}:${pad2(m)}:${pad2(s)}`;
}

/** 时长：N 秒 / N 分钟 / N 小时 N 分。 */
export function formatDuration(ms: number): string {
  const totalMs = Math.max(0, Number.isFinite(ms) ? ms : 0);
  const totalSec = Math.round(totalMs / 1000);
  if (totalSec < 60) return `${totalSec} 秒`;
  const minutes = Math.floor(totalSec / 60);
  const seconds = totalSec % 60;
  if (minutes < 60) {
    return seconds === 0 ? `${minutes} 分钟` : `${minutes} 分 ${seconds} 秒`;
  }
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest === 0 ? `${hours} 小时` : `${hours} 小时 ${rest} 分`;
}

function toDate(iso: string | number | Date): Date {
  if (iso instanceof Date) return iso;
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? new Date() : d;
}

/** M月d日 HH:mm；可带年份。 */
export function formatDateTime(iso: string, options: { year?: boolean; seconds?: boolean } = {}): string {
  const d = toDate(iso);
  const base = `${options.year ? `${d.getFullYear()}年` : ''}${d.getMonth() + 1}月${d.getDate()}日 ${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
  return options.seconds ? `${base}:${pad2(d.getSeconds())}` : base;
}

export function formatTime(iso: string): string {
  const d = toDate(iso);
  return `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

function startOfDay(d: Date): Date {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate());
}

export interface DateGroup<T> {
  key: string;
  label: string;
  items: T[];
}

/** 今天 / 昨天 / 过去 7 天 / M 月 / YYYY 年 M 月。meetings 需已按时间倒序。 */
export function groupMeetings<T extends { startedAt: string }>(items: T[], now: Date = new Date()): DateGroup<T>[] {
  const today = startOfDay(now);
  const groups: DateGroup<T>[] = [];
  const index = new Map<string, DateGroup<T>>();
  for (const item of items) {
    const d = toDate(item.startedAt);
    const day = startOfDay(d);
    const diffDays = Math.round((today.getTime() - day.getTime()) / 86_400_000);
    let key: string;
    let label: string;
    if (diffDays === 0) {
      key = 'today';
      label = '今天';
    } else if (diffDays === 1) {
      key = 'yesterday';
      label = '昨天';
    } else if (diffDays > 1 && diffDays <= 7) {
      key = 'past7';
      label = '过去 7 天';
    } else {
      const month = d.getMonth() + 1;
      if (d.getFullYear() === now.getFullYear()) {
        key = `month-${d.getFullYear()}-${pad2(month)}`;
        label = `${month} 月`;
      } else {
        key = `month-${d.getFullYear()}-${pad2(month)}`;
        label = `${d.getFullYear()} 年 ${month} 月`;
      }
    }
    let group = index.get(key);
    if (!group) {
      group = { key, label, items: [] };
      index.set(key, group);
      groups.push(group);
    }
    group.items.push(item);
  }
  return groups;
}

/** 字节数（十进制）：1.11 GB / 1.55 GB。 */
export function formatBytes(bytes: number): string {
  const n = Math.max(0, Number.isFinite(bytes) ? bytes : 0);
  if (n < 1000) return `${Math.round(n)} B`;
  if (n < 1000_000) return `${(n / 1000).toFixed(n < 10_000 ? 1 : 0)} KB`;
  if (n < 1000_000_000) return `${(n / 1_000_000).toFixed(n < 10_000_000 ? 1 : 0)} MB`;
  return `${(n / 1_000_000_000).toFixed(2)} GB`;
}

export function formatPercent(fraction: number): string {
  return `${Math.round(clamp(fraction, 0, 1) * 100)}%`;
}

export function lastPathSegment(path: string): string {
  const parts = path.split(/[\\/]+/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : path;
}

export function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url.replace(/^https?:\/\//, '').split('/')[0] ?? url;
  }
}

export function meetingSourceLabel(source: Meeting['source']): string {
  switch (source) {
    case 'room':
      return '现场录音';
    case 'feishu':
      return '飞书会议';
    case 'imported':
      return '导入录音';
    case 'tencent':
      return '腾讯会议';
    default:
      return '现场录音';
  }
}

export function modeLabel(mode: Mode): string {
  switch (mode) {
    case 'manual':
      return '手动整理';
    case 'transcript':
      return '保存后自动转写';
    case 'transcriptAndSummary':
      return '保存后自动转写并生成纪要';
    default:
      return mode;
  }
}

export function modelLabel(model: Model): string {
  switch (model) {
    case 'senseVoice':
      return 'SenseVoice · 离线多语种';
    case 'fireRed':
      return 'FireRedASR2 · 普通话';
    case 'qwen':
      return 'Qwen 3.1 · 百炼云端';
    default:
      return model;
  }
}

export function trackLabel(track: Track): string {
  return track === 'meeting' ? '会议声音' : '内置麦克风';
}

export function presetLabel(preset: Provider['preset']): string {
  switch (preset) {
    case 'local':
      return '本机离线 · Qwen3-VL';
    case 'bailianFlash':
      return '阿里云百炼 · 千问 3.8 Flash';
    case 'bailianPlus':
      return '阿里云百炼 · 千问 3.7 Plus';
    case 'deepSeekFlash':
      return 'DeepSeek · Flash';
    case 'deepSeekPro':
      return 'DeepSeek · V4 Pro';
    case 'other':
      return '其他 · 自定义接口';
    default:
      return preset;
  }
}

export function summaryProviderLabel(provider: Provider | undefined | null): string {
  if (!provider) return '本机离线 · Qwen3-VL';
  if (provider.preset === 'other' && provider.model) return `其他 · ${provider.model}`;
  return presetLabel(provider.preset);
}

/** 云纪要外发目标域名（用于 consent.target 与“资料会发送到 {host}”）。 */
export function summaryTargetHost(provider: Provider | undefined | null): string {
  if (!provider || provider.preset === 'local') return '';
  if (provider.preset === 'deepSeekFlash' || provider.preset === 'deepSeekPro') return 'api.deepseek.com';
  if (provider.preset === 'bailianFlash' || provider.preset === 'bailianPlus') {
    return hostOf(provider.baseUrl) || 'dashscope.aliyuncs.com';
  }
  return hostOf(provider.baseUrl);
}

export function entryKindLabel(kind: Entry['kind']): string {
  switch (kind) {
    case 'screenshot':
      return '截图';
    case 'note':
      return '笔记';
    case 'highlight':
      return '重点';
    default:
      return kind;
  }
}

export function entryRefLabel(entry: Entry, entries: Entry[]): string {
  const sorted = [...entries].sort((a, b) => a.timeMs - b.timeMs || a.id.localeCompare(b.id));
  const idx = sorted.findIndex((e) => e.id === entry.id);
  const letter = entry.kind === 'screenshot' ? 'I' : entry.kind === 'note' ? 'N' : 'H';
  return `${letter}${idx + 1}`;
}

export function basenameNoExt(title: string): string {
  return title.replace(/[\\/:*?"<>|]+/g, '_').trim() || '未命名会议';
}

const segmenter: Intl.Segmenter | null =
  typeof Intl !== 'undefined' && typeof (Intl as unknown as { Segmenter?: typeof Intl.Segmenter }).Segmenter === 'function'
    ? new Intl.Segmenter('zh', { granularity: 'grapheme' })
    : null;

/** 按字素簇近似 Swift Character 计数。 */
export function graphemeLength(text: string): number {
  if (!text) return 0;
  if (segmenter) {
    try {
      let count = 0;
      for (const _ of segmenter.segment(text)) count += 1;
      return count;
    } catch {
      /* fallthrough */
    }
  }
  return Array.from(text).length;
}

export function firstGrapheme(text: string): string {
  if (!text) return '';
  if (segmenter) {
    try {
      for (const part of segmenter.segment(text)) return part.segment;
    } catch {
      /* ignore */
    }
  }
  return Array.from(text)[0] ?? '';
}

export function lastGrapheme(text: string): string {
  if (!text) return '';
  if (segmenter) {
    try {
      let last = '';
      for (const part of segmenter.segment(text)) last = part.segment;
      return last;
    } catch {
      /* ignore */
    }
  }
  const arr = Array.from(text);
  return arr[arr.length - 1] ?? '';
}

export function utf8Bytes(text: string): number {
  try {
    return new TextEncoder().encode(text).length;
  } catch {
    return text.length * 3;
  }
}

export function newId(): string {
  try {
    if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') return crypto.randomUUID();
  } catch {
    /* ignore */
  }
  return `id-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

export function timeRangeText(startMs: number, endMs: number): string {
  return `${formatClock(startMs)}–${formatClock(endMs)}`;
}

export function isTerminalStage(stage: string): boolean {
  return stage === 'complete' || stage === 'failed' || stage === 'cancelled';
}

export function isActiveStage(stage: string): boolean {
  return !isTerminalStage(stage);
}
