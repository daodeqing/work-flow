import { useEffect, useRef, useState } from 'react';
import { tween, type Tweenable } from 'shifty';

function prefersReducedMotion(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

export interface ShiftyAnimatedValueProps {
  value: number | null | undefined;
  format: (value: number) => string;
  fallback?: string;
  durationMs?: number;
}

export function ShiftyAnimatedValue({
  value,
  format,
  fallback = '—',
  durationMs = 360,
}: ShiftyAnimatedValueProps) {
  const numericTarget = typeof value === 'number' && Number.isFinite(value) ? value : null;
  const [display, setDisplay] = useState<number | null>(numericTarget);
  const currentRef = useRef<number>(numericTarget ?? 0);

  useEffect(() => {
    if (numericTarget === null) {
      setDisplay(null);
      return;
    }
    if (prefersReducedMotion()) {
      currentRef.current = numericTarget;
      setDisplay(numericTarget);
      return;
    }

    const fromVal = currentRef.current;
    if (Math.abs(fromVal - numericTarget) < 0.0001) {
      currentRef.current = numericTarget;
      setDisplay(numericTarget);
      return;
    }

    const handle: Tweenable = tween({
      from: { v: fromVal },
      to: { v: numericTarget },
      duration: durationMs,
      easing: 'easeOutCubic',
      render: (state) => {
        const next = typeof state.v === 'number' ? state.v : numericTarget;
        currentRef.current = next;
        setDisplay(next);
      },
      finish: () => {
        currentRef.current = numericTarget;
        setDisplay(numericTarget);
      },
    });

    return () => {
      handle.stop(false);
      handle.dispose();
    };
  }, [numericTarget, durationMs]);

  if (display === null || numericTarget === null) {
    return <>{fallback}</>;
  }
  return <>{format(display)}</>;
}
