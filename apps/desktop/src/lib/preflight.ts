import type { Check } from '@/api/contracts';

export interface PreflightView {
  microphone: Check | null;
  meetingAudio: Check | null;
  screenshot: Check | null;
  hotkeyIssue: string | null;
  raw: Check[];
}

function findCheck(checks: Check[], ...keys: string[]): Check | null {
  for (const check of checks) {
    const kind = check.kind.toLowerCase();
    if (keys.some((key) => kind === key || kind.includes(key))) return check;
  }
  return null;
}

/** record.preflight / record.test 的 kind 归一。 */
export function pickPreflight(checks: Check[] | null | undefined): PreflightView {
  const raw = Array.isArray(checks) ? checks : [];
  const microphone = findCheck(raw, 'microphone', 'mic');
  const meetingAudio = findCheck(raw, 'meetingaudio', 'meeting', 'systemaudio', 'loopback');
  const screenshot = findCheck(raw, 'screenshot', 'screen', 'capture');
  const hotkey = findCheck(raw, 'hotkey', 'shortcut');
  const hotkeyIssue = hotkey && (hotkey.state === 'blocked' || hotkey.state === 'error') ? hotkey.message : null;
  return { microphone, meetingAudio, screenshot, hotkeyIssue, raw };
}

export function isAllReady(preflight: PreflightView): boolean {
  return (
    preflight.microphone?.state === 'ready' &&
    preflight.meetingAudio?.state === 'ready' &&
    preflight.screenshot?.state === 'ready'
  );
}

export function canStartRecording(preflight: PreflightView | null): { ok: boolean; reason?: string } {
  if (!preflight) return { ok: true };
  if (!preflight.microphone) return { ok: true };
  if (preflight.microphone.state === 'blocked' || preflight.microphone.state === 'error') {
    return { ok: false, reason: preflight.microphone.message || '麦克风不可用。' };
  }
  return { ok: true };
}

export type PermissionStateWord = '可用' | '未确认' | '受限' | '测试失败';

/** 权限四态：可用 / 未确认 / 受限 / 测试失败。 */
export function permissionStateWord(check: Check | null, options: { screenshot?: boolean } = {}): PermissionStateWord {
  if (!check) return '未确认';
  switch (check.state) {
    case 'ready':
      return '可用';
    case 'waiting':
      return '未确认';
    case 'blocked':
      return '受限';
    case 'error':
      return options.screenshot ? '测试失败' : '受限';
    default:
      return '未确认';
  }
}

/** 麦克风 / 飞书声音 / 截图权限在开录前检查与权限页的说明文案。 */
export function microphoneDescription(check: Check | null): string {
  if (!check) return '尚未检查麦克风。';
  switch (check.state) {
    case 'ready':
      return '内置麦克风可用，说一句话即可试收音。';
    case 'waiting':
      return '首次录音时 Windows 会请求麦克风权限。';
    case 'blocked':
      return '请在 Windows 设置中允许声迹使用麦克风。';
    case 'error':
      return '未找到可用的麦克风。';
    default:
      return check.message;
  }
}

export function meetingAudioDescription(check: Check | null): string {
  if (!check) return '当前无飞书音源，入会后会自动接入。';
  switch (check.state) {
    case 'ready':
      return '已找到飞书音源，录音时会自动接入。';
    case 'waiting':
      return '当前无飞书音源，入会后会自动接入。';
    case 'blocked':
      return '当前无飞书音源，入会后会自动接入。';
    case 'error':
      return check.message || '当前无飞书音源，入会后会自动接入。';
    default:
      return check.message;
  }
}

export function screenshotDescription(check: Check | null): string {
  if (!check) return '尚未测试整屏截图，可在设置 → 权限测试。';
  switch (check.state) {
    case 'ready':
      return 'Windows 无需单独授权，录音时可截取整块屏幕。';
    case 'waiting':
      return '尚未测试整屏截图，可在设置 → 权限测试。';
    case 'blocked':
    case 'error':
      return `截图不可用：${check.message || '原因不可用，请重试。'}`;
    default:
      return check.message;
  }
}

export function permissionTabDescription(capability: 'microphone' | 'screenshot' | 'meetingAudio', check: Check | null): string {
  if (capability === 'microphone') {
    if (!check) return '首次录音时 Windows 会请求麦克风权限。';
    if (check.state === 'ready') return '已允许';
    if (check.state === 'waiting') return '首次录音时 Windows 会请求麦克风权限。';
    if (check.state === 'blocked') return '已拒绝，请在 Windows 设置 > 隐私和安全性 > 麦克风中允许声迹使用。';
    return '未找到可用的麦克风。';
  }
  if (capability === 'screenshot') {
    if (!check) return '尚未测试整屏截图，可在下方测试。';
    if (check.state === 'ready') return '整屏截图可用';
    if (check.state === 'waiting') return '尚未测试整屏截图，可在下方测试。';
    return check.message || '整屏截图失败：原因不可用，请重试。';
  }
  if (!check) return '第一次录音时检测会议声音；未检测到会议进程时可先录现场。';
  if (check.state === 'ready') return '已检测到会议声音源；录音时会自动接入。';
  if (check.state === 'waiting') return '第一次录音时检测会议声音；未检测到会议进程时可先录现场。';
  if (check.state === 'blocked') return '未检测到会议声音源；请确认会议应用正在发声。';
  return check.message || '当前音频设备不可用，请检查输出设备。';
}
