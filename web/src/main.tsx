import { Component, StrictMode, type ErrorInfo, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { Toaster } from 'sonner';
import 'sonner/dist/styles.css';
import App from './App';
import { I18nProvider } from './i18n';
import './index.css';

const IS_TAURI_DESKTOP =
  typeof window !== 'undefined' &&
  ('__TAURI_INTERNALS__' in window ||
    window.location.hostname === 'tauri.localhost' ||
    window.location.protocol === 'tauri:');

async function cleanupLegacyServiceWorkers(clearAllCaches = false): Promise<void> {
  if ('serviceWorker' in navigator) {
    await navigator.serviceWorker
      .getRegistrations()
      .then((regs) => Promise.all(regs.map((r) => r.unregister())))
      .catch(() => undefined);
  }
  if ('caches' in window) {
    await window.caches
      .keys()
      .then((keys) =>
        Promise.all(
          keys
            .filter((k) => clearAllCaches || k.startsWith('work-platform-shell-'))
            .map((k) => window.caches.delete(k)),
        ),
      )
      .catch(() => undefined);
  }
}

if (typeof window !== 'undefined') {
  if (IS_TAURI_DESKTOP) {
    void cleanupLegacyServiceWorkers(false);
  } else if ('serviceWorker' in navigator) {
    window.addEventListener('load', () => {
      navigator.serviceWorker.register('/sw.js').catch(() => undefined);
    });
  }
}

interface AppErrorBoundaryProps {
  children: ReactNode;
}

interface AppErrorBoundaryState {
  error: Error | null;
}

class AppErrorBoundary extends Component<AppErrorBoundaryProps, AppErrorBoundaryState> {
  state: AppErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): AppErrorBoundaryState {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    console.error('Work Flow UI crashed:', error, info.componentStack);
  }

  private handleReload = (): void => {
    window.location.reload();
  };

  private handleClearCacheAndReload = (): void => {
    void cleanupLegacyServiceWorkers(true).finally(() => {
      window.location.reload();
    });
  };

  render(): ReactNode {
    if (!this.state.error) {
      return this.props.children;
    }
    const message = this.state.error.message || String(this.state.error);
    return (
      <div className="flex min-h-screen items-center justify-center bg-[#F7F8FA] p-6 text-[#0F172A]">
        <div className="w-full max-w-md rounded-2xl border border-[#E2E8F0] bg-white p-6 shadow-sm">
          <h1 className="text-lg font-semibold text-[#0F172A]">
            界面渲染异常 / UI Render Error
          </h1>
          <p className="mt-2 break-words rounded-lg bg-[#F8FAFC] p-3 font-mono text-xs text-[#DC2626]">
            {message}
          </p>
          <div className="mt-4 flex flex-wrap items-center gap-2.5">
            <button
              type="button"
              onClick={this.handleReload}
              className="rounded-lg bg-[#2563EB] px-3.5 py-2 text-xs font-medium text-white hover:bg-[#1D4ED8]"
            >
              重新加载 / Reload
            </button>
            <button
              type="button"
              onClick={this.handleClearCacheAndReload}
              className="rounded-lg border border-[#CBD5E1] bg-white px-3.5 py-2 text-xs font-medium text-[#334155] hover:bg-[#F8FAFC]"
            >
              清理缓存并重载 / Clear Cache & Reload
            </button>
          </div>
        </div>
      </div>
    );
  }
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <I18nProvider>
      <Toaster
        position="bottom-right"
        offset={16}
        mobileOffset={16}
        visibleToasts={4}
        gap={8}
        richColors
        closeButton
        duration={2600}
      />
      <AppErrorBoundary>
        <App />
      </AppErrorBoundary>
    </I18nProvider>
  </StrictMode>,
);
