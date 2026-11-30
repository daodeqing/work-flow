import { useEffect, useMemo, useRef } from 'react';
import type { AnimationItem } from 'lottie-web';
import lottie from 'lottie-web/build/player/lottie_light';
import { useEcpaCanvasTheme } from '../themes/useEcpaCanvasTheme';

type RgbTuple = [number, number, number];

function hexToTuple(hex: string, fallback: RgbTuple): RgbTuple {
  const clean = hex.trim().replace(/^#/, '');
  if (clean.length === 6) {
    const r = parseInt(clean.slice(0, 2), 16) / 255;
    const g = parseInt(clean.slice(2, 4), 16) / 255;
    const b = parseInt(clean.slice(4, 6), 16) / 255;
    if ([r, g, b].every((n) => Number.isFinite(n))) return [r, g, b];
  }
  return fallback;
}

function prefersReducedMotion(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

function buildEcpaBeaconData(rgb: RgbTuple) {
  return {
    v: '5.7.4',
    fr: 30,
    ip: 0,
    op: 26,
    w: 24,
    h: 24,
    nm: 'ecpa-beacon',
    ddd: 0,
    assets: [],
    layers: [
      {
        ddd: 0,
        ind: 1,
        ty: 4,
        nm: 'ring',
        sr: 1,
        ks: {
          o: {
            a: 1,
            k: [
              { i: { x: [0.66], y: [1] }, o: { x: [0.33], y: [0] }, t: 0, s: [0] },
              { i: { x: [0.66], y: [1] }, o: { x: [0.33], y: [0] }, t: 6, s: [48] },
              { t: 24, s: [0] },
            ],
          },
          s: {
            a: 1,
            k: [
              { i: { x: [0.22, 0.22, 0.22], y: [1, 1, 1] }, o: { x: [0.33, 0.33, 0.33], y: [0, 0, 0] }, t: 0, s: [42, 42, 100] },
              { t: 24, s: [120, 120, 100] },
            ],
          },
          p: { a: 0, k: [12, 12, 0] },
          a: { a: 0, k: [0, 0, 0] },
        },
        shapes: [
          {
            ty: 'el',
            p: { a: 0, k: [0, 0] },
            s: { a: 0, k: [16, 16] },
            nm: 'ring-el',
          },
          {
            ty: 'st',
            c: { a: 0, k: [...rgb, 1] },
            o: { a: 0, k: 100 },
            w: { a: 0, k: 2 },
            nm: 'ring-st',
          },
        ],
        ip: 0,
        op: 26,
        st: 0,
      },
      {
        ddd: 0,
        ind: 2,
        ty: 4,
        nm: 'core',
        sr: 1,
        ks: {
          o: { a: 0, k: 100 },
          s: {
            a: 1,
            k: [
              { i: { x: [0.22, 0.22, 0.22], y: [1, 1, 1] }, o: { x: [0.33, 0.33, 0.33], y: [0, 0, 0] }, t: 0, s: [76, 76, 100] },
              { i: { x: [0.22, 0.22, 0.22], y: [1, 1, 1] }, o: { x: [0.33, 0.33, 0.33], y: [0, 0, 0] }, t: 10, s: [110, 110, 100] },
              { t: 20, s: [100, 100, 100] },
            ],
          },
          p: { a: 0, k: [12, 12, 0] },
          a: { a: 0, k: [0, 0, 0] },
        },
        shapes: [
          {
            ty: 'el',
            p: { a: 0, k: [0, 0] },
            s: { a: 0, k: [9, 9] },
            nm: 'core-el',
          },
          {
            ty: 'fl',
            c: { a: 0, k: [...rgb, 1] },
            o: { a: 0, k: 100 },
            nm: 'core-fl',
          },
        ],
        ip: 0,
        op: 26,
        st: 0,
      },
    ],
  };
}

export function EcpaLottieBeacon({
  tone,
  size = 14,
  pulseKey = 0,
}: {
  tone: 'success' | 'warning' | 'error' | 'info';
  size?: number;
  pulseKey?: number | string;
}) {
  const theme = useEcpaCanvasTheme();
  const hostRef = useRef<HTMLSpanElement>(null);
  const animRef = useRef<AnimationItem | null>(null);

  const colorHex =
    tone === 'success' ? theme.ok : tone === 'warning' ? theme.warn : tone === 'error' ? theme.err : theme.secondary;

  const animationData = useMemo(
    () => buildEcpaBeaconData(hexToTuple(colorHex, [0.06, 0.72, 0.5])),
    [colorHex],
  );

  useEffect(() => {
    const el = hostRef.current;
    if (!el) return;
    let instance: AnimationItem | null = null;
    try {
      const reduced = prefersReducedMotion();
      instance = lottie.loadAnimation({
        container: el,
        renderer: 'svg',
        loop: false,
        autoplay: !reduced,
        animationData,
      });
      if (reduced) {
        instance.goToAndStop(22, true);
      }
      animRef.current = instance;
    } catch {
      // ignore render error
    }
    return () => {
      instance?.destroy();
      animRef.current = null;
    };
  }, [animationData]);

  useEffect(() => {
    if (prefersReducedMotion() || document.hidden) return;
    animRef.current?.goToAndPlay(0, true);
  }, [pulseKey]);

  return (
    <span
      ref={hostRef}
      aria-hidden="true"
      className="ecpa-lottie-beacon"
      style={{
        display: 'inline-flex',
        flex: 'none',
        alignItems: 'center',
        justifyContent: 'center',
        width: size,
        height: size,
      }}
    />
  );
}
