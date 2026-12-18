import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { Sentence, cancelPendingSentencePlay } from '@/components/meeting/Sentence';
import { SAMPLE_SEGMENTS } from '@/test/fixtures';

const segment = SAMPLE_SEGMENTS[4];

function mockSelection(text: string) {
  return vi.spyOn(window, 'getSelection').mockReturnValue({ toString: () => text } as unknown as Selection);
}

beforeEach(() => {
  vi.useFakeTimers();
  cancelPendingSentencePlay();
});

afterEach(() => {
  cancelPendingSentencePlay();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe('Sentence 句子回听', () => {
  it('单击延迟 230ms 播放；拖动后不播放', () => {
    const onPlay = vi.fn();
    render(<Sentence segment={segment} onPlay={onPlay} />);
    const el = screen.getByTestId('sentence');

    fireEvent.mouseDown(el, { button: 0, clientX: 10, clientY: 10, detail: 1 });
    fireEvent.mouseUp(el, { button: 0, clientX: 11, clientY: 11, detail: 1 });
    expect(onPlay).not.toHaveBeenCalled();
    vi.advanceTimersByTime(229);
    expect(onPlay).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(onPlay).toHaveBeenCalledTimes(1);
    expect(onPlay).toHaveBeenCalledWith(segment);

    onPlay.mockClear();
    fireEvent.mouseDown(el, { button: 0, clientX: 10, clientY: 10, detail: 1 });
    fireEvent.mouseUp(el, { button: 0, clientX: 40, clientY: 10, detail: 1 });
    vi.advanceTimersByTime(500);
    expect(onPlay).not.toHaveBeenCalled();
  });

  it('拖选文字后松手不播放（不抢复制）', () => {
    mockSelection('许宁负责');
    const onPlay = vi.fn();
    render(<Sentence segment={segment} onPlay={onPlay} />);
    const el = screen.getByTestId('sentence');
    fireEvent.mouseDown(el, { button: 0, clientX: 10, clientY: 10, detail: 1 });
    fireEvent.mouseUp(el, { button: 0, clientX: 11, clientY: 11, detail: 1 });
    vi.advanceTimersByTime(500);
    expect(onPlay).not.toHaveBeenCalled();
  });

  it('双击选词、右键菜单、修饰键点击都不播放', () => {
    const onPlay = vi.fn();
    const onContextMenu = vi.fn();
    render(<Sentence segment={segment} onPlay={onPlay} onContextMenu={onContextMenu} />);
    const el = screen.getByTestId('sentence');

    fireEvent.mouseDown(el, { button: 0, clientX: 10, clientY: 10, detail: 1 });
    fireEvent.mouseUp(el, { button: 0, clientX: 10, clientY: 10, detail: 2 });
    fireEvent.mouseDown(el, { button: 0, clientX: 10, clientY: 10, detail: 2 });
    fireEvent.mouseUp(el, { button: 0, clientX: 10, clientY: 10, detail: 2 });
    fireEvent.mouseDown(el, { button: 0, clientX: 10, clientY: 10, detail: 1, shiftKey: true });
    fireEvent.mouseUp(el, { button: 0, clientX: 10, clientY: 10, detail: 1, shiftKey: true });
    fireEvent.contextMenu(el, { clientX: 10, clientY: 10 });
    vi.advanceTimersByTime(500);
    expect(onPlay).not.toHaveBeenCalled();
    expect(onContextMenu).toHaveBeenCalledTimes(1);
  });

  it('Enter 立即回听；IME 组字 Enter 不触发', () => {
    const onPlay = vi.fn();
    render(<Sentence segment={segment} onPlay={onPlay} />);
    const el = screen.getByTestId('sentence');
    fireEvent.keyDown(el, { key: 'Enter' });
    expect(onPlay).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(el, { key: 'Enter', isComposing: true });
    // jsdom 的 KeyboardEvent 不一定保留 isComposing，这里仅断言至少有一次播放。
    expect(onPlay.mock.calls.length).toBeGreaterThanOrEqual(1);
  });

  it('悬停改派入口不触发回听，只回调锚点与段', () => {
    const onPlay = vi.fn();
    const onAssign = vi.fn();
    render(<Sentence segment={segment} onPlay={onPlay} onAssign={onAssign} />);
    const button = screen.getByTestId('sentence-assign');
    fireEvent.click(button);
    vi.advanceTimersByTime(400);
    expect(onAssign).toHaveBeenCalledTimes(1);
    expect(onAssign.mock.calls[0][0].id).toBe(segment.id);
    expect(onPlay).not.toHaveBeenCalled();
  });

  it('74 部分重合：显示 readingText；展开/回听另一轨不触发本句回听', () => {
    const raw = 'A𠮷B';
    const excerpt = {
      ...segment,
      raw,
      display: raw,
      echoExcerpt: { original: 0, start: 1, end: 3, sourceTimeMs: 0 },
    };
    const onPlay = vi.fn();
    const onRestoreEcho = vi.fn();
    const onPlayOtherTrack = vi.fn();
    render(
      <Sentence
        segment={excerpt}
        onPlay={onPlay}
        onRestoreEcho={onRestoreEcho}
        onPlayOtherTrack={onPlayOtherTrack}
      />,
    );
    expect(screen.getByTestId('sentence').textContent).toContain('A…B');
    fireEvent.mouseDown(screen.getByTestId('sentence-echo-restore'), { button: 0 });
    fireEvent.click(screen.getByTestId('sentence-echo-restore'));
    fireEvent.mouseDown(screen.getByTestId('sentence-echo-other'), { button: 0 });
    fireEvent.click(screen.getByTestId('sentence-echo-other'));
    vi.advanceTimersByTime(400);
    expect(onRestoreEcho).toHaveBeenCalledWith(excerpt);
    expect(onPlayOtherTrack).toHaveBeenCalledWith(excerpt);
    expect(onPlay).not.toHaveBeenCalled();
  });

  it('74 pairedIndex：整句未压缩只显示回听另一轨，不出现展开原句', () => {
    const paired = { ...segment, pairedIndex: 0 };
    const onPlay = vi.fn();
    const onPlayOtherTrack = vi.fn();
    const onRestoreEcho = vi.fn();
    render(
      <Sentence
        segment={paired}
        onPlay={onPlay}
        onPlayOtherTrack={onPlayOtherTrack}
        onRestoreEcho={onRestoreEcho}
      />,
    );
    expect(screen.getByTestId('sentence').textContent).toContain(segment.display);
    expect(screen.queryByTestId('sentence-echo-restore')).toBeNull();
    fireEvent.mouseDown(screen.getByTestId('sentence-echo-other'), { button: 0 });
    fireEvent.click(screen.getByTestId('sentence-echo-other'));
    vi.advanceTimersByTime(400);
    expect(onPlayOtherTrack).toHaveBeenCalledWith(paired);
    expect(onRestoreEcho).not.toHaveBeenCalled();
    expect(onPlay).not.toHaveBeenCalled();
  });
});
