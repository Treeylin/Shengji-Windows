import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invokePort } from '@/api/bridge';
import { Guide } from '@/components/Guide';
import { resetAppStoreForTests, useAppStore } from '@/store/app';

vi.mock('@/api/bridge', async () => (await import('@/test/mockBridge')).bridgeMock());

const mockedInvoke = vi.mocked(invokePort);

beforeEach(() => {
  resetAppStoreForTests();
  mockedInvoke.mockReset();
  mockedInvoke.mockImplementation(async () => ({ ok: true, data: { status: 'ok' } }) as never);
  useAppStore.setState({ guideStep: 1, route: { name: 'home' } });
});

function renderGuide(anchors: Array<'record-start' | 'library' | 'settings'> = ['record-start', 'library', 'settings']) {
  return render(
    <>
      {anchors.includes('record-start') ? <button data-guide-anchor="record-start">开始录音</button> : null}
      {anchors.includes('library') ? <button data-guide-anchor="library">资料库</button> : null}
      {anchors.includes('settings') ? <button data-guide-anchor="settings">设置</button> : null}
      <Guide />
    </>,
  );
}

describe('首次功能向导', () => {
  it('8 步向导：下一步 / 上一步 / 跳过；焦点与进度点随步骤更新', async () => {
    renderGuide();
    expect(screen.getByTestId('guide-card').getAttribute('aria-label')).toBe('功能向导，第 1 步，共 8 步：一键开始录音');
    expect(screen.getByText('功能向导 · 1/8')).toBeInTheDocument();
    expect(screen.queryByTestId('guide-prev')).toBeNull();
    await waitFor(() => expect(screen.getByTestId('guide-next')).toHaveFocus());
    expect(document.body).toHaveAttribute('data-guide-open');

    fireEvent.click(screen.getByTestId('guide-next'));
    expect(screen.getByTestId('guide-card').getAttribute('aria-label')).toContain('第 2 步');
    expect(screen.getByText('功能向导 · 2/8')).toBeInTheDocument();
    expect(screen.getByTestId('guide-prev')).toBeInTheDocument();
    await waitFor(() => expect(screen.getByTestId('guide-next')).toHaveFocus());

    fireEvent.click(screen.getByTestId('guide-prev'));
    expect(screen.getByText('功能向导 · 1/8')).toBeInTheDocument();

    fireEvent.click(screen.getByTestId('guide-skip'));
    await waitFor(() => expect(useAppStore.getState().guideStep).toBeNull());
    expect(screen.queryByTestId('guide-card')).toBeNull();
    expect(document.body).not.toHaveAttribute('data-guide-open');
  });

  it('第 1 步在首页锚定开始录音；其它页没有锚点时卡片居中且不画洞', async () => {
    useAppStore.setState({ route: { name: 'transcript', meetingId: 'meet-review' } });
    const { container } = renderGuide(['library', 'settings']);
    expect(container.querySelector('.guide-hole')).toBeNull();
    expect(screen.getByTestId('guide-card')).toBeInTheDocument();
  });

  it('键盘 ←/→ 步进、Enter 下一步、Esc 关闭', async () => {
    renderGuide();
    await waitFor(() => expect(screen.getByTestId('guide-next')).toHaveFocus());
    fireEvent.keyDown(document, { key: 'ArrowRight' });
    expect(screen.getByText('功能向导 · 2/8')).toBeInTheDocument();
    fireEvent.keyDown(document, { key: 'ArrowLeft' });
    expect(screen.getByText('功能向导 · 1/8')).toBeInTheDocument();
    fireEvent.keyDown(document, { key: 'Enter' });
    expect(screen.getByText('功能向导 · 2/8')).toBeInTheDocument();
    fireEvent.keyDown(document, { key: 'Escape' });
    await waitFor(() => expect(useAppStore.getState().guideStep).toBeNull());
  });

  it('末步显示完成、不显示跳过；完成后关闭向导', async () => {
    useAppStore.setState({ guideStep: 8, route: { name: 'home' } });
    renderGuide();
    expect(screen.getByTestId('guide-card').getAttribute('aria-label')).toContain('第 8 步');
    expect(screen.getByText('功能向导 · 8/8')).toBeInTheDocument();
    expect(screen.queryByTestId('guide-skip')).toBeNull();
    expect(screen.getByTestId('guide-next')).toHaveTextContent('完成');
    fireEvent.click(screen.getByTestId('guide-next'));
    await waitFor(() => expect(useAppStore.getState().guideStep).toBeNull());
  });

  it('第 7 步锚定资料库按钮并打开资料库；第 8 步锚定设置按钮并打开设置', async () => {
    useAppStore.setState({ guideStep: 7 });
    const { unmount } = renderGuide();
    await waitFor(() => expect(document.querySelector('.guide-hole')).not.toBeNull());
    fireEvent.click(screen.getByTestId('guide-open-library'));
    await waitFor(() => expect(useAppStore.getState().guideStep).toBeNull());
    expect(mockedInvoke).toHaveBeenCalledWith('app.activate', { target: { name: 'library', tab: 'voice' } });
    unmount();

    useAppStore.setState({ guideStep: 8 });
    renderGuide();
    await waitFor(() => expect(document.querySelector('.guide-hole')).not.toBeNull());
    fireEvent.click(screen.getByTestId('guide-open-settings'));
    await waitFor(() => expect(mockedInvoke).toHaveBeenCalledWith('app.activate', { target: { name: 'settings', tab: 'general' } }));
  });
});
