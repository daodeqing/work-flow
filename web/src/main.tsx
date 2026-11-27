import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { Toaster } from 'sonner';
import 'sonner/dist/styles.css';
import App from './App';
import { I18nProvider } from './i18n';
import './index.css';

if ('serviceWorker' in navigator) {
  window.addEventListener('load', () => {
    navigator.serviceWorker.register('/sw.js').catch(() => undefined);
  });
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <I18nProvider>
      <Toaster
        position="bottom-right"
        mobileOffset={16}
        richColors
        closeButton
        duration={2600}
      />
      <App />
    </I18nProvider>
  </StrictMode>,
);
