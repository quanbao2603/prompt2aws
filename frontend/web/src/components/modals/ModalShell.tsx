import React from "react";
import { IcoX } from "../SvgIcon";

export interface ModalShellProps {
  open?: boolean;
  onClose: () => void;
  title: React.ReactNode;
  subtitle?: React.ReactNode;
  icon?: React.ReactNode;
  headerRight?: React.ReactNode;
  maxWidth?: string;
  ariaLabel: string;
  closeLabel?: string;
  testId?: string;
  children: React.ReactNode;
  footer?: React.ReactNode;
  drawer?: boolean;
}

export const ModalShell: React.FC<ModalShellProps> = ({
  open = true, onClose, title, subtitle, icon, headerRight, maxWidth = "max-w-2xl",
  ariaLabel, closeLabel = "Close", testId, children, footer, drawer
}) => {
  if (!open) return null;
  return (
    <div role="dialog" aria-modal="true" aria-label={ariaLabel} data-testid={testId} onClick={onClose} className="p2a-backdrop">
      <div onClick={(e) => e.stopPropagation()} className={`${drawer ? "p2a-drawer" : "p2a-panel p2a-sh"} flex max-h-[84vh] w-full ${maxWidth} flex-col overflow-hidden rounded-xl border`}>
        <div className="p2a-modal-hdr">
          <div className="min-w-0">
            <div className="flex items-center gap-2 font-bold p2a-txt">{icon}{title}</div>
            {subtitle ? <div className="p2a-sm p2a-muted">{subtitle}</div> : null}
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            {headerRight}
            <button type="button" aria-label={closeLabel} onClick={onClose} className="p2a-close"><IcoX className="h-4 w-4" /></button>
          </div>
        </div>
        {children}
        {footer ? <div className="flex items-center justify-end gap-2 border-t p2a-bdr px-4 py-2">{footer}</div> : null}
      </div>
    </div>
  );
};
export default ModalShell;
