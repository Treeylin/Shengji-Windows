import { describe, expect, it, vi } from 'vitest';

type Envelope = { ok: boolean; data?: unknown; error?: { code: string; message: string } };
type Call = (command: string, payload: unknown) => Promise<Envelope>;

async function load(search: string): Promise<Call> {
  window.history.replaceState({}, '', `/${search}`);
  (globalThis as { __SJ_FIXTURE_READY__?: boolean }).__SJ_FIXTURE_READY__ = undefined;
  vi.resetModules();
  const mod = await import('@/api/fixture');
  return (command, payload) =>
    mod.fixtureDispatch({ apiVersion: 1, command, requestId: `test-${command}`, payload }) as Promise<Envelope>;
}

function okData(res: Envelope): any {
  expect(res.ok, JSON.stringify(res.error)).toBe(true);
  return res.data;
}

function errorOf(res: Envelope): { code: string; message: string } {
  expect(res.ok).toBe(false);
  return res.error!;
}

async function reviewContext(call: Call): Promise<{ meetingId: string; docId: string }> {
  const list = okData(await call('meeting.list', { query: '', offset: 0, limit: 100 }));
  const meeting = list.items.find((m: any) => m.title === '新品设计评审') ?? list.items[0];
  const detail = okData(await call('meeting.open', { meetingId: meeting.id }));
  return { meetingId: meeting.id, docId: detail.activeDoc.id };
}

async function waitForJob(call: Call, jobId: string, timeoutMs = 7000): Promise<any> {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    const jobs = okData(await call('jobs.get', {}));
    const job = jobs.find((item: any) => item.id === jobId);
    if (job && ['complete', 'failed', 'cancelled'].includes(job.stage)) return job;
    await new Promise((resolve) => setTimeout(resolve, 40));
  }
  throw new Error(`job ${jobId} timed out`);
}

describe('fixture · JOB-06 NEEDS_CONFIRMATION', () => {
  it('转写失败 NEEDS_CONFIRMATION：旧同意/无同意重试被拒，失败后新同意才可重试完成', async () => {
    const call = await load('?win=preferences&fail=needs-confirm-transcribe');
    const { meetingId } = await reviewContext(call);

    const oldConsent = okData(
      await call('consent.issue', { purpose: 'transcription', target: 'qwen', scope: '音轨发送至阿里云百炼' }),
    );
    const job = okData(
      await call('jobs.enqueue', { meetingId, model: 'qwen', mode: 'transcript', consentId: oldConsent }),
    );
    const failed = await waitForJob(call, job.id);
    expect(failed).toMatchObject({ stage: 'failed', attempt: 1 });
    expect(failed.error.code).toBe('NEEDS_CONFIRMATION');
    expect(failed.error.message).toContain('qwen-audio-3.1-asr-flash-filetrans');
    expect(failed.error.message).toContain('耗时 820 ms');

    // 无新同意 / 失败前的旧同意：都保持 NEEDS_CONFIRMATION，不重发、不推进 attempt。
    expect(errorOf(await call('jobs.retry', { jobId: job.id })).code).toBe('NEEDS_CONFIRMATION');
    expect(errorOf(await call('jobs.retry', { jobId: job.id, consentId: oldConsent })).code).toBe('NEEDS_CONFIRMATION');
    const stillFailed = okData(await call('jobs.get', {})).find((item: any) => item.id === job.id);
    expect(stillFailed).toMatchObject({ stage: 'failed', attempt: 1 });

    // 失败后签发的新同意：重试 attempt 2 并完成。
    const freshConsent = okData(
      await call('consent.issue', { purpose: 'transcription', target: 'qwen', scope: '音轨发送至阿里云百炼' }),
    );
    const retried = okData(await call('jobs.retry', { jobId: job.id, consentId: freshConsent }));
    expect(retried).toMatchObject({ stage: 'queued', attempt: 2 });
    const done = await waitForJob(call, job.id);
    expect(done).toMatchObject({ stage: 'complete', attempt: 2 });
    expect(done.error).toBeUndefined();
  }, 12000);

  it('纪要失败 NEEDS_CONFIRMATION：旧同意被拒；新同意后重新生成完成（UI 走 minutes.generate）', async () => {
    const call = await load('?win=preferences&fail=needs-confirm-minutes');
    const { meetingId, docId } = await reviewContext(call);
    const target = 'dashscope.aliyuncs.com';
    const oldConsent = okData(await call('consent.issue', { purpose: 'summary', target, scope: '云纪要外发' }));
    const first = okData(
      await call('minutes.generate', {
        meetingId,
        versionId: docId,
        templateId: 'skill-general',
        consentId: oldConsent,
      }),
    );
    const failed = await waitForJob(call, first.id);
    expect(failed).toMatchObject({ stage: 'failed', attempt: 1 });
    expect(failed.error.code).toBe('NEEDS_CONFIRMATION');
    expect(failed.error.message).toContain('bailianFlash · qwen-plus');
    expect(failed.error.message).toContain('耗时 820 ms');

    expect(errorOf(await call('jobs.retry', { jobId: first.id })).code).toBe('NEEDS_CONFIRMATION');
    expect(errorOf(await call('jobs.retry', { jobId: first.id, consentId: oldConsent })).code).toBe('NEEDS_CONFIRMATION');
    expect(okData(await call('jobs.get', {})).find((item: any) => item.id === first.id)).toMatchObject({
      stage: 'failed',
      attempt: 1,
    });

    const freshConsent = okData(await call('consent.issue', { purpose: 'summary', target, scope: '云纪要外发' }));
    const before = okData(await call('minutes.read', { meetingId }));
    const retriedGenerate = okData(
      await call('minutes.generate', {
        meetingId,
        versionId: docId,
        templateId: 'skill-general',
        consentId: freshConsent,
      }),
    );
    const done = await waitForJob(call, retriedGenerate.id);
    expect(done).toMatchObject({ stage: 'complete', attempt: 1 });
    const after = okData(await call('minutes.read', { meetingId }));
    expect(after.id).not.toBe(before.id);
    expect(after).toMatchObject({ active: true, stale: false });
    expect(okData(await call('minutes.history', { meetingId })).filter((m: any) => m.active === true)).toHaveLength(1);
  }, 12000);
});
