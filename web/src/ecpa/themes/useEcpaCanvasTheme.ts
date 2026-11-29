import { useEffect, useState } from 'react';
import { getEcpaHostElement } from '../embedHost';

export interface ConstellationPalette {
  surface: string;
  accent: string;
  secondary: string;
  ok: string;
  warn: string;
  err: string;
  textMuted: string;
  isDark?: boolean;
}

let colorProbeCtx: CanvasRenderingContext2D | null | undefined;

function normalizeCssColor(raw: string, fallback: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return fallback;
  if (/^#[0-9a-f]{3,8}$/i.test(trimmed)) {
    if (trimmed.length === 4) {
      return `#${trimmed[1]}${trimmed[1]}${trimmed[2]}${trimmed[2]}${trimmed[3]}${trimmed[3]}`;
    }
    return trimmed.slice(0, 7);
  }
  try {
    if (colorProbeCtx === undefined && typeof document !== 'undefined') {
      colorProbeCtx = document.createElement('canvas').getContext('2d');
    }
    if (!colorProbeCtx) return fallback;
    colorProbeCtx.fillStyle = fallback;
    colorProbeCtx.fillStyle = trimmed;
    const resolved = colorProbeCtx.fillStyle;
    if (typeof resolved === 'string' && resolved.startsWith('#')) {
      return resolved;
    }
    const m = typeof resolved === 'string' && resolved.match(/rgba?\((\d+),\s*(\d+),\s*(\d+)/i);
    if (m) {
      const hex = [m[1], m[2], m[3]]
        .map((part) => Math.max(0, Math.min(255, Number(part))).toString(16).padStart(2, '0'))
        .join('');
      return `#${hex}`;
    }
  } catch {
    return fallback;
  }
  return fallback;
}

export interface EcpaCanvasTheme extends ConstellationPalette {
  border: string;
  textPrimary: string;
  surfaceSubtle: string;
}

function readHostTheme(): EcpaCanvasTheme {
  const host = getEcpaHostElement();
  const isDark = host?.dataset.theme === 'dark';
  if (!host || typeof window === 'undefined') {
    return {
      isDark,
      surface: isDark ? '#111827' : '#ffffff',
      surfaceSubtle: isDark ? '#1e293b' : '#f4f6fa',
      accent: isDark ? '#60a5fa' : '#2563eb',
      secondary: '#0891b2',
      ok: '#10b981',
      warn: '#f59e0b',
      err: '#ef4444',
      textPrimary: isDark ? '#f1f5f9' : '#0f172a',
      textMuted: isDark ? '#94a3b8' : '#64748b',
      border: isDark ? '#334155' : '#e2e8f0',
    };
  }
  const styles = window.getComputedStyle(host);
  const pick = (names: string[], fallback: string) => {
    for (const name of names) {
      const val = styles.getPropertyValue(name);
      if (val && val.trim()) return normalizeCssColor(val, fallback);
    }
    return fallback;
  };
  return {
    isDark,
    surface: pick(['--color-surface', '--bg-card'], isDark ? '#111827' : '#ffffff'),
    surfaceSubtle: pick(['--color-surface-subtle', '--bg-tertiary'], isDark ? '#1e293b' : '#f4f6fa'),
    accent: pick(['--ui-accent', '--color-accent', '--primary-color'], isDark ? '#60a5fa' : '#2563eb'),
    secondary: pick(['--color-info'], '#0891b2'),
    ok: pick(['--color-success', '--success-color'], '#10b981'),
    warn: pick(['--color-warning', '--warning-color'], '#f59e0b'),
    err: pick(['--color-danger', '--error-color'], '#ef4444'),
    textPrimary: pick(['--color-text-primary', '--text-primary'], isDark ? '#f1f5f9' : '#0f172a'),
    textMuted: pick(['--color-text-muted', '--text-tertiary'], isDark ? '#94a3b8' : '#64748b'),
    border: pick(['--color-border-default', '--border-color'], isDark ? '#334155' : '#e2e8f0'),
  };
}

export function useEcpaCanvasTheme(): EcpaCanvasTheme {
  const [theme, setTheme] = useState<EcpaCanvasTheme>(() => readHostTheme());

  useEffect(() => {
    const sync = () => setTheme(readHostTheme());
    sync();
    const host = getEcpaHostElement();
    if (!host || typeof MutationObserver === 'undefined') return;
    const observer = new MutationObserver(sync);
    observer.observe(host, {
      attributes: true,
      attributeFilter: ['data-theme', 'data-theme-id', 'style'],
    });
    return () => observer.disconnect();
  }, []);

  return theme;
}
