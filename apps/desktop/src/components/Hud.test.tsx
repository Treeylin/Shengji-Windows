import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invokePort } from '@/api/bridge';
import { Hud } from '@/components/Hud';
import { resetAppStoreForTests, useAppStore } from '@/store/app';
import {
  REVIEW_MEETING_ID,
  SAMPLE_MEETING,
  SAMPLE_PREFERENCES,
  SAMPLE_SESSION,
} from '@/test/fixtures';

vi.mock('@/api/bridge', async () => (await import('@/test/mockBridge')).bridgeMock());

const mockedInvoke = vi.mocked(invokePort);
const originalActions = useAppStore.getState();
const anchor = { meetingId: REVIEW_MEETING_ID, sessionId: 'session-1', positionMs: 8000 };
const ACK = { ok: true as const, data: { status: 'ok' } };

function mockApi() {
  mockedInvoke.mockImplementation(async (command, payload) => {
    if (command === 'record.anchor') return { ok: true, data: anchor } as never;
    if (command === 'timeline.note') {
      return { ok: true, data: { id: 'note-new', meetingId: REVIEW_MEETING_ID, timeMs: 8000, kind: 'note', text: (payload as { text: string }).text, revision: 1 } } as never;
    }
    if (command === 'timeline.list') return { ok: true, data: [] } as never;
    if (command === 'hud.expand') return ACK as never;
    if (command === 'timeline.remove') return { ok: true, data: { token: 'undo-1' } } as never;
    return { ok: true, data: {} } as never;
  });
}

beforeEach(() => {
  resetAppStoreForTests();
  mockedInvoke.mockReset();
  mockApi();
  useAppStore.setState({
    windowKind: 'hud',
    booted: true,
    initialized: true,
    session: SAMPLE_SESSION,
    liveEntries: [],
    meetings: [SAMPLE_MEETING],
    recordingTitle: '新品设计评审',
    preferences: SAMPLE_PREFERENCES,
    player: null,
    jobs: [],
    assets: [],
    profiles: [],
    templates: [],
    hudCommand: null,
    shutterFlashSeq: 0,
    applyDocResult: originalActions.applyDocResult,
    showToast: vi.fn(),
  });
});

afterEach(() => {
  useAppStore.setState({ showToast: originalActions.showToast });
});

describe('HUD 录音悬浮条', () => {
  it('紧凑条展开后显示计时、标题、两轨与备注输入', async () => {
    render(<Hud />);
    expect(screen.getByTestId('hud-compact')).toBeInTheDocument();
    expect(screen.getByTestId('hud-stop')).toBeInTheDocument();
    fireEvent.click(screen.getByTestId('hud-expand'));
    expect(screen.getByTestId('hud-expanded')).toBeInTheDocument();
    expect(screen.getByTestId('hud-timer')).toHaveTextContent('00:08');
    expect(screen.getByTestId('hud-source')).toHaveTextContent('飞书双轨');
    expect(screen.getByTestId('hud-track-microphone')).toHaveTextContent('内置麦克风');
    expect(screen.getByTestId('hud-track-meeting')).toHaveTextContent('会议声音');
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('hud.expand', { expanded: true, focusNote: false }),
    );
  });

  it('备注：首有效输入锁定时间点；IME Enter 不保存，Enter 保存并显示“已记下 · 00:08”', async () => {
    render(<Hud />);
    fireEvent.click(screen.getByTestId('hud-expand'));
    const input = screen.getByTestId('hud-note-input');
    fireEvent.focus(input);
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('hud.expand', { expanded: true, focusNote: true }),
    );

    fireEvent.change(input, { target: { value: '夜间亮度降低 50%' } });
    fireEvent.change(input, { target: { value: '夜间亮度降低 50%' } });
    await waitFor(() => expect(screen.getByTestId('hud-note-anchor')).toHaveTextContent('00:08'));
    expect(mockedInvoke.mock.calls.filter(([cmd]) => cmd === 'record.anchor')).toHaveLength(1);
    expect(mockedInvoke.mock.calls.filter(([cmd]) => cmd === 'timeline.note')).toHaveLength(0);

    // 输入法组字中的 Enter 不提交。
    fireEvent.keyDown(input, { key: 'Enter', keyCode: 229 });
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(mockedInvoke.mock.calls.filter(([cmd]) => cmd === 'timeline.note')).toHaveLength(0);

    // Shift+Enter 不提交（换行）。
    fireEvent.keyDown(input, { key: 'Enter', shiftKey: true });
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(mockedInvoke.mock.calls.filter(([cmd]) => cmd === 'timeline.note')).toHaveLength(0);

    fireEvent.keyDown(input, { key: 'Enter' });
    await waitFor(() => expect(screen.getByTestId('hud-feedback')).toHaveTextContent('已记下 · 00:08'));
    const noteCall = mockedInvoke.mock.calls.find(([cmd]) => cmd === 'timeline.note')!;
    expect(noteCall[1]).toMatchObject({ meetingId: REVIEW_MEETING_ID, text: '夜间亮度降低 50%', anchor });
    await waitFor(() => expect(screen.getByTestId('hud-note-input')).toHaveValue(''));
    expect(screen.queryByTestId('hud-note-anchor')).toBeNull();
    // 保存后释放备注焦点但保持面板展开。
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('hud.expand', { expanded: true, focusNote: false }),
    );
    // 不会把面板收起。
    expect(screen.getByTestId('hud-expanded')).toBeInTheDocument();
  });

  it('收起再展开保留草稿与已锁定的时间点；不发 timeline.note', async () => {
    render(<Hud />);
    fireEvent.click(screen.getByTestId('hud-expand'));
    const input = screen.getByTestId('hud-note-input');
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: '先记一半' } });
    await waitFor(() => expect(screen.getByTestId('hud-note-anchor')).toHaveTextContent('00:08'));
    fireEvent.click(screen.getByTestId('hud-collapse'));
    expect(screen.getByTestId('hud-compact')).toBeInTheDocument();
    expect(mockedInvoke).toHaveBeenCalledWith('hud.expand', { expanded: false, focusNote: false });

    fireEvent.click(screen.getByTestId('hud-expand'));
    expect(screen.getByTestId('hud-note-input')).toHaveValue('先记一半');
    expect(screen.getByTestId('hud-note-anchor')).toHaveTextContent('00:08');
    expect(mockedInvoke.mock.calls.filter(([cmd]) => cmd === 'timeline.note')).toHaveLength(0);
  });

  it('hud.state 要求聚焦备注时展开并聚焦输入框', async () => {
    render(<Hud />);
    useAppStore.setState({ hudCommand: { expanded: true, focusNote: true, seq: 1 } });
    await waitFor(() => expect(screen.getByTestId('hud-note-input')).toHaveFocus());
    expect(screen.getByTestId('hud-expanded')).toBeInTheDocument();
  });
});
