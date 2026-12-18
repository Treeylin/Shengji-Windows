import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invokePort } from '@/api/bridge';
import { ArchiveTab } from '@/components/Settings';
import { resetAppStoreForTests, useAppStore } from '@/store/app';
import { SAMPLE_PREFERENCES } from '@/test/fixtures';
import type { MigrationLibrary } from '@/api/contracts';

vi.mock('@/api/bridge', async () => (await import('@/test/mockBridge')).bridgeMock());

const mockedInvoke = vi.mocked(invokePort);
const originalActions = useAppStore.getState();

let showToastMock: ReturnType<typeof vi.fn>;
let loadMeetingsMock: ReturnType<typeof vi.fn>;
let refreshJobsMock: ReturnType<typeof vi.fn>;

const previewMigration = (overrides: Record<string, unknown> = {}) => ({
  token: 'token-1',
  created: ['m1', 'm2'],
  skipped: ['s1'],
  conflicts: ['c1'],
  ...overrides,
});
const doneMigration = (overrides: Record<string, unknown> = {}) => ({
  token: 'token-1',
  created: ['m1', 'm2'],
  skipped: [],
  conflicts: ['c1'],
  ...overrides,
});

const defaultOptions = {
  includeGlossary: true,
  includeInbox: false,
  includeVoiceprints: false,
};

function library(overrides: {
  glossary?: Partial<MigrationLibrary['glossary']>;
  voiceprints?: Partial<MigrationLibrary['voiceprints']>;
  summarySettings?: Partial<MigrationLibrary['summarySettings']>;
  issues?: MigrationLibrary['issues'];
  options?: Partial<MigrationLibrary['options']>;
} = {}): MigrationLibrary {
  return {
    glossary: {
      present: true,
      included: true,
      includeInbox: false,
      imported: false,
      categories: 4,
      entries: 3,
      inbox: 1,
      importable: 2,
      created: 0,
      updated: 0,
      skipped: 0,
      importableCategories: 1,
      createdCategories: 0,
      skippedCategories: 0,
      importableBatches: 0,
      createdBatches: 0,
      skippedBatches: 0,
      conflicts: ['AURA：源内同一标准词存在多条写法'],
      confirmedStandard: [{ id: 'mig-term-aura', standard: 'AURA', confirmedStandard: true }],
      ...overrides.glossary,
    },
    voiceprints: {
      present: true,
      included: false,
      imported: false,
      compatible: null,
      profiles: 1,
      samples: 5,
      importableProfiles: 0,
      importableSamples: 0,
      createdProfiles: 0,
      createdSamples: 0,
      skippedProfiles: 0,
      skippedSamples: 0,
      verifiedProfiles: 0,
      consents: 0,
      consentRequired: true,
      consentSatisfied: false,
      modelVersion: 'fixture-model-v1',
      vectorDimension: null,
      sourceVectorDimensions: [3],
      ownerProfiles: [],
      droppedSamples: [],
      conflicts: [],
      ...overrides.voiceprints,
    },
    summarySettings: {
      present: true,
      customSkills: 1,
      active: 'mig-skill-weekly',
      hasConnection: true,
      imported: false,
      plannedSkills: [{ id: 'mig-skill-weekly', name: 'Mac 周报', action: 'import' }],
      createdSkills: [],
      reason:
        '自定义模板/Skill 默认导入为未激活项；active 只作映射报告，不自动改写当前模板。连接配置与 Mac 密钥绝不导入。',
      ...overrides.summarySettings,
    },
    issues: overrides.issues ?? [],
    options: {
      includeGlossary: true,
      includeInbox: false,
      includeVoiceprints: false,
      voiceConsent: false,
      ...overrides.options,
    },
  };
}

beforeEach(() => {
  resetAppStoreForTests();
  mockedInvoke.mockReset();
  showToastMock = vi.fn();
  loadMeetingsMock = vi.fn(async () => undefined);
  refreshJobsMock = vi.fn(async () => undefined);
  useAppStore.setState({
    preferences: { ...SAMPLE_PREFERENCES, libraryDir: 'D:\\Shengji\\录音库' },
    meetings: [],
    setPreferences: vi.fn(),
    refreshSettingsBasics: vi.fn(async () => undefined),
    openLibrary: vi.fn(async () => undefined),
    copyText: vi.fn(async () => undefined),
    showToast: showToastMock as never,
    loadMeetings: loadMeetingsMock as never,
    refreshJobs: refreshJobsMock as never,
  });
});

afterEach(() => {
  useAppStore.setState({
    setPreferences: originalActions.setPreferences,
    refreshSettingsBasics: originalActions.refreshSettingsBasics,
    openLibrary: originalActions.openLibrary,
    copyText: originalActions.copyText,
    showToast: originalActions.showToast,
    loadMeetings: originalActions.loadMeetings,
    refreshJobs: originalActions.refreshJobs,
  });
});

function renderArchive() {
  render(<ArchiveTab />);
}

function archivePickButton(): HTMLButtonElement {
  return screen.getByTestId('migration-pick') as HTMLButtonElement;
}

function diagnosticsButton(): HTMLButtonElement {
  return screen.getByTestId('diagnostics-export') as HTMLButtonElement;
}

// V1.1：Mac 库级迁移入口暂时隐藏；保留后端与测试，等界面/流程完善后恢复。
describe.skip('归档与集成 · 从 Mac 声迹导入（V1.1 暂缓）', () => {
  it('取消选择文件夹：不预检、不写库、不改变现有提示，可再次点击', async () => {
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'dialog.pick') return { ok: true, data: null } as never;
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    expect(screen.getByTestId('migration-card')).toHaveTextContent('从 Mac 声迹导入');
    expect(screen.getByTestId('migration-card')).toHaveTextContent('只读副本');

    fireEvent.click(archivePickButton());
    await waitFor(() => expect(mockedInvoke).toHaveBeenCalledWith('dialog.pick', { purpose: 'migration' }));
    await waitFor(() => expect(archivePickButton()).not.toBeDisabled());
    expect(mockedInvoke.mock.calls.filter(([command]) => command === 'migration.run')).toHaveLength(0);
    expect(screen.queryByTestId('migration-preview')).toBeNull();
    expect(screen.queryByTestId('migration-done')).toBeNull();
    expect(screen.queryByTestId('migration-error')).toBeNull();
    expect(loadMeetingsMock).not.toHaveBeenCalled();
    expect(refreshJobsMock).not.toHaveBeenCalled();

    // 再次点击仍可发起选择，没有被 busy 卡住。
    fireEvent.click(archivePickButton());
    await waitFor(() => expect(mockedInvoke.mock.calls.filter(([command]) => command === 'dialog.pick')).toHaveLength(2));
    await waitFor(() => expect(archivePickButton()).not.toBeDisabled());
  });

  it('预检展示摘要与冲突，确认后刷新列表并允许打开新会议（不自动打开）', async () => {
    const preview = previewMigration();
    const done = doneMigration();
    mockedInvoke.mockImplementation(async (command, payload) => {
      if (command === 'dialog.pick') return { ok: true, data: 'grant-migration' } as never;
      if (command === 'migration.run') {
        return { ok: true, data: (payload as { preview: boolean }).preview ? preview : done } as never;
      }
      if (command === 'app.activate') return { ok: true, data: { accepted: true } } as never;
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();

    fireEvent.click(archivePickButton());
    await waitFor(() =>
      expect(screen.getByTestId('migration-preview-summary')).toHaveTextContent('将导入 2 场 · 跳过 1 场 · 冲突 1 项'),
    );
    expect(screen.getByTestId('migration-conflicts')).toHaveTextContent('c1');
    expect(screen.getByTestId('migration-conflicts')).toHaveTextContent('不会导入');
    expect(screen.getByTestId('migration-confirm')).toHaveTextContent('确认导入 2 场');
    expect(screen.getByTestId('migration-confirm')).not.toBeDisabled();
    expect(mockedInvoke).toHaveBeenCalledWith('migration.run', {
      folderGrant: 'grant-migration',
      preview: true,
      ...defaultOptions,
    });
    // 预检不刷新会议、不写库、不弹成功提示。
    expect(loadMeetingsMock).not.toHaveBeenCalled();
    expect(refreshJobsMock).not.toHaveBeenCalled();
    expect(showToastMock).not.toHaveBeenCalled();
    expect(mockedInvoke.mock.calls.filter(([command]) => command === 'app.activate')).toHaveLength(0);

    fireEvent.click(screen.getByTestId('migration-confirm'));
    await waitFor(() =>
      expect(screen.getByTestId('migration-done-summary')).toHaveTextContent('导入完成：新增 2 场 · 跳过 0 场 · 冲突 1 项'),
    );
    expect(mockedInvoke).toHaveBeenCalledWith('migration.run', {
      folderGrant: 'grant-migration',
      preview: false,
      token: 'token-1',
      ...defaultOptions,
      voiceConsent: false,
    });
    expect(loadMeetingsMock).toHaveBeenCalledTimes(1);
    expect(refreshJobsMock).toHaveBeenCalledTimes(1);
    expect(showToastMock).toHaveBeenCalledWith('已导入 2 场会议', 'success');
    expect(screen.getByTestId('migration-created').querySelectorAll('[data-testid="migration-created-row"]')).toHaveLength(2);
    // 刷新列表但不自动打开。
    expect(mockedInvoke.mock.calls.filter(([command]) => command === 'app.activate')).toHaveLength(0);

    fireEvent.click(screen.getByTestId('migration-open-m1'));
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('app.activate', { target: { name: 'transcript', meetingId: 'm1' } }),
    );
    expect(screen.getByTestId('migration-done')).toBeInTheDocument();
  });

  it('预检只有冲突/跳过时禁用确认并提示重新选择', async () => {
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'dialog.pick') return { ok: true, data: 'grant-migration' } as never;
      if (command === 'migration.run') return { ok: true, data: previewMigration({ created: [], skipped: ['s1'], conflicts: ['c1'] }) } as never;
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    fireEvent.click(archivePickButton());
    await waitFor(() => expect(screen.getByTestId('migration-preview')).toBeInTheDocument());
    expect(screen.getByTestId('migration-preview-summary')).toHaveTextContent('将导入 0 场 · 跳过 1 场 · 冲突 1 项');
    expect(screen.getByTestId('migration-confirm')).toBeDisabled();
    expect(screen.getByTestId('migration-preview')).toHaveTextContent('没有可导入的新会议');
    expect(screen.getByTestId('migration-conflicts')).toHaveTextContent('c1');
    expect(mockedInvoke.mock.calls.filter(([command]) => command === 'migration.run')).toHaveLength(1);
  });

  it('确认时预检过期/源变化（STALE_REVISION）：提示重新选择并作废旧预检', async () => {
    mockedInvoke.mockImplementation(async (command, payload) => {
      if (command === 'dialog.pick') return { ok: true, data: 'grant-migration' } as never;
      if (command === 'migration.run') {
        if ((payload as { preview: boolean }).preview) return { ok: true, data: previewMigration() } as never;
        return {
          ok: false,
          error: { code: 'STALE_REVISION', message: '源目录内容在预检后发生变化，请重新预检后再确认导入。' },
        } as never;
      }
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    fireEvent.click(archivePickButton());
    await waitFor(() => expect(screen.getByTestId('migration-preview')).toBeInTheDocument());
    fireEvent.click(screen.getByTestId('migration-confirm'));
    await waitFor(() => expect(screen.getByTestId('migration-error')).toBeInTheDocument());
    expect(screen.getByTestId('migration-error')).toHaveTextContent(
      '预检已过期、库级选项变化或导出文件夹内容发生变化，请重新选择 Mac 导出文件夹并预检后再导入。',
    );
    expect(screen.queryByTestId('migration-preview')).toBeNull();
    expect(screen.queryByTestId('migration-confirm')).toBeNull();
    expect(screen.queryByTestId('migration-done')).toBeNull();
    expect(screen.queryByTestId('migration-retry-preview')).toBeNull();
    await waitFor(() => expect(archivePickButton()).not.toBeDisabled());
    expect(loadMeetingsMock).not.toHaveBeenCalled();
    expect(refreshJobsMock).not.toHaveBeenCalled();
    expect(showToastMock).not.toHaveBeenCalled();
  });

  it('预检失败时保留错误和重新选择/重试入口；重试成功后展示预览', async () => {
    let previewAttempts = 0;
    mockedInvoke.mockImplementation(async (command, payload) => {
      if (command === 'dialog.pick') return { ok: true, data: 'grant-migration' } as never;
      if (command === 'migration.run') {
        if ((payload as { preview: boolean }).preview) {
          previewAttempts += 1;
          if (previewAttempts === 1) {
            return {
              ok: false,
              error: { code: 'IO_ERROR', message: '无法读取 Mac 导出文件夹，请检查文件夹是否完整。' },
            } as never;
          }
          return { ok: true, data: previewMigration() } as never;
        }
      }
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    fireEvent.click(archivePickButton());
    await waitFor(() =>
      expect(screen.getByTestId('migration-error')).toHaveTextContent('无法读取 Mac 导出文件夹，请检查文件夹是否完整。'),
    );
    expect(screen.queryByTestId('migration-preview')).toBeNull();
    expect(loadMeetingsMock).not.toHaveBeenCalled();
    expect(screen.getByTestId('migration-retry-preview')).toBeInTheDocument();
    // 重新选择按钮仍可用。
    expect(archivePickButton()).not.toBeDisabled();

    fireEvent.click(screen.getByTestId('migration-retry-preview'));
    await waitFor(() => expect(screen.getByTestId('migration-preview-summary')).toHaveTextContent('将导入 2 场 · 跳过 1 场 · 冲突 1 项'));
    expect(previewAttempts).toBe(2);
    expect(screen.queryByTestId('migration-error')).toBeNull();
  });

  it('重复点击选择/预检：进行中禁用且只发一次请求', async () => {
    let resolvePick: ((value: unknown) => void) | null = null;
    const pickPromise = new Promise((resolve) => {
      resolvePick = resolve;
    });
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'dialog.pick') return (await pickPromise) as never;
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();

    fireEvent.click(archivePickButton());
    await waitFor(() => expect(archivePickButton()).toBeDisabled());
    fireEvent.click(archivePickButton());
    expect(mockedInvoke.mock.calls.filter(([command]) => command === 'dialog.pick')).toHaveLength(1);
    resolvePick!({ ok: true, data: null });
    await waitFor(() => expect(archivePickButton()).not.toBeDisabled());
  });

  it('确认导入进行中重复点击只提交一次', async () => {
    let resolveConfirm: ((value: unknown) => void) | null = null;
    let confirmCalls = 0;
    mockedInvoke.mockImplementation(async (command, payload) => {
      if (command === 'dialog.pick') return { ok: true, data: 'grant-migration' } as never;
      if (command === 'migration.run') {
        if ((payload as { preview: boolean }).preview) return { ok: true, data: previewMigration() } as never;
        confirmCalls += 1;
        return (await new Promise<unknown>((resolve) => {
          resolveConfirm = resolve;
        })) as never;
      }
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    fireEvent.click(archivePickButton());
    await waitFor(() => expect(screen.getByTestId('migration-confirm')).toBeInTheDocument());
    const confirmBtn = screen.getByTestId('migration-confirm');
    fireEvent.click(confirmBtn);
    await waitFor(() => expect(confirmBtn).toBeDisabled());
    fireEvent.click(confirmBtn);
    expect(confirmCalls).toBe(1);
    resolveConfirm!({ ok: true, data: doneMigration() });
    await waitFor(() => expect(screen.getByTestId('migration-done-summary')).toBeInTheDocument());
  });

  it('默认选项；切换 Inbox / 术语库会自动重新预检，不重复选择文件夹', async () => {
    const calls: Record<string, unknown>[] = [];
    mockedInvoke.mockImplementation(async (command, payload) => {
      if (command === 'dialog.pick') return { ok: true, data: 'grant-migration' } as never;
      if (command === 'migration.run') {
        const req = payload as Record<string, unknown>;
        calls.push(req);
        const inbox = req.includeInbox === true;
        const glossaryOn = req.includeGlossary !== false;
        return {
          ok: true,
          data: previewMigration({
            token: `token-${calls.length}`,
            library: library({
              glossary: {
                included: glossaryOn,
                includeInbox: inbox,
                importable: glossaryOn ? 2 : 0,
                importableCategories: glossaryOn ? 1 : 0,
                importableBatches: inbox ? 1 : 0,
              },
              options: { includeGlossary: glossaryOn, includeInbox: inbox, includeVoiceprints: false },
            }),
          }),
        } as never;
      }
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    expect(screen.getByTestId('migration-option-glossary')).toBeChecked();
    expect(screen.getByTestId('migration-option-inbox')).not.toBeChecked();
    expect(screen.getByTestId('migration-option-voiceprints')).not.toBeChecked();
    expect(screen.queryByTestId('migration-consent')).toBeNull();

    fireEvent.click(archivePickButton());
    await waitFor(() => expect(screen.getByTestId('migration-preview')).toBeInTheDocument());
    expect(calls).toHaveLength(1);
    expect(calls[0]).toEqual({ folderGrant: 'grant-migration', preview: true, ...defaultOptions });
    expect(screen.getByTestId('migration-lib-glossary')).toHaveTextContent('共 3 条术语，可导入 2 条；分类 4 个（可导入 1 个）');
    expect(screen.getByTestId('migration-lib-glossary')).toHaveTextContent('Inbox 待审批 1 条，未勾选导入（不会创建批次）');
    expect(screen.getByTestId('migration-lib-skills')).toHaveTextContent('自定义模板 1 个，可导入 1 个');
    // compatible=null 只是未评估，不应显示不兼容警告。
    expect(screen.queryByTestId('migration-voice-warning')).toBeNull();
    expect(screen.getByTestId('migration-confirm')).toHaveTextContent('确认导入 2 场');
    expect(mockedInvoke.mock.calls.filter(([command]) => command === 'dialog.pick')).toHaveLength(1);

    fireEvent.click(screen.getByTestId('migration-option-inbox'));
    await waitFor(() => expect(calls).toHaveLength(2));
    expect(calls[1]).toEqual({
      folderGrant: 'grant-migration',
      preview: true,
      includeGlossary: true,
      includeInbox: true,
      includeVoiceprints: false,
    });
    await waitFor(() =>
      expect(screen.getByTestId('migration-lib-glossary')).toHaveTextContent(
        'Inbox 待审批 1 条，本次可导入 1 批（导入后仍为待审批，不会自动应用）',
      ),
    );
    expect(screen.getByTestId('migration-confirm')).toHaveTextContent('确认导入 2 场');
    expect(mockedInvoke.mock.calls.filter(([command]) => command === 'dialog.pick')).toHaveLength(1);

    fireEvent.click(screen.getByTestId('migration-option-glossary'));
    await waitFor(() => expect(calls).toHaveLength(3));
    expect(calls[2]).toEqual({
      folderGrant: 'grant-migration',
      preview: true,
      includeGlossary: false,
      includeInbox: true,
      includeVoiceprints: false,
    });
    await waitFor(() => expect(screen.getByTestId('migration-lib-glossary')).toHaveTextContent('未勾选导入'));
    expect(screen.getByTestId('migration-lib-glossary')).toHaveTextContent('可导入 0 条');
    expect(screen.getByTestId('migration-confirm')).toBeEnabled();
  });

  it('勾选声纹后出现同意项、数量与丢弃/本人档案提示；切换同意项不重新预检，未同意时禁用确认', async () => {
    const calls: Record<string, unknown>[] = [];
    mockedInvoke.mockImplementation(async (command, payload) => {
      if (command === 'dialog.pick') return { ok: true, data: 'grant-migration' } as never;
      if (command === 'migration.run') {
        calls.push(payload as Record<string, unknown>);
        return {
          ok: true,
          data: previewMigration({
            library: library({
              voiceprints: {
                included: true,
                compatible: true,
                profiles: 2,
                samples: 5,
                importableProfiles: 1,
                importableSamples: 3,
                verifiedProfiles: 1,
                ownerProfiles: [
                  {
                    id: 'mig-profile-lin',
                    name: '林晨（Mac）',
                    note: 'Mac 本机本人身份不沿用，已作为普通档案导入；建议在 Windows 重新登记本机声纹。',
                  },
                ],
                droppedSamples: [
                  {
                    profileId: 'mig-profile-lin',
                    profileName: '林晨（Mac）',
                    meetingID: 'm1',
                    track: 'meeting',
                    startFrame: 96000,
                    endFrame: 144000,
                    reason: 'echo_segment',
                    message: '覆盖该帧区间的发言被标记为回声',
                  },
                  {
                    profileId: 'mig-profile-lin',
                    profileName: '林晨（Mac）',
                    meetingID: 'm2',
                    track: 'microphone',
                    startFrame: 20000,
                    endFrame: 26000,
                    reason: 'speaker_not_confirmed',
                    message: '说话人「许宁」未确认',
                  },
                ],
              },
              options: { includeVoiceprints: true },
            }),
          }),
        } as never;
      }
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    fireEvent.click(archivePickButton());
    await waitFor(() => expect(screen.getByTestId('migration-preview')).toBeInTheDocument());
    expect(calls[0]).toEqual({ folderGrant: 'grant-migration', preview: true, ...defaultOptions });
    expect(screen.queryByTestId('migration-consent')).toBeNull();

    fireEvent.click(screen.getByTestId('migration-option-voiceprints'));
    await waitFor(() => expect(calls).toHaveLength(2));
    expect(calls[1]).toEqual({
      folderGrant: 'grant-migration',
      preview: true,
      includeGlossary: true,
      includeInbox: false,
      includeVoiceprints: true,
    });
    await waitFor(() => expect(screen.getByTestId('migration-consent')).toBeInTheDocument());
    expect(screen.getByTestId('migration-voice-consent')).not.toBeChecked();
    expect(screen.getByTestId('migration-consent')).toHaveTextContent('我确认已获得档案本人同意，将在本机保存其声纹样本');
    expect(screen.getByTestId('migration-consent')).toHaveTextContent('Mac 的本机本人身份不会沿用');
    expect(screen.getByTestId('migration-lib-voiceprints')).toHaveTextContent('可导入 1 个档案、3 个样本');
    expect(screen.getByTestId('migration-voice-owner')).toHaveTextContent('本机本人档案：林晨（Mac）');
    expect(screen.getByTestId('migration-voice-owner')).toHaveTextContent('将作为普通档案导入');
    expect(screen.getByTestId('migration-voice-dropped')).toHaveTextContent('丢弃样本 2 个：回声片段 1、说话人未确认 1');
    expect(screen.getByTestId('migration-confirm')).toBeDisabled();
    expect(screen.getByTestId('migration-consent-hint')).toHaveTextContent('导入声纹前请先勾选并确认同意');
    expect(screen.queryByTestId('migration-voice-warning')).toBeNull();

    fireEvent.click(screen.getByTestId('migration-voice-consent'));
    expect(calls).toHaveLength(2);
    await waitFor(() => expect(screen.getByTestId('migration-confirm')).toBeEnabled());
    expect(screen.queryByTestId('migration-consent-hint')).toBeNull();
  });

  it('确认发送四个库级选项；created=[] 但库级 created>0 时展示库级结果而不是“没有导入任何内容”', async () => {
    const doneLibrary = library({
      glossary: {
        includeInbox: true,
        imported: true,
        skipped: 2,
        created: 0,
        createdBatches: 1,
        importableBatches: 1,
        importable: 0,
        importableCategories: 0,
      },
      summarySettings: {
        imported: true,
        plannedSkills: [],
        createdSkills: [{ id: 'mig-skill-weekly', name: 'Mac 周报', origin: 'mac-import', active: false }],
      },
      options: { includeInbox: true },
    });
    mockedInvoke.mockImplementation(async (command, payload) => {
      if (command === 'dialog.pick') return { ok: true, data: 'grant-migration' } as never;
      if (command === 'migration.run') {
        const req = payload as { preview: boolean };
        if (req.preview) {
          return {
            ok: true,
            data: previewMigration({
              token: 'token-lib',
              created: [],
              skipped: ['m1', 'm2'],
              conflicts: [],
              library: library({
                glossary: {
                  includeInbox: true,
                  importable: 0,
                  importableCategories: 0,
                  importableBatches: 1,
                },
                summarySettings: { plannedSkills: [] },
                options: { includeInbox: true },
              }),
            }),
          } as never;
        }
        return {
          ok: true,
          data: doneMigration({ token: 'token-lib', created: [], skipped: ['m1', 'm2'], conflicts: [], library: doneLibrary }),
        } as never;
      }
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    // 先勾选 Inbox，再选择文件夹，预检就只含库级可导入项。
    fireEvent.click(screen.getByTestId('migration-option-inbox'));
    fireEvent.click(archivePickButton());
    await waitFor(() => expect(screen.getByTestId('migration-preview')).toBeInTheDocument());
    expect(screen.getByTestId('migration-preview')).toHaveTextContent('本次没有新增会议；确认后只导入库级数据。');
    expect(screen.getByTestId('migration-confirm')).toHaveTextContent('确认导入库级数据');
    expect(screen.getByTestId('migration-confirm')).toBeEnabled();

    fireEvent.click(screen.getByTestId('migration-confirm'));
    await waitFor(() => expect(screen.getByTestId('migration-done')).toBeInTheDocument());
    expect(mockedInvoke).toHaveBeenCalledWith('migration.run', {
      folderGrant: 'grant-migration',
      preview: false,
      token: 'token-lib',
      includeGlossary: true,
      includeInbox: true,
      includeVoiceprints: false,
      voiceConsent: false,
    });
    expect(screen.getByTestId('migration-done-summary')).toHaveTextContent('导入完成：新增 0 场 · 跳过 2 场 · 冲突 0 项');
    expect(screen.getByTestId('migration-lib-glossary')).toHaveTextContent('Inbox：新增待审批批次 1 个、跳过 0 个');
    expect(screen.getByTestId('migration-lib-skills')).toHaveTextContent('已导入 1 个模板（未激活）：Mac 周报');
    expect(screen.getByTestId('migration-done-no-meetings')).toHaveTextContent('本次没有新增会议；库级数据已导入，可在资料库中查看。');
    expect(screen.getByTestId('migration-done')).not.toHaveTextContent('本次没有新增会议或库级数据');
    expect(screen.queryByTestId('migration-created')).toBeNull();
    expect(loadMeetingsMock).toHaveBeenCalledTimes(1);
    expect(refreshJobsMock).toHaveBeenCalledTimes(1);
    expect(showToastMock).toHaveBeenCalledWith('库级数据已导入', 'success');
  });

  it('声纹不兼容：显示原因；会议与术语仍可导入；库级冲突与提示可展开且不误报', async () => {
    const incompatibleVoice = {
      included: true,
      compatible: false,
      importableProfiles: 0,
      importableSamples: 0,
      conflicts: ['声纹库 version=99 与当前兼容版本 1 不一致，整库隔离不导入。'],
    };
    const issues = [
      { code: 'TERM_SKIPPED', severity: 'warning', path: 'Glossary/entries.json', message: '源内一条术语被跳过。' },
    ];
    mockedInvoke.mockImplementation(async (command, payload) => {
      if (command === 'dialog.pick') return { ok: true, data: 'grant-migration' } as never;
      if (command === 'migration.run') {
        const req = payload as { preview: boolean };
        if (req.preview) {
          return {
            ok: true,
            data: previewMigration({
              library: library({
                voiceprints: incompatibleVoice,
                issues,
                options: { includeVoiceprints: true, voiceConsent: true },
              }),
            }),
          } as never;
        }
        return {
          ok: true,
          data: doneMigration({
            library: library({
              glossary: {
                imported: true,
                created: 2,
                createdCategories: 1,
                importable: 2,
                importableCategories: 1,
              },
              voiceprints: incompatibleVoice,
              summarySettings: {
                imported: true,
                plannedSkills: [],
                createdSkills: [{ id: 'mig-skill-weekly', name: 'Mac 周报', origin: 'mac-import', active: false }],
              },
              issues,
              options: { includeVoiceprints: true, voiceConsent: true },
            }),
          }),
        } as never;
      }
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    fireEvent.click(screen.getByTestId('migration-option-voiceprints'));
    fireEvent.click(screen.getByTestId('migration-voice-consent'));
    fireEvent.click(archivePickButton());
    await waitFor(() => expect(screen.getByTestId('migration-preview')).toBeInTheDocument());

    expect(screen.getByTestId('migration-voice-warning')).toHaveTextContent(
      '声纹库与当前 Windows 模型不兼容，本次不会导入声纹；会议、术语库与模板仍可导入。',
    );
    expect(screen.getByTestId('migration-voice-warning')).toHaveTextContent('声纹库 version=99');
    const details = screen.getByTestId('migration-library-details');
    expect(details.tagName).toBe('DETAILS');
    expect(details).toHaveTextContent('术语库冲突（不会导入）');
    expect(details).toHaveTextContent('AURA：源内同一标准词存在多条写法');
    expect(details).toHaveTextContent('其他提示');
    expect(details).toHaveTextContent('源内一条术语被跳过。');
    expect(screen.getByTestId('migration-confirm')).toHaveTextContent('确认导入 2 场');
    expect(screen.getByTestId('migration-confirm')).toBeEnabled();

    fireEvent.click(screen.getByTestId('migration-confirm'));
    await waitFor(() => expect(screen.getByTestId('migration-done')).toBeInTheDocument());
    expect(screen.getByTestId('migration-done-summary')).toHaveTextContent('导入完成：新增 2 场 · 跳过 0 场 · 冲突 1 项');
    expect(screen.getByTestId('migration-voice-warning')).toHaveTextContent('声纹库与当前 Windows 模型不兼容');
    expect(screen.getByTestId('migration-lib-glossary')).toHaveTextContent('术语：新增 2 条、更新 0 条、跳过 0 条');
    expect(screen.getByTestId('migration-lib-skills')).toHaveTextContent('已导入 1 个模板（未激活）：Mac 周报');
    expect(showToastMock).toHaveBeenCalledWith('已导入 2 场会议及库级数据', 'success');
    expect(screen.getByTestId('migration-done')).not.toHaveTextContent('本次没有新增会议');
    expect(screen.getByTestId('migration-done')).not.toHaveTextContent('没有导入任何内容');
  });

  it('后端返回 NO_CONSENT：保留预检与令牌，提示同意后可再次确认', async () => {
    let confirmCalls = 0;
    mockedInvoke.mockImplementation(async (command, payload) => {
      if (command === 'dialog.pick') return { ok: true, data: 'grant-migration' } as never;
      if (command === 'migration.run') {
        const req = payload as { preview: boolean };
        if (req.preview) {
          return {
            ok: true,
            data: previewMigration({
              token: 'token-vp',
              library: library({
                voiceprints: { included: true, compatible: true, importableProfiles: 1, importableSamples: 3 },
                options: { includeVoiceprints: true },
              }),
            }),
          } as never;
        }
        confirmCalls += 1;
        if (confirmCalls === 1) {
          return {
            ok: false,
            error: { code: 'NO_CONSENT', message: '导入 Mac 声纹需要用户明确勾选并同意；请确认同意后重新提交。' },
          } as never;
        }
        return {
          ok: true,
          data: doneMigration({
            token: 'token-vp',
            library: library({
              voiceprints: {
                included: true,
                imported: true,
                compatible: true,
                importableProfiles: 1,
                importableSamples: 3,
                createdProfiles: 1,
                createdSamples: 3,
                verifiedProfiles: 1,
                consents: 1,
                consentSatisfied: true,
                ownerProfiles: [{ id: 'mig-profile-lin', name: '林晨（Mac）' }],
              },
              summarySettings: { imported: true, plannedSkills: [], createdSkills: [] },
              options: { includeVoiceprints: true, voiceConsent: true },
            }),
          }),
        } as never;
      }
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    fireEvent.click(screen.getByTestId('migration-option-voiceprints'));
    fireEvent.click(screen.getByTestId('migration-voice-consent'));
    fireEvent.click(archivePickButton());
    await waitFor(() => expect(screen.getByTestId('migration-preview')).toBeInTheDocument());
    fireEvent.click(screen.getByTestId('migration-confirm'));
    await waitFor(() => expect(screen.getByTestId('migration-error')).toBeInTheDocument());
    expect(screen.getByTestId('migration-error')).toHaveTextContent('勾选并确认同意');
    expect(screen.getByTestId('migration-preview')).toBeInTheDocument();
    expect(screen.queryByTestId('migration-done')).toBeNull();
    expect(loadMeetingsMock).not.toHaveBeenCalled();
    expect(refreshJobsMock).not.toHaveBeenCalled();
    expect(screen.getByTestId('migration-confirm')).toBeEnabled();

    fireEvent.click(screen.getByTestId('migration-confirm'));
    await waitFor(() => expect(screen.getByTestId('migration-done')).toBeInTheDocument());
    expect(confirmCalls).toBe(2);
    expect(screen.getByTestId('migration-lib-voiceprints')).toHaveTextContent('已导入 1 个档案、3 个样本');
    expect(screen.getByTestId('migration-voice-owner')).toHaveTextContent('本机本人档案：林晨（Mac）');
    expect(screen.getByTestId('migration-voice-owner')).toHaveTextContent('已作为普通档案导入');
    expect(showToastMock).toHaveBeenCalledWith('已导入 2 场会议及库级数据', 'success');
  });

  it('本人档案被跳过（createdProfiles=0 / skippedProfiles=1）时不宣称“已作为普通档案导入”', async () => {
    const voiceSkipped: Partial<MigrationLibrary['voiceprints']> = {
      included: true,
      compatible: true,
      profiles: 1,
      samples: 2,
      importableProfiles: 0,
      importableSamples: 0,
      createdProfiles: 0,
      createdSamples: 0,
      skippedProfiles: 1,
      skippedSamples: 0,
      verifiedProfiles: 0,
      consents: 0,
      ownerProfiles: [{ id: 'mig-profile-lin', name: '林晨（Mac）' }],
      droppedSamples: [
        {
          profileId: 'mig-profile-lin',
          profileName: '林晨（Mac）',
          meetingID: 'm1',
          track: 'meeting',
          startFrame: 96000,
          endFrame: 144000,
          reason: 'source_not_imported',
          message: '来源会议未导入',
        },
        {
          profileId: 'mig-profile-lin',
          profileName: '林晨（Mac）',
          meetingID: 'm2',
          track: 'microphone',
          startFrame: 20000,
          endFrame: 26000,
          reason: 'frame_out_of_range',
          message: '帧区间超出音轨长度',
        },
      ],
      conflicts: ['声纹档案「林晨（Mac）」(mig-profile-lin) 没有符合条件的样本，未导入。'],
    };
    mockedInvoke.mockImplementation(async (command, payload) => {
      if (command === 'dialog.pick') return { ok: true, data: 'grant-migration' } as never;
      if (command === 'migration.run') {
        const req = payload as { preview: boolean };
        if (req.preview) {
          return {
            ok: true,
            data: previewMigration({
              token: 'token-owner-skip',
              library: library({
                voiceprints: voiceSkipped,
                options: { includeVoiceprints: true, voiceConsent: true },
              }),
            }),
          } as never;
        }
        return {
          ok: true,
          data: doneMigration({
            token: 'token-owner-skip',
            library: library({
              glossary: {
                imported: true,
                created: 2,
                createdCategories: 1,
                importable: 2,
                importableCategories: 1,
              },
              voiceprints: { ...voiceSkipped, imported: true, consentSatisfied: true },
              summarySettings: {
                imported: true,
                plannedSkills: [],
                createdSkills: [{ id: 'mig-skill-weekly', name: 'Mac 周报', origin: 'mac-import', active: false }],
              },
              options: { includeVoiceprints: true, voiceConsent: true },
            }),
          }),
        } as never;
      }
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    fireEvent.click(screen.getByTestId('migration-option-voiceprints'));
    fireEvent.click(screen.getByTestId('migration-voice-consent'));
    fireEvent.click(archivePickButton());
    await waitFor(() => expect(screen.getByTestId('migration-preview')).toBeInTheDocument());
    expect(screen.getByTestId('migration-lib-voiceprints')).toHaveTextContent('可导入 0 个档案、0 个样本');
    expect(screen.getByTestId('migration-voice-owner')).toHaveTextContent('本次不会导入该档案（无可用样本/不兼容等）');
    expect(screen.getByTestId('migration-voice-owner')).not.toHaveTextContent('将作为普通档案导入');
    expect(screen.getByTestId('migration-voice-owner')).not.toHaveTextContent('已作为普通档案导入');

    fireEvent.click(screen.getByTestId('migration-confirm'));
    await waitFor(() => expect(screen.getByTestId('migration-done')).toBeInTheDocument());
    expect(screen.getByTestId('migration-lib-voiceprints')).toHaveTextContent(
      '已导入 0 个档案、0 个样本；跳过档案 1 个、样本 0 个；验证档案 0 个；同意记录 0 条。',
    );
    expect(screen.getByTestId('migration-voice-owner')).toHaveTextContent(
      '本次未导入该档案（无可用样本/不兼容等），Mac 的本人身份不沿用；建议在 Windows 重新登记本机声纹。',
    );
    expect(screen.getByTestId('migration-voice-owner')).not.toHaveTextContent('已作为普通档案导入');
    expect(screen.getByTestId('migration-voice-dropped')).toHaveTextContent('丢弃样本 2 个：来源会议未导入 1、帧区间越界 1');
    expect(showToastMock).toHaveBeenCalledWith('已导入 2 场会议及库级数据', 'success');
  });

  it('没有库级文件时显示“未发现”，仍可只导入会议', async () => {
    mockedInvoke.mockImplementation(async (command, payload) => {
      if (command === 'dialog.pick') return { ok: true, data: 'grant-migration' } as never;
      if (command === 'migration.run') {
        const req = payload as { preview: boolean };
        if (req.preview) {
          return {
            ok: true,
            data: previewMigration({
              created: ['m1'],
              skipped: [],
              conflicts: [],
              library: library({
                glossary: { present: false, included: false, categories: 0, entries: 0, inbox: 0, importable: 0, importableCategories: 0, importableBatches: 0, conflicts: [] },
                voiceprints: { present: false, profiles: 0, samples: 0, sourceVectorDimensions: [], importableProfiles: 0, importableSamples: 0 },
                summarySettings: { present: false, customSkills: 0, plannedSkills: [], createdSkills: [] },
              }),
            }),
          } as never;
        }
        return { ok: true, data: doneMigration({ created: ['m1'], skipped: [], conflicts: [], library: undefined }) } as never;
      }
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    fireEvent.click(archivePickButton());
    await waitFor(() => expect(screen.getByTestId('migration-preview')).toBeInTheDocument());
    expect(screen.getByTestId('migration-library-empty')).toHaveTextContent(
      '未发现 Mac 库级文件（术语库 / 待审批 / 声纹 / 模板）；本次只导入会议。',
    );
    expect(screen.queryByTestId('migration-lib-glossary')).toBeNull();
    expect(screen.queryByTestId('migration-lib-voiceprints')).toBeNull();
    expect(screen.getByTestId('migration-confirm')).toHaveTextContent('确认导入 1 场');
    expect(screen.getByTestId('migration-confirm')).toBeEnabled();
  });
});

describe('归档与集成 · 导出诊断包', () => {
  it('取消选择：不导出、不弹成功提示、无错误、可再次点击', async () => {
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'dialog.pick') return { ok: true, data: null } as never;
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    expect(screen.getByTestId('diagnostics-card')).toHaveTextContent('故障诊断');
    expect(screen.getByTestId('diagnostics-card')).toHaveTextContent('不包含录音、截图、逐字稿、路径、姓名或密钥');

    fireEvent.click(diagnosticsButton());
    await waitFor(() => expect(mockedInvoke).toHaveBeenCalledWith('dialog.pick', { purpose: 'diagnostics' }));
    await waitFor(() => expect(diagnosticsButton()).not.toBeDisabled());
    expect(mockedInvoke.mock.calls.filter(([command]) => command === 'diagnostics.export')).toHaveLength(0);
    expect(screen.queryByTestId('diagnostics-notice')).toBeNull();
    expect(screen.queryByTestId('diagnostics-error')).toBeNull();
    expect(showToastMock).not.toHaveBeenCalled();
  });

  it('导出成功：调用 diagnostics.export，显示 toast 与持久提示', async () => {
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'dialog.pick') return { ok: true, data: 'grant-diagnostics' } as never;
      if (command === 'diagnostics.export') return { ok: true, data: { accepted: true } } as never;
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    fireEvent.click(diagnosticsButton());
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith('diagnostics.export', { folderGrant: 'grant-diagnostics' }),
    );
    await waitFor(() => expect(screen.getByTestId('diagnostics-notice')).toHaveTextContent('诊断包已导出到所选文件夹'));
    expect(showToastMock).toHaveBeenCalledWith('诊断包已导出到所选文件夹', 'success');
    expect(screen.queryByTestId('diagnostics-error')).toBeNull();
    await waitFor(() => expect(diagnosticsButton()).not.toBeDisabled());
  });

  it('导出失败：展示错误，保留重试；重试成功后给出提示', async () => {
    let exportCalls = 0;
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'dialog.pick') return { ok: true, data: 'grant-diagnostics' } as never;
      if (command === 'diagnostics.export') {
        exportCalls += 1;
        if (exportCalls === 1) {
          return {
            ok: false,
            error: { code: 'IO_ERROR', message: '无法写入诊断包，请检查目标文件夹是否可写。' },
          } as never;
        }
        return { ok: true, data: { accepted: true } } as never;
      }
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    fireEvent.click(diagnosticsButton());
    await waitFor(() =>
      expect(screen.getByTestId('diagnostics-error')).toHaveTextContent('无法写入诊断包，请检查目标文件夹是否可写。'),
    );
    expect(screen.queryByTestId('diagnostics-notice')).toBeNull();
    expect(showToastMock).not.toHaveBeenCalled();
    await waitFor(() => expect(diagnosticsButton()).not.toBeDisabled());

    fireEvent.click(diagnosticsButton());
    await waitFor(() => expect(screen.getByTestId('diagnostics-notice')).toHaveTextContent('诊断包已导出到所选文件夹'));
    expect(exportCalls).toBe(2);
    expect(showToastMock).toHaveBeenCalledWith('诊断包已导出到所选文件夹', 'success');
    expect(screen.queryByTestId('diagnostics-error')).toBeNull();
  });

  it('重复点击导出：进行中禁用且只发一次请求', async () => {
    let resolvePick: ((value: unknown) => void) | null = null;
    const pickPromise = new Promise((resolve) => {
      resolvePick = resolve;
    });
    mockedInvoke.mockImplementation(async (command) => {
      if (command === 'dialog.pick') return (await pickPromise) as never;
      return { ok: true, data: { accepted: true } } as never;
    });
    renderArchive();
    fireEvent.click(diagnosticsButton());
    await waitFor(() => expect(diagnosticsButton()).toBeDisabled());
    fireEvent.click(diagnosticsButton());
    expect(mockedInvoke.mock.calls.filter(([command]) => command === 'dialog.pick')).toHaveLength(1);
    expect(mockedInvoke.mock.calls.filter(([command]) => command === 'diagnostics.export')).toHaveLength(0);
    resolvePick!({ ok: true, data: null });
    await waitFor(() => expect(diagnosticsButton()).not.toBeDisabled());
  });
});
