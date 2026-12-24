import React, { useState } from "react";

export function sanitizePositiveNumeric(raw: string, allowDecimal: boolean): string {
  if (!allowDecimal) return raw.replace(/[^0-9]/g, "");
  const c = raw.replace(/[^0-9.]/g, "");
  const d = c.indexOf(".");
  return d === -1 ? c : c.slice(0, d + 1) + c.slice(d + 1).replace(/\./g, "");
}

const CONTROL_KEYS = new Set([
  "Backspace", "Delete", "Tab", "Escape", "Enter",
  "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End"
]);

function guardNumericKeyDown(e: React.KeyboardEvent<HTMLInputElement>, allowDecimal: boolean): void {
  if (e.ctrlKey || e.metaKey || e.altKey || CONTROL_KEYS.has(e.key)) return;
  if (e.key.length === 1) {
    if (/^[0-9]$/.test(e.key)) return;
    if (allowDecimal && e.key === ".") {
      const inp = e.currentTarget;
      const s = inp.selectionStart ?? inp.value.length;
      const t = inp.selectionEnd ?? inp.value.length;
      if (!(inp.value.slice(0, s) + inp.value.slice(t)).includes(".")) return;
    }
    e.preventDefault();
  }
}

function guardNumericPaste(e: React.ClipboardEvent<HTMLInputElement>, allowDecimal: boolean): void {
  if (!sanitizePositiveNumeric(e.clipboardData.getData("text"), allowDecimal)) e.preventDefault();
}

function numericInputProps(
  ariaLabel: string,
  testId: string | undefined,
  value: string,
  allowDecimal: boolean,
  placeholder: string | undefined,
  disabled: boolean | undefined,
  className: string | undefined,
  onChange: React.ChangeEventHandler<HTMLInputElement>,
  onBlur?: React.FocusEventHandler<HTMLInputElement>
) {
  return {
    type: "text",
    inputMode: (allowDecimal ? "decimal" : "numeric") as "decimal" | "numeric",
    autoComplete: "off",
    spellCheck: false,
    "aria-label": ariaLabel,
    "data-testid": testId,
    placeholder,
    disabled,
    value,
    onChange,
    onBlur,
    onKeyDown: (e: React.KeyboardEvent<HTMLInputElement>) => guardNumericKeyDown(e, allowDecimal),
    onPaste: (e: React.ClipboardEvent<HTMLInputElement>) => guardNumericPaste(e, allowDecimal),
    className
  };
}

export interface PositiveNumericTextInputProps {
  ariaLabel: string;
  testId?: string;
  value: string;
  onChange: (next: string) => void;
  allowDecimal?: boolean;
  max?: number;
  placeholder?: string;
  className?: string;
  disabled?: boolean;
}

export const PositiveNumericTextInput: React.FC<PositiveNumericTextInputProps> = ({
  ariaLabel, testId, value, onChange, allowDecimal = true, max, placeholder, className, disabled
}) => {
  const [draft, setDraft] = useState<string | null>(null);

  const handleChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const s = sanitizePositiveNumeric(e.target.value, allowDecimal);
    if (!s) { setDraft(null); onChange(""); return; }
    if (s === ".") { setDraft("."); return; }
    if (max !== undefined && Number(s) > max) { setDraft(null); onChange(String(max)); return; }
    setDraft(s === value ? null : s);
    onChange(s);
  };

  const handleBlur = () => {
    if (draft === ".") { setDraft(null); onChange(""); return; }
    if (draft !== null) setDraft(null);
  };

  return <input {...numericInputProps(ariaLabel, testId, draft ?? value, allowDecimal, placeholder, disabled, className, handleChange, handleBlur)} />;
};

export interface SimulationNumberInputProps {
  ariaLabel: string;
  testId?: string;
  value: number | undefined | null;
  onChange: (value: number | undefined) => void;
  allowDecimal?: boolean;
  min?: number;
  max?: number;
  fallbackOnEmpty?: number;
  placeholder?: string;
  className?: string;
  disabled?: boolean;
}

export const SimulationNumberInput: React.FC<SimulationNumberInputProps> = ({
  ariaLabel, testId, value, onChange, allowDecimal = false, min, max, fallbackOnEmpty, placeholder, className, disabled
}) => {
  const externalText = value == null ? "" : String(value);
  const [draft, setDraft] = useState<{ external: string; text: string } | null>(null);
  const displayValue = draft && draft.external === externalText ? draft.text : externalText;

  const handleChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const s = sanitizePositiveNumeric(e.target.value, allowDecimal);
    if (s === "") {
      if (fallbackOnEmpty === undefined) { onChange(undefined); setDraft(null); }
      else setDraft({ external: externalText, text: "" });
      return;
    }
    if (s === ".") { setDraft({ external: externalText, text: "." }); return; }
    let n = Number(s);
    if (!Number.isFinite(n)) return;
    if (!allowDecimal) n = Math.trunc(n);
    if (max !== undefined && n > max) {
      onChange(max);
      setDraft({ external: String(max), text: String(max) });
      return;
    }
    if (min !== undefined && n < min) { setDraft({ external: externalText, text: s }); return; }
    onChange(n);
    const norm = String(n);
    setDraft(s === norm ? null : { external: norm, text: s });
  };

  const handleBlur = () => {
    if (draft === null) return;
    const raw = draft.text.trim();
    setDraft(null);
    if (!raw || raw === ".") { onChange(fallbackOnEmpty); return; }
    let n = Number(raw);
    if (!Number.isFinite(n)) { onChange(fallbackOnEmpty); return; }
    if (!allowDecimal) n = Math.trunc(n);
    if (min !== undefined && n < min) n = min;
    if (max !== undefined && n > max) n = max;
    onChange(n);
  };

  return <input {...numericInputProps(ariaLabel, testId, displayValue, allowDecimal, placeholder, disabled, className, handleChange, handleBlur)} />;
};

export default SimulationNumberInput;
