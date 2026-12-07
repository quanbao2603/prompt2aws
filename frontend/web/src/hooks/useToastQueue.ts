import { useCallback, useEffect, useRef, useState } from "react";

export type ToastKind = "info" | "success" | "warning";

export interface ToastItem {
  id: string;
  kind: ToastKind;
  text: string;
}

const TOAST_TTL_MS = 4000;
const MAX_TOASTS = 3;

export function useToastQueue() {
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const nextIdRef = useRef(0);
  const timersRef = useRef(new Map<string, ReturnType<typeof setTimeout>>());
  const metaRef = useRef(new Map<string, { remaining: number; startedAt: number | null }>());

  const clearTimer = useCallback((id: string) => {
    const t = timersRef.current.get(id);
    if (t !== undefined) {
      clearTimeout(t);
      timersRef.current.delete(id);
    }
  }, []);

  const dismissToast = useCallback((id: string) => {
    clearTimer(id);
    metaRef.current.delete(id);
    setToasts((prev) => prev.filter((item) => item.id !== id));
  }, [clearTimer]);

  const startTimer = useCallback((id: string, delay: number) => {
    clearTimer(id);
    const safe = Math.max(0, delay);
    metaRef.current.set(id, { remaining: safe, startedAt: Date.now() });
    timersRef.current.set(id, setTimeout(() => dismissToast(id), safe));
  }, [clearTimer, dismissToast]);

  const pushToast = useCallback((kind: ToastKind, text: string) => {
    const id = `toast_${++nextIdRef.current}`;
    setToasts((prev) => {
      const next = [...prev, { id, kind, text }];
      if (next.length <= MAX_TOASTS) return next;
      for (const old of next.slice(0, next.length - MAX_TOASTS)) {
        clearTimer(old.id);
        metaRef.current.delete(old.id);
      }
      return next.slice(-MAX_TOASTS);
    });
    startTimer(id, TOAST_TTL_MS);
    return id;
  }, [clearTimer, startTimer]);

  const pauseToast = useCallback((id: string) => {
    const meta = metaRef.current.get(id);
    if (!meta || meta.startedAt === null) return;
    clearTimer(id);
    metaRef.current.set(id, {
      remaining: Math.max(0, meta.remaining - (Date.now() - meta.startedAt)),
      startedAt: null
    });
  }, [clearTimer]);

  const resumeToast = useCallback((id: string) => {
    const meta = metaRef.current.get(id);
    if (meta && meta.startedAt === null) startTimer(id, meta.remaining);
  }, [startTimer]);

  const clearToasts = useCallback(() => {
    for (const id of timersRef.current.keys()) clearTimer(id);
    metaRef.current.clear();
    setToasts([]);
  }, [clearTimer]);

  useEffect(() => () => {
    for (const t of timersRef.current.values()) clearTimeout(t);
    timersRef.current.clear();
    metaRef.current.clear();
  }, []);

  return { toasts, pushToast, dismissToast, clearToasts, pauseToast, resumeToast };
}
