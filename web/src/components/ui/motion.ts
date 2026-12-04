import { useEffect, type RefObject } from 'react';
import { animate } from 'animejs/animation';
import { stagger } from 'animejs/utils';
import { shouldAnimateTransition } from '../../lib/uxRuntime';

export const EASE_OUT_STANDARD = [0.22, 1, 0.36, 1] as const;
export const EASE_IN_EXIT = [0.4, 0, 1, 1] as const;

export const TRANSITION_UI = {
  duration: 0.16,
  ease: EASE_OUT_STANDARD,
} as const;

export const SPRING_PILL_TRANSITION = {
  type: 'spring' as const,
  stiffness: 540,
  damping: 38,
  mass: 0.7,
};

export const SPRING_CARD_LAYOUT = {
  type: 'spring' as const,
  stiffness: 420,
  damping: 34,
  mass: 0.8,
};

export const SPRING_MODAL_ENTER = {
  type: 'spring' as const,
  stiffness: 460,
  damping: 34,
  mass: 0.78,
};

export const SPRING_DRAWER_TRANSITION = {
  type: 'spring' as const,
  stiffness: 380,
  damping: 34,
  mass: 0.85,
};

/** Snappy 50ms exit transition so Escape-dismissal finishes well within 400ms (and 100-120ms E2E). */
export const FAST_EXIT_TRANSITION = {
  duration: 0.05,
  ease: EASE_IN_EXIT,
};

export function prefersReducedMotion(): boolean {
  return (
    typeof window !== 'undefined' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches
  );
}

/**
 * Returns interruptible transition props gated by switch frequency and reduced-motion.
 */
export function getFrequencyGatedTransition(scope = 'view') {
  if (!shouldAnimateTransition(scope)) {
    return { duration: 0 };
  }
  return TRANSITION_UI;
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
      opacity: [0.22, 1],
      translateY: [8, 0],
      duration: 240,
      delay: stagger(32),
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
