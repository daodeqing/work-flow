import {
  useCallback,
  useEffect,
  useRef,
  type CSSProperties,
  type HTMLAttributes,
  type MouseEvent,
  type ReactNode,
} from 'react';
import Ola from 'ola';
import { prefersReducedMotion } from './motion';

type OlaMultiHandle<K extends string> = Record<K, number> & {
  get: (name: K, now?: Date) => number;
  set: (values: Record<K, number>, time?: number) => void;
};

interface OlaSpotlightSurfaceProps extends HTMLAttributes<HTMLDivElement> {
  /** Accent RGB triplet for the radial sheen, e.g. "37 99 235" */
  spotRgb?: string;
  children: ReactNode;
}

/**
 * Interactive card surface powered by `ola` cubic-Hermite physics interpolation.
 * Updates CSS custom properties directly on the DOM node inside a self-stopping rAF loop
 * ONLY while the pointer is hovering or fading out — zero React re-renders and 0% idle CPU.
 */
export function OlaSpotlightSurface({
  spotRgb = '37 99 235',
  className = '',
  style,
  onMouseMove,
  onMouseLeave,
  children,
  ...rest
}: OlaSpotlightSurfaceProps) {
  const elRef = useRef<HTMLDivElement>(null);
  const springRef = useRef<OlaMultiHandle<'x' | 'y' | 'alpha'> | null>(null);
  const targetRef = useRef({ x: 0, y: 0, alpha: 0 });
  const rafRef = useRef<number | null>(null);

  const stopLoop = useCallback(() => {
    if (rafRef.current !== null) {
      window.cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
  }, []);

  const ensureSpring = useCallback((x: number, y: number) => {
    if (!springRef.current) {
      springRef.current = Ola({ x, y, alpha: 0 }, 220);
    }
    return springRef.current;
  }, []);

  const startLoop = useCallback(() => {
    if (rafRef.current !== null || document.hidden) return;
    const tick = () => {
      const el = elRef.current;
      const sp = springRef.current;
      if (!el || !sp || document.hidden) {
        rafRef.current = null;
        return;
      }
      const cx = sp.get('x');
      const cy = sp.get('y');
      const ca = sp.get('alpha');
      el.style.setProperty('--spot-x', `${cx.toFixed(1)}px`);
      el.style.setProperty('--spot-y', `${cy.toFixed(1)}px`);
      el.style.setProperty('--spot-alpha', ca.toFixed(3));

      const tgt = targetRef.current;
      const done =
        Math.abs(cx - tgt.x) < 0.35 &&
        Math.abs(cy - tgt.y) < 0.35 &&
        Math.abs(ca - tgt.alpha) < 0.008;
      if (done) {
        el.style.setProperty('--spot-x', `${tgt.x.toFixed(1)}px`);
        el.style.setProperty('--spot-y', `${tgt.y.toFixed(1)}px`);
        el.style.setProperty('--spot-alpha', tgt.alpha.toFixed(3));
        rafRef.current = null;
        return;
      }
      rafRef.current = window.requestAnimationFrame(tick);
    };
    rafRef.current = window.requestAnimationFrame(tick);
  }, []);

  useEffect(() => stopLoop, [stopLoop]);

  const handleMouseMove = (e: MouseEvent<HTMLDivElement>) => {
    onMouseMove?.(e);
    if (prefersReducedMotion()) return;
    const el = elRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const y = e.clientY - rect.top;
    const sp = ensureSpring(x, y);
    targetRef.current = { x, y, alpha: 1 };
    sp.set({ x, y, alpha: 1 }, 190);
    startLoop();
  };

  const handleMouseLeave = (e: MouseEvent<HTMLDivElement>) => {
    onMouseLeave?.(e);
    const sp = springRef.current;
    if (!sp) return;
    targetRef.current = { ...targetRef.current, alpha: 0 };
    sp.set({ ...targetRef.current, alpha: 0 }, 240);
    startLoop();
  };

  const mergedStyle = {
    ...style,
    '--spot-rgb': spotRgb,
  } as CSSProperties;

  return (
    <div
      ref={elRef}
      onMouseMove={handleMouseMove}
      onMouseLeave={handleMouseLeave}
      style={mergedStyle}
      className={`ola-spotlight-card ${className}`}
      {...rest}
    >
      {children}
    </div>
  );
}
