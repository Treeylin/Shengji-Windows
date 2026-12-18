import { useEffect, useRef } from 'react';

type Handler = () => void;

interface StackEntry {
  handler: Handler;
}

const stack: StackEntry[] = [];
let listening = false;

function onKeyDown(event: KeyboardEvent): void {
  if (event.key !== 'Escape') return;
  // 输入法组词中的 Esc 交给原生处理。
  if (event.isComposing || event.keyCode === 229) return;
  if (event.defaultPrevented) return;
  const top = stack[stack.length - 1];
  if (!top) return;
  event.preventDefault();
  event.stopPropagation();
  top.handler();
}

function ensureListener(): void {
  if (listening || typeof window === 'undefined') return;
  listening = true;
  window.addEventListener('keydown', onKeyDown, true);
}

/** 注册一个 Esc 处理函数；后注册者优先（模态/菜单/浮层）。返回注销函数。 */
export function pushEscape(handler: Handler): () => void {
  ensureListener();
  const entry: StackEntry = { handler };
  stack.push(entry);
  return () => {
    const index = stack.indexOf(entry);
    if (index >= 0) stack.splice(index, 1);
  };
}

export function useEscape(handler: Handler, active = true): void {
  const ref = useRef(handler);
  ref.current = handler;
  useEffect(() => {
    if (!active) return;
    return pushEscape(() => ref.current());
  }, [active]);
}

/** 仅用于测试重置。 */
export function resetEscapeStackForTests(): void {
  stack.length = 0;
}

export function hasOpenEscapeLayer(): boolean {
  return stack.length > 0;
}

export function isEditableTarget(target: EventTarget | null): boolean {
  if (!target || !(target instanceof Element)) return false;
  const el = target as HTMLElement;
  if (el.isContentEditable) return true;
  const tag = el.tagName;
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true;
  return Boolean(el.closest('[contenteditable="true"]'));
}

export function isTextEntryTarget(target: EventTarget | null): boolean {
  if (!target || !(target instanceof Element)) return false;
  const el = target as HTMLElement;
  if (el.isContentEditable) return true;
  const tag = el.tagName;
  return tag === 'TEXTAREA' || (tag === 'INPUT' && !['checkbox', 'radio', 'button', 'submit', 'range'].includes((el as HTMLInputElement).type));
}
