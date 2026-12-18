import '@testing-library/jest-dom/vitest';
import { cleanup } from '@testing-library/react';
import { afterEach } from 'vitest';
import { resetEscapeStackForTests } from '@/lib/escape';

afterEach(() => {
  cleanup();
  resetEscapeStackForTests();
  try {
    window.getSelection()?.removeAllRanges();
  } catch {
    /* ignore */
  }
  document.body.removeAttribute('data-guide-open');
  document.body.classList.remove('lightbox-open');
  document.body.removeAttribute('data-window');
  document.documentElement.removeAttribute('data-window');
});

// jsdom 没有实现 ResizeObserver；Guide / MeetingPage 会用到。
if (typeof globalThis.ResizeObserver === 'undefined') {
  class ResizeObserverStub {
    observe(): void {
      /* noop */
    }
    unobserve(): void {
      /* noop */
    }
    disconnect(): void {
      /* noop */
    }
  }
  (globalThis as unknown as { ResizeObserver: typeof ResizeObserver }).ResizeObserver = ResizeObserverStub as unknown as typeof ResizeObserver;
}

if (typeof globalThis.requestAnimationFrame === 'undefined') {
  (globalThis as unknown as { requestAnimationFrame: (cb: FrameRequestCallback) => number }).requestAnimationFrame = (cb) =>
    window.setTimeout(() => cb(Date.now()), 0) as unknown as number;
  (globalThis as unknown as { cancelAnimationFrame: (id: number) => void }).cancelAnimationFrame = (id) => window.clearTimeout(id);
}

// jsdom 的 HTMLElement.prototype.scrollIntoView 未实现；MeetingPage / 引导会调用。
if (typeof Element !== 'undefined' && !Element.prototype.scrollIntoView) {
  Element.prototype.scrollIntoView = function scrollIntoView(): void {
    /* noop */
  };
}

if (typeof window !== 'undefined' && !window.matchMedia) {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    onchange: null,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
    addListener: () => undefined,
    removeListener: () => undefined,
    dispatchEvent: () => false,
  })) as unknown as typeof window.matchMedia;
}
