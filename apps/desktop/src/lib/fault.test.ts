import { describe, expect, it } from 'vitest';
import {
  NEEDS_CONFIRMATION_HINT,
  NEEDS_CONFIRMATION_RETRY_MESSAGE,
  failureBannerMessage,
  faultMessage,
  isNeedsConfirmation,
  needsConfirmationConfirmOptions,
} from './fault';

const backendDetail =
  '外部模型请求已发出，但未得到完整响应（HTTP 500，bailianFlash · qwen-plus，耗时 820 ms）。本次请求可能已产生费用，不会自动重发。';

describe('lib/fault · JOB-06 错误映射', () => {
  it('NEEDS_CONFIRMATION 明确说明可能已受理/计费、不自动重发、需重新同意，并保留后端详情', () => {
    const fault = { code: 'NEEDS_CONFIRMATION', message: backendDetail };
    expect(isNeedsConfirmation(fault)).toBe(true);
    const message = faultMessage(fault);
    expect(message).toContain(NEEDS_CONFIRMATION_HINT);
    expect(message).toContain('外部请求可能已被受理');
    expect(message).toContain('可能已产生费用');
    expect(message).toContain('不会自动重发');
    expect(message).toContain('重试前需重新确认外发同意');
    expect(message).toContain('bailianFlash · qwen-plus');
    expect(message).toContain('耗时 820 ms');
    expect(failureBannerMessage(fault)).toBe(message);
    expect(failureBannerMessage(fault)).not.toContain('从失败的步骤继续');
  });

  it('NO_CONSENT 与普通网络错误保留后端文案，不误用 NEEDS_CONFIRMATION 提示', () => {
    expect(isNeedsConfirmation({ code: 'NO_CONSENT', message: '未同意外发，未开始。' })).toBe(false);
    const noConsent = faultMessage({ code: 'NO_CONSENT', message: '未同意外发，未开始。' });
    expect(noConsent).toBe('未同意外发，未开始。');
    expect(noConsent).not.toContain('可能已产生费用');
    const network = failureBannerMessage({ code: 'NETWORK', message: '连接超时。' });
    expect(network).toBe('上次失败原因：连接超时。从失败的步骤继续，已完成的部分不会重做。');
  });

  it('重试确认弹窗说明新的外发同意与可能重复计费', () => {
    const options = needsConfirmationConfirmOptions('重试');
    expect(options.title).toBe('确认后重试？');
    expect(options.confirmLabel).toBe('确认并重试');
    expect(options.cancelLabel).toBe('取消');
    expect(options.message).toContain(NEEDS_CONFIRMATION_RETRY_MESSAGE);
    expect(options.message).toContain('可能重复计费');
    expect(options.message).toContain('重新确认外发同意');
    expect(options.icon).toBe('warning');
    expect(options.testId).toBe('needs-confirmation-retry-dialog');
    expect(needsConfirmationConfirmOptions('重新转写', '补充说明。').message).toContain('补充说明。');
  });
});
