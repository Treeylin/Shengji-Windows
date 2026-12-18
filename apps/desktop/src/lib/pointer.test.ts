import { describe, expect, it } from 'vitest';
import { contextMenuMode, isInteractiveTarget, pointerDistance, shouldPlayOnPointerUp, type PointerStart, type PointerUpInput } from '@/lib/pointer';

const start: PointerStart = { segId: 'seg-5', x: 100, y: 100, time: 1000, detail: 1 };

function input(overrides: Partial<PointerUpInput> = {}): PointerUpInput {
  return {
    start,
    segId: 'seg-5',
    x: 101,
    y: 101,
    button: 0,
    detail: 1,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
    selectionText: '',
    interactive: false,
    ...overrides,
  };
}

describe('句子点击 / 拖选判定', () => {
  it('单击同一句、位移 <4、无选区、无修饰键才播放', () => {
    expect(shouldPlayOnPointerUp(input())).toBe(true);
    expect(shouldPlayOnPointerUp(input({ x: 102, y: 102 }))).toBe(true);
    expect(shouldPlayOnPointerUp(input({ x: 103, y: 103 }))).toBe(false);
  });

  it('拖选（位移 ≥4 或选区非空）不播放', () => {
    expect(shouldPlayOnPointerUp(input({ x: 105, y: 100 }))).toBe(false);
    expect(shouldPlayOnPointerUp(input({ selectionText: '许宁负责' }))).toBe(false);
    expect(shouldPlayOnPointerUp(input({ selectionText: '   ' }))).toBe(true);
  });

  it('双击 / 右键 / 修饰键 / 交互元素 / 跨句 / 无起点不播放', () => {
    expect(shouldPlayOnPointerUp(input({ detail: 2 }))).toBe(false);
    expect(shouldPlayOnPointerUp(input({ start: { ...start, detail: 2 } }))).toBe(false);
    expect(shouldPlayOnPointerUp(input({ button: 2 }))).toBe(false);
    expect(shouldPlayOnPointerUp(input({ shiftKey: true }))).toBe(false);
    expect(shouldPlayOnPointerUp(input({ ctrlKey: true }))).toBe(false);
    expect(shouldPlayOnPointerUp(input({ altKey: true }))).toBe(false);
    expect(shouldPlayOnPointerUp(input({ metaKey: true }))).toBe(false);
    expect(shouldPlayOnPointerUp(input({ interactive: true }))).toBe(false);
    expect(shouldPlayOnPointerUp(input({ segId: 'seg-6' }))).toBe(false);
    expect(shouldPlayOnPointerUp(input({ start: null }))).toBe(false);
  });

  it('isInteractiveTarget 识别按钮、链接、输入框与菜单', () => {
    const button = document.createElement('button');
    const span = document.createElement('span');
    button.appendChild(span);
    document.body.appendChild(button);
    expect(isInteractiveTarget(span)).toBe(true);
    expect(isInteractiveTarget(document.body)).toBe(false);
    const inputEl = document.createElement('input');
    expect(isInteractiveTarget(inputEl)).toBe(true);
    button.remove();
  });

  it('右键菜单：有选区给出替换，否则句子菜单', () => {
    expect(contextMenuMode('许宁负责')).toBe('replace');
    expect(contextMenuMode('')).toBe('sentence');
    expect(contextMenuMode('  ')).toBe('sentence');
    expect(pointerDistance(start, 103, 104)).toBe(5);
    expect(pointerDistance(null, 0, 0)).toBe(Number.POSITIVE_INFINITY);
  });
});
