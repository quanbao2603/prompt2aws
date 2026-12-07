import React from "react";
import { ChevronDown, History, Keyboard, KeyRound, Monitor, Moon, Settings2, Sun } from "lucide-react";

import type { ThemePreset } from "../../api/types";

interface SettingsMenuProps {
  activeDocId: string;
  revision: number;
  theme: ThemePreset;
  open: boolean;
  onToggle: () => void;
  onClose: () => void;
  onThemeChange: (theme: ThemePreset) => void;
  onOpenVersions: () => void;
  onToggleAiDrawer: () => void;
  onOpenShortcuts?: () => void;
}

const THEME_OPTIONS = [
  { id: "light" as const, label: "Light", icon: <Sun className="h-3.5 w-3.5" /> },
  { id: "dark" as const, label: "Dark", icon: <Moon className="h-3.5 w-3.5" /> },
  { id: "system" as const, label: "System", icon: <Monitor className="h-3.5 w-3.5" /> }
];

export const SettingsMenu: React.FC<SettingsMenuProps> = ({
  activeDocId,
  revision,
  theme,
  open,
  onToggle,
  onClose,
  onThemeChange,
  onOpenVersions,
  onToggleAiDrawer,
  onOpenShortcuts
}) => (
  <div className="relative shrink-0">
    <button
      type="button"
      aria-label="Workspace settings, theme and history"
      title="Theme, Version History & BYOK Settings"
      onClick={onToggle}
      className="inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded bg-slate-700 px-2 text-xs font-medium text-slate-100 hover:bg-slate-600"
    >
      <Settings2 className="h-3.5 w-3.5 shrink-0" />
      <span className="hidden md:inline">r{revision}</span>
      <ChevronDown className="h-3 w-3 shrink-0" />
    </button>
    {open ? (
      <div className="p2a-panel absolute right-0 z-50 mt-1 w-60 rounded-lg border py-1.5 shadow-lg">
        <div className="px-3 pb-1 text-[10px] font-bold uppercase tracking-wider text-[var(--p2a-text-muted)]">
          Appearance
        </div>
        <div
          role="radiogroup"
          aria-label="Canvas theme"
          className="mx-2 mb-1.5 grid grid-cols-3 gap-1 rounded-lg bg-[var(--p2a-surface-chip)] p-1"
        >
          {THEME_OPTIONS.map((opt) => (
            <button
              key={opt.id}
              type="button"
              role="radio"
              aria-checked={theme === opt.id}
              onClick={() => onThemeChange(opt.id)}
              className={`flex flex-col items-center justify-center gap-0.5 rounded-md py-1.5 text-[11px] font-medium transition ${
                theme === opt.id
                  ? "bg-[#232F3E] text-white shadow-xs"
                  : "text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface)] hover:text-[var(--p2a-text)]"
              }`}
            >
              {opt.icon}
              <span>{opt.label}</span>
            </button>
          ))}
        </div>
        <div className="my-1 border-t border-[var(--p2a-border-subtle)]" />
        <button
          type="button"
          disabled={!activeDocId}
          onClick={() => {
            onClose();
            onOpenVersions();
          }}
          className="flex w-full items-center justify-between px-3 py-1.5 text-left text-xs text-[var(--p2a-text)] hover:bg-[var(--p2a-accent-bg)] disabled:opacity-40"
        >
          <span className="inline-flex items-center gap-2 font-medium">
            <History className="h-3.5 w-3.5 text-[var(--p2a-text-muted)]" />
            Version History
          </span>
          <span className="rounded bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 text-[10px] font-semibold text-[var(--p2a-text-secondary)]">
            r{revision}
          </span>
        </button>
        <button
          type="button"
          onClick={() => {
            onClose();
            onToggleAiDrawer();
          }}
          className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-xs font-medium text-[var(--p2a-text)] hover:bg-[var(--p2a-accent-bg)]"
        >
          <KeyRound className="h-3.5 w-3.5 text-[var(--p2a-text-muted)]" />
          Toggle AI / BYOK Panel
        </button>
        {onOpenShortcuts ? (
          <button
            type="button"
            data-testid="settings-shortcuts-btn"
            onClick={() => {
              onClose();
              onOpenShortcuts();
            }}
            className="flex w-full items-center justify-between px-3 py-1.5 text-left text-xs font-medium text-[var(--p2a-text)] hover:bg-[var(--p2a-accent-bg)]"
          >
            <span className="inline-flex items-center gap-2">
              <Keyboard className="h-3.5 w-3.5 text-[var(--p2a-text-muted)]" />
              Keyboard Shortcuts
            </span>
            <kbd className="rounded bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--p2a-text-secondary)]">
              ?
            </kbd>
          </button>
        ) : null}
      </div>
    ) : null}
  </div>
);
