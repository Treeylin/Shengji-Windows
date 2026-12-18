import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from 'react';
import { createPortal } from 'react-dom';
import { useEscape } from '@/lib/escape';
import { keyCaps } from '@/lib/hotkey';
import { useAppStore } from '@/store/app';
import { Icon, type IconName } from './icons';

export function cx(...parts: Array<string | false | null | undefined>): string {
  return parts.filter(Boolean).join(' ');
}

/* ------------------------------ 图标按钮 / 文字按钮 / 键帽 / 加载 ------------------------------ */

export interface IconButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'children'> {
  icon: IconName;
  label: string;
  tip?: string;
  shortcut?: string;
  disabled?: boolean;
  busy?: boolean;
  active?: boolean;
  tone?: 'default' | 'primary' | 'danger' | 'ghost' | 'solid';
  iconSize?: number;
  children?: ReactNode;
}

export function IconButton({
  icon,
  label,
  tip,
  shortcut,
  disabled = false,
  busy = false,
  active = false,
  tone = 'default',
  iconSize = 18,
  className,
  onClick,
  children,
  ...rest
}: IconButtonProps): JSX.Element {
  const blocked = disabled || busy;
  const dataTip = tip ?? label;
  return (
    <button
      {...rest}
      type="button"
      className={cx('icon-btn', `icon-btn-${tone}`, active && 'is-active', busy && 'is-busy', className)}
      aria-label={label}
      aria-disabled={blocked || undefined}
      aria-pressed={active || undefined}
      aria-busy={busy || undefined}
      data-tip={dataTip}
      data-tip-shortcut={shortcut}
      onClick={(event) => {
        if (blocked) {
          event.preventDefault();
          event.stopPropagation();
          return;
        }
        onClick?.(event);
      }}
    >
      {busy ? <Spinner size={iconSize} /> : <Icon name={icon} size={iconSize} />}
      {children}
    </button>
  );
}

export interface ButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'children'> {
  variant?: 'primary' | 'secondary' | 'ghost' | 'danger' | 'record';
  size?: 'sm' | 'md' | 'lg';
  icon?: IconName;
  busy?: boolean;
  disabled?: boolean;
  disabledReason?: string;
  children?: ReactNode;
}

export function Button({
  variant = 'secondary',
  size = 'md',
  icon,
  busy = false,
  disabled = false,
  disabledReason,
  className,
  onClick,
  children,
  ...rest
}: ButtonProps): JSX.Element {
  const blocked = disabled || busy;
  const button = (
    <button
      {...rest}
      type="button"
      className={cx('btn', `btn-${variant}`, `btn-${size}`, busy && 'is-busy', className)}
      disabled={blocked}
      aria-busy={busy || undefined}
      onClick={(event) => {
        if (blocked) {
          event.preventDefault();
          return;
        }
        onClick?.(event);
      }}
    >
      {busy ? <Spinner size={16} /> : icon ? <Icon name={icon} size={size === 'lg' ? 20 : 16} /> : null}
      {children}
    </button>
  );
  if (disabledReason) {
    return (
      <span className="tip-wrap" data-tip={disabledReason}>
        {button}
      </span>
    );
  }
  return button;
}

export function Spinner({ size = 16, label = '加载中' }: { size?: number; label?: string }): JSX.Element {
  return (
    <span
      className="spinner"
      role="progressbar"
      aria-label={label}
      style={{ width: size, height: size, borderWidth: Math.max(1.5, size / 9) }}
    />
  );
}

export function KeyCaps({ combo, size = 'md' }: { combo: string; size?: 'sm' | 'md' | 'lg' }): JSX.Element {
  const caps = keyCaps(combo);
  return (
    <span className={cx('keycaps', `keycaps-${size}`)} aria-label={caps.join('+')}>
      {caps.map((cap, index) => (
        <kbd key={`${cap}-${index}`} className="keycap">
          {cap}
        </kbd>
      ))}
    </span>
  );
}

export function Switch({
  checked,
  onChange,
  label,
  disabled = false,
  testId,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  label: string;
  disabled?: boolean;
  testId?: string;
}): JSX.Element {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      className={cx('switch', checked && 'is-on')}
      aria-disabled={disabled || undefined}
      data-testid={testId}
      onClick={() => {
        if (!disabled) onChange(!checked);
      }}
    >
      <span className="switch-thumb" />
    </button>
  );
}

export function Segmented<T extends string>({
  value,
  options,
  onChange,
  ariaLabel,
  testId,
  size = 'md',
}: {
  value: T;
  options: { value: T; label: string; icon?: IconName; disabled?: boolean; tip?: string; testId?: string }[];
  onChange: (value: T) => void;
  ariaLabel: string;
  testId?: string;
  size?: 'sm' | 'md';
}): JSX.Element {
  return (
    <div className={cx('segmented', `segmented-${size}`)} role="group" aria-label={ariaLabel} data-testid={testId}>
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          className={cx('segmented-item', value === option.value && 'is-selected')}
          aria-pressed={value === option.value}
          aria-disabled={option.disabled || undefined}
          data-tip={option.tip}
          data-testid={option.testId}
          onClick={() => {
            if (!option.disabled && value !== option.value) onChange(option.value);
          }}
        >
          {option.icon ? <Icon name={option.icon} size={14} /> : null}
          {option.label}
        </button>
      ))}
    </div>
  );
}

/* ------------------------------ Tooltip 顶层（事件委托） ------------------------------ */

interface TipState {
  text: string;
  shortcut?: string;
  rect: DOMRect;
}

export function TooltipLayer(): JSX.Element | null {
  const [tip, setTip] = useState<TipState | null>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const tipRef = useRef<HTMLDivElement>(null);
  const showTimer = useRef<number | null>(null);
  const lastHideAt = useRef(0);
  const activeTrigger = useRef<Element | null>(null);

  const hideNow = useCallback(() => {
    if (showTimer.current) {
      window.clearTimeout(showTimer.current);
      showTimer.current = null;
    }
    if (activeTrigger.current) lastHideAt.current = Date.now();
    activeTrigger.current = null;
    setTip(null);
    setPos(null);
  }, []);

  useEffect(() => {
    const scheduleShow = (trigger: Element) => {
      if (document.body.hasAttribute('data-guide-open')) return;
      if (activeTrigger.current === trigger) return;
      if (showTimer.current) window.clearTimeout(showTimer.current);
      activeTrigger.current = trigger;
      const text = trigger.getAttribute('data-tip') ?? '';
      if (!text) return;
      const shortcut = trigger.getAttribute('data-tip-shortcut') ?? undefined;
      const delay = Date.now() - lastHideAt.current < 700 ? 60 : 550;
      showTimer.current = window.setTimeout(() => {
        showTimer.current = null;
        if (activeTrigger.current !== trigger || !trigger.isConnected) return;
        setTip({ text, ...(shortcut ? { shortcut } : {}), rect: trigger.getBoundingClientRect() });
      }, delay);
    };
    const closestTip = (target: EventTarget | null): Element | null => {
      if (!(target instanceof Element)) return null;
      return target.closest('[data-tip]');
    };
    const onOver = (event: PointerEvent) => {
      const trigger = closestTip(event.target);
      if (trigger) scheduleShow(trigger);
    };
    const onOut = (event: PointerEvent) => {
      const trigger = closestTip(event.target);
      if (!trigger) return;
      const related = event.relatedTarget as Node | null;
      if (related && trigger.contains(related)) return;
      if (activeTrigger.current === trigger) hideNow();
    };
    const onFocusIn = (event: FocusEvent) => {
      const trigger = closestTip(event.target);
      if (trigger) scheduleShow(trigger);
    };
    const onFocusOut = () => hideNow();
    const onPointerDown = () => hideNow();
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' || event.key === 'Tab' || event.key === 'Enter') hideNow();
    };
    const onScroll = () => hideNow();
    const onGuide = () => hideNow();
    document.addEventListener('pointerover', onOver);
    document.addEventListener('pointerout', onOut);
    document.addEventListener('focusin', onFocusIn);
    document.addEventListener('focusout', onFocusOut);
    document.addEventListener('pointerdown', onPointerDown, true);
    document.addEventListener('keydown', onKeyDown, true);
    window.addEventListener('scroll', onScroll, true);
    window.addEventListener('resize', onScroll);
    window.addEventListener('sj-tooltip-hide', onGuide);
    return () => {
      document.removeEventListener('pointerover', onOver);
      document.removeEventListener('pointerout', onOut);
      document.removeEventListener('focusin', onFocusIn);
      document.removeEventListener('focusout', onFocusOut);
      document.removeEventListener('pointerdown', onPointerDown, true);
      document.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('scroll', onScroll, true);
      window.removeEventListener('resize', onScroll);
      window.removeEventListener('sj-tooltip-hide', onGuide);
      if (showTimer.current) window.clearTimeout(showTimer.current);
    };
  }, [hideNow]);

  useLayoutEffect(() => {
    if (!tip || !tipRef.current) {
      setPos(null);
      return;
    }
    const el = tipRef.current;
    const rect = el.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    let left = tip.rect.left + tip.rect.width / 2 - rect.width / 2;
    left = Math.max(8, Math.min(vw - rect.width - 8, left));
    let top = tip.rect.bottom + 8;
    if (top + rect.height > vh - 8) {
      const above = tip.rect.top - rect.height - 8;
      top = above >= 8 ? above : Math.max(8, vh - rect.height - 8);
    }
    setPos({ left, top });
  }, [tip]);

  if (!tip) return null;
  return createPortal(
    <div
      ref={tipRef}
      className="tooltip"
      role="tooltip"
      style={pos ? { left: pos.left, top: pos.top } : { left: -9999, top: -9999 }}
    >
      <span className="tooltip-text">{tip.text}</span>
      {tip.shortcut ? <span className="tooltip-shortcut">{tip.shortcut}</span> : null}
    </div>,
    document.body,
  );
}

/* ------------------------------ Toast / Banner ------------------------------ */

export function ToastHost(): JSX.Element | null {
  const toast = useAppStore((s) => s.toast);
  const dismiss = useAppStore((s) => s.dismissToast);
  if (!toast) return null;
  const icon: IconName = toast.kind === 'error' ? 'warning' : toast.kind === 'undo' ? 'trash' : toast.kind === 'info' ? 'info' : 'checkCircle';
  const runUndo = () => {
    const action = toast.onUndo;
    dismiss();
    if (action) {
      try {
        void Promise.resolve(action()).catch(() => undefined);
      } catch {
        /* ignore */
      }
    }
  };
  return createPortal(
    <div className={cx('toast-layer', toast.kind === 'undo' && 'is-undo')} data-testid="toast-layer">
      <div
        className={cx('toast', `toast-${toast.kind}`)}
        data-testid="toast"
        data-kind={toast.kind}
        role={toast.kind === 'error' ? 'alert' : 'status'}
        aria-live={toast.kind === 'error' ? 'assertive' : 'polite'}
      >
        <Icon name={icon} size={16} className="toast-icon" />
        <span className="toast-text">{toast.text}</span>
        {toast.kind === 'undo' ? (
          <button type="button" className="toast-action" data-testid="toast-undo" onClick={runUndo}>
            {toast.undoLabel ?? '撤销'}
          </button>
        ) : null}
        {toast.kind === 'error' ? (
          <button type="button" className="toast-close" aria-label="关闭提示" data-testid="toast-close" onClick={dismiss}>
            <Icon name="x" size={14} />
          </button>
        ) : null}
      </div>
    </div>,
    document.body,
  );
}

export function Banner({
  text,
  kind = 'error',
  onClose,
  testId = 'banner',
}: {
  text: string;
  kind?: 'error' | 'warning' | 'info';
  onClose?: () => void;
  testId?: string;
}): JSX.Element {
  return (
    <div className={cx('banner', `banner-${kind}`)} role={kind === 'error' ? 'alert' : 'status'} data-testid={testId}>
      <Icon name={kind === 'info' ? 'info' : 'warning'} size={16} className="banner-icon" />
      <span className="banner-text">{text}</span>
      {onClose ? (
        <button type="button" className="banner-close" aria-label="关闭提示" onClick={onClose}>
          <Icon name="x" size={14} />
        </button>
      ) : null}
    </div>
  );
}

/* ------------------------------ Popup / Menu ------------------------------ */

type AnchorInput =
  | HTMLElement
  | DOMRect
  | null
  | { current: HTMLElement | null }
  | (() => HTMLElement | DOMRect | null);

function anchorElement(anchor: AnchorInput): HTMLElement | null {
  try {
    const value = typeof anchor === 'function' ? anchor() : anchor;
    if (value instanceof HTMLElement) return value;
    if (value && typeof value === 'object' && 'current' in value) return value.current ?? null;
    return null;
  } catch {
    return null;
  }
}

function resolveAnchor(anchor: AnchorInput): DOMRect | null {
  try {
    const value = typeof anchor === 'function' ? anchor() : anchor;
    if (!value) return null;
    if (value instanceof HTMLElement) {
      if (!value.isConnected) return null;
      return value.getBoundingClientRect();
    }
    if (typeof value === 'object' && 'current' in value) {
      const current = value.current;
      if (current && current.isConnected) return current.getBoundingClientRect();
      return null;
    }
    return value;
  } catch {
    return null;
  }
}

export interface PopupProps {
  open: boolean;
  onClose: () => void;
  anchor: AnchorInput;
  children: ReactNode;
  ariaLabel: string;
  testId?: string;
  width?: number | 'auto';
  minWidth?: number;
  maxHeight?: number;
  align?: 'start' | 'end' | 'center';
  side?: 'bottom' | 'top';
  className?: string;
  role?: string;
  initialFocus?: 'first' | 'container' | 'none';
  restoreFocus?: boolean;
  arrow?: boolean;
  onKeyDown?: (event: ReactKeyboardEvent<HTMLDivElement>) => void;
}

const modalStack: symbol[] = [];

export function Popup({
  open,
  onClose,
  anchor,
  children,
  ariaLabel,
  testId,
  width,
  minWidth,
  maxHeight,
  align = 'start',
  side = 'bottom',
  className,
  role = 'dialog',
  initialFocus = 'container',
  restoreFocus = true,
  arrow = false,
  onKeyDown,
}: PopupProps): JSX.Element | null {
  const ref = useRef<HTMLDivElement>(null);
  const [style, setStyle] = useState<CSSProperties>({ position: 'fixed', left: -9999, top: -9999, visibility: 'hidden' });
  const previousFocus = useRef<Element | null>(null);
  const skipRestore = useRef(false);
  const [placed, setPlaced] = useState(false);

  const updatePosition = useCallback(() => {
    const el = ref.current;
    const rect = resolveAnchor(anchor);
    if (!el || !rect) {
      setStyle((prev) => ({ ...prev, visibility: 'hidden' }));
      return;
    }
    const rectEl = el.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const w = rectEl.width || (typeof width === 'number' ? width : 260);
    const h = rectEl.height || 200;
    let left: number;
    if (align === 'end') left = rect.right - w;
    else if (align === 'center') left = rect.left + rect.width / 2 - w / 2;
    else left = rect.left;
    left = Math.max(8, Math.min(vw - w - 8, left));
    let top = rect.bottom + 6;
    if (side === 'top') top = rect.top - h - 6;
    else if (top + h > vh - 8) {
      const above = rect.top - h - 6;
      top = above >= 8 ? above : Math.max(8, vh - h - 8);
    }
    setStyle({
      position: 'fixed',
      left,
      top,
      ...(typeof width === 'number' ? { width } : width === 'auto' ? { minWidth: minWidth ?? Math.max(180, rect.width) } : {}),
      ...(minWidth && width !== 'auto' ? { minWidth } : {}),
      ...(maxHeight ? { maxHeight, overflowY: 'auto' as const } : {}),
      visibility: 'visible',
      zIndex: 9000,
    });
    setPlaced(true);
  }, [anchor, align, side, width, minWidth, maxHeight]);

  useLayoutEffect(() => {
    if (!open) return;
    previousFocus.current = document.activeElement;
    updatePosition();
    const timer = window.setTimeout(() => {
      updatePosition();
      const el = ref.current;
      if (!el) return;
      if (initialFocus === 'container') {
        el.focus({ preventScroll: true });
      } else if (initialFocus === 'first') {
        const first = el.querySelector<HTMLElement>('button:not([aria-disabled="true"]), [href], input:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])');
        if (first) first.focus({ preventScroll: true });
        else el.focus({ preventScroll: true });
      }
    }, 0);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  useEscape(onClose, open);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (!target) return;
      if (ref.current?.contains(target)) return;
      const anchorRect = resolveAnchor(anchor);
      if (anchorRect) {
        const element = anchorElement(anchor);
        if (element && element.contains(target)) return;
      }
      skipRestore.current = true;
      onClose();
    };
    const onResize = () => updatePosition();
    document.addEventListener('pointerdown', onPointerDown, true);
    window.addEventListener('resize', onResize);
    return () => {
      document.removeEventListener('pointerdown', onPointerDown, true);
      window.removeEventListener('resize', onResize);
    };
  }, [open, onClose, anchor, updatePosition]);

  useEffect(() => {
    if (!open) {
      setPlaced(false);
      return;
    }
    return () => {
      if (restoreFocus && !skipRestore.current) {
        const prev = previousFocus.current;
        if (prev instanceof HTMLElement && prev.isConnected) {
          window.setTimeout(() => {
            if (prev.isConnected && !document.querySelector('[role="dialog"][aria-modal="true"]')) {
              prev.focus({ preventScroll: true });
            }
          }, 0);
        }
      }
      skipRestore.current = false;
    };
  }, [open, restoreFocus]);

  if (!open) return null;

  return createPortal(
    <div
      ref={ref}
      className={cx('popup', className)}
      role={role}
      aria-label={ariaLabel}
      aria-modal={role === 'dialog' ? undefined : undefined}
      data-testid={testId}
      tabIndex={-1}
      style={style}
      onKeyDown={(event) => {
        onKeyDown?.(event);
        if (event.key === 'Tab' && role === 'menu') {
          event.preventDefault();
          onClose();
        }
      }}
      data-placed={placed ? '1' : '0'}
    >
      {arrow ? <span className="popup-arrow" aria-hidden="true" /> : null}
      {children}
    </div>,
    document.body,
  );
}

export interface MenuItem {
  id: string;
  label?: string;
  icon?: IconName;
  shortcut?: string;
  disabled?: boolean;
  disabledReason?: string;
  danger?: boolean;
  checked?: boolean;
  heading?: string;
  separator?: boolean;
  testId?: string;
  onSelect?: () => void;
}

export function Menu({
  open,
  onClose,
  anchor,
  items,
  ariaLabel,
  testId,
  width = 264,
  align = 'start',
}: {
  open: boolean;
  onClose: () => void;
  anchor: AnchorInput;
  items: MenuItem[];
  ariaLabel: string;
  testId?: string;
  width?: number;
  align?: 'start' | 'end';
}): JSX.Element | null {
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const timer = window.setTimeout(() => {
      const first = ref.current?.querySelector<HTMLElement>('button[role="menuitem"]:not([aria-disabled="true"])');
      if (first) first.focus({ preventScroll: true });
    }, 0);
    return () => window.clearTimeout(timer);
  }, [open]);

  const focusMove = (delta: number) => {
    const nodes = Array.from(ref.current?.querySelectorAll<HTMLElement>('button[role="menuitem"]:not([aria-disabled="true"])') ?? []);
    if (nodes.length === 0) return;
    const current = nodes.indexOf(document.activeElement as HTMLElement);
    const next = (current + delta + nodes.length) % nodes.length;
    nodes[next]?.focus({ preventScroll: true });
  };

  if (!open) return null;
  return (
    <Popup
      open={open}
      onClose={onClose}
      anchor={anchor}
      ariaLabel={ariaLabel}
      testId={testId}
      width={width}
      align={align}
      role="menu"
      initialFocus="none"
      className="menu"
    >
      <div
        ref={ref}
        onKeyDown={(event) => {
          if (event.key === 'ArrowDown') {
            event.preventDefault();
            focusMove(1);
          } else if (event.key === 'ArrowUp') {
            event.preventDefault();
            focusMove(-1);
          } else if (event.key === 'Home') {
            event.preventDefault();
            focusMove(9999);
          } else if (event.key === 'End') {
            event.preventDefault();
            focusMove(-9999);
          }
        }}
      >
        {items.map((item) => {
          if (item.separator) return <div key={item.id} className="menu-sep" role="separator" />;
          if (item.heading) {
            return (
              <div key={item.id} className="menu-heading" role="presentation">
                {item.heading}
              </div>
            );
          }
          return (
            <button
              key={item.id}
              type="button"
              role="menuitem"
              className={cx('menu-item', item.danger && 'is-danger', item.disabled && 'is-disabled')}
              aria-disabled={item.disabled || undefined}
              data-tip={item.disabled ? item.disabledReason ?? item.label : undefined}
              data-testid={item.testId}
              onClick={(event) => {
                event.preventDefault();
                if (item.disabled) return;
                onClose();
                if (item.onSelect) {
                  const action = item.onSelect;
                  window.setTimeout(action, 0);
                }
              }}
            >
              <span className="menu-check">
                {item.checked ? <Icon name="check" size={14} /> : item.icon ? <Icon name={item.icon} size={16} /> : null}
              </span>
              <span className="menu-label">{item.label}</span>
              {item.shortcut ? <span className="menu-shortcut">{item.shortcut}</span> : null}
            </button>
          );
        })}
      </div>
    </Popup>
  );
}

/* ------------------------------ Modal / Confirm ------------------------------ */

export interface ModalProps {
  open: boolean;
  onClose: () => void;
  title?: string;
  subtitle?: string;
  icon?: IconName;
  width?: number;
  height?: number;
  maxHeight?: number | string;
  children: ReactNode;
  footer?: ReactNode;
  ariaLabel?: string;
  testId?: string;
  className?: string;
  headerExtra?: ReactNode;
  initialFocusRef?: React.RefObject<HTMLElement>;
  closeOnBackdrop?: boolean;
  closeLabel?: string;
}

export function Modal({
  open,
  onClose,
  title,
  subtitle,
  icon,
  width = 482,
  height,
  maxHeight,
  children,
  footer,
  ariaLabel,
  testId,
  className,
  headerExtra,
  initialFocusRef,
  closeOnBackdrop = false,
}: ModalProps): JSX.Element | null {
  const dialogRef = useRef<HTMLDivElement>(null);
  const idRef = useRef<symbol>(Symbol('modal'));
  const previousFocus = useRef<Element | null>(null);
  const [entered, setEntered] = useState(false);

  useEscape(onClose, open);

  useEffect(() => {
    if (!open) return;
    previousFocus.current = document.activeElement;
    modalStack.push(idRef.current);
    setEntered(false);
    const focusTimer = window.setTimeout(() => {
      const el = dialogRef.current;
      if (!el) return;
      setEntered(true);
      const target = initialFocusRef?.current ?? el.querySelector<HTMLElement>('[data-autofocus="true"], input:not([disabled]), textarea:not([disabled]), select:not([disabled]), button:not([aria-disabled="true"]), [tabindex="0"]');
      if (target && target instanceof HTMLElement) target.focus({ preventScroll: true });
      else el.focus({ preventScroll: true });
    }, 0);
    return () => {
      window.clearTimeout(focusTimer);
      const index = modalStack.indexOf(idRef.current);
      if (index >= 0) modalStack.splice(index, 1);
      const prev = previousFocus.current;
      if (prev instanceof HTMLElement && prev.isConnected) {
        window.setTimeout(() => {
          if (prev.isConnected && modalStack.length === 0) prev.focus({ preventScroll: true });
        }, 0);
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Tab') return;
      if (modalStack[modalStack.length - 1] !== idRef.current) return;
      const el = dialogRef.current;
      if (!el) return;
      const nodes = Array.from(
        el.querySelectorAll<HTMLElement>(
          'button:not([aria-disabled="true"]):not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
        ),
      ).filter((node) => node.offsetParent !== null || node.getClientRects().length > 0 || node === document.activeElement);
      if (nodes.length === 0) {
        event.preventDefault();
        el.focus();
        return;
      }
      const first = nodes[0];
      const last = nodes[nodes.length - 1];
      const active = document.activeElement as HTMLElement | null;
      if (event.shiftKey) {
        if (active === first || !el.contains(active)) {
          event.preventDefault();
          last.focus();
        }
      } else if (active === last || !el.contains(active)) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener('keydown', onKeyDown, true);
    return () => document.removeEventListener('keydown', onKeyDown, true);
  }, [open]);

  if (!open) return null;

  return createPortal(
    <div
      className="modal-backdrop"
      onMouseDown={(event) => {
        if (closeOnBackdrop && event.target === event.currentTarget) onClose();
      }}
    >
      <div
        ref={dialogRef}
        className={cx('modal', entered && 'is-entered', className)}
        role="dialog"
        aria-modal="true"
        aria-label={ariaLabel ?? title ?? '对话框'}
        data-testid={testId}
        tabIndex={-1}
        style={{
          width,
          ...(height ? { height } : {}),
          ...(maxHeight ? { maxHeight } : {}),
        }}
      >
        {title || headerExtra ? (
          <div className="modal-head">
            <div className="modal-title-wrap">
              {icon ? (
                <span className="modal-icon">
                  <Icon name={icon} size={20} />
                </span>
              ) : null}
              <div>
                {title ? <h2 className="modal-title">{title}</h2> : null}
                {subtitle ? <p className="modal-subtitle">{subtitle}</p> : null}
              </div>
            </div>
            {headerExtra}
          </div>
        ) : null}
        <div className="modal-body">{children}</div>
        {footer ? <div className="modal-foot">{footer}</div> : null}
      </div>
    </div>,
    document.body,
  );
}

export function ConfirmHost(): JSX.Element | null {
  const confirm = useAppStore((s) => s.confirm);
  const resolveConfirm = useAppStore((s) => s.resolveConfirm);
  if (!confirm) return null;
  const {
    title,
    message,
    confirmLabel = '确定',
    cancelLabel = '取消',
    tone = 'primary',
    icon = 'question',
    testId = 'confirm-dialog',
  } = confirm;
  const iconName: IconName =
    icon === 'trash' ? 'trash' : icon === 'warning' ? 'warning' : icon === 'merge' ? 'merge' : icon === 'voice' ? 'personWave' : icon === 'key' ? 'key' : 'circleQuestion';
  return (
    <Modal
      open
      onClose={() => resolveConfirm(false)}
      title={title}
      icon={iconName}
      width={420}
      testId={testId}
      ariaLabel={title}
      footer={
        <>
          <Button variant="secondary" onClick={() => resolveConfirm(false)} data-testid="confirm-cancel">
            {cancelLabel}
          </Button>
          <Button
            variant={tone === 'danger' ? 'danger' : 'primary'}
            onClick={() => resolveConfirm(true)}
            data-testid="confirm-ok"
          >
            {confirmLabel}
          </Button>
        </>
      }
    >
      {message ? <p className="confirm-message">{message}</p> : null}
    </Modal>
  );
}

/* ------------------------------ 空态 / 进度 ------------------------------ */

export function EmptyState({
  icon = 'info',
  title,
  description,
  action,
  testId,
  compact = false,
}: {
  icon?: IconName;
  title: string;
  description?: string;
  action?: ReactNode;
  testId?: string;
  compact?: boolean;
}): JSX.Element {
  return (
    <div className={cx('empty-state', compact && 'is-compact')} data-testid={testId}>
      <span className="empty-icon">
        <Icon name={icon} size={compact ? 24 : 34} strokeWidth={1.5} />
      </span>
      <h3 className="empty-title">{title}</h3>
      {description ? <p className="empty-desc">{description}</p> : null}
      {action ? <div className="empty-action">{action}</div> : null}
    </div>
  );
}

export function ProgressBar({
  value,
  label,
  tone = 'accent',
}: {
  value?: number;
  label?: string;
  tone?: 'accent' | 'record' | 'warning';
}): JSX.Element {
  return (
    <div
      className={cx('progress', `progress-${tone}`, value === undefined && 'is-indeterminate')}
      role="progressbar"
      aria-label={label ?? '进度'}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={value !== undefined ? Math.round(value * 100) : undefined}
    >
      <span className="progress-fill" style={value !== undefined ? { width: `${Math.max(0, Math.min(100, value * 100))}%` } : undefined} />
    </div>
  );
}

/* ------------------------------ 简单上下文（HUD/工具） ------------------------------ */

const PortalContext = createContext<HTMLElement | null>(null);
export const PortalProvider = PortalContext.Provider;
export function usePortalTarget(): HTMLElement | null {
  return useContext(PortalContext);
}

export function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() => {
    try {
      return typeof window !== 'undefined' && window.matchMedia ? window.matchMedia(query).matches : false;
    } catch {
      return false;
    }
  });
  useEffect(() => {
    if (typeof window === 'undefined' || !window.matchMedia) return;
    const mq = window.matchMedia(query);
    const onChange = () => setMatches(mq.matches);
    onChange();
    mq.addEventListener?.('change', onChange);
    return () => mq.removeEventListener?.('change', onChange);
  }, [query]);
  return matches;
}
