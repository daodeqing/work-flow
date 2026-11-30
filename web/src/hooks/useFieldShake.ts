import { useCallback, useEffect, useRef, useState } from 'react';
import { clsx } from 'clsx';

const SHAKE_RESET_MS = 380;

export interface UseFieldShakeResult<K extends string = string> {
  errors: Partial<Record<K, string>>;
  shaking: Partial<Record<K, boolean>>;
  triggerError: (field: K, msg?: string) => void;
  clearError: (field: K) => void;
  clearAll: () => void;
  fieldClass: (field: K, baseCls?: string) => string;
  errorMessage: (field: K) => string | undefined;
}

/**
 * Manages per-field validation error state (`.wp-input-error`) and replayable
 * one-shot horizontal shake feedback (`.wp-input-shake`).
 */
export function useFieldShake<K extends string = string>(): UseFieldShakeResult<K> {
  const [errors, setErrors] = useState<Partial<Record<K, string>>>({});
  const [shaking, setShaking] = useState<Partial<Record<K, boolean>>>({});

  const mountedRef = useRef(true);
  const shakingRef = useRef<Partial<Record<K, boolean>>>({});
  const timersRef = useRef<Partial<Record<K, number>>>({});
  const rafRef = useRef<Partial<Record<K, number>>>({});

  const cancelFieldTimers = useCallback((field: K) => {
    const timerId = timersRef.current[field];
    if (timerId !== undefined) {
      window.clearTimeout(timerId);
      delete timersRef.current[field];
    }
    const frameId = rafRef.current[field];
    if (frameId !== undefined) {
      window.cancelAnimationFrame(frameId);
      delete rafRef.current[field];
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      for (const key of Object.keys(timersRef.current) as K[]) {
        const timerId = timersRef.current[key];
        if (timerId !== undefined) {
          window.clearTimeout(timerId);
        }
      }
      timersRef.current = {};
      for (const key of Object.keys(rafRef.current) as K[]) {
        const frameId = rafRef.current[key];
        if (frameId !== undefined) {
          window.cancelAnimationFrame(frameId);
        }
      }
      rafRef.current = {};
    };
  }, []);

  const startShake = useCallback(
    (field: K) => {
      shakingRef.current[field] = true;
      setShaking((prev) => ({ ...prev, [field]: true }));
      timersRef.current[field] = window.setTimeout(() => {
        delete timersRef.current[field];
        shakingRef.current[field] = false;
        if (!mountedRef.current) return;
        setShaking((prev) => {
          if (!prev[field]) return prev;
          return { ...prev, [field]: false };
        });
      }, SHAKE_RESET_MS);
    },
    [],
  );

  const triggerError = useCallback(
    (field: K, msg?: string) => {
      cancelFieldTimers(field);
      setErrors((prev) => ({ ...prev, [field]: msg ?? '' }));

      if (shakingRef.current[field]) {
        shakingRef.current[field] = false;
        setShaking((prev) => ({ ...prev, [field]: false }));
        rafRef.current[field] = window.requestAnimationFrame(() => {
          delete rafRef.current[field];
          if (!mountedRef.current) return;
          startShake(field);
        });
        return;
      }

      startShake(field);
    },
    [cancelFieldTimers, startShake],
  );

  const clearError = useCallback(
    (field: K) => {
      cancelFieldTimers(field);
      delete shakingRef.current[field];
      setErrors((prev) => {
        if (!Object.prototype.hasOwnProperty.call(prev, field)) return prev;
        const next: Partial<Record<K, string>> = { ...prev };
        delete next[field];
        return next;
      });
      setShaking((prev) => {
        if (!Object.prototype.hasOwnProperty.call(prev, field)) return prev;
        const next: Partial<Record<K, boolean>> = { ...prev };
        delete next[field];
        return next;
      });
    },
    [cancelFieldTimers],
  );

  const clearAll = useCallback(() => {
    for (const key of Object.keys(timersRef.current) as K[]) {
      const timerId = timersRef.current[key];
      if (timerId !== undefined) {
        window.clearTimeout(timerId);
      }
    }
    timersRef.current = {};
    for (const key of Object.keys(rafRef.current) as K[]) {
      const frameId = rafRef.current[key];
      if (frameId !== undefined) {
        window.cancelAnimationFrame(frameId);
      }
    }
    rafRef.current = {};
    shakingRef.current = {};
    setErrors({});
    setShaking({});
  }, []);

  const fieldClass = useCallback(
    (field: K, baseCls?: string): string => {
      const hasError = Object.prototype.hasOwnProperty.call(errors, field);
      const isShaking = Boolean(shaking[field]);
      return clsx(baseCls, hasError && 'wp-input-error', isShaking && 'wp-input-shake');
    },
    [errors, shaking],
  );

  const errorMessage = useCallback(
    (field: K): string | undefined => {
      const msg = errors[field];
      return msg ? msg : undefined;
    },
    [errors],
  );

  return {
    errors,
    shaking,
    triggerError,
    clearError,
    clearAll,
    fieldClass,
    errorMessage,
  };
}
