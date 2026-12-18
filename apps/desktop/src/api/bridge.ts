// 与宿主通信的唯一入口。
// 生产构建（未设置 VITE_SJ_FIXTURE=1）只调用 Tauri invoke('dispatch') 与 listen('sj-event')；
// 没有 Tauri runtime 时显式返回错误，不回退假数据。
// fixture 只用于 UI 测试与截图（VITE_SJ_FIXTURE=1，见 .env.fixture 与 api/fixture.ts），不进入生产构建路径。
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { EventEnvelope, Fault, Result } from './contracts';
import { toFault, type AllPorts, type WindowKind } from './extensions';

/** 仅测试/截图构建为 true；生产构建中为 false，fixture 模块会被摇树移除。 */
export const IS_FIXTURE = import.meta.env.VITE_SJ_FIXTURE === '1';

export type CommandName = keyof AllPorts;

export interface DispatchRequest<K extends CommandName = CommandName> {
  apiVersion: 1;
  command: K;
  requestId: string;
  expectedRevision?: number;
  payload: AllPorts[K]['input'];
}

export const NO_RUNTIME_MESSAGE = '未连接到声迹桌面服务。请从声迹应用启动，或检查声迹是否正在运行。';

export function isTauriRuntime(): boolean {
  if (typeof window === 'undefined') return false;
  const w = window as unknown as Record<string, unknown>;
  return '__TAURI_INTERNALS__' in w || '__TAURI__' in w;
}

export function makeRequestId(): string {
  try {
    if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') return crypto.randomUUID();
  } catch {
    /* ignore */
  }
  return `req-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

function runtimeFault(message = NO_RUNTIME_MESSAGE): Fault {
  return toFault({ code: 'NO_RUNTIME', message, retryable: true, retained: [] });
}

function transportFault(error: unknown): Fault {
  const raw = typeof error === 'string' ? error : error instanceof Error ? error.message : '';
  if (/not found|unknown command|no such command|未找到.*命令/i.test(raw)) {
    return toFault({
      code: 'UNSUPPORTED_COMMAND',
      message: '当前后端版本不支持这项操作，请更新声迹后重试。',
      retryable: false,
      retained: [],
    });
  }
  return toFault({
    code: 'RUNTIME_ERROR',
    message: '无法连接声迹服务，请稍后重试。',
    retryable: true,
    retained: [],
  });
}

async function loadFixture() {
  // 仅在 fixture 模式动态加载；该分支在生产构建中被静态常量折叠删除。
  return import('./fixture');
}

export async function invokePort<K extends CommandName>(
  command: K,
  payload: AllPorts[K]['input'],
  expectedRevision?: number,
): Promise<Result<AllPorts[K]['output']>> {
  const request: DispatchRequest<K> = {
    apiVersion: 1,
    command,
    requestId: makeRequestId(),
    ...(expectedRevision !== undefined ? { expectedRevision } : {}),
    payload,
  };

  if (IS_FIXTURE) {
    try {
      const mod = await loadFixture();
      return (await mod.fixtureDispatch(request)) as Result<AllPorts[K]['output']>;
    } catch (error) {
      return { ok: false, error: toFault({ code: 'FIXTURE_ERROR', message: '演示数据没有正常加载，请刷新重试。', retained: [] }) };
    }
  }

  if (!isTauriRuntime()) {
    return { ok: false, error: runtimeFault() };
  }

  try {
    const result = await invoke<Result<AllPorts[K]['output']>>('dispatch', { request });
    if (!result || typeof result !== 'object' || !('ok' in result)) {
      return { ok: false, error: toFault({ code: 'BAD_RESPONSE', message: '声迹服务返回了无法识别的结果，请重试。', retryable: true }) };
    }
    if (!result.ok) {
      return { ok: false, error: toFault(result.error, '操作未完成，请重试。') };
    }
    return result;
  } catch (error) {
    return { ok: false, error: transportFault(error) };
  }
}

/** 扩展命令（后端暂未实现时返回 UNSUPPORTED_COMMAND）。 */
export async function invokeExtension<K extends 'guide.dismiss' | 'clipboard.copyText'>(
  command: K,
  payload: AllPorts[K]['input'],
): Promise<Result<AllPorts[K]['output']>> {
  return invokePort(command, payload);
}

export async function subscribeEvents(listener: (event: EventEnvelope<unknown>) => void): Promise<() => void> {
  if (IS_FIXTURE) {
    try {
      const mod = await loadFixture();
      return mod.fixtureSubscribe(listener);
    } catch {
      return () => {};
    }
  }
  if (!isTauriRuntime()) return () => {};
  try {
    const unlisten = await listen<EventEnvelope<unknown>>('sj-event', (event) => {
      const envelope = event.payload;
      if (envelope && typeof envelope === 'object' && typeof (envelope as EventEnvelope<unknown>).seq === 'number') {
        listener(envelope as EventEnvelope<unknown>);
      }
    });
    return typeof unlisten === 'function' ? unlisten : () => {};
  } catch {
    return () => {};
  }
}

/**
 * 关闭当前窗口。仅用于独立的图片灯箱窗口（Esc/关闭/最后一张删除后）；
 * 主窗关闭到托盘、设置/资料库的销毁由宿主窗口逻辑处理，前端不调用。
 */
export async function closeOwnWindow(): Promise<void> {
  if (IS_FIXTURE) {
    try {
      window.close();
    } catch {
      /* ignore */
    }
    return;
  }
  if (!isTauriRuntime()) return;
  try {
    await getCurrentWindow().close();
  } catch {
    /* ignore */
  }
}

function normalizeLabel(label: string | null | undefined): WindowKind | null {
  if (!label) return null;
  const clean = label.trim().toLowerCase();
  if (clean === 'main' || clean === 'hud' || clean === 'preferences' || clean === 'library' || clean === 'lightbox' || clean === 'shutter') return clean;
  if (clean === 'settings' || clean === 'prefs') return 'preferences';
  if (clean === 'glossary' || clean === 'voice') return 'library';
  return null;
}

export function getQuery(): URLSearchParams {
  if (typeof window === 'undefined') return new URLSearchParams();
  return new URLSearchParams(window.location.search);
}

/** 通过 ?win= 识别窗口；取不到时用 Tauri 窗口 label；再取不到为 main。 */
export function detectWindowKind(): WindowKind {
  const fromQuery = normalizeLabel(getQuery().get('win'));
  if (fromQuery) return fromQuery;
  try {
    if (isTauriRuntime()) {
      const fromLabel = normalizeLabel(getCurrentWindow().label);
      if (fromLabel) return fromLabel;
    }
  } catch {
    /* 非 Tauri 环境 */
  }
  return 'main';
}

/** 仅拖动 HUD 空白区时调用；其他窗口 API 不直接使用。 */
export async function startWindowDrag(): Promise<void> {
  if (IS_FIXTURE) return;
  try {
    const win = getCurrentWindow();
    if (typeof win.startDragging === 'function') await win.startDragging();
  } catch {
    /* 拖动失败不影响按钮操作 */
  }
}

/** 主窗请求后端打开/聚焦设置或资料库独立窗口。 */
export async function activateWindow(target: { name: 'settings' | 'library'; tab?: string }): Promise<Result<{ accepted: boolean }>> {
  return invokePort('app.activate', {
    target: { name: target.name === 'settings' ? 'settings' : 'library', ...(target.tab ? { tab: target.tab } : {}) },
  });
}
