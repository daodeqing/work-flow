let ecpaHostElement: HTMLElement | null = null;

export function setEcpaHostElement(element: HTMLElement | null): void {
  ecpaHostElement = element;
}

export function getEcpaHostElement(): HTMLElement | null {
  if (ecpaHostElement && ecpaHostElement.isConnected) {
    return ecpaHostElement;
  }
  if (typeof document === 'undefined') return null;
  return document.querySelector<HTMLElement>('.ecpa-embed-root');
}

export function getEcpaPortalContainer(): HTMLElement {
  return getEcpaHostElement() ?? document.body;
}
