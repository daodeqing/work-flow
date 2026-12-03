import { Puzzle } from '../../assets/work-flow-action-icons';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { pluginsApi, type PluginListEntry } from '../services/plugins';
import { safePluginLogoUrl } from '../services/pluginLogos';

let pluginLookup: Promise<PluginListEntry[]> | undefined;
const MAX_LOADED_LOGO_CACHE = 500;
const loadedLogoUrls = new Set<string>();

function rememberLoadedLogo(url: string) {
  if (loadedLogoUrls.has(url)) return;
  if (loadedLogoUrls.size >= MAX_LOADED_LOGO_CACHE) {
    const oldest = loadedLogoUrls.values().next().value;
    if (oldest !== undefined) loadedLogoUrls.delete(oldest);
  }
  loadedLogoUrls.add(url);
}

export type PluginLogoLoadState = {
  url: string;
  reloadKey: number;
  status: 'loading' | 'loaded' | 'failed';
};

export function resolvePluginLogoStatus(
  safeUrl: string | undefined,
  reloadKey: number,
  state: PluginLogoLoadState | null,
  cachedLoaded: boolean,
): 'fallback' | 'loading' | 'loaded' {
  if (!safeUrl) return 'fallback';
  if (state && state.url === safeUrl && state.reloadKey === reloadKey) {
    return state.status === 'failed' ? 'fallback' : state.status;
  }
  return cachedLoaded ? 'loaded' : 'loading';
}

/** Installed plugins, shared by concurrent callers; failures yield no logos. */
export function usePluginList(): PluginListEntry[] {
  const [plugins, setPlugins] = useState<PluginListEntry[]>([]);
  useEffect(() => {
    let active = true;
    const lookup = pluginLookup ??= pluginsApi.list().then(result => result.plugins).catch(() => []);
    void lookup.then(list => { if (active) setPlugins(list); }).finally(() => {
      if (pluginLookup === lookup) pluginLookup = undefined;
    });
    return () => { active = false; };
  }, []);
  return plugins;
}

type ProviderLogoProps = { src?: string; size: number; className?: string; reloadKey?: number; };

/** Remote plugin logo with a generic icon when it is missing, unsafe or fails to load. */
export function PluginLogo({ src, size, className = 'provider-logo', reloadKey = 0 }: ProviderLogoProps) {
  const safe = safePluginLogoUrl(src);
  const imgRef = useRef<HTMLImageElement>(null);
  const [loadState, setLoadState] = useState<PluginLogoLoadState | null>(null);
  const cachedLoaded = Boolean(safe && loadedLogoUrls.has(safe));
  const status = resolvePluginLogoStatus(safe, reloadKey, loadState, cachedLoaded);

  useLayoutEffect(() => {
    if (!safe || status !== 'loading') return;
    const img = imgRef.current;
    if (img && img.complete && img.naturalWidth > 0) {
      rememberLoadedLogo(safe);
      setLoadState({ url: safe, reloadKey, status: 'loaded' });
    }
  }, [safe, reloadKey, status]);

  if (!safe || status === 'fallback') {
    return <Puzzle className={className} size={size} aria-hidden="true" />;
  }
  return <img
    ref={imgRef}
    key={`${safe}:${reloadKey}`}
    src={safe}
    alt=""
    className={className}
    width={size}
    height={size}
    referrerPolicy="no-referrer"
    loading="lazy"
    onLoad={() => {
      rememberLoadedLogo(safe);
      setLoadState({ url: safe, reloadKey, status: 'loaded' });
    }}
    onError={() => {
      loadedLogoUrls.delete(safe);
      setLoadState({ url: safe, reloadKey, status: 'failed' });
    }}
  />;
}
