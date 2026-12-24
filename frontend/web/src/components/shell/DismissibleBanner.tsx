import React from "react";

import { IcoX } from "../SvgIcon";

export type BannerTone = "danger" | "success" | "warning";

const TONE_CLS: Record<BannerTone, string> = {
  danger: "p2a-badge-danger",
  success: "p2a-badge-success",
  warning: "p2a-btn-accent"
};

export const DismissBtn: React.FC<{ onClick: () => void; label?: string; sm?: boolean }> = ({
  onClick,
  label = "Dismiss notification",
  sm
}) => (
  <button
    type="button"
    onClick={onClick}
    aria-label={label}
    className="p2a-tr shrink-0 rounded p-0.5 opacity-70 hover:opacity-100"
  >
    <IcoX className={sm ? "h-3 w-3" : "h-3.5 w-3.5"} />
  </button>
);

export interface DismissibleBannerProps {
  tone?: BannerTone;
  role?: "alert" | "status";
  testId?: string;
  className?: string;
  onDismiss?: () => void;
  dismissLabel?: string;
  children: React.ReactNode;
}

export const DismissibleBanner: React.FC<DismissibleBannerProps> = ({
  tone = "danger",
  role,
  testId,
  className = "",
  onDismiss,
  dismissLabel = "Dismiss notification",
  children
}) => (
  <div
    role={role ?? (tone === "danger" ? "alert" : "status")}
    data-testid={testId}
    className={`${TONE_CLS[tone]} flex items-start justify-between gap-2 rounded-lg border px-3 py-2 text-xs ${className}`}
  >
    <div className="min-w-0 flex-1 break-words">{children}</div>
    {onDismiss ? <DismissBtn onClick={onDismiss} label={dismissLabel} /> : null}
  </div>
);
