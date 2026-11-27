import { useCallback, useLayoutEffect, useState, type RefObject } from 'react';

export interface PillMetrics {
  ready: boolean;
  left: number;
  top: number;
  width: number;
  height: number;
}

/**
 * Measures the active tab button inside a flex/wrap container via ResizeObserver
 * so the sliding pill glides smoothly via `translate3d(left, top, 0)` even when
 * items wrap onto multiple lines at 390px mobile width.
 */
export function useSlidingPill(
  containerRef: RefObject<HTMLElement | null>,
  activeKey: string,
): PillMetrics {
  const [metrics, setMetrics] = useState<PillMetrics>({
    ready: false,
    left: 0,
    top: 0,
    width: 0,
    height: 0,
  });

  const measure = useCallback(() => {
    const container = containerRef.current;
    if (!container) return;
    const activeEl = container.querySelector<HTMLElement>(`[data-pill-key="${activeKey}"]`);
    if (!activeEl) {
      setMetrics((prev) => (prev.ready ? { ...prev, ready: false } : prev));
      return;
    }
    const next = {
      ready: true,
      left: activeEl.offsetLeft,
      top: activeEl.offsetTop,
      width: activeEl.offsetWidth,
      height: activeEl.offsetHeight,
    };
    setMetrics((prev) =>
      prev.ready === next.ready &&
      prev.left === next.left &&
      prev.top === next.top &&
      prev.width === next.width &&
      prev.height === next.height
        ? prev
        : next,
    );
  }, [containerRef, activeKey]);

  useLayoutEffect(() => {
    measure();
    const container = containerRef.current;
    if (!container) return;

    const ro = new ResizeObserver(() => measure());
    ro.observe(container);
    window.addEventListener('resize', measure);
    return () => {
      ro.disconnect();
      window.removeEventListener('resize', measure);
    };
  }, [containerRef, measure]);

  return metrics;
}
