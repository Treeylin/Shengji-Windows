import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { useAppStore } from '@/store/app';
import { Icon } from '@/components/icons';
import { KeyCaps, cx } from '@/components/ui';

interface GuideStepDef {
  title: string;
  body: string;
  anchor?: 'record-start' | 'library' | 'settings';
  demo: JSX.Element;
}

const TOTAL = 8;

function Dots({ step }: { step: number }): JSX.Element {
  return (
    <div className="guide-dots" aria-hidden="true">
      {Array.from({ length: TOTAL }, (_, index) => (
        <span key={index} className={cx('guide-dot', index + 1 === step && 'is-current', index + 1 < step && 'is-done')} />
      ))}
    </div>
  );
}

function GuideCard({
  step,
  title,
  body,
  demo,
  onClose,
  onPrev,
  onNext,
  onLibrary,
  onSettings,
  nextRef,
}: {
  step: number;
  title: string;
  body: string;
  demo: JSX.Element;
  onClose: () => void;
  onPrev: () => void;
  onNext: () => void;
  onLibrary: () => void;
  onSettings: () => void;
  nextRef: React.RefObject<HTMLButtonElement>;
}): JSX.Element {
  return (
    <div className="guide-card" role="document">
      <div className="guide-card-top">
        <span className="guide-progress">功能向导 · {step}/{TOTAL}</span>
        <button type="button" className="guide-close" aria-label="关闭向导" data-testid="guide-close" onClick={onClose}>
          <Icon name="x" size={16} />
        </button>
      </div>
      <div className="guide-step-body">
        <h2 className="guide-title">{title}</h2>
        <p className="guide-text">{body}</p>
        <div className="guide-demo">{demo}</div>
      </div>
      {step === 7 || step === 8 ? (
        <div className="guide-shortcut">
          <button type="button" className="link-btn" onClick={step === 7 ? onLibrary : onSettings} data-testid={step === 7 ? 'guide-open-library' : 'guide-open-settings'}>
            {step === 7 ? '打开资料库' : '打开设置'}
          </button>
        </div>
      ) : null}
      <div className="guide-foot">
        {step < TOTAL ? (
          <button type="button" className="link-btn guide-skip" data-testid="guide-skip" onClick={onClose}>
            跳过向导
          </button>
        ) : (
          <span />
        )}
        <div className="guide-nav">
          {step > 1 ? (
            <button type="button" className="guide-btn guide-btn-secondary" data-testid="guide-prev" onClick={onPrev}>
              上一步
            </button>
          ) : null}
          <button ref={nextRef} type="button" className="guide-btn guide-btn-primary" data-testid="guide-next" onClick={onNext}>
            {step === TOTAL ? '完成' : '下一步'}
          </button>
        </div>
      </div>
      <Dots step={step} />
    </div>
  );
}

export function Guide(): JSX.Element | null {
  const guideStep = useAppStore((s) => s.guideStep);
  const route = useAppStore((s) => s.route);
  const closeGuide = useAppStore((s) => s.closeGuide);
  const openGuide = useAppStore((s) => s.openGuide);
  const openLibrary = useAppStore((s) => s.openLibrary);
  const openSettings = useAppStore((s) => s.openSettings);
  const [rect, setRect] = useState<{ left: number; top: number; width: number; height: number } | null>(null);
  const [viewport, setViewport] = useState({ w: 1280, h: 800 });
  const cardRef = useRef<HTMLDivElement>(null);
  const nextRef = useRef<HTMLButtonElement>(null);
  const previousFocus = useRef<Element | null>(null);
  const step = guideStep ?? 1;
  const open = guideStep !== null;

  const defs = useMemo<GuideStepDef[]>(
    () => [
      {
        title: '一键开始录音',
        body: '点「开始录音」，或在其他应用里按 Ctrl+Shift+E。首次使用请允许麦克风访问，录音前请征得参会人同意。',
        anchor: 'record-start',
        demo: (
          <div className="guide-demo-inner guide-demo-record">
            <div className="guide-demo-meeting">
              <span className="guide-demo-meeting-title">示例会议 · 新品评审</span>
              <span className="guide-demo-meeting-meta">今天 10:00 · 飞书会议</span>
            </div>
            <span className="guide-demo-record-btn">
              <span className="guide-demo-record-dot" />
              开始录音
            </span>
            <div className="guide-demo-hotkey">
              或在任何应用里按 <KeyCaps combo="Ctrl+Shift+E" />
            </div>
          </div>
        ),
      },
      {
        title: '悬浮条陪你录完整场',
        body: '开始后，桌面会浮着一条小工具条：标记重点、截图、记一笔、结束。可以拖动到顺手的位置。',
        demo: (
          <div className="guide-demo-inner guide-demo-hud">
            <div className="guide-mini-hud">
              <Icon name="star" size={16} />
              <Icon name="camera" size={16} />
              <Icon name="expand" size={16} />
              <span className="guide-mini-stop" />
            </div>
            <div className="guide-demo-caption">点中间的展开按钮，可以看时间、记笔记；悬停左上角可以暂时收起。</div>
          </div>
        ),
      },
      {
        title: '截图，留住屏幕上的关键信息',
        body: '点悬浮条或录音页的「截图」，会截取鼠标所在的屏幕，时间点自动对齐到录音。会后在逐字稿和纪要里都能看到。',
        demo: (
          <div className="guide-demo-inner guide-demo-shot">
            <div className="guide-shot-screen">
              <div className="guide-shot-slide">
                <div className="guide-shot-bar" />
                <div className="guide-shot-line" />
                <div className="guide-shot-line is-short" />
                <div className="guide-shot-blocks">
                  <span />
                  <span />
                  <span />
                </div>
              </div>
              <div className="guide-shot-card">
                <Icon name="camera" size={13} />
                截图 · 00:05
              </div>
            </div>
          </div>
        ),
      },
      {
        title: '笔记和星标，只记最要紧的',
        body: '点「记一笔」写下要点；重要时刻按星标。会后只听重点时，会播放每个标记前 8 秒到后 12 秒。',
        demo: (
          <div className="guide-demo-inner guide-demo-note">
            <div className="guide-mini-note">
              <span className="guide-mini-time">00:08</span>
              <Icon name="note" size={13} />
              <span>夜间亮度降低 50%</span>
            </div>
            <div className="guide-mini-highlight">
              <span className="guide-mini-time">00:12</span>
              <Icon name="starFilled" size={13} />
              <span>重点</span>
              <span className="guide-mini-rule" />
              <span>回听前后</span>
            </div>
          </div>
        ),
      },
      {
        title: '逐字回听，改对人名',
        body: '点击任意一句从那里回听；拖动选中文字后松手不会播放。点句首名字可改名、合并说话人，或只改这一段。',
        demo: (
          <div className="guide-demo-inner guide-demo-sentence">
            <div className="guide-mini-sentence">
              <span className="guide-mini-avatar">林</span>
              <span className="guide-mini-name">林晨</span>
              <span className="guide-mini-time">00:00:12</span>
            </div>
            <div className="guide-mini-text">
              这批样机，<span className="guide-mini-selected">许宁负责</span>，周五寄出。
            </div>
            <div className="guide-demo-caption">拖选文字后松手不会播放；单击句子空白处从这句开始回听。</div>
          </div>
        ),
      },
      {
        title: 'AI 纪要，每条都有依据',
        body: '会后自动整理摘要、结论、行动项和待确认事项；蓝色时间点可以跳回原话，负责人由你核对。',
        demo: (
          <div className="guide-demo-inner guide-demo-minutes">
            <div className="guide-mini-minutes-title">新品设计评审</div>
            <div className="guide-mini-minutes-line">
              <span className="guide-mini-blue">00:12</span>
              许宁负责这批样机，周五寄出。
            </div>
            <div className="guide-mini-minutes-line">
              <span className="guide-mini-blue">00:08</span>
              夜间模式亮度降低 50%。
            </div>
            <div className="guide-mini-check">
              <span className="guide-mini-person">许宁</span>
              <span>确认候选</span>
            </div>
          </div>
        ),
      },
      {
        title: '让声迹记住熟悉的声音',
        body: '在资料库里管理本机声纹和会议术语库；确认过的说话人可以选择「记住声音」，下次自动认出来。',
        anchor: 'library',
        demo: (
          <div className="guide-demo-inner guide-demo-two">
            <div className="guide-mini-panel">
              <Icon name="personWave" size={17} />
              <span className="guide-mini-panel-name">本机声纹</span>
              <span className="guide-mini-panel-desc">记住「我」和常出现的说话人</span>
            </div>
            <div className="guide-mini-panel">
              <Icon name="bookOpen" size={17} />
              <span className="guide-mini-panel-name">会议术语库</span>
              <span className="guide-mini-panel-desc">统一产品名、项目和常用说法</span>
            </div>
          </div>
        ),
      },
      {
        title: '按你的习惯设置声迹',
        body: '在设置里改默认转写模型、录完后动作、快捷键、归档位置和权限。',
        anchor: 'settings',
        demo: (
          <div className="guide-demo-inner guide-demo-settings">
            <div className="guide-mini-tabs">
              <span className="is-active">通用</span>
              <span>转写与纪要</span>
              <span>纪要 Skill</span>
              <span>归档与集成</span>
              <span>权限</span>
            </div>
            <div className="guide-mini-setting-row">
              <span>录完后</span>
              <span className="guide-mini-select">转写并整理纪要</span>
            </div>
            <div className="guide-mini-setting-row">
              <span>开始/结束录音</span>
              <KeyCaps combo="Ctrl+Shift+E" />
            </div>
          </div>
        ),
      },
    ],
    [],
  );

  const def = defs[Math.min(defs.length, Math.max(0, step)) - 1];

  const measure = useCallback(() => {
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    setViewport({ w: vw, h: vh });
    if (!open || !def) {
      setRect(null);
      return;
    }
    let selector: string | null = null;
    if (def.anchor === 'record-start') {
      if (route.name === 'home') selector = '[data-guide-anchor="record-start"]';
    } else if (def.anchor === 'library') {
      selector = '[data-guide-anchor="library"]';
    } else if (def.anchor === 'settings') {
      selector = '[data-guide-anchor="settings"]';
    }
    if (!selector) {
      setRect(null);
      return;
    }
    const el = document.querySelector<HTMLElement>(selector);
    if (!el) {
      setRect(null);
      return;
    }
    const r = el.getBoundingClientRect();
    setRect({
      left: Math.max(0, r.left - 5),
      top: Math.max(0, r.top - 5),
      width: Math.min(vw, r.width + 10),
      height: Math.min(vh, r.height + 10),
    });
  }, [def, open, route.name]);

  useLayoutEffect(() => {
    measure();
    const onResize = () => measure();
    window.addEventListener('resize', onResize);
    window.addEventListener('scroll', onResize, true);
    const raf = requestAnimationFrame(measure);
    return () => {
      window.removeEventListener('resize', onResize);
      window.removeEventListener('scroll', onResize, true);
      cancelAnimationFrame(raf);
    };
  }, [measure, step]);

  useEffect(() => {
    if (!open) return;
    previousFocus.current = document.activeElement;
    document.body.setAttribute('data-guide-open', '');
    window.dispatchEvent(new CustomEvent('sj-tooltip-hide'));
    const timer = window.setTimeout(() => nextRef.current?.focus(), 30);
    return () => {
      window.clearTimeout(timer);
      document.body.removeAttribute('data-guide-open');
      const prev = previousFocus.current;
      if (prev instanceof HTMLElement && prev.isConnected) {
        window.setTimeout(() => {
          if (prev.isConnected) prev.focus({ preventScroll: true });
        }, 0);
      }
    };
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const timer = window.setTimeout(() => nextRef.current?.focus(), 20);
    return () => window.clearTimeout(timer);
  }, [step, open]);

  const goNext = useCallback(() => {
    if (step < TOTAL) openGuide(step + 1);
    else closeGuide();
  }, [step, openGuide, closeGuide]);

  const goPrev = useCallback(() => {
    if (step > 1) openGuide(step - 1);
  }, [step, openGuide]);

  useEffect(() => {
    if (!open) return;
    const card = () => cardRef.current;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      const root = card();
      if (!root) return;
      const target = event.target as HTMLElement | null;
      const isButton = Boolean(target && (target.tagName === 'BUTTON' || target.tagName === 'A' || target.tagName === 'INPUT'));
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        closeGuide();
        return;
      }
      if (event.key === 'Tab') {
        const nodes = Array.from(root.querySelectorAll<HTMLElement>('button:not([disabled]), a[href]')).filter((n) => n.getClientRects().length > 0);
        if (nodes.length === 0) {
          event.preventDefault();
          return;
        }
        const first = nodes[0];
        const last = nodes[nodes.length - 1];
        const active = document.activeElement;
        if (event.shiftKey) {
          if (active === first || !root.contains(active)) {
            event.preventDefault();
            last.focus();
          }
        } else if (active === last || !root.contains(active)) {
          event.preventDefault();
          first.focus();
        }
        return;
      }
      if (event.key === 'ArrowRight') {
        event.preventDefault();
        goNext();
        return;
      }
      if (event.key === 'ArrowLeft') {
        event.preventDefault();
        goPrev();
        return;
      }
      if (event.key === 'Enter' && !isButton) {
        event.preventDefault();
        goNext();
      }
    };
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
    };
    document.addEventListener('keydown', onKeyDown, true);
    window.addEventListener('wheel', onWheel, { passive: false });
    return () => {
      document.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('wheel', onWheel);
    };
  }, [open, step, goNext, goPrev, closeGuide]);

  if (!open || !def) return null;

  const cardWidth = 348;
  const gap = 24;
  let cardLeft: number;
  let cardTop: number;
  const viewportW = viewport.w || 1280;
  const viewportH = viewport.h || 800;
  if (rect) {
    if (rect.left + rect.width + gap + cardWidth <= viewportW - 24) {
      cardLeft = rect.left + rect.width + gap;
    } else if (rect.left - gap - cardWidth >= 24) {
      cardLeft = rect.left - gap - cardWidth;
    } else {
      cardLeft = Math.max(24, (viewportW - cardWidth) / 2);
    }
    cardTop = Math.min(Math.max(24, rect.top + rect.height / 2 - 200), Math.max(24, viewportH - 468));
  } else {
    cardLeft = Math.max(24, (viewportW - cardWidth) / 2);
    cardTop = Math.max(24, (viewportH - 440) / 2);
  }

  const hole = rect;
  const backdropRects = hole
    ? [
        { left: 0, top: 0, width: viewportW, height: Math.max(0, hole.top) },
        { left: 0, top: hole.top + hole.height, width: viewportW, height: Math.max(0, viewportH - hole.top - hole.height) },
        { left: 0, top: hole.top, width: Math.max(0, hole.left), height: hole.height },
        { left: hole.left + hole.width, top: hole.top, width: Math.max(0, viewportW - hole.left - hole.width), height: hole.height },
      ]
    : [{ left: 0, top: 0, width: viewportW, height: viewportH }];

  const onLibrary = () => {
    closeGuide();
    void openLibrary('voice');
  };
  const onSettings = () => {
    closeGuide();
    void openSettings('general');
  };

  return (
    <div className="guide-root" data-testid="guide" role="presentation">
      {backdropRects.map((r, index) => (
        <div key={index} className="guide-backdrop" style={{ left: r.left, top: r.top, width: r.width, height: r.height }} />
      ))}
      {hole ? (
        <div
          className="guide-hole"
          aria-hidden="true"
          style={{ left: hole.left, top: hole.top, width: hole.width, height: hole.height }}
        />
      ) : null}
      <div
        ref={cardRef}
        className="guide-card-wrap"
        role="dialog"
        aria-modal="true"
        aria-label={`功能向导，第 ${step} 步，共 ${TOTAL} 步：${def.title}`}
        data-testid="guide-card"
        style={{ left: cardLeft, top: cardTop, width: cardWidth }}
      >
        <GuideCard
          step={step}
          title={def.title}
          body={def.body}
          demo={def.demo}
          onClose={closeGuide}
          onPrev={goPrev}
          onNext={goNext}
          onLibrary={onLibrary}
          onSettings={onSettings}
          nextRef={nextRef}
        />
        <div className="sr-only" aria-live="polite">
          第 {step} 步，共 {TOTAL} 步：{def.title}
        </div>
      </div>
    </div>
  );
}

export default Guide;
