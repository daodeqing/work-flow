import { useEffect, useRef, type CSSProperties, type PointerEvent as ReactPointerEvent, type ReactNode } from 'react';
import { animate, stagger } from 'animejs';
import Ola from 'ola';
import { RefreshCw } from '../../assets/work-flow-action-icons';
import { useI18n } from '../i18n';
import { requestRateColor } from '../services/authFileRequests';
import type { HomeOverviewSnapshot } from '../services/homeOverview';
import { ShiftyAnimatedValue } from '../components/ShiftyAnimatedValue';

type OlaMultiHandle<K extends string> = Record<K, number> & {
  get: (name: K, now?: Date) => number;
  set: (values: Record<K, number>, time?: number) => void;
};

function prefersReducedMotion(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

function HomeSpotlightCard({
  className,
  dataStat,
  style,
  children,
}: {
  className: string;
  dataStat: string;
  style?: CSSProperties;
  children: ReactNode;
}) {
  const cardRef = useRef<HTMLElement>(null);
  const springRef = useRef<OlaMultiHandle<'x' | 'y' | 'alpha'> | null>(null);
  const targetRef = useRef({ x: 0, y: 0, alpha: 0 });
  const rafRef = useRef<number | null>(null);

  const startLoop = () => {
    if (rafRef.current !== null) return;
    const tick = () => {
      const el = cardRef.current;
      const sp = springRef.current;
      if (!el || !sp) {
        rafRef.current = null;
        return;
      }
      const x = sp.get('x');
      const y = sp.get('y');
      const alpha = sp.get('alpha');
      el.style.setProperty('--spot-x', `${x.toFixed(1)}px`);
      el.style.setProperty('--spot-y', `${y.toFixed(1)}px`);
      el.style.setProperty('--spot-alpha', alpha.toFixed(3));
      const tgt = targetRef.current;
      if (Math.abs(x - tgt.x) < 0.4 && Math.abs(y - tgt.y) < 0.4 && Math.abs(alpha - tgt.alpha) < 0.01) {
        el.style.setProperty('--spot-x', `${tgt.x.toFixed(1)}px`);
        el.style.setProperty('--spot-y', `${tgt.y.toFixed(1)}px`);
        el.style.setProperty('--spot-alpha', tgt.alpha.toFixed(3));
        rafRef.current = null;
        return;
      }
      rafRef.current = window.requestAnimationFrame(tick);
    };
    rafRef.current = window.requestAnimationFrame(tick);
  };

  useEffect(() => {
    return () => {
      if (rafRef.current !== null) window.cancelAnimationFrame(rafRef.current);
    };
  }, []);

  const handleMove = (e: ReactPointerEvent<HTMLElement>) => {
    if (prefersReducedMotion()) return;
    const el = cardRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const y = e.clientY - rect.top;
    if (!springRef.current) {
      springRef.current = Ola({ x, y, alpha: 0 }, 160) as unknown as OlaMultiHandle<'x' | 'y' | 'alpha'>;
    }
    const sp = springRef.current;
    targetRef.current = { x, y, alpha: 1 };
    sp.set({ x, y, alpha: 1 }, 140);
    startLoop();
  };

  const handleLeave = () => {
    const sp = springRef.current;
    if (!sp) return;
    targetRef.current = { ...targetRef.current, alpha: 0 };
    sp.set({ ...targetRef.current, alpha: 0 }, 180);
    startLoop();
  };

  return (
    <article
      ref={cardRef}
      className={`${className} ola-spotlight-card`}
      data-stat={dataStat}
      style={style}
      onPointerMove={handleMove}
      onPointerLeave={handleLeave}
    >
      {children}
    </article>
  );
}

export function HomeOverviewCards({ snapshot, loading, coreReady, onRefresh, actions }: {
  snapshot: HomeOverviewSnapshot | null;
  loading: boolean;
  coreReady: boolean;
  onRefresh: () => void;
  actions?: ReactNode;
}) {
  const { t, formatNumber } = useI18n();
  const gridRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const grid = gridRef.current;
    if (!grid || prefersReducedMotion()) return;
    const items = Array.from(grid.querySelectorAll<HTMLElement>('.home-stat-card'));
    if (items.length === 0) return;
    const anim = animate(items, {
      opacity: [0.25, 1],
      translateY: [6, 0],
      duration: 240,
      delay: stagger(36),
      ease: 'outCubic',
    });
    return () => {
      anim.pause();
      items.forEach((node) => {
        node.style.opacity = '';
        node.style.transform = '';
      });
    };
  }, []);

  const usage = snapshot?.usage;
  const credentials = snapshot?.credentials;
  const rate = usage?.successRate;
  const availability = credentials && credentials.total > 0 && credentials.unknown < credentials.total
    ? credentials.available / credentials.total * 100 : null;
  const unavailable = (remote: boolean) => t(loading ? 'common.loading' : remote && !coreReady ? 'home.overview.offline' : 'home.overview.unavailable');
  const cards = [
    {
      id: 'usage', label: t('home.overview.successRate'),
      valueNode: rate == null
        ? '—'
        : <ShiftyAnimatedValue value={rate} format={(v) => `${formatNumber(v, { maximumFractionDigits: 1 })}%`} />,
      description: usage ? t(usage.totalRequests ? 'home.overview.requests' : 'home.overview.noRequests', { count: formatNumber(usage.totalRequests) }) : unavailable(false),
      tone: 'neutral',
      error: snapshot?.errors.usage,
      percent: rate ?? null,
      meterLabel: t('home.overview.successRate'),
      meterColor: rate == null ? undefined : requestRateColor(rate / 100),
    },
    {
      id: 'credentials', label: t('home.overview.credentials'),
      valueNode: credentials
        ? <ShiftyAnimatedValue value={credentials.total} format={(v) => formatNumber(Math.round(v))} />
        : '—',
      description: credentials ? t('home.overview.credentialSummary', credentials)
        + (credentials.unknown ? ` · ${t('home.overview.unknownCredentials', { count: credentials.unknown })}` : '') : unavailable(true),
      tone: credentials?.available ? 'success' : credentials?.unavailable ? 'warning' : 'neutral',
      error: snapshot?.errors.credentials,
      percent: availability,
      meterColor: availability === null ? undefined : requestRateColor(availability / 100),
      meterLabel: t('home.overview.credentialAvailability'),
    },
    {
      id: 'providerKeys', label: t('home.overview.providerKeys'),
      valueNode: snapshot?.providerKeys == null
        ? '—'
        : <ShiftyAnimatedValue value={snapshot.providerKeys} format={(v) => formatNumber(Math.round(v))} />,
      description: snapshot?.providerKeys == null ? unavailable(true) : t('home.overview.providerKeysHint'),
      tone: 'neutral', error: snapshot?.errors.providerKeys,
    },
    {
      id: 'models', label: t('home.overview.models'),
      valueNode: snapshot?.models == null
        ? '—'
        : <ShiftyAnimatedValue value={snapshot.models.length} format={(v) => formatNumber(Math.round(v))} />,
      description: snapshot?.models == null ? unavailable(true) : t('home.overview.modelsHint'),
      tone: 'neutral', error: snapshot?.errors.models,
    },
  ];
  return (
    <section className="home-overview" aria-labelledby="home-overview-title" aria-busy={loading}>
      <div className="home-overview-heading">
        <div className="home-overview-label"><h2 id="home-overview-title">{t('home.overview.title')}</h2><span>{t('home.overview.period')}</span></div>
        <div className="home-overview-actions">{actions}<button type="button" className="icon-button quiet small-button" aria-label={t('home.overview.refresh')} title={t('home.overview.refresh')} disabled={loading} onClick={onRefresh}><RefreshCw size={14} className={loading ? 'spin' : undefined} /></button></div>
      </div>
      <div ref={gridRef} className="surface-card home-stat-grid">
        {cards.map((card) => <HomeSpotlightCard className={`home-stat-card ${card.tone}`} key={card.id} dataStat={card.id} style={'meterColor' in card && card.meterColor ? { '--stat-color': card.meterColor } as CSSProperties : undefined}>
          <h3>{card.label}</h3>
          <strong className="home-stat-value">{card.valueNode}</strong>
          {'percent' in card && <div
            className="home-stat-track"
            role={card.percent != null ? 'meter' : undefined}
            aria-hidden={card.percent == null ? true : undefined}
            aria-label={card.percent != null ? card.meterLabel : undefined}
            aria-valuemin={card.percent != null ? 0 : undefined}
            aria-valuemax={card.percent != null ? 100 : undefined}
            aria-valuenow={card.percent != null ? Math.max(0, Math.min(100, card.percent)) : undefined}
          ><span style={{ width: `${Math.max(0, Math.min(100, card.percent ?? 0))}%` }} /></div>}
          <p title={card.error || undefined}>{card.description}</p>
        </HomeSpotlightCard>)}
      </div>
    </section>
  );
}
