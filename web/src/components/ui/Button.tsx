import {
  useEffect,
  useRef,
  useState,
  type ComponentPropsWithRef,
  type MouseEvent,
  type ReactNode,
} from 'react';
import { animate } from 'animejs/animation';
import { clsx } from 'clsx';
import { Check, Loader2, Terminal } from '../../assets/work-flow-action-icons';
import { prefersReducedMotion } from './motion';

export type ButtonVariant = 'primary' | 'secondary' | 'subtle' | 'danger' | 'ghost' | 'accent';
export type ButtonSize = 'xs' | 'sm' | 'md' | 'touch';

export interface ButtonProps extends ComponentPropsWithRef<'button'> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  loading?: boolean;
  leadingIcon?: ReactNode;
}

export function Button({
  variant = 'secondary',
  size = 'md',
  loading = false,
  leadingIcon,
  disabled,
  className,
  children,
  type = 'button',
  'aria-busy': ariaBusy,
  ...rest
}: ButtonProps) {
  return (
    <button
      {...rest}
      type={type}
      disabled={disabled || loading}
      aria-busy={loading ? true : ariaBusy}
      data-wf-loading={loading || undefined}
      data-wf-variant={variant}
      data-wf-size={size}
      className={clsx('wf-button tactile-press', className)}
    >
      {(loading || leadingIcon) && (
        <span className="wf-button__icon" aria-hidden="true">
          {loading ? <Loader2 className="wf-button__spinner" /> : leadingIcon}
        </span>
      )}
      {children}
    </button>
  );
}

export interface IconButtonProps extends Omit<ButtonProps, 'children' | 'leadingIcon' | 'aria-label'> {
  label: string;
  icon: ReactNode;
}

export function IconButton({
  label,
  icon,
  size = 'sm',
  variant = 'ghost',
  title = label,
  className,
  ...rest
}: IconButtonProps) {
  return (
    <Button
      {...rest}
      variant={variant}
      size={size}
      title={title}
      aria-label={label}
      leadingIcon={icon}
      className={clsx('wf-icon-button', className)}
    />
  );
}

export interface MorphButtonProps
  extends Omit<ComponentPropsWithRef<'button'>, 'children' | 'onClick'> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  idleLabel: string;
  loadingLabel?: string;
  successLabel?: string;
  idleIcon?: ReactNode;
  /** Controlled status (for form submits or external async flows). */
  status?: 'idle' | 'loading' | 'success';
  /** Async click handler; resolves to idle -> loading -> success -> idle automatically. */
  onAction?: () => Promise<boolean | void>;
  onClick?: (e: MouseEvent<HTMLButtonElement>) => void;
  resetMs?: number;
}

export function MorphButton({
  variant = 'primary',
  size = 'md',
  idleLabel,
  loadingLabel,
  successLabel = '已完成',
  idleIcon,
  status: controlledStatus,
  onAction,
  onClick,
  resetMs = 1400,
  disabled,
  className,
  type = 'button',
  ...rest
}: MorphButtonProps) {
  const [internalStatus, setInternalStatus] = useState<'idle' | 'loading' | 'success'>('idle');
  const timerRef = useRef<number | null>(null);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
    };
  }, []);

  const activeStatus = controlledStatus ?? internalStatus;

  const handleClick = async (e: MouseEvent<HTMLButtonElement>) => {
    onClick?.(e);
    if (!onAction || activeStatus === 'loading') return;

    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    setInternalStatus('loading');
    try {
      const outcome = await onAction();
      if (!mountedRef.current) return;
      if (outcome === false) {
        setInternalStatus('idle');
        return;
      }
      setInternalStatus('success');
      timerRef.current = window.setTimeout(() => {
        if (mountedRef.current) {
          setInternalStatus('idle');
        }
      }, resetMs);
    } catch {
      if (mountedRef.current) {
        setInternalStatus('idle');
      }
    }
  };

  const isSuccess = activeStatus === 'success';
  const isLoading = activeStatus === 'loading';

  return (
    <Button
      {...rest}
      type={type}
      variant={variant}
      size={size}
      disabled={disabled}
      loading={isLoading}
      leadingIcon={isSuccess ? <Check className="morph-check-pop" /> : idleIcon}
      onClick={(e) => void handleClick(e)}
      data-morph-state={activeStatus}
      className={className}
    >
      <span className="blur-swap">
        {isLoading ? (loadingLabel ?? idleLabel) : isSuccess ? successLabel : idleLabel}
      </span>
    </Button>
  );
}

export interface StretchToggleProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
  className?: string;
}

export function StretchToggle({ checked, onChange, label, className }: StretchToggleProps) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      onClick={() => onChange(!checked)}
      className={clsx('wf-switch tactile-press', className)}
    >
      <span className="wf-switch__track" aria-hidden="true" />
      <span>{label}</span>
    </button>
  );
}

/**
 * Smooth mechanical rolling integer counter via animejs v4.
 * Always renders clean finite integer text in DOM (no NaN, no undefined).
 */
export function OdometerNumber({
  value,
  className,
}: {
  value: number | null | undefined;
  className?: string;
}) {
  const safeVal =
    typeof value === 'number' && Number.isFinite(value) ? Math.max(0, Math.round(value)) : 0;
  const spanRef = useRef<HTMLSpanElement>(null);
  const prevRef = useRef<number>(safeVal);

  useEffect(() => {
    const el = spanRef.current;
    if (!el) return;

    const from = prevRef.current;
    const to = safeVal;
    prevRef.current = to;

    if (from === to || prefersReducedMotion()) {
      el.textContent = String(to);
      return;
    }

    const proxy = { val: from };
    const anim = animate(proxy, {
      val: to,
      duration: 320,
      ease: 'outExpo',
      onUpdate: () => {
        if (spanRef.current) {
          spanRef.current.textContent = String(Math.round(proxy.val));
        }
      },
      onComplete: () => {
        if (spanRef.current) {
          spanRef.current.textContent = String(to);
        }
      },
    });

    return () => {
      anim.pause();
      if (spanRef.current) {
        spanRef.current.textContent = String(to);
      }
    };
  }, [safeVal]);

  return (
    <span ref={spanRef} className={clsx('tabular-nums inline-block', className)}>
      {safeVal}
    </span>
  );
}

export interface RippleChipProps {
  label: string;
  copiedLabel?: string;
  title?: string;
  copied?: boolean;
  onClick: () => void;
  className?: string;
}

export function RippleChip({
  label,
  copiedLabel = '已复制',
  title,
  copied = false,
  onClick,
  className,
}: RippleChipProps) {
  const [ripple, setRipple] = useState<{ id: number; x: number; y: number } | null>(null);
  const btnRef = useRef<HTMLButtonElement>(null);
  const timerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
    };
  }, []);

  const handleClick = (e: MouseEvent<HTMLButtonElement>) => {
    if (!prefersReducedMotion() && btnRef.current) {
      const rect = btnRef.current.getBoundingClientRect();
      const x = e.clientX > 0 ? e.clientX - rect.left : rect.width / 2;
      const y = e.clientY > 0 ? e.clientY - rect.top : rect.height / 2;
      setRipple({ id: Date.now(), x, y });
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
      timerRef.current = window.setTimeout(() => setRipple(null), 440);
    }
    onClick();
  };

  return (
    <button
      ref={btnRef}
      type="button"
      title={title}
      onClick={handleClick}
      className={clsx(
        'tactile-press ripple-chip relative overflow-hidden inline-flex items-center gap-1 rounded-lg border px-2 py-0.5 text-[12px] font-medium shadow-[var(--shadow-btn-secondary)]',
        copied
          ? 'border-[#6EE7B7] bg-[#ECFDF5] text-[#047857]'
          : 'border-[#D5DFEE] bg-[#F8FAFC] text-[#0F172A]',
        className,
      )}
    >
      {ripple && (
        <span
          key={ripple.id}
          aria-hidden="true"
          className="chip-ripple-wave"
          style={{ left: ripple.x, top: ripple.y }}
        />
      )}
      <span className="blur-swap relative z-10 inline-flex items-center">
        {copied ? (
          <Check className="h-3 w-3 text-[#059669] morph-check-pop" />
        ) : (
          <Terminal className="h-3 w-3 text-[#64748B]" />
        )}
      </span>
      <span className="blur-swap relative z-10">{copied ? copiedLabel : label}</span>
    </button>
  );
}
