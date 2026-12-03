import { useEffect, useRef, type RefObject } from 'react';

interface ModalLayer {
  id: string;
  dialog?: HTMLElement | null;
  returnFocus: HTMLElement[];
}

const modalStack: ModalLayer[] = [];

export function hasOpenModalLayer(): boolean {
  return modalStack.length > 0 || document.querySelector('[role="dialog"]') !== null;
}

interface ModalFocus {
  dialogRef: RefObject<HTMLElement | null>;
  initialFocusRef?: RefObject<HTMLElement | null>;
}

const FOCUSABLE = 'a[href], button, input, select, textarea, [tabindex], [contenteditable="true"]';

export function useModalLayer(id: string, onClose: () => void, focus?: ModalFocus): void {
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  const dialogRef = focus?.dialogRef;
  const initialFocusRef = focus?.initialFocusRef;

  useEffect(() => {
    const idx = modalStack.findIndex((layer) => layer.id === id);
    if (idx !== -1) {
      modalStack.splice(idx, 1);
    }

    const dialog = dialogRef?.current;
    const opener = document.activeElement;
    const previous = modalStack.at(-1);
    const returnFocus: HTMLElement[] = [];
    if (dialog && opener instanceof HTMLElement) {
      returnFocus.push(opener);
      if (previous?.dialog?.contains(opener)) {
        returnFocus.push(...previous.returnFocus);
      }
    }
    const layer = { id, dialog, returnFocus };
    modalStack.push(layer);
    (initialFocusRef?.current ?? dialog)?.focus({ preventScroll: true });

    const onKeyDown = (e: KeyboardEvent) => {
      if (modalStack.at(-1) !== layer) return;
      if (e.key === 'Escape' && !e.isComposing) {
        e.preventDefault();
        e.stopImmediatePropagation();
        onCloseRef.current();
      }
      if (e.key !== 'Tab' || !dialog || e.defaultPrevented) return;

      const controls = Array.from(dialog.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
        (element) =>
          element.tabIndex >= 0 &&
          !element.matches(':disabled') &&
          !element.closest('[hidden], [inert]') &&
          element.getClientRects().length > 0 &&
          getComputedStyle(element).visibility === 'visible',
      );
      const active = document.activeElement;
      if (!(active instanceof HTMLElement) || !controls.includes(active)) {
        e.preventDefault();
        (e.shiftKey ? controls.at(-1) ?? dialog : controls[0] ?? dialog).focus();
      } else if (e.shiftKey && active === controls[0]) {
        e.preventDefault();
        controls.at(-1)?.focus();
      } else if (!e.shiftKey && active === controls.at(-1)) {
        e.preventDefault();
        controls[0]?.focus();
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      const pos = modalStack.lastIndexOf(layer);
      if (pos !== -1) {
        modalStack.splice(pos, 1);
      }
      if (document.activeElement === document.body || dialog?.contains(document.activeElement)) {
        returnFocus.find((element) => element.isConnected)?.focus({ preventScroll: true });
      }
    };
  }, [id, dialogRef, initialFocusRef]);
}
