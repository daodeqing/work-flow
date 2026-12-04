import { useEffect, useMemo, useRef } from 'react';
import type { AnimationItem } from 'lottie-web';
import lottie from 'lottie-web/build/player/lottie_light';
import { prefersReducedMotion } from './motion';

type RgbaTuple = [number, number, number, number];

const BEACON_COLORS: Record<'live' | 'new' | 'paused', RgbaTuple> = {
  live: [0.063, 0.725, 0.506, 1], // #10B981
  new: [0.145, 0.388, 0.922, 1], // #2563EB
  paused: [0.851, 0.467, 0.024, 1], // #D97706
};

function buildBeaconLottieData(color: RgbaTuple) {
  return {
    v: '5.7.4',
    fr: 30,
    ip: 0,
    op: 36,
    w: 24,
    h: 24,
    nm: 'wf-sync-beacon',
    ddd: 0,
    assets: [],
    layers: [
      {
        ddd: 0,
        ind: 1,
        ty: 4,
        nm: 'sonar-ring',
        sr: 1,
        ks: {
          o: {
            a: 1,
            k: [
              { t: 0, s: [68], i: { x: [0.22], y: [1] }, o: { x: [0.36], y: [0] } },
              { t: 30, s: [0], i: { x: [0.22], y: [1] }, o: { x: [0.36], y: [0] } },
              { t: 36, s: [0] },
            ],
          },
          r: { a: 0, k: 0 },
          p: { a: 0, k: [12, 12, 0] },
          a: { a: 0, k: [0, 0, 0] },
          s: {
            a: 1,
            k: [
              {
                t: 0,
                s: [42, 42, 100],
                i: { x: [0.22, 0.22, 0.22], y: [1, 1, 1] },
                o: { x: [0.36, 0.36, 0.36], y: [0, 0, 0] },
              },
              { t: 30, s: [115, 115, 100] },
            ],
          },
        },
        ao: 0,
        shapes: [
          {
            ty: 'gr',
            nm: 'ring-group',
            it: [
              { ty: 'el', p: { a: 0, k: [0, 0] }, s: { a: 0, k: [18, 18] }, nm: 'ellipse' },
              {
                ty: 'st',
                c: { a: 0, k: color },
                o: { a: 0, k: 100 },
                w: { a: 0, k: 2 },
                lc: 2,
                lj: 2,
                nm: 'stroke',
              },
              {
                ty: 'tr',
                p: { a: 0, k: [0, 0] },
                a: { a: 0, k: [0, 0] },
                s: { a: 0, k: [100, 100] },
                r: { a: 0, k: 0 },
                o: { a: 0, k: 100 },
              },
            ],
          },
        ],
        ip: 0,
        op: 36,
        st: 0,
      },
      {
        ddd: 0,
        ind: 2,
        ty: 4,
        nm: 'core-dot',
        sr: 1,
        ks: {
          o: { a: 0, k: 100 },
          r: { a: 0, k: 0 },
          p: { a: 0, k: [12, 12, 0] },
          a: { a: 0, k: [0, 0, 0] },
          s: {
            a: 1,
            k: [
              {
                t: 0,
                s: [100, 100, 100],
                i: { x: [0.22, 0.22, 0.22], y: [1, 1, 1] },
                o: { x: [0.36, 0.36, 0.36], y: [0, 0, 0] },
              },
              {
                t: 10,
                s: [122, 122, 100],
                i: { x: [0.22, 0.22, 0.22], y: [1, 1, 1] },
                o: { x: [0.36, 0.36, 0.36], y: [0, 0, 0] },
              },
              { t: 24, s: [100, 100, 100] },
            ],
          },
        },
        ao: 0,
        shapes: [
          {
            ty: 'gr',
            nm: 'dot-group',
            it: [
              { ty: 'el', p: { a: 0, k: [0, 0] }, s: { a: 0, k: [8, 8] }, nm: 'ellipse' },
              { ty: 'fl', c: { a: 0, k: color }, o: { a: 0, k: 100 }, nm: 'fill' },
              {
                ty: 'tr',
                p: { a: 0, k: [0, 0] },
                a: { a: 0, k: [0, 0] },
                s: { a: 0, k: [100, 100] },
                r: { a: 0, k: 0 },
                o: { a: 0, k: 100 },
              },
            ],
          },
        ],
        ip: 0,
        op: 36,
        st: 0,
      },
    ],
  };
}

function buildSuccessPulseLottieData() {
  const emerald: RgbaTuple = [0.02, 0.588, 0.412, 1];
  return {
    v: '5.7.4',
    fr: 30,
    ip: 0,
    op: 28,
    w: 28,
    h: 28,
    nm: 'wf-sync-success',
    ddd: 0,
    assets: [],
    layers: [
      {
        ddd: 0,
        ind: 1,
        ty: 4,
        nm: 'burst-ring',
        sr: 1,
        ks: {
          o: {
            a: 1,
            k: [
              { t: 0, s: [85], i: { x: [0.22], y: [1] }, o: { x: [0.36], y: [0] } },
              { t: 22, s: [0] },
            ],
          },
          r: { a: 0, k: 0 },
          p: { a: 0, k: [14, 14, 0] },
          a: { a: 0, k: [0, 0, 0] },
          s: {
            a: 1,
            k: [
              {
                t: 0,
                s: [45, 45, 100],
                i: { x: [0.22, 0.22, 0.22], y: [1, 1, 1] },
                o: { x: [0.36, 0.36, 0.36], y: [0, 0, 0] },
              },
              { t: 22, s: [118, 118, 100] },
            ],
          },
        },
        ao: 0,
        shapes: [
          {
            ty: 'gr',
            nm: 'ring',
            it: [
              { ty: 'el', p: { a: 0, k: [0, 0] }, s: { a: 0, k: [20, 20] }, nm: 'el' },
              {
                ty: 'st',
                c: { a: 0, k: emerald },
                o: { a: 0, k: 100 },
                w: { a: 0, k: 2 },
                lc: 2,
                lj: 2,
                nm: 'st',
              },
              {
                ty: 'tr',
                p: { a: 0, k: [0, 0] },
                a: { a: 0, k: [0, 0] },
                s: { a: 0, k: [100, 100] },
                r: { a: 0, k: 0 },
                o: { a: 0, k: 100 },
              },
            ],
          },
        ],
        ip: 0,
        op: 28,
        st: 0,
      },
      {
        ddd: 0,
        ind: 2,
        ty: 4,
        nm: 'check-mark',
        sr: 1,
        ks: {
          o: {
            a: 1,
            k: [
              { t: 0, s: [0] },
              { t: 5, s: [100] },
              { t: 28, s: [100] },
            ],
          },
          r: { a: 0, k: 0 },
          p: { a: 0, k: [14, 14, 0] },
          a: { a: 0, k: [0, 0, 0] },
          s: {
            a: 1,
            k: [
              {
                t: 0,
                s: [65, 65, 100],
                i: { x: [0.22, 0.22, 0.22], y: [1, 1, 1] },
                o: { x: [0.36, 0.36, 0.36], y: [0, 0, 0] },
              },
              {
                t: 11,
                s: [110, 110, 100],
                i: { x: [0.22, 0.22, 0.22], y: [1, 1, 1] },
                o: { x: [0.36, 0.36, 0.36], y: [0, 0, 0] },
              },
              { t: 18, s: [100, 100, 100] },
            ],
          },
        },
        ao: 0,
        shapes: [
          {
            ty: 'gr',
            nm: 'check',
            it: [
              {
                ty: 'sh',
                nm: 'path',
                ks: {
                  a: 0,
                  k: {
                    c: false,
                    v: [
                      [-5, 0.5],
                      [-1.5, 4],
                      [5.5, -3.5],
                    ],
                    i: [
                      [0, 0],
                      [0, 0],
                      [0, 0],
                    ],
                    o: [
                      [0, 0],
                      [0, 0],
                      [0, 0],
                    ],
                  },
                },
              },
              {
                ty: 'st',
                c: { a: 0, k: emerald },
                o: { a: 0, k: 100 },
                w: { a: 0, k: 2.4 },
                lc: 2,
                lj: 2,
                nm: 'st',
              },
              {
                ty: 'tr',
                p: { a: 0, k: [0, 0] },
                a: { a: 0, k: [0, 0] },
                s: { a: 0, k: [100, 100] },
                r: { a: 0, k: 0 },
                o: { a: 0, k: 100 },
              },
            ],
          },
        ],
        ip: 0,
        op: 28,
        st: 0,
      },
    ],
  };
}

function buildEmptyOrbitLottieData(tone: 'blue' | 'violet') {
  const primary: RgbaTuple =
    tone === 'violet' ? [0.486, 0.227, 0.929, 1] : [0.145, 0.388, 0.922, 1];
  const secondary: RgbaTuple =
    tone === 'violet' ? [0.655, 0.545, 0.98, 1] : [0.031, 0.569, 0.698, 1];
  return {
    v: '5.7.4',
    fr: 30,
    ip: 0,
    op: 45,
    w: 64,
    h: 64,
    nm: 'wf-empty-orbit',
    ddd: 0,
    assets: [],
    layers: [
      {
        ddd: 0,
        ind: 1,
        ty: 4,
        nm: 'outer-orbit',
        sr: 1,
        ks: {
          o: {
            a: 1,
            k: [
              { t: 0, s: [0] },
              { t: 18, s: [42] },
            ],
          },
          r: {
            a: 1,
            k: [
              { t: 0, s: [-40], i: { x: [0.22], y: [1] }, o: { x: [0.36], y: [0] } },
              { t: 45, s: [0] },
            ],
          },
          p: { a: 0, k: [32, 32, 0] },
          a: { a: 0, k: [0, 0, 0] },
          s: {
            a: 1,
            k: [
              {
                t: 0,
                s: [82, 82, 100],
                i: { x: [0.22, 0.22, 0.22], y: [1, 1, 1] },
                o: { x: [0.36, 0.36, 0.36], y: [0, 0, 0] },
              },
              { t: 36, s: [100, 100, 100] },
            ],
          },
        },
        ao: 0,
        shapes: [
          {
            ty: 'gr',
            nm: 'orbit',
            it: [
              { ty: 'el', p: { a: 0, k: [0, 0] }, s: { a: 0, k: [48, 48] }, nm: 'el' },
              {
                ty: 'st',
                c: { a: 0, k: secondary },
                o: { a: 0, k: 100 },
                w: { a: 0, k: 1.8 },
                lc: 2,
                lj: 2,
                d: [
                  { n: 'd', nm: 'dash', v: { a: 0, k: 6 } },
                  { n: 'g', nm: 'gap', v: { a: 0, k: 5 } },
                ],
                nm: 'st',
              },
              {
                ty: 'tr',
                p: { a: 0, k: [0, 0] },
                a: { a: 0, k: [0, 0] },
                s: { a: 0, k: [100, 100] },
                r: { a: 0, k: 0 },
                o: { a: 0, k: 100 },
              },
            ],
          },
        ],
        ip: 0,
        op: 45,
        st: 0,
      },
      {
        ddd: 0,
        ind: 2,
        ty: 4,
        nm: 'core-diamond',
        sr: 1,
        ks: {
          o: {
            a: 1,
            k: [
              { t: 0, s: [20] },
              { t: 20, s: [100] },
            ],
          },
          r: {
            a: 1,
            k: [
              { t: 0, s: [25], i: { x: [0.22], y: [1] }, o: { x: [0.36], y: [0] } },
              { t: 34, s: [45] },
            ],
          },
          p: { a: 0, k: [32, 32, 0] },
          a: { a: 0, k: [0, 0, 0] },
          s: {
            a: 1,
            k: [
              {
                t: 0,
                s: [70, 70, 100],
                i: { x: [0.22, 0.22, 0.22], y: [1, 1, 1] },
                o: { x: [0.36, 0.36, 0.36], y: [0, 0, 0] },
              },
              { t: 34, s: [100, 100, 100] },
            ],
          },
        },
        ao: 0,
        shapes: [
          {
            ty: 'gr',
            nm: 'diamond',
            it: [
              {
                ty: 'rc',
                p: { a: 0, k: [0, 0] },
                s: { a: 0, k: [18, 18] },
                r: { a: 0, k: 4 },
                nm: 'rc',
              },
              { ty: 'fl', c: { a: 0, k: primary }, o: { a: 0, k: 18 }, nm: 'fl' },
              {
                ty: 'st',
                c: { a: 0, k: primary },
                o: { a: 0, k: 100 },
                w: { a: 0, k: 2 },
                lc: 2,
                lj: 2,
                nm: 'st',
              },
              {
                ty: 'tr',
                p: { a: 0, k: [0, 0] },
                a: { a: 0, k: [0, 0] },
                s: { a: 0, k: [100, 100] },
                r: { a: 0, k: 0 },
                o: { a: 0, k: 100 },
              },
            ],
          },
        ],
        ip: 0,
        op: 45,
        st: 0,
      },
    ],
  };
}

/**
 * Finite vector Lottie beacon (`lottie-web/build/player/lottie_light`).
 * Plays a single crisp radar pulse on mount, status change, or sync pulseTrigger —
 * zero infinite animations at rest and respects `prefers-reduced-motion`.
 */
export function LottieSyncBeacon({
  status,
  pulseTrigger = 0,
  size = 16,
}: {
  status: 'live' | 'new' | 'paused';
  pulseTrigger?: number;
  size?: number;
}) {
  const hostRef = useRef<HTMLSpanElement>(null);
  const animRef = useRef<AnimationItem | null>(null);
  const animationData = useMemo(
    () => buildBeaconLottieData(BEACON_COLORS[status]),
    [status],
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
        instance.goToAndStop(24, true);
      }
      animRef.current = instance;
    } catch {
      // keep fallback dot clean
    }
    return () => {
      instance?.destroy();
      animRef.current = null;
    };
  }, [animationData]);

  useEffect(() => {
    if (pulseTrigger <= 0 || prefersReducedMotion() || document.hidden) return;
    animRef.current?.goToAndPlay(0, true);
  }, [pulseTrigger]);

  return (
    <span
      ref={hostRef}
      aria-hidden="true"
      className="inline-flex shrink-0 items-center justify-center"
      style={{ width: size, height: size }}
    />
  );
}

/**
 * Crisp finite Lottie vector check-burst played after Overview refresh completes.
 */
export function LottieSuccessBurst({
  playKey,
  size = 18,
}: {
  playKey: number;
  size?: number;
}) {
  const hostRef = useRef<HTMLSpanElement>(null);
  const animationData = useMemo(() => buildSuccessPulseLottieData(), []);

  useEffect(() => {
    if (playKey <= 0) return;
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
        instance.goToAndStop(18, true);
      }
    } catch {
      // safe no-op
    }
    return () => {
      instance?.destroy();
    };
  }, [animationData, playKey]);

  return (
    <span
      ref={hostRef}
      aria-hidden="true"
      className="inline-flex shrink-0 items-center justify-center"
      style={{ width: size, height: size }}
    />
  );
}

/**
 * Architectural Lottie geometric orbit emblem for empty states (finite entrance, 0 idle CPU).
 */
export function LottieEmptyOrbit({
  tone = 'blue',
  size = 54,
}: {
  tone?: 'blue' | 'violet';
  size?: number;
}) {
  const hostRef = useRef<HTMLDivElement>(null);
  const animationData = useMemo(() => buildEmptyOrbitLottieData(tone), [tone]);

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
        instance.goToAndStop(45, true);
      }
    } catch {
      // safe no-op
    }
    return () => {
      instance?.destroy();
    };
  }, [animationData]);

  return (
    <div
      ref={hostRef}
      aria-hidden="true"
      className="mx-auto flex items-center justify-center"
      style={{ width: size, height: size }}
    />
  );
}
