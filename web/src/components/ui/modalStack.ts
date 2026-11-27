import { useEffect, useRef } from 'react';

const modalStack: string[] = [];

export function hasOpenModalLayer(): boolean {
  return modalStack.length > 0 || document.querySelector('[role="dialog"]') !== null;
}

export function useModalLayer(id: string, onClose: () => void): void {
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  useEffect(() => {
    const idx = modalStack.indexOf(id);
    if (idx !== -1) {
      modalStack.splice(idx, 1);
    }
    modalStack.push(id);

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (modalStack[modalStack.length - 1] !== id) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      onCloseRef.current();
    };

    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      const pos = modalStack.lastIndexOf(id);
      if (pos !== -1) {
        modalStack.splice(pos, 1);
      }
    };
  }, [id]);
}
