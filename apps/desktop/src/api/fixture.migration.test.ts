import { describe, expect, it, vi } from 'vitest';

const MIG_1 = '11111111-1111-4111-8111-111111111111';
const MIG_2 = '22222222-2222-4222-8222-222222222222';
const MIG_CONFLICT = '33333333-3333-4333-8333-333333333333';

type Call = (command: string, payload: unknown) => Promise<{ ok: boolean; data?: unknown; error?: { code: string; message: string } }>;

/** 按 URL 参数重新加载一份全新的 fixture 模块；只用于验证 fixture 自身的迁移/诊断语义。 */
async function load(search: string): Promise<Call> {
  window.history.replaceState({}, '', `/${search.replace(/^\?/, '?')}`);
  (globalThis as { __SJ_FIXTURE_READY__?: boolean }).__SJ_FIXTURE_READY__ = undefined;
  vi.resetModules();
  const mod = await import('@/api/fixture');
  return (command, payload) =>
    mod.fixtureDispatch({ apiVersion: 1, command, requestId: `test-${command}`, payload }) as Promise<{
      ok: boolean;
      data?: unknown;
      error?: { code: string; message: string };
    }>;
}

async function loadFixtureModule(search: string) {
  window.history.replaceState({}, '', `/${search.replace(/^\?/, '?')}`);
  (globalThis as { __SJ_FIXTURE_READY__?: boolean }).__SJ_FIXTURE_READY__ = undefined;
  vi.resetModules();
  return import('@/api/fixture');
}

function okData(res: { ok: boolean; data?: unknown; error?: { code: string; message: string } }): any {
  expect(res.ok, JSON.stringify(res.error)).toBe(true);
  return res.data;
}

function errorOf(res: { ok: boolean; data?: unknown; error?: { code: string; message: string } }): { code: string; message: string } {
  expect(res.ok).toBe(false);
  return res.error!;
}

async function listMeetings(call: Call): Promise<any[]> {
  const data = okData(await call('meeting.list', { query: '', offset: 0, limit: 100 }));
  return data.items;
}

async function readGlossary(call: Call): Promise<any> {
  return okData(await call('glossary.list', {}));
}

async function readVoice(call: Call): Promise<any[]> {
  return okData(await call('voice.list', {}));
}

async function readSkills(call: Call): Promise<any[]> {
  return okData(await call('skill.list', {}));
}

async function readPrefs(call: Call): Promise<any> {
  return okData(await call('settings.read', {}));
}

describe('fixture · Mac 迁移端口语义', () => {
  it('预检不写库、确认后才导入；令牌一次性、重复导入跳过已存在会议；可打开新会议', async () => {
    const call = await load('?win=preferences');
    const initial = await listMeetings(call);
    expect(initial).toHaveLength(1);

    const pick = okData(await call('dialog.pick', { purpose: 'migration' }));
    expect(pick).toBe('grant-migration');

    const preview = okData(await call('migration.run', { folderGrant: pick, preview: true }));
    expect(typeof preview.token).toBe('string');
    expect(preview.token.length).toBeGreaterThan(0);
    expect(preview).toMatchObject({
      created: [MIG_1, MIG_2],
      skipped: [],
      conflicts: [MIG_CONFLICT],
    });
    // 默认库级选择：导入术语库与模板；Inbox、声纹默认不选；声纹兼容性未评估（null，不是 false）。
    expect(preview.library.glossary).toMatchObject({
      present: true,
      included: true,
      includeInbox: false,
      imported: false,
      entries: 3,
      importable: 2,
      importableCategories: 1,
      importableBatches: 0,
      created: 0,
    });
    expect(preview.library.glossary.confirmedStandard.length).toBeGreaterThan(0);
    expect(preview.library.voiceprints).toMatchObject({
      present: true,
      included: false,
      compatible: null,
      profiles: 1,
      samples: 5,
      importableProfiles: 0,
      importableSamples: 0,
      ownerProfiles: [],
      droppedSamples: [],
    });
    expect(preview.library.summarySettings).toMatchObject({
      present: true,
      customSkills: 1,
      imported: false,
      hasConnection: true,
    });
    expect(preview.library.summarySettings.plannedSkills).toHaveLength(1);
    expect(preview.library.options).toEqual({
      includeGlossary: true,
      includeInbox: false,
      includeVoiceprints: false,
      voiceConsent: false,
    });
    // 预检只登记令牌，不写会议。
    expect(await listMeetings(call)).toHaveLength(1);
    expect((await readGlossary(call)).terms).toHaveLength(0);
    expect((await readVoice(call))).toHaveLength(0);
    expect((await readSkills(call))).toHaveLength(3);

    const confirm = okData(await call('migration.run', { folderGrant: pick, preview: false, token: preview.token }));
    expect(confirm).toMatchObject({
      token: preview.token,
      created: [MIG_1, MIG_2],
      skipped: [],
      conflicts: [MIG_CONFLICT],
    });
    expect(confirm.library.glossary).toMatchObject({
      imported: true,
      created: 2,
      updated: 0,
      skipped: 0,
      createdCategories: 1,
      createdBatches: 0,
      importable: 2,
    });
    expect(confirm.library.voiceprints).toMatchObject({
      included: false,
      imported: false,
      createdProfiles: 0,
      createdSamples: 0,
      consents: 0,
    });
    expect(confirm.library.summarySettings.createdSkills).toEqual([
      { id: 'mig-skill-weekly', name: 'Mac 周报', origin: 'mac-import', active: false },
    ]);
    expect(confirm.library.summarySettings.imported).toBe(true);
    const after = await listMeetings(call);
    expect(after).toHaveLength(3);
    expect(after.map((m) => m.title)).toContain('Mac 迁移 · 产品周会');
    expect(after.map((m) => m.title)).toContain('Mac 迁移 · 客户访谈');
    expect(after.some((m) => m.id === MIG_CONFLICT)).toBe(false);
    // 库级数据写入：术语、分类、未激活模板；不改变当前激活模板。
    const glossary = await readGlossary(call);
    expect(glossary.terms.map((term: any) => term.standard)).toEqual(['暖白色', '声迹']);
    expect(glossary.categories).toContain('项目');
    expect(glossary.pending).toHaveLength(0);
    expect(await readVoice(call)).toHaveLength(0);
    const skills = await readSkills(call);
    expect(skills).toHaveLength(4);
    expect(skills.find((skill: any) => skill.id === 'mig-skill-weekly')).toMatchObject({
      name: 'Mac 周报',
      active: false,
    });
    expect((await readPrefs(call)).activeSkillId).toBe('skill-general');

    // 新导入的会议可打开，并有可朗读的逐字稿。
    const detail = okData(await call('meeting.open', { meetingId: MIG_1 }));
    expect(detail.meeting.title).toBe('Mac 迁移 · 产品周会');
    expect(detail.activeDoc).toBeTruthy();
    const page = okData(await call('text.range', { versionId: detail.activeDoc.id, offset: 0, limit: 50 }));
    expect(page.items).toHaveLength(2);
    expect(page.items[0].display).toContain('样机');

    // 令牌已消费：同一个 token 再次确认不会重复写入。
    const replay = await call('migration.run', { folderGrant: pick, preview: false, token: preview.token });
    const replayError = errorOf(replay);
    expect(['NOT_FOUND', 'STALE_REVISION']).toContain(replayError.code);
    expect(await listMeetings(call)).toHaveLength(3);

    // 再次预检：已存在的会议进入 skipped，冲突项仍为冲突；不写库。
    const preview2 = okData(await call('migration.run', { folderGrant: pick, preview: true }));
    expect(preview2).toMatchObject({
      created: [],
      skipped: [MIG_1, MIG_2],
      conflicts: [MIG_CONFLICT],
    });
    expect(preview2.library.glossary).toMatchObject({
      included: true,
      importable: 0,
      importableCategories: 0,
      importableBatches: 0,
    });
    expect(preview2.library.summarySettings.plannedSkills).toEqual([]);
    expect(await listMeetings(call)).toHaveLength(3);

    // 预检令牌与目录 scope 不一致时拒绝。
    const wrongScope = await call('migration.run', { folderGrant: 'grant-other', preview: false, token: preview2.token });
    expect(errorOf(wrongScope).code).toBe('WRONG_SCOPE');

    // 诊断导出不改会议数据。
    const diagPick = okData(await call('dialog.pick', { purpose: 'diagnostics' }));
    expect(diagPick).toBe('grant-diagnostics');
    expect(okData(await call('diagnostics.export', { folderGrant: diagPick }))).toEqual({ accepted: true });
    expect(await listMeetings(call)).toHaveLength(3);
  });

  it('migration-stale：确认时返回 STALE_REVISION 并作废令牌；重新预检后可导入', async () => {
    const call = await load('?win=preferences&fail=migration-stale');
    expect(await listMeetings(call)).toHaveLength(1);
    const pick = okData(await call('dialog.pick', { purpose: 'migration' }));
    const preview = okData(await call('migration.run', { folderGrant: pick, preview: true }));
    expect(preview.created).toEqual([MIG_1, MIG_2]);

    const stale = await call('migration.run', { folderGrant: pick, preview: false, token: preview.token });
    expect(errorOf(stale).code).toBe('STALE_REVISION');
    expect(await listMeetings(call)).toHaveLength(1);

    // 旧令牌已作废。
    const again = await call('migration.run', { folderGrant: pick, preview: false, token: preview.token });
    expect(errorOf(again).code).toBe('NOT_FOUND');
    expect(await listMeetings(call)).toHaveLength(1);

    // 重新预检后可成功导入。
    const preview2 = okData(await call('migration.run', { folderGrant: pick, preview: true }));
    const confirm = okData(await call('migration.run', { folderGrant: pick, preview: false, token: preview2.token }));
    expect(confirm.created).toEqual([MIG_1, MIG_2]);
    expect(await listMeetings(call)).toHaveLength(3);
  });

  it('migration / diagnostics 失败注入：第一次失败不写库，重试成功', async () => {
    const call = await load('?win=preferences&fail=migration');
    const pick = okData(await call('dialog.pick', { purpose: 'migration' }));
    const first = await call('migration.run', { folderGrant: pick, preview: true });
    expect(errorOf(first).code).toBe('IO_ERROR');
    expect(await listMeetings(call)).toHaveLength(1);
    const retry = okData(await call('migration.run', { folderGrant: pick, preview: true }));
    expect(retry.created).toEqual([MIG_1, MIG_2]);
    const confirm = okData(await call('migration.run', { folderGrant: pick, preview: false, token: retry.token }));
    expect(confirm.created).toEqual([MIG_1, MIG_2]);

    const diagCall = await load('?win=preferences&fail=diagnostics');
    const diagPick = okData(await diagCall('dialog.pick', { purpose: 'diagnostics' }));
    const diagFail = await diagCall('diagnostics.export', { folderGrant: diagPick });
    expect(errorOf(diagFail).code).toBe('IO_ERROR');
    expect(okData(await diagCall('diagnostics.export', { folderGrant: diagPick }))).toEqual({ accepted: true });
  });

  it('pick=cancel：两个用途都返回 null，不写入任何数据', async () => {
    const call = await load('?win=preferences&pick=cancel');
    expect(okData(await call('dialog.pick', { purpose: 'migration' }))).toBeNull();
    expect(okData(await call('dialog.pick', { purpose: 'diagnostics' }))).toBeNull();
    expect(await listMeetings(call)).toHaveLength(1);
  });

  it('库级选项绑定 token；NO_CONSENT 不写库、不消费令牌；同意后导入声纹并记录同意', async () => {
    const call = await load('?win=preferences');
    const pick = okData(await call('dialog.pick', { purpose: 'migration' }));
    const preview = okData(
      await call('migration.run', { folderGrant: pick, preview: true, includeVoiceprints: true }),
    );
    expect(preview.library.voiceprints).toMatchObject({
      present: true,
      included: true,
      compatible: true,
      imported: false,
      profiles: 1,
      samples: 5,
      importableProfiles: 1,
      importableSamples: 3,
      createdProfiles: 0,
      createdSamples: 0,
      consents: 0,
      consentRequired: true,
      consentSatisfied: false,
    });
    expect(preview.library.voiceprints.ownerProfiles).toHaveLength(1);
    expect(preview.library.voiceprints.ownerProfiles[0]).toMatchObject({
      id: 'mig-profile-lin',
      name: '林晨（Mac）',
    });
    expect(preview.library.voiceprints.droppedSamples.map((sample: any) => sample.reason)).toEqual([
      'echo_segment',
      'speaker_not_confirmed',
    ]);
    expect(preview.library.options).toMatchObject({ includeVoiceprints: true, voiceConsent: false });
    // 预检不写声纹/术语/模板。
    expect(await readVoice(call)).toHaveLength(0);
    expect((await readGlossary(call)).terms).toHaveLength(0);
    expect(await readSkills(call)).toHaveLength(3);

    // 前三项选择必须与预检一致，否则 STALE_REVISION；不写库，令牌仍保留。
    const mismatch = await call('migration.run', {
      folderGrant: pick,
      preview: false,
      token: preview.token,
      includeVoiceprints: false,
    });
    expect(errorOf(mismatch).code).toBe('STALE_REVISION');
    expect(await listMeetings(call)).toHaveLength(1);
    expect(await readVoice(call)).toHaveLength(0);
    expect((await readGlossary(call)).terms).toHaveLength(0);

    // 未同意：NO_CONSENT；不写库、不消费令牌。
    const noConsent = await call('migration.run', {
      folderGrant: pick,
      preview: false,
      token: preview.token,
      includeGlossary: true,
      includeInbox: false,
      includeVoiceprints: true,
      voiceConsent: false,
    });
    expect(errorOf(noConsent).code).toBe('NO_CONSENT');
    expect(await listMeetings(call)).toHaveLength(1);
    expect(await readVoice(call)).toHaveLength(0);
    expect((await readGlossary(call)).terms).toHaveLength(0);

    // 同一 token 加上同意后确认成功；voiceConsent 不参与 token 绑定。
    const confirm = okData(
      await call('migration.run', {
        folderGrant: pick,
        preview: false,
        token: preview.token,
        includeGlossary: true,
        includeInbox: false,
        includeVoiceprints: true,
        voiceConsent: true,
      }),
    );
    expect(confirm.created).toEqual([MIG_1, MIG_2]);
    expect(confirm.library.voiceprints).toMatchObject({
      included: true,
      imported: true,
      compatible: true,
      createdProfiles: 1,
      createdSamples: 3,
      verifiedProfiles: 1,
      consents: 1,
      consentSatisfied: true,
    });
    expect(confirm.library.voiceprints.ownerProfiles).toHaveLength(1);
    expect(confirm.library.voiceprints.droppedSamples).toHaveLength(2);
    expect(confirm.library.glossary.created).toBe(2);
    expect(confirm.library.summarySettings.createdSkills).toHaveLength(1);
    const voices = await readVoice(call);
    expect(voices).toHaveLength(1);
    expect(voices[0]).toMatchObject({
      id: 'mig-profile-lin',
      name: '林晨（Mac）',
      verified: true,
      sampleCount: 3,
    });
    expect(await listMeetings(call)).toHaveLength(3);

    const replay = await call('migration.run', {
      folderGrant: pick,
      preview: false,
      token: preview.token,
      includeGlossary: true,
      includeInbox: false,
      includeVoiceprints: true,
      voiceConsent: true,
    });
    expect(errorOf(replay).code).toBe('NOT_FOUND');
  });

  it('库级 only：会议已存在时二次预检只导入 Inbox 待审批批次，created=[] 但库级 createdBatches=1', async () => {
    const call = await load('?win=preferences');
    const pick = okData(await call('dialog.pick', { purpose: 'migration' }));
    const first = okData(await call('migration.run', { folderGrant: pick, preview: true }));
    const firstConfirm = okData(
      await call('migration.run', { folderGrant: pick, preview: false, token: first.token }),
    );
    expect(firstConfirm.created).toEqual([MIG_1, MIG_2]);
    expect((await readGlossary(call)).pending).toHaveLength(0);

    const preview = okData(
      await call('migration.run', {
        folderGrant: pick,
        preview: true,
        includeGlossary: true,
        includeInbox: true,
      }),
    );
    expect(preview.created).toEqual([]);
    expect(preview.skipped).toEqual([MIG_1, MIG_2]);
    expect(preview.library.glossary).toMatchObject({
      present: true,
      included: true,
      includeInbox: true,
      imported: false,
      entries: 3,
      inbox: 1,
      importable: 0,
      importableCategories: 0,
      importableBatches: 1,
    });
    expect(preview.library.summarySettings.plannedSkills).toEqual([]);
    expect((await readGlossary(call)).pending).toHaveLength(0);

    const confirm = okData(
      await call('migration.run', {
        folderGrant: pick,
        preview: false,
        token: preview.token,
        includeGlossary: true,
        includeInbox: true,
      }),
    );
    expect(confirm.created).toEqual([]);
    expect(confirm.skipped).toEqual([MIG_1, MIG_2]);
    expect(confirm.library.glossary).toMatchObject({
      imported: true,
      includeInbox: true,
      created: 0,
      updated: 0,
      skipped: 2,
      createdCategories: 0,
      skippedCategories: 1,
      createdBatches: 1,
      skippedBatches: 0,
    });
    expect(confirm.library.summarySettings).toMatchObject({ imported: true, createdSkills: [] });
    const glossary = await readGlossary(call);
    expect(glossary.pending).toHaveLength(1);
    expect(glossary.pending[0]).toMatchObject({ id: 'mig-inbox-1', count: 2 });
    expect(glossary.terms).toHaveLength(2);
    expect(await listMeetings(call)).toHaveLength(3);

    const preview2 = okData(
      await call('migration.run', {
        folderGrant: pick,
        preview: true,
        includeGlossary: true,
        includeInbox: true,
      }),
    );
    expect(preview2.library.glossary).toMatchObject({
      importable: 0,
      importableCategories: 0,
      importableBatches: 0,
    });
    expect(preview2.library.summarySettings.plannedSkills).toEqual([]);
  });

  it('声纹不兼容：compatible=false 时会议、术语与模板仍导入，仅跳过声纹', async () => {
    const call = await load('?win=preferences&demo=voice-incompat');
    const pick = okData(await call('dialog.pick', { purpose: 'migration' }));

    const base = okData(await call('migration.run', { folderGrant: pick, preview: true }));
    expect(base.library.voiceprints).toMatchObject({
      present: true,
      included: false,
      compatible: false,
      importableProfiles: 0,
      importableSamples: 0,
    });
    expect(base.library.voiceprints.conflicts.length).toBeGreaterThan(0);
    expect(base.library.voiceprints.conflicts.some((conflict: string) => conflict.includes('version=99'))).toBe(true);

    const preview = okData(
      await call('migration.run', {
        folderGrant: pick,
        preview: true,
        includeGlossary: true,
        includeInbox: false,
        includeVoiceprints: true,
      }),
    );
    expect(preview.library.voiceprints).toMatchObject({
      present: true,
      included: true,
      compatible: false,
      importableProfiles: 0,
      importableSamples: 0,
      ownerProfiles: [],
      droppedSamples: [],
    });
    expect(preview.library.voiceprints.conflicts.length).toBeGreaterThan(0);

    const confirm = okData(
      await call('migration.run', {
        folderGrant: pick,
        preview: false,
        token: preview.token,
        includeGlossary: true,
        includeInbox: false,
        includeVoiceprints: true,
        voiceConsent: true,
      }),
    );
    expect(confirm.created).toEqual([MIG_1, MIG_2]);
    expect(confirm.library.voiceprints).toMatchObject({
      included: true,
      imported: false,
      compatible: false,
      createdProfiles: 0,
      createdSamples: 0,
      consents: 0,
    });
    expect(confirm.library.glossary.created).toBe(2);
    expect(confirm.library.summarySettings.createdSkills).toHaveLength(1);
    expect(await readVoice(call)).toHaveLength(0);
    expect((await readGlossary(call)).terms).toHaveLength(2);
    expect(await listMeetings(call)).toHaveLength(3);
  });

  it('demo=nolibrary：没有库级文件时只导入会议', async () => {
    const call = await load('?win=preferences&demo=nolibrary');
    const pick = okData(await call('dialog.pick', { purpose: 'migration' }));
    const preview = okData(await call('migration.run', { folderGrant: pick, preview: true }));
    expect(preview.library.glossary).toMatchObject({
      present: false,
      entries: 0,
      inbox: 0,
      importable: 0,
      importableCategories: 0,
      importableBatches: 0,
    });
    expect(preview.library.voiceprints).toMatchObject({
      present: false,
      compatible: null,
      profiles: 0,
      samples: 0,
    });
    expect(preview.library.summarySettings).toEqual({ present: false });

    const confirm = okData(
      await call('migration.run', { folderGrant: pick, preview: false, token: preview.token }),
    );
    expect(confirm.created).toEqual([MIG_1, MIG_2]);
    expect(confirm.library.glossary.imported).toBe(false);
    expect(confirm.library.glossary.created).toBe(0);
    expect(confirm.library.summarySettings).toEqual({ present: false });
    expect(await readGlossary(call)).toMatchObject({ terms: [], pending: [] });
    expect(await readSkills(call)).toHaveLength(3);
    expect(await readVoice(call)).toHaveLength(0);
    expect(await listMeetings(call)).toHaveLength(3);
  });

  it('demo=voice-owner-skip：本人档案无可用样本被跳过，不创建档案/样本/同意', async () => {
    const call = await load('?win=preferences&demo=voice-owner-skip');
    const pick = okData(await call('dialog.pick', { purpose: 'migration' }));
    const preview = okData(
      await call('migration.run', {
        folderGrant: pick,
        preview: true,
        includeGlossary: true,
        includeInbox: false,
        includeVoiceprints: true,
      }),
    );
    expect(preview.library.voiceprints).toMatchObject({
      present: true,
      included: true,
      compatible: true,
      profiles: 1,
      samples: 2,
      importableProfiles: 0,
      importableSamples: 0,
      skippedProfiles: 1,
      skippedSamples: 0,
      verifiedProfiles: 0,
      consents: 0,
    });
    expect(preview.library.voiceprints.ownerProfiles).toHaveLength(1);
    expect(preview.library.voiceprints.ownerProfiles[0]).toMatchObject({
      id: 'mig-profile-lin',
      name: '林晨（Mac）',
    });
    expect(preview.library.voiceprints.droppedSamples).toHaveLength(2);
    expect(
      preview.library.voiceprints.conflicts.some((conflict: string) => conflict.includes('没有符合条件的样本')),
    ).toBe(true);
    expect(await readVoice(call)).toHaveLength(0);

    const confirm = okData(
      await call('migration.run', {
        folderGrant: pick,
        preview: false,
        token: preview.token,
        includeGlossary: true,
        includeInbox: false,
        includeVoiceprints: true,
        voiceConsent: true,
      }),
    );
    expect(confirm.created).toEqual([MIG_1, MIG_2]);
    expect(confirm.library.voiceprints).toMatchObject({
      included: true,
      imported: true,
      compatible: true,
      createdProfiles: 0,
      createdSamples: 0,
      skippedProfiles: 1,
      skippedSamples: 0,
      verifiedProfiles: 0,
      consents: 0,
    });
    expect(confirm.library.voiceprints.ownerProfiles).toHaveLength(1);
    expect(confirm.library.voiceprints.droppedSamples).toHaveLength(2);
    expect(await readVoice(call)).toHaveLength(0);
    expect((await readGlossary(call)).terms).toHaveLength(2);
    expect(await listMeetings(call)).toHaveLength(3);
  });

  it('迁移完成只发 migration.changed（以及既有 meeting.changed），不依赖 glossary.changed / voice.changed', async () => {
    const mod = await loadFixtureModule('?win=preferences');
    const events: { type: string; payload: any }[] = [];
    const off = mod.fixtureSubscribe((event) => events.push(event as { type: string; payload: any }));
    const call: Call = (command, payload) =>
      mod.fixtureDispatch({ apiVersion: 1, command, requestId: `test-${command}`, payload }) as Promise<{
        ok: boolean;
        data?: unknown;
        error?: { code: string; message: string };
      }>;
    const pick = okData(await call('dialog.pick', { purpose: 'migration' }));
    const preview = okData(
      await call('migration.run', {
        folderGrant: pick,
        preview: true,
        includeGlossary: true,
        includeInbox: true,
        includeVoiceprints: true,
      }),
    );
    expect(events.filter((event) => event.type.startsWith('migration'))).toHaveLength(0);
    const confirm = okData(
      await call('migration.run', {
        folderGrant: pick,
        preview: false,
        token: preview.token,
        includeGlossary: true,
        includeInbox: true,
        includeVoiceprints: true,
        voiceConsent: true,
      }),
    );
    const types = events.map((event) => event.type);
    expect(types.filter((type) => type === 'glossary.changed')).toHaveLength(0);
    expect(types.filter((type) => type === 'voice.changed')).toHaveLength(0);
    const changed = events.find((event) => event.type === 'migration.changed');
    expect(changed).toBeTruthy();
    expect(changed!.payload).toMatchObject({
      phase: 'done',
      token: preview.token,
      created: [MIG_1, MIG_2],
      skipped: [],
      conflicts: [MIG_CONFLICT],
    });
    expect(confirm.library.glossary.createdBatches).toBe(1);
    expect(confirm.library.voiceprints.createdProfiles).toBe(1);
    off();
  });
});
