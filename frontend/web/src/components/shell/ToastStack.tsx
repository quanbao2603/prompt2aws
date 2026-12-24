import React from "react";

import { IcoAlert, IcoCheck, IcoX } from "../SvgIcon";

import type { ToastItem, ToastKind } from "../../hooks/useToastQueue";

export interface ToastStackProps {
  toasts: ToastItem[];
  onDismiss: (id: string) => void;
  onPause: (id: string) => void;
  onResume: (id: string) => void;
}

const KIND_CLASS: Record<ToastKind, string> = {
  info: "p2a-inf",
  success: "p2a-badge-success",
  warning: "p2a-btn-accent"
};

function ToastIcon({ kind }: { kind: ToastKind }) {
  if (kind === "success") return <IcoCheck className="mt-0.5 h-3.5 w-3.5 shrink-0" />;
  return <IcoAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />;
}

export const ToastStack: React.FC<ToastStackProps> = ({
  toasts,
  onDismiss,
  onPause,
  onResume
}) => (
  <div
    role="status"
    aria-live="polite"
    className="pointer-events-none fixed right-4 bottom-12 z-40 flex w-80 max-w-[calc(100vw-2rem)] flex-col gap-2"
  >
    {toasts.map((toast) => (
      <div
        key={toast.id}
        data-testid="toast-item"
        data-toast-kind={toast.kind}
        onMouseEnter={() => onPause(toast.id)}
        onMouseLeave={() => onResume(toast.id)}
        onFocus={() => onPause(toast.id)}
        onBlur={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget as Node | null)) onResume(toast.id);
        }}
        className={`p2a-sh pointer-events-auto flex items-start justify-between gap-2 rounded-lg border px-3 py-2 text-xs ${KIND_CLASS[toast.kind]}`}
      >
        <div className="flex min-w-0 items-start gap-2">
          <ToastIcon kind={toast.kind} />
          <span className="break-words leading-relaxed">{toast.text}</span>
        </div>
        <button
          type="button"
          onClick={() => onDismiss(toast.id)}
          aria-label="Dismiss notification"
          className="p2a-tr shrink-0 rounded p-0.5 opacity-70 hover:opacity-100"
        >
          <IcoX className="h-3.5 w-3.5" />
        </button>
      </div>
    ))}
  </div>
);
