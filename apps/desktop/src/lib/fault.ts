import type { Fault } from '@/api/contracts';

type FaultLike = { code?: string | null; message?: string | null } | null | undefined;

export const NEEDS_CONFIRMATION_HINT =
  '外部请求可能已被受理，可能已产生费用；不会自动重发。重试前需重新确认外发同意。';
export const NEEDS_CONFIRMATION_RETRY_MESSAGE =
  '上次外部请求可能已被受理，继续会再次发送并可能重复计费；需要重新确认外发同意后才会重试。';

export function isNeedsConfirmation(fault: FaultLike): boolean {
  return fault?.code === 'NEEDS_CONFIRMATION';
}

/**
 * 统一把 Fault 转成用户可见文案：
 * - NEEDS_CONFIRMATION：明确说明可能已受理/计费、不自动重发、需重新同意，并保留后端细节；
 * - NO_CONSENT 与普通网络/权限错误保留后端 message，不与 NEEDS_CONFIRMATION 混用。
 */
export function faultMessage(fault: FaultLike, fallback = '操作未完成，请重试。'): string {
  if (!fault) return fallback;
  const detail = (fault.message ?? '').trim();
  if (isNeedsConfirmation(fault)) {
    return `${NEEDS_CONFIRMATION_HINT}${detail ? ` 详情：${detail}` : ''}`;
  }
  return detail || fallback;
}

/** 转写失败横幅：普通失败保留“从失败步骤继续”的说明；NEEDS_CONFIRMATION 用专门文案。 */
export function failureBannerMessage(fault: FaultLike, fallback = '操作未完成，请重试。'): string {
  if (isNeedsConfirmation(fault)) return faultMessage(fault, fallback);
  const detail = (fault?.message?.trim() || fallback).replace(/[。.!！?？]+$/, '');
  return `上次失败原因：${detail}。从失败的步骤继续，已完成的部分不会重做。`;
}

/** NEEDS_CONFIRMATION 的重试确认弹窗（新的外发同意 + 可能重复计费）。 */
export function needsConfirmationConfirmOptions(actionLabel = '重试', extraMessage?: string): {
  title: string;
  message: string;
  confirmLabel: string;
  cancelLabel: string;
  tone: 'primary' | 'danger';
  icon: 'warning';
  testId: string;
} {
  return {
    title: `确认后${actionLabel}？`,
    message: `${NEEDS_CONFIRMATION_RETRY_MESSAGE}${extraMessage ? ` ${extraMessage}` : ''}`,
    confirmLabel: `确认并${actionLabel}`,
    cancelLabel: '取消',
    tone: 'danger',
    icon: 'warning',
    testId: 'needs-confirmation-retry-dialog',
  };
}

/** 保留类型关联，避免调用方误传完整 Fault 之外的结构。 */
export type NeedsConfirmationFault = Pick<Fault, 'code' | 'message'>;
