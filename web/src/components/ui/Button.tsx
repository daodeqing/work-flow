import {
  useEffect,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type MouseEvent,
  type ReactNode,
} from 'react';
import { animate } from 'animejs/animation';
import { clsx } from 'clsx';
import { Check, Loader2, Terminal } from 'lucide-react';
import { prefersReducedMotion } from './motion';

export type ButtonVariant = 'primary' | 'secondary' | 'subtle' | 'danger' | 'ghost' | 'accent';
export type ButtonSize = 'xs' | 'sm' | 'md' | 'touch';

const VARIANT_CLASSES: Record<ButtonVariant, string> = {
  primary:
    'border border-[#1D4ED8] bg-[#2563EB] text-white shadow-[var(--shadow-btn-primary)] hover:bg-[#1D4ED8]',
  accent:
    'border border-[#4338CA] bg-[#4F46E5] text-white shadow-[0_1px_2px_rgb(67_56_202/0.22),0_4px_12px_-4px_rgb(79_70_229/0.28)] hover:bg-[#4338CA]',
  secondary:
    'border border-[#D6DCE6] bg-white text-[#0F172A] shadow-[var(--shadow-btn-secondary)] hover:border-[#94A3B8] hover:bg-[#F8FAFC]',
  subtle:
    'border border-[#E3E8F0] bg-[#F1F4F9] text-[#1E293B] hover:border-[#CBD5E1] hover:bg-[#E8EEF7]',
  danger:
    'border border-[#FECDD3] bg-[#FFF1F2] text-[#BE123C] shadow-[var(--shadow-btn-danger)] hover:border-[#FDA4AF] hover:bg-[#FFE4E6]',
  ghost:
    'border border-transparent bg-transparent text-[#475569] hover:bg-[#F1F4F9] hover:text-[#0F172A]',
};

const SIZE_CLASSES: Record<ButtonSize, string> = {
  xs: 'px-2.5 py-1 text-[12px]',
  sm: 'px-3 py-1.5 text-[13px]',
  md: 'px-4 py-1.5 text-[13.5px]',
  touch: 'min-h-[44px] px-4 py-2 text-[14px]',
};

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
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
  ...rest
}: ButtonProps) {
  return (
    <button
      type={type}
      disabled={disabled || loading}
      className={clsx(
        'tactile-press inline-flex items-center justify-center gap-1.5 rounded-lg font-medium whitespace-nowrap disabled:pointer-events-none disabled:!bg-[#E5E9F0] disabled:!border-[#D8DEE8] disabled:!text-[#64748B] disabled:!shadow-none',
        VARIANT_CLASSES[variant],
        SIZE_CLASSES[size],
        className,
      )}
      {...rest}
    >
      {loading ? (
        <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin" />
      ) : (
        leadingIcon && <span className="shrink-0 inline-flex items-center">{leadingIcon}</span>
      )}
      {children}
    </button>
  );
}

export interface MorphButtonProps
  extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'children' | 'onClick'> {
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
    <button
      type={type}
      disabled={disabled || isLoading}
      onClick={(e) => void handleClick(e)}
      data-morph-state={activeStatus}
      className={clsx(
        'tactile-press inline-flex items-center justify-center gap-1.5 rounded-lg font-medium whitespace-nowrap disabled:pointer-events-none disabled:!bg-[#E5E9F0] disabled:!border-[#D8DEE8] disabled:!text-[#64748B] disabled:!shadow-none',
        isSuccess
          ? 'border border-[#059669] bg-[#059669] text-white shadow-[0_2px_8px_-2px_rgb(5_150_105/0.3)]'
          : VARIANT_CLASSES[variant],
        SIZE_CLASSES[size],
        className,
      )}
      {...rest}
    >
      <span className="inline-flex items-center justify-center shrink-0">
        {isLoading ? (
          <Loader2 className="h-3.5 w-3.5 animate-spin" />
        ) : isSuccess ? (
          <Check className="h-3.5 w-3.5 morph-check-pop" />
        ) : (
          idleIcon
        )}
      </span>
      <span className="blur-swap">
        {isLoading ? (loadingLabel ?? idleLabel) : isSuccess ? successLabel : idleLabel}
      </span>
    </button>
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
    <label
      className={clsx(
        'group inline-flex items-center gap-2 rounded-lg border border-[#D5DFEE] bg-white/95 px-2.5 py-1 text-[13px] text-[#475569] shadow-[var(--shadow-btn-secondary)] cursor-pointer select-none tactile-press',
        checked && 'border-[#93C5FD] bg-[#EFF6FF]/90 text-[#0F172A]',
        className,
      )}
    >
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        aria-label={label}
        onClick={() => onChange(!checked)}
        className={clsx(
          'relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border p-0.5 transition-colors duration-200',
          checked
            ? 'border-[#1D4ED8] bg-gradient-to-r from-[#2563EB] to-[#0EA5E9]'
            : 'border-[#CBD5E1] bg-[#E2E8F0]',
        )}
      >
        <span
          aria-hidden="true"
          className={clsx(
            'block h-3.5 rounded-full bg-white shadow-xs transition-[transform,width] duration-200 ease-[var(--ease-spring)] group-active:w-4.5',
            checked ? 'w-3.5 translate-x-4' : 'w-3.5 translate-x-0',
          )}
        />
      </button>
      <span className="font-medium whitespace-nowrap">{label}</span>
    </label>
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
