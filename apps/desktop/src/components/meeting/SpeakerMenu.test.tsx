import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { Doc } from '@/api/contracts';
import { invokePort } from '@/api/bridge';
import { SpeakerMenu } from '@/components/meeting/SpeakerMenu';
import { useAppStore } from '@/store/app';
import { resetAppStoreForTests } from '@/store/app';
import { SAMPLE_DOC, SAMPLE_SEGMENTS, SAMPLE_SPEAKERS } from '@/test/fixtures';

vi.mock('@/api/bridge', async () => (await import('@/test/mockBridge')).bridgeMock());

const mockedInvoke = vi.mocked(invokePort);
const originalActions = useAppStore.getState();
const anchor = { left: 300, top: 200, right: 320, bottom: 220, width: 20, height: 20, x: 300, y: 200, toJSON: () => ({}) } as DOMRect;

const doc: Doc = { ...SAMPLE_DOC, speakers: SAMPLE_SPEAKERS };

function mockDocResult() {
  mockedInvoke.mockImplementation(async (command) => {
    if (command === 'speaker.assign' || command === 'speaker.save' || command === 'speaker.merge') {
      return { ok: true, data: SAMPLE_DOC } as never;
    }
    if (command === 'voice.review' || command === 'voice.learn' || command === 'voice.bind') {
      return { ok: true, data: SAMPLE_DOC } as never;
    }
    if (command === 'consent.issue') {
      return { ok: true, data: 'consent-1' } as never;
    }
    if (command === 'speaker.reidentify') {
      return { ok: true, data: { id: 'job-1' } } as never;
    }
    return { ok: true, data: SAMPLE_DOC } as never;
  });
}

beforeEach(() => {
  resetAppStoreForTests();
  mockedInvoke.mockReset();
  mockDocResult();
  useAppStore.setState({
    applyDocResult: vi.fn(async () => undefined),
    refreshMeeting: vi.fn(),
    refreshVoice: vi.fn(async () => undefined),
    showToast: vi.fn(),
  });
});

afterEach(() => {
  useAppStore.setState({
    applyDocResult: originalActions.applyDocResult,
    refreshMeeting: originalActions.refreshMeeting,
    refreshVoice: originalActions.refreshVoice,
    showToast: originalActions.showToast,
  });
});

function renderMenu(segment = SAMPLE_SEGMENTS[2]) {
  const onClose = vi.fn();
  const onManage = vi.fn();
  render(
    <SpeakerMenu
      open
      anchor={anchor}
      segment={segment}
      doc={doc}
      segments={SAMPLE_SEGMENTS}
      profiles={[]}
      onClose={onClose}
      onManage={onManage}
    />,
  );
  return { onClose, onManage };
}

describe('SpeakerMenu 说话人浮层', () => {
  it('初始焦点在浮层容器；数字键直接改派给对应说话人', async () => {
    const { onClose } = renderMenu();
    const menu = screen.getByTestId('speaker-menu');
    await waitFor(() => expect(menu).toHaveFocus());
    // 当前是林晨：目标列表为 许宁(1) / 待确认(0)
    expect(screen.getByTestId('speaker-target-spk-xu')).toHaveTextContent('1');
    expect(screen.getByTestId('speaker-target-unconfirmed')).toHaveTextContent('0');
    expect(screen.queryByTestId('speaker-target-spk-lin')).toBeNull();

    fireEvent.keyDown(menu, { key: '1' });
    await waitFor(() => expect(mockedInvoke).toHaveBeenCalledWith('speaker.assign', { versionId: doc.id, segmentIds: ['seg-3'], speakerId: 'spk-xu' }, 1));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
  });

  it('“连同后面 N 段”选中后按 0 改派为待确认，范围包含连续同人段', async () => {
    renderMenu();
    const menu = screen.getByTestId('speaker-menu');
    await waitFor(() => expect(menu).toHaveFocus());
    expect(screen.getByTestId('speaker-include-run').closest('label')).toHaveTextContent('连同后面 2 段');
    fireEvent.click(screen.getByTestId('speaker-include-run'));
    fireEvent.keyDown(menu, { key: '0' });
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith(
        'speaker.assign',
        { versionId: doc.id, segmentIds: ['seg-3', 'seg-4', 'seg-5'], speakerId: null },
        1,
      ),
    );
  });

  it('改名输入聚焦时数字只输入、不触发改派；Esc 关闭浮层', async () => {
    const { onClose } = renderMenu();
    const menu = screen.getByTestId('speaker-menu');
    await waitFor(() => expect(menu).toHaveFocus());
    const input = screen.getByTestId('speaker-rename-input');
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: '林晨1' } });
    fireEvent.keyDown(input, { key: '1' });
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(mockedInvoke).not.toHaveBeenCalledWith('speaker.assign', expect.anything(), expect.anything());

    fireEvent.keyDown(input, { key: 'Escape' });
    await waitFor(() => expect(onClose).toHaveBeenCalled());
  });

  it('范围「全部 N 段」重名时默认合并并说明；点合并链接调用 speaker.merge', async () => {
    renderMenu();
    const menu = screen.getByTestId('speaker-menu');
    await waitFor(() => expect(menu).toHaveFocus());
    fireEvent.change(screen.getByTestId('speaker-rename-input'), { target: { value: '许宁' } });
    const merge = screen.getByTestId('speaker-merge-duplicate');
    expect(merge).toHaveTextContent('已有「许宁」，把 林晨 合并过去');
    expect(screen.getByTestId('speaker-scope-all')).toHaveAttribute('aria-pressed', 'true');
    fireEvent.click(merge);
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('speaker.merge', { versionId: doc.id, from: 'spk-lin', to: 'spk-xu', confirm: true }, 1),
    );
  });

  it('范围切到「只改这一段」后重名改为改派，不合并其他段；并显示范围提示', async () => {
    renderMenu();
    const menu = screen.getByTestId('speaker-menu');
    await waitFor(() => expect(menu).toHaveFocus());
    fireEvent.change(screen.getByTestId('speaker-rename-input'), { target: { value: '许宁' } });
    fireEvent.click(screen.getByTestId('speaker-scope-one'));
    expect(screen.queryByTestId('speaker-merge-duplicate')).toBeNull();
    expect(screen.getByTestId('speaker-menu')).toHaveTextContent('只这一段改成「许宁」，其他段仍是 林晨');
    expect(screen.getByTestId('speaker-scope-one')).toHaveAttribute('aria-pressed', 'true');
    fireEvent.click(screen.getByTestId('speaker-rename-confirm'));
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('speaker.assign', { versionId: doc.id, segmentIds: ['seg-3'], speakerId: 'spk-xu' }, 1),
    );
  });
});
