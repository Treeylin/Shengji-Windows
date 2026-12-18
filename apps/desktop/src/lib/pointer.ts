/** 句子点击与拖选判定（纯函数，便于测试）。 */

export interface PointerStart {
  segId: string;
  x: number;
  y: number;
  time: number;
  detail: number;
}

export interface PointerUpInput {
  start: PointerStart | null;
  segId: string;
  x: number;
  y: number;
  button: number;
  detail: number;
  shiftKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  metaKey: boolean;
  selectionText: string;
  interactive: boolean;
  distanceThreshold?: number;
}

export function selectionText(): string {
  if (typeof window === 'undefined') return '';
  try {
    return window.getSelection()?.toString() ?? '';
  } catch {
    return '';
  }
}

export function isInteractiveTarget(target: EventTarget | null): boolean {
  if (!target || typeof Element === 'undefined' || !(target instanceof Element)) return false;
  return Boolean(target.closest('button, a, input, textarea, select, [contenteditable="true"], [role="menu"], [role="menuitem"]'));
}

/** 单击（无修饰键、未拖动、选区为空、位移 <4、同句、非双击、非交互元素）才播放。 */
export function shouldPlayOnPointerUp(input: PointerUpInput): boolean {
  const { start } = input;
  if (!start) return false;
  if (input.button !== 0) return false;
  if (input.detail >= 2) return false;
  if (input.interactive) return false;
  if (input.shiftKey || input.ctrlKey || input.altKey || input.metaKey) return false;
  if (start.detail >= 2) return false;
  if (input.segId !== start.segId) return false;
  if (input.selectionText.trim().length > 0) return false;
  const threshold = input.distanceThreshold ?? 4;
  const dx = input.x - start.x;
  const dy = input.y - start.y;
  return Math.hypot(dx, dy) < threshold;
}

/** 右键菜单：有选区时给出“查找与替换…”（预填）；否则给出回听/复制/改派。 */
export function contextMenuMode(selection: string): 'replace' | 'sentence' {
  return selection.trim().length > 0 ? 'replace' : 'sentence';
}

export function pointerDistance(start: PointerStart | null, x: number, y: number): number {
  if (!start) return Number.POSITIVE_INFINITY;
  return Math.hypot(x - start.x, y - start.y);
}
