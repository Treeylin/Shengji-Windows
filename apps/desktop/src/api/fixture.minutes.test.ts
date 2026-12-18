import { describe, expect, it, vi } from 'vitest';

type Call = (command: string, payload: unknown) => Promise<{ ok: boolean; data?: unknown; error?: { code: string; message: string } }>;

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

function okData(res: { ok: boolean; data?: unknown; error?: { code: string; message: string } }): any {
  expect(res.ok, JSON.stringify(res.error)).toBe(true);
  return res.data;
}

function errorOf(res: { ok: boolean; data?: unknown; error?: { code: string; message: string } }): { code: string; message: string } {
  expect(res.ok).toBe(false);
  return res.error!;
}

async function reviewContext(call: Call): Promise<{ meetingId: string; docId: string }> {
  const list = okData(await call('meeting.list', { query: '', offset: 0, limit: 100 }));
  const meeting = list.items.find((m: any) => m.title === '新品设计评审') ?? list.items[0];
  const detail = okData(await call('meeting.open', { meetingId: meeting.id }));
  return { meetingId: meeting.id, docId: detail.activeDoc.id };
}

async function history(call: Call, meetingId: string): Promise<any[]> {
  return okData(await call('minutes.history', { meetingId }));
}

async function waitForMinutesJob(call: Call, jobId: string, timeoutMs = 6000): Promise<any> {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    const jobs = okData(await call('jobs.get', {}));
    const job = jobs.find((item: any) => item.id === jobId);
    if (job && ['complete', 'failed', 'cancelled'].includes(job.stage)) return job;
    await new Promise((resolve) => setTimeout(resolve, 40));
  }
  throw new Error(`minutes job ${jobId} timed out`);
}

describe('fixture · AI-04 重新生成 / 候选 / 采用 / stale', () => {
  it('manualText 重新生成得到非 active 候选；采用后候选成为 active，旧版保留历史', async () => {
    const call = await load('?win=preferences');
    const { meetingId, docId } = await reviewContext(call);

    const initial = okData(await call('minutes.read', { meetingId }));
    expect(initial).toMatchObject({ active: true, current: true, stale: false });
    expect(await history(call, meetingId)).toHaveLength(1);

    // 来源变化（新增笔记）只把当前 active 标为 stale。
    okData(
      await call('timeline.note', {
        meetingId,
        text: '补充一条笔记',
        anchor: { positionMs: 5000 },
      }),
    );
    expect(okData(await call('minutes.read', { meetingId }))).toMatchObject({
      id: initial.id,
      active: true,
      current: true,
      stale: true,
    });

    // 人工补充保留编辑前历史：新 active 版本，旧版保留在历史中。
    const edited = okData(await call('minutes.edit', { summaryId: initial.id, manualText: '人工补充内容' }));
    expect(edited.id).not.toBe(initial.id);
    expect(edited.revision).toBeGreaterThan(initial.revision);
    expect(edited).toMatchObject({ active: true, current: true, stale: true, manualText: '人工补充内容' });
    const afterEdit = await history(call, meetingId);
    expect(afterEdit.filter((m: any) => m.active === true)).toHaveLength(1);
    expect(afterEdit.find((m: any) => m.id === initial.id)).toMatchObject({
      active: false,
      current: false,
      stale: false,
    });
    expect(afterEdit.find((m: any) => m.id === initial.id)?.manualText).toBeUndefined();

    // 重新生成：当前 active 有 manualText → 新结果是非 active 候选，不切换当前显示。
    const job = okData(
      await call('minutes.generate', {
        meetingId,
        versionId: docId,
        templateId: 'skill-general',
      }),
    );
    const finished = await waitForMinutesJob(call, job.id);
    expect(finished.stage).toBe('complete');
    const stillActive = okData(await call('minutes.read', { meetingId }));
    expect(stillActive).toMatchObject({
      id: edited.id,
      active: true,
      current: true,
      stale: true,
      manualText: '人工补充内容',
    });
    const withCandidate = await history(call, meetingId);
    expect(withCandidate.filter((m: any) => m.active === true)).toHaveLength(1);
    const candidate = withCandidate.find((m: any) => m.id !== edited.id && m.revision > edited.revision);
    expect(candidate).toBeTruthy();
    expect(candidate).toMatchObject({
      active: false,
      current: false,
      stale: false,
    });
    expect(candidate.manualText).toBeUndefined();
    expect(candidate.id).not.toBe(edited.id);

    // 采用候选：候选成为 active；旧 active 变为历史；stale 清掉。
    const adopted = okData(await call('minutes.adopt', { summaryId: candidate.id }));
    expect(adopted).toMatchObject({
      id: candidate.id,
      active: true,
      current: true,
      stale: false,
    });
    expect(adopted.manualText).toBeUndefined();
    expect(okData(await call('minutes.read', { meetingId }))).toMatchObject({
      id: candidate.id,
      active: true,
      stale: false,
    });
    const afterAdopt = await history(call, meetingId);
    expect(afterAdopt.filter((m: any) => m.active === true)).toHaveLength(1);
    expect(afterAdopt.filter((m: any) => m.active === true)[0].id).toBe(candidate.id);
    expect(afterAdopt.find((m: any) => m.id === edited.id)).toMatchObject({
      active: false,
      current: false,
      stale: false,
      manualText: '人工补充内容',
    });
    expect(afterAdopt.find((m: any) => m.id === candidate.id)).toMatchObject({ active: true, stale: false });

    // 采用当前版本 / 不存在的版本分别返回 INVALID_REQUEST / NOT_FOUND。
    expect(errorOf(await call('minutes.adopt', { summaryId: candidate.id })).code).toBe('INVALID_REQUEST');
    expect(errorOf(await call('minutes.adopt', { summaryId: 'missing-summary' })).code).toBe('NOT_FOUND');
  }, 12000);

  it('owner 修改保留编辑前历史；切换 Skill 只把 active 标为 stale', async () => {
    const call = await load('?win=preferences');
    const { meetingId, docId } = await reviewContext(call);
    const initial = okData(await call('minutes.read', { meetingId }));

    // 标题/显示名、人工补充与负责人都不改变 stale（与后端 freshness 快照一致）。
    okData(await call('meeting.rename', { meetingId, title: '新品设计评审（已改名）' }));
    expect(okData(await call('minutes.read', { meetingId }))).toMatchObject({ id: initial.id, stale: false });
    okData(await call('speaker.save', { versionId: docId, speakerId: 'spk-lin', name: '林晨老师' }));
    expect(okData(await call('minutes.read', { meetingId }))).toMatchObject({ id: initial.id, stale: false });

    const edited = okData(await call('minutes.edit', { summaryId: initial.id, manualText: '人工补充内容' }));

    const owned = okData(
      await call('minutes.owner', {
        summaryId: edited.id,
        changes: [{ taskId: 'task-1', operation: 'set', speakerIds: ['spk-lin'] }],
      }),
    );
    expect(owned.id).not.toBe(edited.id);
    expect(owned.revision).toBeGreaterThan(edited.revision);
    expect(owned).toMatchObject({ active: true, current: true, stale: false, manualText: '人工补充内容' });
    expect(owned.tasks.find((t: any) => t.id === 'task-1')).toMatchObject({
      ownerState: 'manual',
      owners: ['spk-lin'],
    });
    const afterOwner = await history(call, meetingId);
    expect(afterOwner.filter((m: any) => m.active === true)).toHaveLength(1);
    expect(afterOwner.find((m: any) => m.id === edited.id)).toMatchObject({
      active: false,
      current: false,
      stale: false,
      manualText: '人工补充内容',
    });
    expect(afterOwner.find((m: any) => m.id === edited.id)?.tasks.find((t: any) => t.id === 'task-1')).toMatchObject({
      ownerState: 'candidate',
    });

    // 旧版只读：对历史版本调用 edit/owner 会被拒绝。
    expect(errorOf(await call('minutes.edit', { summaryId: initial.id, manualText: 'x' })).code).toBe('STALE_REVISION');
    expect(
      errorOf(
        await call('minutes.owner', {
          summaryId: initial.id,
          changes: [{ taskId: 'task-1', operation: 'restoreAuto', speakerIds: [] }],
        }),
      ).code,
    ).toBe('STALE_REVISION');

    // 切换当前 Skill → 当前 active stale=true；历史版本 stale=false。
    okData(await call('skill.activate', { templateId: 'skill-complete' }));
    expect(okData(await call('minutes.read', { meetingId }))).toMatchObject({
      id: owned.id,
      active: true,
      stale: true,
    });
    const afterSwitch = await history(call, meetingId);
    expect(afterSwitch.find((m: any) => m.id === owned.id)).toMatchObject({ active: true, stale: true });
    for (const old of afterSwitch.filter((m: any) => m.id !== owned.id)) {
      expect(old).toMatchObject({ active: false, stale: false });
    }
  }, 12000);

  it('无 manualText 重新生成：新结果直接成为 active，旧版停用并保留历史', async () => {
    const call = await load('?win=preferences');
    const { meetingId, docId } = await reviewContext(call);
    const initial = okData(await call('minutes.read', { meetingId }));
    expect(initial.manualText).toBeUndefined();

    const job = okData(
      await call('minutes.generate', {
        meetingId,
        versionId: docId,
        templateId: 'skill-general',
      }),
    );
    expect((await waitForMinutesJob(call, job.id)).stage).toBe('complete');
    const active = okData(await call('minutes.read', { meetingId }));
    expect(active.id).not.toBe(initial.id);
    expect(active.revision).toBeGreaterThan(initial.revision);
    expect(active).toMatchObject({ active: true, current: true, stale: false });
    expect(active.manualText).toBeUndefined();

    const all = await history(call, meetingId);
    expect(all.filter((m: any) => m.active === true)).toHaveLength(1);
    expect(all.find((m: any) => m.id === active.id)).toMatchObject({ active: true, stale: false });
    expect(all.find((m: any) => m.id === initial.id)).toMatchObject({
      active: false,
      current: false,
      stale: false,
    });
  }, 12000);
});
