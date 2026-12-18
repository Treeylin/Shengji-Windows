import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invokePort } from '@/api/bridge';
import type { Fault, Job, Model } from '@/api/contracts';
import { NoTranscriptState } from '@/components/meeting/MeetingPage';
import { resetAppStoreForTests, useAppStore } from '@/store/app';
import { SAMPLE_PREFERENCES } from '@/test/fixtures';

vi.mock('@/api/bridge', async () => (await import('@/test/mockBridge')).bridgeMock());

const mockedInvoke = vi.mocked(invokePort);
const originalActions = useAppStore.getState();
let askConfirmMock: ReturnType<typeof vi.fn>;
let showToastMock: ReturnType<typeof vi.fn>;
let refreshJobsMock: ReturnType<typeof vi.fn>;
let onTranscribeMock: ReturnType<typeof vi.fn>;

const needsConfirmationFault: Fault = {
  code: 'NEEDS_CONFIRMATION',
  message:
    '百炼提交请求已发出，但未得到明确结果（HTTP 500，qwen · qwen-audio-3.1-asr-flash-filetrans，耗时 820 ms）。不会自动重提；请确认外发后带新的同意重试。',
  retryable: true,
  retained: ['原录音', '已有逐字稿'],
  action: 'consent',
  traceId: 'local',
};

function failedJob(error: Fault): Job {
  return {
    id: 'job-fail',
    meetingId: 'meet-review',
    kind: 'post_meeting',
    stage: 'failed',
    attempt: 1,
    model: 'qwen',
    mode: 'transcript',
    error,
    canCancel: false,
  };
}

type NoTranscriptProps = Parameters<typeof NoTranscriptState>[0];

function props(overrides: Partial<NoTranscriptProps> = {}): NoTranscriptProps {
  return {
    meetingId: 'meet-review',
    jobs: [failedJob(needsConfirmationFault)],
    entries: [],
    doc: null,
    selectedModel: 'qwen' as Model,
    transcriptionConfigured: true,
    fireRedInstalled: false,
    processingJobs: [] as Job[],
    onSelectModel: vi.fn(),
    onTranscribe: onTranscribeMock,
    onOpenSettings: vi.fn(),
    onEntryAction: vi.fn(),
    imageUrls: {},
    imageErrors: {},
    flash: null,
    ...overrides,
  };
}

beforeEach(() => {
  resetAppStoreForTests();
  mockedInvoke.mockReset();
  askConfirmMock = vi.fn(async () => true);
  showToastMock = vi.fn();
  refreshJobsMock = vi.fn(async () => undefined);
  onTranscribeMock = vi.fn();
  useAppStore.setState({
    askConfirm: askConfirmMock as never,
    showToast: showToastMock as never,
    refreshJobs: refreshJobsMock as never,
    preferences: SAMPLE_PREFERENCES,
  });
});

afterEach(() => {
  useAppStore.setState({
    askConfirm: originalActions.askConfirm,
    showToast: originalActions.showToast,
    refreshJobs: originalActions.refreshJobs,
    preferences: originalActions.preferences,
  });
});

describe('转写失败 · JOB-06 NEEDS_CONFIRMATION', () => {
  it('横幅说明可能已受理/计费且不自动重发；确认取消不发请求，同意后带新 consentId 重试', async () => {
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'consent.issue') return { ok: true, data: 'consent-new' } as never;
      if (command === 'jobs.retry') return { ok: true, data: failedJob(needsConfirmationFault) } as never;
      return { ok: true, data: {} } as never;
    });
    render(<NoTranscriptState {...props()} />);

    expect(screen.getByTestId('transcript-failure-banner')).toHaveTextContent('外部请求可能已被受理');
    expect(screen.getByTestId('transcript-failure-banner')).toHaveTextContent('可能已产生费用');
    expect(screen.getByTestId('transcript-failure-banner')).toHaveTextContent('不会自动重发');
    expect(screen.getByTestId('transcript-failure-banner')).toHaveTextContent('重试前需重新确认外发同意');
    expect(screen.getByTestId('transcript-failure-banner')).toHaveTextContent('qwen-audio-3.1-asr-flash-filetrans');
    expect(screen.getByTestId('transcript-failure-banner')).toHaveTextContent('耗时 820 ms');
    expect(screen.getByTestId('transcript-retry')).toHaveTextContent('确认后重试');

    // 取消“确认后重试”：不发 consent.issue、不调用 jobs.retry，失败态保留。
    askConfirmMock.mockResolvedValueOnce(false);
    fireEvent.click(screen.getByTestId('transcript-retry'));
    await waitFor(() => expect(askConfirmMock).toHaveBeenCalledTimes(1));
    expect(askConfirmMock.mock.calls[0][0]).toEqual(
      expect.objectContaining({ title: '确认后重试？', confirmLabel: '确认并重试', testId: 'needs-confirmation-retry-dialog' }),
    );
    expect(String(askConfirmMock.mock.calls[0][0].message)).toContain('可能重复计费');
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(mockedInvoke).not.toHaveBeenCalled();
    expect(screen.getByTestId('transcript-failure-banner')).toBeInTheDocument();
    expect(screen.getByTestId('transcript-retry')).toBeEnabled();

    // 同意确认但拒绝新的外发同意：不发 jobs.retry，仍保留失败态并提示。
    askConfirmMock.mockResolvedValueOnce(true);
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'consent.issue') return { ok: true, data: null } as never;
      return { ok: true, data: {} } as never;
    });
    fireEvent.click(screen.getByTestId('transcript-retry'));
    await waitFor(() => expect(mockedInvoke).toHaveBeenCalledWith('consent.issue', expect.objectContaining({ purpose: 'transcription', target: 'qwen' })));
    await waitFor(() =>
      expect(showToastMock).toHaveBeenCalledWith('未同意将音轨发送到阿里云百炼，未继续转写。', 'error'),
    );
    expect(mockedInvoke).not.toHaveBeenCalledWith('jobs.retry', expect.anything());
    expect(screen.getByTestId('transcript-failure-banner')).toBeInTheDocument();

    // 同意重试 + 新外发同意：jobs.retry 携带新的 consentId，成功后刷新任务。
    askConfirmMock.mockResolvedValueOnce(true);
    mockedInvoke.mockClear();
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'consent.issue') return { ok: true, data: 'consent-new' } as never;
      if (command === 'jobs.retry') return { ok: true, data: failedJob(needsConfirmationFault) } as never;
      return { ok: true, data: {} } as never;
    });
    fireEvent.click(screen.getByTestId('transcript-retry'));
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('consent.issue', {
        purpose: 'transcription',
        target: 'qwen',
        scope: '音轨发送至阿里云百炼',
      }),
    );
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('jobs.retry', { jobId: 'job-fail', consentId: 'consent-new' }),
    );
    await waitFor(() => expect(refreshJobsMock).toHaveBeenCalledTimes(1));
  });

  it('重新转写同样先确认；取消不发请求，同意后才开始新转写', async () => {
    askConfirmMock.mockResolvedValueOnce(false);
    render(<NoTranscriptState {...props()} />);
    fireEvent.click(screen.getByTestId('transcript-re-transcribe'));
    await waitFor(() => expect(askConfirmMock).toHaveBeenCalledTimes(1));
    expect(askConfirmMock.mock.calls[0][0]).toEqual(
      expect.objectContaining({ title: '确认后重新转写？', testId: 'needs-confirmation-retry-dialog' }),
    );
    expect(onTranscribeMock).not.toHaveBeenCalled();

    askConfirmMock.mockResolvedValueOnce(true);
    fireEvent.click(screen.getByTestId('transcript-re-transcribe'));
    await waitFor(() => expect(onTranscribeMock).toHaveBeenCalledWith('qwen'));
    expect(mockedInvoke).not.toHaveBeenCalled();
  });

  it('普通失败不走 NEEDS_CONFIRMATION 弹窗，保留原重试与同意流程', async () => {
    const networkFault: Fault = { ...needsConfirmationFault, code: 'NETWORK', message: '连接超时。' };
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'consent.issue') return { ok: true, data: 'consent-old' } as never;
      if (command === 'jobs.retry') return { ok: true, data: failedJob(networkFault) } as never;
      return { ok: true, data: {} } as never;
    });
    render(<NoTranscriptState {...props({ jobs: [failedJob(networkFault)] })} />);
    expect(screen.getByTestId('transcript-retry')).toHaveTextContent('从失败的步骤继续');
    expect(screen.getByTestId('transcript-failure-banner')).toHaveTextContent('上次失败原因：连接超时。从失败的步骤继续');
    fireEvent.click(screen.getByTestId('transcript-retry'));
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('jobs.retry', { jobId: 'job-fail', consentId: 'consent-old' }),
    );
    expect(askConfirmMock).not.toHaveBeenCalled();
    expect(refreshJobsMock).toHaveBeenCalledTimes(1);
  });

  it('非 qwen 的 transcriptAndSummary 且配置云端纪要：确认后申请云端纪要同意再重试', async () => {
    useAppStore.setState({
      preferences: {
        ...SAMPLE_PREFERENCES,
        hasKey: true,
        summary: {
          preset: 'bailianFlash',
          baseUrl: 'https://dashscope.aliyuncs.com/compatible-mode/v1',
          model: 'qwen-plus',
          sendsImages: false,
        },
      },
    });
    const localModelJob: Job = {
      ...failedJob(needsConfirmationFault),
      model: 'senseVoice',
      mode: 'transcriptAndSummary',
    };
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'consent.issue') return { ok: true, data: 'consent-summary' } as never;
      if (command === 'jobs.retry') return { ok: true, data: localModelJob } as never;
      return { ok: true, data: {} } as never;
    });
    askConfirmMock.mockResolvedValueOnce(true);
    render(<NoTranscriptState {...props({ jobs: [localModelJob] })} />);
    fireEvent.click(screen.getByTestId('transcript-retry'));
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('consent.issue', {
        purpose: 'summary',
        target: 'dashscope.aliyuncs.com',
        scope: '云纪要外发',
      }),
    );
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('jobs.retry', { jobId: 'job-fail', consentId: 'consent-summary' }),
    );
    await waitFor(() => expect(refreshJobsMock).toHaveBeenCalledTimes(1));
  });
});
