export interface OmarchyThemeDto {
  available: boolean;
  theme_name: string | null;
  is_light: boolean;
  colors: Record<string, string>;
  source_path: string | null;
}

const SURFACE_STORAGE_KEY = 'wf:surface';
const HEX_COLOR_RE = /^#[0-9a-fA-F]{6}([0-9a-fA-F]{2})?$/;

const FALLBACK_DARK_OMARCHY: OmarchyThemeDto = {
  available: true,
  theme_name: 'tokyo-night',
  is_light: false,
  colors: {
    background: '#1a1b26',
    foreground: '#c0caf5',
    accent: '#7aa2f7',
    color0: '#15161e',
    color1: '#f7768e',
    color2: '#9ece6a',
    color3: '#e0af68',
    color4: '#7aa2f7',
    color8: '#414868',
  },
  source_path: null,
};

function safeHex(raw: string | undefined, fallback: string): string {
  if (!raw) return fallback;
  const trimmed = raw.trim();
  return HEX_COLOR_RE.test(trimmed) ? trimmed : fallback;
}

export function isOmarchySurface(): boolean {
  if (typeof window === 'undefined') return false;
  try {
    const params = new URLSearchParams(window.location.search);
    const param = params.get('surface')?.trim().toLowerCase();
    if (param === 'omarchy') {
      window.localStorage.setItem(SURFACE_STORAGE_KEY, 'omarchy');
      return true;
    }
    if (param === 'default') {
      window.localStorage.removeItem(SURFACE_STORAGE_KEY);
      return false;
    }
    return window.localStorage.getItem(SURFACE_STORAGE_KEY) === 'omarchy';
  } catch {
    return false;
  }
}

export function clearOmarchyTheme(): void {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  delete root.dataset.omarchyTheme;
  delete root.dataset.omarchyMode;
  delete root.dataset.omarchyName;
}

export function applyOmarchyTheme(theme: OmarchyThemeDto): void {
  if (typeof document === 'undefined') return;
  const c = theme.colors ?? {};
  const isLight = Boolean(theme.is_light);
  const bg = safeHex(c.background, isLight ? '#eff1f5' : '#1a1b26');
  const bgSurface = safeHex(
    c.lighter_background,
    isLight ? '#ffffff' : '#24283b',
  );
  const bgSunken = safeHex(
    c.darker_background || c.color0,
    isLight ? '#e6e9ef' : '#0e0e14',
  );
  const fg = safeHex(c.foreground, isLight ? '#2c2f3e' : '#a9b1d6');
  const fgBright = safeHex(c.bright_foreground, fg);
  const fgDim = safeHex(
    c.dark_foreground || c.color8,
    isLight ? '#6c6f85' : '#565f89',
  );
  const accent = safeHex(c.accent || c.color4 || c.color12, isLight ? '#1e66f5' : '#7aa2f7');
  const red = safeHex(c.color1 || c.color9, isLight ? '#d20f39' : '#f7768e');
  const green = safeHex(c.color2 || c.color10, isLight ? '#40a02b' : '#9ece6a');
  const yellow = safeHex(c.color3 || c.color11, isLight ? '#df8e1d' : '#e0af68');
  const magenta = safeHex(c.color5 || c.color13, isLight ? '#8839ef' : '#bb9af7');
  const cyan = safeHex(c.color6 || c.color14, isLight ? '#179299' : '#7dcfff');
  const muted = safeHex(c.color8 || c.dark_foreground, fgDim);

  const root = document.documentElement;
  root.dataset.omarchyTheme = 'active';
  root.dataset.omarchyMode = isLight ? 'light' : 'dark';
  if (theme.theme_name) {
    root.dataset.omarchyName = theme.theme_name;
  }

  root.style.setProperty('--omarchy-bg', bg);
  root.style.setProperty('--omarchy-bg-surface', bgSurface);
  root.style.setProperty('--omarchy-bg-sunken', bgSunken);
  root.style.setProperty('--omarchy-fg', fg);
  root.style.setProperty('--omarchy-fg-bright', fgBright);
  root.style.setProperty('--omarchy-fg-dim', fgDim);
  root.style.setProperty('--omarchy-accent', accent);
  root.style.setProperty('--omarchy-red', red);
  root.style.setProperty('--omarchy-green', green);
  root.style.setProperty('--omarchy-yellow', yellow);
  root.style.setProperty('--omarchy-magenta', magenta);
  root.style.setProperty('--omarchy-cyan', cyan);
  root.style.setProperty('--omarchy-muted', muted);
}

export async function syncOmarchyThemeFromHub(baseUrl: string): Promise<OmarchyThemeDto | null> {
  if (!isOmarchySurface()) {
    clearOmarchyTheme();
    return null;
  }
  const url = baseUrl ? `${baseUrl}/api/v1/theme/omarchy` : '/api/v1/theme/omarchy';
  try {
    const resp = await fetch(url, { headers: { Accept: 'application/json' } });
    if (resp.ok) {
      const data = (await resp.json()) as OmarchyThemeDto;
      if (data && data.available && data.colors && Object.keys(data.colors).length > 0) {
        applyOmarchyTheme(data);
        return data;
      }
    }
  } catch {
    // Fall back to clean Omarchy dark defaults when hub theme file is absent
  }
  applyOmarchyTheme(FALLBACK_DARK_OMARCHY);
  return FALLBACK_DARK_OMARCHY;
}
