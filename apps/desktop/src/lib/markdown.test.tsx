import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import type { Citation } from '@/api/contracts';
import { MarkdownBlocks } from '@/lib/markdown';

const citation: Citation = {
  meetingId: 'm1',
  versionId: 'd1',
  targetId: 'seg-7',
  kind: 'T',
  ordinal: 7,
  timeMs: 18000,
  track: 'meeting',
  quote: '好，外壳就定暖白色',
  status: 'valid',
};

describe('MarkdownBlocks 纯文本引用', () => {
  it('把引擎/Mac 纪要的 [mm:ss Tn] 转成可点击证据并解析长会 hh:mm:ss', () => {
    const onJump = vi.fn();
    const onJumpError = vi.fn();
    render(
      <MarkdownBlocks
        markdown={'- 已确认结论 [00:18 T7]\n- 历史引用 [01:02:03 T9]'}
        citations={[citation]}
        onJump={onJump}
        onJumpError={onJumpError}
        testId="body"
      />,
    );
    const links = screen.getAllByTestId('evidence-link');
    expect(links).toHaveLength(2);
    expect(links[0].textContent).toBe('[00:18 T7]');
    expect(links[0].className).not.toContain('is-stale');
    fireEvent.click(links[0]);
    expect(onJump).toHaveBeenCalledWith(citation);
    expect(onJumpError).not.toHaveBeenCalled();

    expect(links[1].textContent).toBe('[01:02:03 T9]');
    expect(links[1].className).toContain('is-stale');
    fireEvent.click(links[1]);
    expect(onJump).toHaveBeenCalledTimes(1);
    expect(onJumpError).toHaveBeenCalledWith('引用需复核：这条引用在当前纪要中找不到对应依据。');
  });

  it('缺少引用清单时保留纯文本引用但标为需复核，不静默丢失', () => {
    const onJumpError = vi.fn();
    render(<MarkdownBlocks markdown={'- 结论 [00:18 T7]'} citations={[]} onJumpError={onJumpError} testId="body" />);
    const link = screen.getByTestId('evidence-link');
    expect(link.className).toContain('is-stale');
    fireEvent.click(link);
    expect(onJumpError).toHaveBeenCalledWith('引用需复核：这条引用在当前纪要中找不到对应依据。');
  });

  it('已有 meetingtime 链接仍按原逻辑渲染，不被纯文本规则重复处理', () => {
    const onJump = vi.fn();
    render(
      <MarkdownBlocks
        markdown={'[00:18 T7](meetingtime:18/T7)'}
        citations={[citation]}
        onJump={onJump}
        testId="body"
      />,
    );
    const links = screen.getAllByTestId('evidence-link');
    expect(links).toHaveLength(1);
    expect(links[0].textContent).toBe('00:18 T7');
    fireEvent.click(links[0]);
    expect(onJump).toHaveBeenCalledWith(citation);
  });
});
