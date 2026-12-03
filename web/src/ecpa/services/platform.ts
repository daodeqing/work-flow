import { isTauri as nativeIsTauri, invoke as nativeInvoke } from '@tauri-apps/api/core';
import { getVersion as nativeGetVersion } from '@tauri-apps/api/app';
import { getCurrentWindow as nativeWindow } from '@tauri-apps/api/window';
import { getCurrentWebview as nativeWebview } from '@tauri-apps/api/webview';
import { open as nativeOpen, save as nativeSave } from '@tauri-apps/plugin-dialog';

let browserMockInstalled = false;
let browserMockInitPromise: Promise<boolean> | null = null;
const startedInNativeTauri = typeof window !== 'undefined' && nativeIsTauri();

export const isTauri = (): boolean => startedInNativeTauri || nativeIsTauri();
export const isEmbeddedBrowserMock = (): boolean => browserMockInstalled;

/**
 * Installs ECPA's headless browser mock IPC when running outside native Tauri
 * (e.g. plain browser dev mode or Playwright E2E) without injecting any floating
 * debug toolbar into `document.body`.
 */
export async function ensureEcpaBrowserMock(): Promise<boolean> {
  if (startedInNativeTauri || nativeIsTauri()) return false;
  if (browserMockInstalled) return true;
  if (browserMockInitPromise) return browserMockInitPromise;

  browserMockInitPromise = (async () => {
    try {
      const [{ emit }, { mockConvertFileSrc, mockIPC, mockWindows }, { createBrowserMockRuntime }] =
        await Promise.all([
          import('@tauri-apps/api/event'),
          import('@tauri-apps/api/mocks'),
          import('../mocks/browserMockRuntime'),
        ]);

      mockWindows('main');
      mockConvertFileSrc('windows');

      const runtime = createBrowserMockRuntime(
        'running',
        (event, payload) => {
          queueMicrotask(() => {
            void emit(event, payload).catch(() => undefined);
          });
        },
        0,
        0,
        () => undefined,
      );

      mockIPC(
        (command, payload) => {
          if (command === 'wp_get_hub_url') {
            return Promise.resolve(
              typeof window !== 'undefined' && window.location?.origin
                ? window.location.origin
                : '',
            );
          }
          return runtime.invoke(command, payload);
        },
        { shouldMockEvents: true },
      );

      browserMockInstalled = true;
      return true;
    } catch (error) {
      console.warn('[ECPA] Failed to initialize browser mock runtime:', error);
      return false;
    }
  })();

  return browserMockInitPromise;
}

export const getVersion = (): Promise<string> => {
  if (!startedInNativeTauri) {
    return Promise.resolve('0.3.120-web');
  }
  return nativeGetVersion().catch(() => '0.3.120');
};

export async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!startedInNativeTauri && !nativeIsTauri()) {
    await ensureEcpaBrowserMock();
  }
  return nativeInvoke<T>(cmd, args);
}

type FileFilter = { name: string; extensions: string[] };
type FileDialogOptions = { title?: string; defaultPath?: string; filters?: FileFilter[] };
export const open = (options: FileDialogOptions & { directory?: boolean; multiple?: false }): Promise<string | null> => {
  if (!startedInNativeTauri) return Promise.resolve(null);
  return nativeOpen(options);
};
export const save = (options: FileDialogOptions): Promise<string | null> => {
  if (!startedInNativeTauri) return Promise.resolve(null);
  return nativeSave(options);
};

const fallbackWindow = {
  isMaximized: (): Promise<boolean> => Promise.resolve(false),
  isFocused: (): Promise<boolean> => Promise.resolve(true),
  minimize: (): Promise<void> => Promise.resolve(),
  toggleMaximize: (): Promise<void> => Promise.resolve(),
  close: (): Promise<void> => Promise.resolve(),
  onResized: (_handler: () => void): Promise<() => void> => Promise.resolve(() => {}),
  onFocusChanged: (_handler: (event: { payload: boolean }) => void): Promise<() => void> => Promise.resolve(() => {}),
  setTheme: (_theme: 'light' | 'dark' | null): Promise<void> => Promise.resolve(),
  theme: (): Promise<'light' | 'dark' | null> => Promise.resolve(null),
  onThemeChanged: (_handler: (event: { payload: 'light' | 'dark' }) => void): Promise<() => void> => Promise.resolve(() => {}),
  setBackgroundColor: (_color: string): Promise<void> => Promise.resolve(),
};

export function getCurrentWindow() {
  if (!startedInNativeTauri) return fallbackWindow;
  const currentWindow = nativeWindow();
  return {
    isMaximized: (): Promise<boolean> => currentWindow.isMaximized(),
    isFocused: (): Promise<boolean> => currentWindow.isFocused(),
    minimize: (): Promise<void> => currentWindow.minimize(),
    toggleMaximize: (): Promise<void> => currentWindow.toggleMaximize(),
    close: (): Promise<void> => currentWindow.close(),
    onResized: (handler: () => void): Promise<() => void> => currentWindow.onResized(handler),
    onFocusChanged: (handler: (event: { payload: boolean }) => void): Promise<() => void> => currentWindow.onFocusChanged(handler),
    setTheme: (theme: 'light' | 'dark' | null): Promise<void> => currentWindow.setTheme(theme),
    theme: (): Promise<'light' | 'dark' | null> => currentWindow.theme(),
    onThemeChanged: (handler: (event: { payload: 'light' | 'dark' }) => void): Promise<() => void> => currentWindow.onThemeChanged(handler),
    setBackgroundColor: (color: string): Promise<void> => currentWindow.setBackgroundColor(color),
  };
}

export function getCurrentWebview() {
  if (!startedInNativeTauri) {
    return { setBackgroundColor: (_color: string): Promise<void> => Promise.resolve() };
  }
  const webview = nativeWebview();
  return { setBackgroundColor: (color: string): Promise<void> => webview.setBackgroundColor(color) };
}
