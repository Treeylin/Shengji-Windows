import type { HotAction } from '@/api/contracts';

export interface ParsedCombo {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  win: boolean;
  key: string;
}

export const DEFAULT_HOTKEYS: Record<HotAction, string> = {
  record: 'Ctrl+Shift+E',
  capture: 'Ctrl+Shift+S',
  note: 'Ctrl+Shift+J',
  mark: 'Ctrl+Alt+M',
};

export const HOTKEY_LABELS: Record<HotAction, string> = {
  record: '开始 / 结束录音',
  capture: '截图',
  note: '记一笔',
  mark: '标记重点（录音中）',
};

const MOD_ALIASES: Record<string, 'ctrl' | 'alt' | 'shift' | 'win'> = {
  ctrl: 'ctrl',
  control: 'ctrl',
  ctl: 'ctrl',
  alt: 'alt',
  option: 'alt',
  opt: 'alt',
  shift: 'shift',
  win: 'win',
  meta: 'win',
  cmd: 'win',
  command: 'win',
};

export function parseCombo(combo: string): ParsedCombo | null {
  if (!combo || typeof combo !== 'string') return null;
  const parts = combo
    .split('+')
    .map((p) => p.trim())
    .filter(Boolean);
  if (parts.length < 2) return null;
  const key = parts[parts.length - 1];
  const mods = { ctrl: false, alt: false, shift: false, win: false };
  for (const part of parts.slice(0, -1)) {
    const mod = MOD_ALIASES[part.toLowerCase()];
    if (!mod) return null;
    mods[mod] = true;
  }
  if (!/^[A-Za-z0-9]$/.test(key)) return null;
  return { ...mods, key: key.toUpperCase() };
}

export function comboFromParsed(parsed: ParsedCombo): string {
  const parts: string[] = [];
  if (parsed.ctrl) parts.push('Ctrl');
  if (parsed.alt) parts.push('Alt');
  if (parsed.shift) parts.push('Shift');
  if (parsed.win) parts.push('Win');
  parts.push(parsed.key.toUpperCase());
  return parts.join('+');
}

export function normalizeCombo(combo: string): string | null {
  const parsed = parseCombo(combo);
  return parsed ? comboFromParsed(parsed) : null;
}

/** 录音快捷键至少需要 Ctrl、Alt 之一，再配一个字母或数字。 */
export function isValidRecordingCombo(combo: string): boolean {
  const parsed = parseCombo(combo);
  if (!parsed) return false;
  if (!parsed.ctrl && !parsed.alt) return false;
  if (parsed.win) return false;
  return /^[A-Z0-9]$/.test(parsed.key);
}

export interface ComboCaptureResult {
  combo?: string;
  valid: boolean;
  message?: string;
  modifierOnly?: boolean;
}

/** 录入新快捷键：先忽略纯修饰键；非法组合给出提示；合法返回规范化组合。 */
export function captureCombo(event: {
  key: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}): ComboCaptureResult {
  const key = event.key;
  if (['Control', 'Alt', 'Shift', 'Meta', 'OS', 'CapsLock', 'Dead', 'Process', 'Unidentified'].includes(key)) {
    return { valid: false, modifierOnly: true };
  }
  const isLetter = /^[a-zA-Z]$/.test(key);
  const isDigit = /^[0-9]$/.test(key);
  if (!isLetter && !isDigit) {
    return { valid: false, message: '请用修饰键加字母或数字。按 Esc 取消。' };
  }
  if (event.metaKey) {
    return { valid: false, message: '请用 Ctrl 或 Alt 加字母或数字。按 Esc 取消。' };
  }
  if (!event.ctrlKey && !event.altKey) {
    return { valid: false, message: '请用修饰键加字母或数字。按 Esc 取消。' };
  }
  const parts: string[] = [];
  if (event.ctrlKey) parts.push('Ctrl');
  if (event.altKey) parts.push('Alt');
  if (event.shiftKey) parts.push('Shift');
  parts.push(key.toUpperCase());
  return { valid: true, combo: parts.join('+') };
}

/** 键帽展示：Ctrl / Shift / E。 */
export function keyCaps(combo: string): string[] {
  const parsed = parseCombo(combo);
  if (!parsed) return combo ? [combo] : [];
  const caps: string[] = [];
  if (parsed.ctrl) caps.push('Ctrl');
  if (parsed.alt) caps.push('Alt');
  if (parsed.shift) caps.push('Shift');
  if (parsed.win) caps.push('Win');
  caps.push(parsed.key);
  return caps;
}

export function comboText(combo: string): string {
  return keyCaps(combo).join('+');
}

/** 与平台无关的展示：不出现 ⌘/⌥/⇧/⌃。 */
export function sanitizeComboText(combo: string): string {
  return combo.replace(/⌘|Command/g, 'Ctrl').replace(/⌥|Option/g, 'Alt').replace(/⇧|Shift/g, 'Shift').replace(/⌃|Control/g, 'Ctrl');
}

export function isMacKeyPressed(event: { metaKey: boolean; ctrlKey: boolean }): boolean {
  return event.metaKey && !event.ctrlKey;
}
