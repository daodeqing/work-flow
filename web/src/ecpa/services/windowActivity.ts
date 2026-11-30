import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { startActivePolling } from './activePolling';

let nativeActive = false;
let embeddedHostActive = true;
let active = false;
let initialized = false;
const listeners = new Set<() => void>();
const recompute = () => {
  const next = nativeActive && embeddedHostActive;
  if (active === next) return;
  active = next;
  listeners.forEach(listener => listener());
};
const publishNative = (value: boolean) => {
  if (nativeActive === value) return;
  nativeActive = value;
  recompute();
};
export const setEmbeddedHostActive = (value: boolean) => {
  if (embeddedHostActive === value) return;
  embeddedHostActive = value;
  recompute();
};
export const windowActivity = {
  active: () => active,
  subscribe: (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; },
};
export const pollWhileActive = (refresh: () => void, interval: number, pause?: () => void) =>
  startActivePolling(windowActivity, refresh, interval, pause);

// One application-lifetime subscription. Native visibility avoids treating an
// unfocused/occluded window on a second monitor as hidden (#493).
export async function initializeWindowActivity() {
  if (initialized) return;
  initialized = true;
  if (!isTauri()) {
    const update = () => publishNative(!document.hidden);
    document.addEventListener('visibilitychange', update);
    update();
    return;
  }
  let revision = 0;
  try {
    await listen<boolean>('main-window-activity', ({ payload }) => { ++revision; publishNative(payload); });
    const before = revision;
    const initial = await invoke<boolean>('main_window_active');
    if (revision === before) publishNative(initial);
  } catch (error) {
    // A visibility-query failure must not prevent the application from starting.
    console.error('Failed to initialize window activity', error);
    if (revision === 0) publishNative(true);
  }
}
