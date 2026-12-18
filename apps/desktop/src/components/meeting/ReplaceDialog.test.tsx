import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { Doc } from '@/api/contracts';
import { invokePort } from '@/api/bridge';
import { ReplaceDialog, type ReplaceRequestState } from '@/components/meeting/Dialogs';
import { REVIEW_DOC_ID, REVIEW_MEETING_ID, SAMPLE_DOC, SAMPLE_SEGMENTS } from '@/test/fixtures';

vi.mock('@/api/bridge', () => ({ invokePort: vi.fn() }));

const mockedInvoke = vi.mocked(invokePort);

const previewOk = {
  ok: true as const,
  data: {
    token: 'tok-1',
    count: 2,
    segmentCount: 2,
    preview: [
      { id: 'seg-3', before: '这批样机，周五寄出', after: '这批样品，周五寄出' },
      { id: 'seg-5', before: '这批样机，许宁负责', after: '这批样品，许宁负责' },
    ],
  },
};

const fullRequest: ReplaceRequestState = {
  scope: 'full',
  versionId: REVIEW_DOC_ID,
  baseRevision: 1,
  meetingId: REVIEW_MEETING_ID,
};

function mockPreview(result: unknown) {
  mockedInvoke.mockImplementation(async (command) => {
    if (command === 'text.preview') return result as never;
    if (command === 'text.apply') {
      return {
        ok: true,
        data: { ...SAMPLE_DOC, id: 'doc-applied', revision: 2, editId: 'edit-1' } as Doc & { editId: string },
      } as never;
    }
    return { ok: false, error: { code: 'UNSUPPORTED', message: 'unexpected' } } as never;
  });
}

async function typeSearch(search: string, replacement = '') {
  fireEvent.change(screen.getByTestId('replace-search'), { target: { value: search } });
  if (replacement) fireEvent.change(screen.getByTestId('replace-replacement'), { target: { value: replacement } });
}

beforeEach(() => {
  mockedInvoke.mockReset();
});

describe('查找与替换对话框', () => {
  it('预览显示“将在 N 段中替换 M 处”，可确认并回传替换后的版本', async () => {
    mockPreview(previewOk);
    const onApplied = vi.fn();
    const onClose = vi.fn();
    render(<ReplaceDialog request={fullRequest} segments={SAMPLE_SEGMENTS} onClose={onClose} onApplied={onApplied} />);

    expect(screen.getByTestId('replace-dialog')).toBeInTheDocument();
    expect(screen.getByTestId('replace-confirm')).toBeDisabled();
    await typeSearch('样机', '样品');
    await waitFor(() => expect(screen.getByTestId('replace-count')).toHaveTextContent('将在 2 段中替换 2 处'));
    expect(screen.getByTestId('replace-list').querySelectorAll('[data-testid="replace-preview-item"]')).toHaveLength(2);
    expect(screen.getByText('这批样品，许宁负责')).toBeInTheDocument();
    expect(screen.getByTestId('replace-confirm')).toBeEnabled();

    fireEvent.click(screen.getByTestId('replace-confirm'));
    await waitFor(() => expect(onApplied).toHaveBeenCalledTimes(1));
    const [doc, info] = onApplied.mock.calls[0];
    expect(doc).toMatchObject({ id: 'doc-applied', revision: 2, editId: 'edit-1' });
    expect(info).toMatchObject({ token: 'tok-1', editId: 'edit-1', count: 2 });
    const [previewCmd, previewPayload] = mockedInvoke.mock.calls[0];
    expect(previewCmd).toBe('text.preview');
    expect(previewPayload).toMatchObject({
      versionId: REVIEW_DOC_ID,
      search: '样机',
      replacement: '样品',
      caseSensitive: true,
      wholeWords: true,
    });
    const [applyCmd, applyPayload, expectedRevision] = mockedInvoke.mock.calls[1];
    expect(applyCmd).toBe('text.apply');
    expect(applyPayload).toMatchObject({ versionId: REVIEW_DOC_ID, token: 'tok-1', confirm: true });
    expect(expectedRevision).toBe(1);
  });

  it('空查找不请求预览；无匹配时禁用确认；预览请求可带大小写/整词开关', async () => {
    mockPreview({ ok: true, data: { token: 'tok-2', count: 0, segmentCount: 0, preview: [] } });
    render(<ReplaceDialog request={fullRequest} segments={SAMPLE_SEGMENTS} onClose={vi.fn()} onApplied={vi.fn()} />);
    expect(screen.getByText('输入文字后预览替换结果。')).toBeInTheDocument();
    await new Promise((resolve) => setTimeout(resolve, 280));
    expect(mockedInvoke).not.toHaveBeenCalled();

    await typeSearch('不存在的词');
    await waitFor(() => expect(screen.getByText('没有需要替换的文字。')).toBeInTheDocument());
    expect(screen.getByTestId('replace-confirm')).toBeDisabled();

    fireEvent.click(screen.getByTestId('replace-case'));
    fireEvent.click(screen.getByTestId('replace-whole'));
    await waitFor(() => expect(mockedInvoke.mock.calls.length).toBeGreaterThan(1));
    const lastPreview = mockedInvoke.mock.calls[mockedInvoke.mock.calls.length - 1];
    expect(lastPreview[1]).toMatchObject({ caseSensitive: false, wholeWords: false, search: '不存在的词' });
  });

  it('本段范围内替换为空禁止确认，并提示不能清空本段', async () => {
    mockPreview({
      ok: true,
      data: { token: 'tok-3', count: 1, segmentCount: 1, preview: [{ id: 'seg-5', before: '这批样机', after: '这批样机' }] },
    });
    render(
      <ReplaceDialog
        request={{ ...fullRequest, scope: 'segment', segmentId: 'seg-5', search: '样机' }}
        segments={SAMPLE_SEGMENTS}
        onClose={vi.fn()}
        onApplied={vi.fn()}
      />,
    );
    expect(screen.getByTestId('replace-dialog')).toHaveTextContent('修正本段术语');
    expect(screen.getByTestId('replace-search')).toHaveValue('样机');
    expect(screen.getByTestId('replace-confirm')).toHaveTextContent('确认替换本段');
    await waitFor(() => expect(screen.getByText('本段替换不能为空。要修正这段文字，请输入替换内容。')).toBeInTheDocument());
    expect(screen.getByTestId('replace-confirm')).toBeDisabled();

    fireEvent.change(screen.getByTestId('replace-replacement'), { target: { value: '样品' } });
    await waitFor(() => expect(screen.getByTestId('replace-confirm')).toBeEnabled());
    const lastCall = mockedInvoke.mock.calls[mockedInvoke.mock.calls.length - 1];
    expect(lastCall[1]).toMatchObject({ segmentId: 'seg-5' });
  });

  it('预览 token 过期/切换模型时提示重新打开，并保留已输入内容', async () => {
    mockPreview({ ok: false, error: { code: 'STALE_REVISION', message: '逐字稿已变化' } });
    render(<ReplaceDialog request={fullRequest} segments={SAMPLE_SEGMENTS} onClose={vi.fn()} onApplied={vi.fn()} />);
    await typeSearch('样机', '样品');
    await waitFor(() =>
      expect(screen.getByText('当前会议或转写模型已变化，请重新打开查找与替换。')).toBeInTheDocument(),
    );
    expect(screen.getByTestId('replace-search')).toHaveValue('样机');
    expect(screen.getByTestId('replace-replacement')).toHaveValue('样品');
    expect(screen.getByTestId('replace-confirm')).toBeDisabled();
  });

  it('应用时提交冲突保留输入并显示可重试错误', async () => {
    const onApplied = vi.fn();
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'text.preview') return previewOk as never;
      if (command === 'text.apply') {
        return { ok: false, error: { code: 'STALE_REVISION', message: '逐字稿已变化，请重新预览。' } } as never;
      }
      return { ok: false, error: { code: 'UNSUPPORTED', message: 'unexpected' } } as never;
    });
    render(<ReplaceDialog request={fullRequest} segments={SAMPLE_SEGMENTS} onClose={vi.fn()} onApplied={onApplied} />);
    await typeSearch('样机', '样品');
    await waitFor(() => expect(screen.getByTestId('replace-confirm')).toBeEnabled());
    fireEvent.click(screen.getByTestId('replace-confirm'));
    await waitFor(() =>
      expect(screen.getByTestId('replace-error')).toHaveTextContent('逐字稿已经变化，请重新预览后替换。'),
    );
    expect(screen.getByTestId('replace-search')).toHaveValue('样机');
    expect(screen.getByTestId('replace-replacement')).toHaveValue('样品');
    expect(onApplied).not.toHaveBeenCalled();
  });
});
