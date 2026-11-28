import { useEffect, type RefObject } from 'react';
import { animate } from 'animejs/animation';
import { stagger } from 'animejs/utils';

export const SPRING_PILL_TRANSITION = {
  type: 'spring' as const,
  stiffness: 540,
  damping: 38,
  mass: 0.7,
};

export function prefersReducedMotion(): boolean {
  return (
    typeof window !== 'undefined' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches
  );
}

/**
 * Subtle initial card reveal via animejs v4 (`animate` + `stagger`).
 * Respects `prefers-reduced-motion`, caps stagger to keep controls responsive,
 * starts above opacity 0 so layout/visibility checks never stall, and cleans up on unmount.
 */
export function useCardStagger(
  containerRef: RefObject<HTMLElement | null>,
  selector: string,
  triggerKey: string | number,
) {
  useEffect(() => {
    const root = containerRef.current;
    if (!root || prefersReducedMotion()) return;

    const nodes = Array.from(root.querySelectorAll<HTMLElement>(selector)).slice(0, 8);
    if (nodes.length === 0) return;

    const anim = animate(nodes, {
      opacity: [0.18, 1],
      translateY: [6, 0],
      duration: 210,
      delay: stagger(28),
      ease: 'outCubic',
    });

    return () => {
      anim.pause();
      for (const el of nodes) {
        el.style.opacity = '';
        el.style.transform = '';
      }
    };
  }, [containerRef, selector, triggerKey]);
}
