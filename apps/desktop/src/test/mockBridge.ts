import { vi } from 'vitest';

/**
 * 组件测试用的 bridge 替身。测试里通过 vi.mock('@/api/bridge', ...) 使用，
 * 所有网络调用都由测试自行用 vi.mocked(invokePort) 控制。
 */
export function bridgeMock() {
  return {
    IS_FIXTURE: true,
    invokePort: vi.fn(),
    invokeExtension: vi.fn(async () => ({
      ok: false as const,
      error: { code: 'UNSUPPORTED_COMMAND', message: '测试环境未实现该扩展命令。', retryable: false, retained: [] },
    })),
    subscribeEvents: vi.fn(async () => () => undefined),
    detectWindowKind: vi.fn(() => 'main'),
    getQuery: vi.fn(() => new URLSearchParams()),
    startWindowDrag: vi.fn(async () => undefined),
    activateWindow: vi.fn(async () => undefined),
    closeOwnWindow: vi.fn(async () => undefined),
    isTauriRuntime: vi.fn(() => false),
    NO_RUNTIME_MESSAGE: '未连接到声迹桌面服务。',
    makeRequestId: vi.fn(() => 'req-test'),
  };
}
