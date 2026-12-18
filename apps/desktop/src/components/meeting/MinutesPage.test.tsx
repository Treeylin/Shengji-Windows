import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invokePort } from '@/api/bridge';
import type { Asset, Template } from '@/api/contracts';
import type { MinutesExt } from '@/api/extensions';
import { MinutesPage, type MinutesPageProps } from '@/components/meeting/MinutesPage';
import { resetAppStoreForTests, useAppStore } from '@/store/app';
import { SAMPLE_DOC, SAMPLE_ENTRIES, SAMPLE_MEETING, SAMPLE_PREFERENCES, SAMPLE_SEGMENTS } from '@/test/fixtures';

vi.mock('@/api/bridge', async () => (await import('@/test/mockBridge')).bridgeMock());

const mockedInvoke = vi.mocked(invokePort);
const originalActions = useAppStore.getState();

let askConfirmMock: ReturnType<typeof vi.fn>;
let showToastMock: ReturnType<typeof vi.fn>;
let refreshMeetingMock: ReturnType<typeof vi.fn>;
let refreshJobsMock: ReturnType<typeof vi.fn>;

const TEMPLATES: Template[] = [{ id: 'skill-general', name: '通用', body: '通用纪要', revision: 1, active: true }];
const ASSETS: Asset[] = [{ id: 'qwen3vl', state: 'installed', bytes: 1, total: 1 }];

function minutesVersion(
  overrides: Partial<MinutesExt> & Pick<MinutesExt, 'id' | 'revision' | 'active' | 'stale'>,
): MinutesExt {
  return {
    versionId: SAMPLE_DOC.id,
    meetingId: SAMPLE_MEETING.id,
    markdown: '### 当前 AI 正文\n- 默认内容',
    tasks: [],
    references: [],
    findings: [],
    current: overrides.active ?? false,
    createdAt: '2026-12-15T04:10:00.000Z',
    ...overrides,
  };
}

const baseProps: MinutesPageProps = {
  meeting: SAMPLE_MEETING,
  doc: SAMPLE_DOC,
  segments: SAMPLE_SEGMENTS,
  entries: SAMPLE_ENTRIES,
  minutes: null,
  minutesHistory: [],
  jobs: [],
  templates: TEMPLATES,
  preferences: { ...SAMPLE_PREFERENCES, activeSkillId: 'skill-general' },
  assets: ASSETS,
  ownerExpanded: false,
  onOwnerExpandedChange: vi.fn(),
  onJump: vi.fn(),
  onJumpError: vi.fn(),
  onGoTranscript: vi.fn(),
};

function pageProps(overrides: Partial<MinutesPageProps> = {}): MinutesPageProps {
  return { ...baseProps, ...overrides };
}

function renderPage(overrides: Partial<MinutesPageProps> = {}) {
  return render(<MinutesPage {...pageProps(overrides)} />);
}

async function openHistoryAndSelect(id: string): Promise<void> {
  fireEvent.click(screen.getByTestId('minutes-history'));
  await waitFor(() => expect(screen.getByTestId(`minutes-history-item-${id}`)).toBeInTheDocument());
  fireEvent.click(screen.getByTestId(`minutes-history-item-${id}`));
  await waitFor(() => expect(screen.getByTestId('minutes-old-bar')).toBeInTheDocument());
}

beforeEach(() => {
  resetAppStoreForTests();
  mockedInvoke.mockReset();
  askConfirmMock = vi.fn(async () => true);
  showToastMock = vi.fn();
  refreshMeetingMock = vi.fn(async () => undefined);
  refreshJobsMock = vi.fn(async () => undefined);
  useAppStore.setState({
    askConfirm: askConfirmMock as never,
    showToast: showToastMock as never,
    copy: vi.fn(async () => undefined) as never,
    openSettings: vi.fn(async () => undefined) as never,
    refreshMeeting: refreshMeetingMock as never,
    refreshJobs: refreshJobsMock as never,
    minutesError: null,
  });
});

afterEach(() => {
  useAppStore.setState({
    askConfirm: originalActions.askConfirm,
    showToast: originalActions.showToast,
    copy: originalActions.copy,
    openSettings: originalActions.openSettings,
    refreshMeeting: originalActions.refreshMeeting,
    refreshJobs: originalActions.refreshJobs,
    minutesError: originalActions.minutesError,
  });
});

describe('AI 纪要 · 重新生成 / 候选 / 采用 / stale', () => {
  it('stale 只提示当前 active；存在 manualText 时重生成得到候选并提示从历史版本查看采用', async () => {
    const active = minutesVersion({
      id: 'm-current',
      revision: 2,
      active: true,
      stale: true,
      manualText: '人工补充内容',
      markdown: '### 当前 AI 正文\n- 当前内容',
    });
    const old = minutesVersion({
      id: 'm-old',
      revision: 1,
      active: false,
      stale: false,
      markdown: '### 旧版正文\n- 旧内容',
      createdAt: '2026-12-15T04:00:00.000Z',
    });
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'minutes.generate') {
        return {
          ok: true,
          data: {
            id: 'job-min-1',
            meetingId: SAMPLE_MEETING.id,
            kind: 'minutes',
            stage: 'queued',
            attempt: 1,
            model: 'senseVoice',
            mode: 'transcriptAndSummary',
            progress: 0,
            canCancel: true,
          },
        } as never;
      }
      return { ok: true, data: { accepted: true } } as never;
    });
    const view = renderPage({ minutes: active, minutesHistory: [active, old] });

    expect(screen.getByTestId('minutes-stale')).toHaveTextContent('来源有更新，建议重新生成');
    expect(mockedInvoke).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId('minutes-stale-regenerate'));
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('minutes.generate', {
        meetingId: SAMPLE_MEETING.id,
        versionId: SAMPLE_DOC.id,
        templateId: 'skill-general',
      }),
    );
    expect(askConfirmMock).toHaveBeenCalled();
    expect(String(askConfirmMock.mock.calls[0][0].message)).toContain('候选版本');
    await waitFor(() => expect(refreshJobsMock).toHaveBeenCalled());
    // 生成期间不会有“候选已生成”的提前提示。
    expect(showToastMock).not.toHaveBeenCalled();

    const candidate = minutesVersion({
      id: 'm-candidate',
      revision: 3,
      active: false,
      stale: false,
      markdown: '### 候选 AI 正文\n- 新内容',
      createdAt: '2026-12-15T04:20:00.000Z',
    });
    view.rerender(
      <MinutesPage {...pageProps({ minutes: active, minutesHistory: [active, old, candidate] })} />,
    );
    await waitFor(() =>
      expect(showToastMock).toHaveBeenCalledWith('已生成候选版本，可在历史版本中查看并采用', 'info'),
    );
    expect(screen.getByTestId('minutes-stale')).toHaveTextContent('来源有更新，建议重新生成');
    // 当前仍显示旧 active（含人工补充），候选不抢占当前版。
    expect(screen.getByTestId('minutes-manual-bar')).toHaveTextContent('当前显示人工补充内容');
    expect(screen.getByTestId('minutes-history')).toHaveTextContent('候选 1');
  });

  it('历史版本菜单区分当前/候选/历史；候选与历史可查看，历史 manualText 正常显示；候选/历史不显示 stale', async () => {
    const active = minutesVersion({
      id: 'm-current',
      revision: 2,
      active: true,
      stale: true,
      markdown: '### 当前 AI 正文\n- 当前内容',
    });
    const candidate = minutesVersion({
      id: 'm-candidate',
      revision: 3,
      active: false,
      stale: false,
      markdown: '### 候选 AI 正文\n- 候选内容',
      createdAt: '2026-12-15T04:20:00.000Z',
    });
    const old = minutesVersion({
      id: 'm-old',
      revision: 1,
      active: false,
      stale: false,
      manualText: '旧版的人工补充内容',
      markdown: '### 旧版 AI 正文\n- 旧内容',
      createdAt: '2026-12-15T04:00:00.000Z',
    });
    renderPage({ minutes: active, minutesHistory: [active, candidate, old] });

    expect(screen.getByTestId('minutes-stale')).toHaveTextContent('来源有更新，建议重新生成');
    expect(screen.getByTestId('minutes-history')).toHaveTextContent('候选 1');
    fireEvent.click(screen.getByTestId('minutes-history'));
    await waitFor(() => expect(screen.getByTestId('minutes-history-item-m-current')).toBeInTheDocument());
    expect(screen.getByTestId('minutes-history-item-m-current')).toHaveTextContent('当前');
    expect(screen.getByTestId('minutes-history-item-m-candidate')).toHaveTextContent('候选');
    expect(screen.getByTestId('minutes-history-item-m-old')).toHaveTextContent('历史');
    fireEvent.click(screen.getByTestId('minutes-history-item-m-candidate'));
    await waitFor(() => expect(screen.getByTestId('minutes-old-bar')).toBeInTheDocument());
    expect(screen.getByTestId('minutes-old-bar')).toHaveTextContent('正在查看候选版本');
    expect(screen.queryByTestId('minutes-stale')).toBeNull();
    expect(screen.getByTestId('minutes-adopt')).toHaveTextContent('采用此版本');
    expect(screen.queryByTestId('minutes-manual-bar')).toBeNull();
    expect(screen.getByTestId('minutes-markdown')).toHaveTextContent('候选 AI 正文');

    await openHistoryAndSelect('m-old');
    expect(screen.getByTestId('minutes-old-bar')).toHaveTextContent('正在查看历史版本');
    expect(screen.getByTestId('minutes-adopt')).toBeInTheDocument();
    expect(screen.queryByTestId('minutes-stale')).toBeNull();
    expect(screen.getByTestId('minutes-manual-bar')).toHaveTextContent('该版本显示人工补充内容');
    expect(screen.getByTestId('minutes-markdown')).toHaveTextContent('旧版的人工补充内容');
    fireEvent.click(screen.getByTestId('minutes-toggle-original'));
    expect(screen.getByTestId('minutes-markdown')).toHaveTextContent('旧版 AI 正文');

    fireEvent.click(screen.getByTestId('minutes-back-current'));
    await waitFor(() => expect(screen.queryByTestId('minutes-old-bar')).toBeNull());
    expect(screen.getByTestId('minutes-stale')).toBeInTheDocument();
    expect(screen.getByTestId('minutes-markdown')).toHaveTextContent('当前 AI 正文');
  });

  it('采用此版本：确认取消不调用 adopt；成功后刷新并清查看状态；失败保留候选视图并提示', async () => {
    const active = minutesVersion({ id: 'm-current', revision: 2, active: true, stale: false });
    const candidate = minutesVersion({
      id: 'm-candidate',
      revision: 3,
      active: false,
      stale: false,
      markdown: '### 候选 AI 正文\n- 候选内容',
      createdAt: '2026-12-15T04:20:00.000Z',
    });
    mockedInvoke.mockResolvedValue({ ok: true, data: candidate } as never);
    const view = renderPage({ minutes: active, minutesHistory: [active, candidate] });
    await openHistoryAndSelect('m-candidate');

    // 取消确认：不发 adopt、保留候选视图。
    askConfirmMock.mockResolvedValueOnce(false);
    fireEvent.click(screen.getByTestId('minutes-adopt'));
    await waitFor(() =>
      expect(askConfirmMock).toHaveBeenCalledWith(
        expect.objectContaining({
          title: '采用此版本？',
          confirmLabel: '采用此版本',
          testId: 'adopt-minutes-dialog',
        }),
      ),
    );
    const confirmOptions = askConfirmMock.mock.calls[0][0];
    expect(String(confirmOptions.message)).toContain('当前版本会保留在历史版本中');
    expect(String(confirmOptions.message)).toContain('人工补充文本优先');
    expect(mockedInvoke).not.toHaveBeenCalledWith('minutes.adopt', expect.anything());
    expect(screen.getByTestId('minutes-old-bar')).toHaveTextContent('正在查看候选版本');
    expect(screen.queryByTestId('minutes-adopt-error')).toBeNull();

    // 失败：展示错误、保留候选视图，不刷新不弹成功。
    askConfirmMock.mockResolvedValueOnce(true);
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'minutes.adopt') {
        return { ok: false, error: { code: 'BUSY', message: '正在生成纪要，请稍后再采用。' } } as never;
      }
      return { ok: true, data: {} } as never;
    });
    fireEvent.click(screen.getByTestId('minutes-adopt'));
    await waitFor(() => expect(screen.getByTestId('minutes-adopt-error')).toHaveTextContent('正在生成纪要，请稍后再采用。'));
    expect(screen.getByTestId('minutes-old-bar')).toHaveTextContent('正在查看候选版本');
    expect(screen.getByTestId('minutes-adopt')).toBeEnabled();
    expect(refreshMeetingMock).not.toHaveBeenCalled();
    expect(showToastMock).not.toHaveBeenCalled();

    // 成功：调用 adopt，刷新，清 viewingHistoryId，提示成功。
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'minutes.adopt') return { ok: true, data: { ...candidate, active: true, current: true } } as never;
      return { ok: true, data: {} } as never;
    });
    fireEvent.click(screen.getByTestId('minutes-adopt'));
    await waitFor(() => expect(mockedInvoke).toHaveBeenCalledWith('minutes.adopt', { summaryId: 'm-candidate' }));
    await waitFor(() => expect(refreshMeetingMock).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByTestId('minutes-old-bar')).toBeNull());
    expect(showToastMock).toHaveBeenCalledWith('已采用此版本为当前纪要', 'success');

    const adopted = minutesVersion({
      id: 'm-candidate',
      revision: 3,
      active: true,
      stale: false,
      markdown: '### 候选 AI 正文\n- 候选内容',
      createdAt: '2026-12-15T04:20:00.000Z',
    });
    view.rerender(
      <MinutesPage {...pageProps({ minutes: adopted, minutesHistory: [adopted, active] })} />,
    );
    expect(screen.queryByTestId('minutes-old-bar')).toBeNull();
    expect(screen.queryByTestId('minutes-manual-bar')).toBeNull();
    expect(screen.getByTestId('minutes-markdown')).toHaveTextContent('候选 AI 正文');
  });

  it('手动编辑后刷新：旧版本自动出现在历史中，不假设同 id 覆盖', async () => {
    const active = minutesVersion({
      id: 'm-v1',
      revision: 1,
      active: true,
      stale: false,
      markdown: '### AI 正文\n- 第一版',
    });
    const edited = minutesVersion({
      id: 'm-v2',
      revision: 2,
      active: true,
      stale: false,
      manualText: '手动补充内容',
      markdown: '### AI 正文\n- 第一版',
      createdAt: '2026-12-15T04:15:00.000Z',
    });
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'minutes.edit') return { ok: true, data: edited } as never;
      return { ok: true, data: {} } as never;
    });
    const view = renderPage({ minutes: active, minutesHistory: [active] });
    fireEvent.click(screen.getByTestId('minutes-manual-edit'));
    await waitFor(() => expect(screen.getByTestId('manual-input')).toBeInTheDocument());
    fireEvent.change(screen.getByTestId('manual-input'), { target: { value: '手动补充内容' } });
    fireEvent.click(screen.getByTestId('manual-save'));
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith(
        'minutes.edit',
        { summaryId: 'm-v1', manualText: '手动补充内容' },
        1,
      ),
    );
    await waitFor(() => expect(refreshMeetingMock).toHaveBeenCalledTimes(1));
    expect(showToastMock).toHaveBeenCalledWith('已保存人工补充。', 'success');

    view.rerender(
      <MinutesPage {...pageProps({ minutes: edited, minutesHistory: [edited, active] })} />,
    );
    expect(screen.getByTestId('minutes-history')).toHaveTextContent('历史版本');
    fireEvent.click(screen.getByTestId('minutes-history'));
    await waitFor(() => expect(screen.getByTestId('minutes-history-item-m-v1')).toBeInTheDocument());
    expect(screen.getByTestId('minutes-history-item-m-v2')).toHaveTextContent('当前');
    expect(screen.getByTestId('minutes-history-item-m-v1')).toHaveTextContent('历史');
    expect(screen.getByTestId('minutes-manual-bar')).toHaveTextContent('当前显示人工补充内容');
    expect(screen.getByTestId('minutes-markdown')).toHaveTextContent('手动补充内容');
  });

  it('纪要失败 NEEDS_CONFIRMATION：确认后重试才申请新同意并重新生成；取消/拒绝不发请求', async () => {
    const active = minutesVersion({ id: 'm-current', revision: 2, active: true, stale: false });
    const remotePreferences = {
      ...SAMPLE_PREFERENCES,
      activeSkillId: 'skill-general',
      hasKey: true,
      summary: {
        preset: 'bailianFlash' as const,
        baseUrl: 'https://dashscope.aliyuncs.com/compatible-mode/v1',
        model: 'qwen-plus',
        sendsImages: false,
      },
    };
    const failureDetail =
      '外部模型请求已发出，但未得到完整响应（HTTP 500，bailianFlash · qwen-plus，耗时 820 ms）。本次请求可能已产生费用，不会自动重发；请确认外发后带新的同意重试。';
    useAppStore.setState({
      minutesError: {
        meetingId: SAMPLE_MEETING.id,
        jobId: 'job-min-failed',
        message: failureDetail,
        code: 'NEEDS_CONFIRMATION',
      },
    });
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'consent.issue') return { ok: true, data: 'consent-new' } as never;
      if (command === 'minutes.generate') {
        return {
          ok: true,
          data: {
            id: 'job-min-retry',
            meetingId: SAMPLE_MEETING.id,
            kind: 'minutes',
            stage: 'queued',
            attempt: 1,
            model: 'senseVoice',
            mode: 'transcriptAndSummary',
            progress: 0,
            canCancel: true,
          },
        } as never;
      }
      return { ok: true, data: {} } as never;
    });
    renderPage({ minutes: active, minutesHistory: [active], preferences: remotePreferences });

    expect(screen.getByTestId('minutes-error-banner')).toHaveTextContent('外部请求可能已被受理');
    expect(screen.getByTestId('minutes-error-banner')).toHaveTextContent('可能已产生费用');
    expect(screen.getByTestId('minutes-error-banner')).toHaveTextContent('不会自动重发');
    expect(screen.getByTestId('minutes-error-banner')).toHaveTextContent('重试前需重新确认外发同意');
    expect(screen.getByTestId('minutes-error-banner')).toHaveTextContent('bailianFlash · qwen-plus');
    expect(screen.getByTestId('minutes-error-banner')).toHaveTextContent('耗时 820 ms');
    expect(screen.getByTestId('minutes-retry')).toHaveTextContent('确认后重试');

    // 取消确认：不申请新同意、不生成，错误横幅保留。
    askConfirmMock.mockResolvedValueOnce(false);
    fireEvent.click(screen.getByTestId('minutes-retry'));
    await waitFor(() => expect(askConfirmMock).toHaveBeenCalledTimes(1));
    expect(askConfirmMock.mock.calls[0][0]).toEqual(
      expect.objectContaining({ title: '确认后重试？', confirmLabel: '确认并重试', testId: 'needs-confirmation-retry-dialog' }),
    );
    expect(String(askConfirmMock.mock.calls[0][0].message)).toContain('可能重复计费');
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(mockedInvoke).not.toHaveBeenCalled();
    expect(screen.getByTestId('minutes-error-banner')).toBeInTheDocument();

    // 同意重试但拒绝新外发同意：不生成，保留错误态并提示。
    askConfirmMock.mockResolvedValueOnce(true);
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'consent.issue') return { ok: true, data: null } as never;
      return { ok: true, data: {} } as never;
    });
    fireEvent.click(screen.getByTestId('minutes-retry'));
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('consent.issue', {
        purpose: 'summary',
        target: 'dashscope.aliyuncs.com',
        scope: '云纪要外发',
      }),
    );
    await waitFor(() =>
      expect(showToastMock).toHaveBeenCalledWith('未同意将资料发送到云纪要服务，已取消。', 'error'),
    );
    expect(mockedInvoke).not.toHaveBeenCalledWith('minutes.generate', expect.anything());
    expect(screen.getByTestId('minutes-error-banner')).toBeInTheDocument();

    // 同意重试 + 新外发同意：minutes.generate 携带新的 consentId，成功后刷新任务。
    askConfirmMock.mockResolvedValueOnce(true);
    mockedInvoke.mockClear();
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'consent.issue') return { ok: true, data: 'consent-new' } as never;
      if (command === 'minutes.generate') {
        return {
          ok: true,
          data: {
            id: 'job-min-retry',
            meetingId: SAMPLE_MEETING.id,
            kind: 'minutes',
            stage: 'queued',
            attempt: 1,
            model: 'senseVoice',
            mode: 'transcriptAndSummary',
            progress: 0,
            canCancel: true,
          },
        } as never;
      }
      return { ok: true, data: {} } as never;
    });
    fireEvent.click(screen.getByTestId('minutes-retry'));
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('minutes.generate', {
        meetingId: SAMPLE_MEETING.id,
        versionId: SAMPLE_DOC.id,
        templateId: 'skill-general',
        consentId: 'consent-new',
      }),
    );
    await waitFor(() => expect(refreshJobsMock).toHaveBeenCalledTimes(1));
  });
});
