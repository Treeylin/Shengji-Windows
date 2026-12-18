import type { Segment, Speaker } from '@/api/contracts';
import { graphemeLength } from './format';
import { sortSegments } from './transcript';

export type RenameScope = 'all' | 'one';

export interface SpeakerTarget {
  kind: 'speaker' | 'unconfirmed';
  id: string | null;
  name: string;
  /** 0-based 展示顺序，1..9 对应数字键；待确认固定为 0。 */
  index: number;
}

/** “这段改给”目标：除当前说话人外的所有说话人，最后是待确认（当前为待确认时不显示）。 */
export function speakerTargets(speakers: Speaker[], currentSpeakerId: string | null): SpeakerTarget[] {
  const targets: SpeakerTarget[] = speakers
    .filter((s) => s.id !== currentSpeakerId)
    .map((s, index) => ({ kind: 'speaker' as const, id: s.id, name: s.name, index }));
  if (currentSpeakerId !== null) {
    targets.push({ kind: 'unconfirmed', id: null, name: '待确认', index: targets.length });
  }
  return targets;
}

/** 数字键 1–9 对应展示顺序，0 = 待确认。输入框聚焦或输入法组字时不生效。 */
export function digitTargetFor(
  key: string,
  targets: SpeakerTarget[],
  options: { inputFocused?: boolean; composing?: boolean } = {},
): SpeakerTarget | null {
  if (options.inputFocused || options.composing) return null;
  if (!/^[0-9]$/.test(key)) return null;
  if (key === '0') return targets.find((t) => t.kind === 'unconfirmed') ?? null;
  const n = Number(key);
  if (n < 1 || n > 9) return null;
  const target = targets[n - 1];
  return target && target.kind === 'speaker' ? target : null;
}

export function keycapForTarget(target: SpeakerTarget): string | null {
  if (target.kind === 'unconfirmed') return '0';
  return target.index < 9 ? String(target.index + 1) : null;
}

export function validateSpeakerName(name: string): string | null {
  const clean = name.trim();
  if (!clean) return '说话人名称不能为空。';
  if (/[\r\n]/.test(name)) return '说话人名称只能使用一行文字。';
  if (graphemeLength(clean) > 60) return '说话人名称最多 60 个字。';
  return null;
}

export function duplicateSpeaker(speakers: Speaker[], name: string, currentSpeakerId: string | null): Speaker | null {
  return speakers.find((s) => s.name === name && s.id !== currentSpeakerId) ?? null;
}

export type RenameAction =
  | { type: 'noop' }
  | { type: 'rename'; speakerId: string; name: string }
  | { type: 'merge'; from: string; to: string }
  | { type: 'assign'; segmentIds: string[]; speakerId: string }
  | { type: 'create'; name: string; segmentId: string };

export interface RenamePlanInput {
  cleanName: string;
  scope: RenameScope;
  current: Speaker | null;
  speakers: Speaker[];
  segmentId: string;
}

/**
 * 改名范围规则：
 * - 空白或未改：不动作；
 * - 只改这一段：重名则把这段改给已有说话人，否则新建再改派；不动该人其他段；
 * - 全部 N 段：重名默认合并到同名说话人；否则整体改名。
 */
export function planRename(input: RenamePlanInput): RenameAction {
  const clean = input.cleanName.trim();
  if (!clean) return { type: 'noop' };
  if (!input.current) return { type: 'noop' };
  if (clean === input.current.name) return { type: 'noop' };
  const duplicate = duplicateSpeaker(input.speakers, clean, input.current.id);
  if (input.scope === 'one') {
    if (duplicate) return { type: 'assign', segmentIds: [input.segmentId], speakerId: duplicate.id };
    return { type: 'create', name: clean, segmentId: input.segmentId };
  }
  if (duplicate) return { type: 'merge', from: input.current.id, to: duplicate.id };
  return { type: 'rename', speakerId: input.current.id, name: clean };
}

/** 当前段 + 后面连续同一说话人的段（“连同后面 N 段”）。 */
export function runSegmentIds(segments: Segment[], segmentId: string, includeRun: boolean): { ids: string[]; following: number } {
  const ordered = sortSegments(segments);
  const at = ordered.findIndex((s) => s.id === segmentId);
  if (at < 0) return { ids: [], following: 0 };
  const ids = [ordered[at].id];
  let following = 0;
  if (includeRun) {
    const baseSpeaker = ordered[at].speakerId;
    for (let i = at + 1; i < ordered.length; i += 1) {
      if (ordered[i].speakerId !== baseSpeaker) break;
      ids.push(ordered[i].id);
      following += 1;
    }
  }
  return { ids, following };
}

export function monogramFor(name: string, speakerId: string | null): string {
  if (!speakerId || name === '待确认') return '?';
  const m = /^说话人\s+(\d+)$/.exec(name);
  if (m) return m[1];
  return Array.from(name.trim())[0] ?? '?';
}

export function speakerColorIndex(speakers: Speaker[], speakerId: string | null): number {
  if (!speakerId) return -1;
  const index = speakers.findIndex((s) => s.id === speakerId);
  return index < 0 ? -1 : index % 8;
}

export const SPEAKER_PALETTE = ['#457DDB', '#DB7838', '#389E7A', '#9966D1', '#D14D73', '#2999B3', '#B38F29', '#757D96'];

export function speakerColor(speakers: Speaker[], speakerId: string | null): string {
  const index = speakerColorIndex(speakers, speakerId);
  return index < 0 ? '#8A8D93' : SPEAKER_PALETTE[index];
}
