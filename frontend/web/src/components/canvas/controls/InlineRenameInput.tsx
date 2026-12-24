import React, { useRef, useState } from "react";

interface InlineRenameInputProps {
  initialValue: string;
  ariaLabel: string;
  testId?: string;
  className?: string;
  style?: React.CSSProperties;
  onCommit: (nextLabel: string) => void;
  onCancel: () => void;
}

export const InlineRenameInput: React.FC<InlineRenameInputProps> = ({
  initialValue,
  ariaLabel,
  testId,
  className = "",
  style,
  onCommit,
  onCancel
}) => {
  const [draft, setDraft] = useState(initialValue);
  const doneRef = useRef(false);

  const commit = () => {
    if (doneRef.current) return;
    doneRef.current = true;
    const trimmed = draft.trim();
    if (trimmed && trimmed !== initialValue.trim()) {
      onCommit(trimmed);
    } else {
      onCancel();
    }
  };

  const cancel = () => {
    if (doneRef.current) return;
    doneRef.current = true;
    onCancel();
  };

  const stop = (e: React.SyntheticEvent) => e.stopPropagation();

  return (
    <input
      type="text"
      autoFocus
      value={draft}
      aria-label={ariaLabel}
      data-testid={testId}
      style={style}
      onChange={(e) => setDraft(e.target.value)}
      onMouseDown={stop}
      onPointerDown={stop}
      onClick={stop}
      onDoubleClick={stop}
      onBlur={commit}
      onKeyDown={(e) => {
        if (["Backspace", "Delete", "Enter", "Escape"].includes(e.key)) e.stopPropagation();
        if (e.key === "Enter") { e.preventDefault(); commit(); }
        else if (e.key === "Escape") { e.preventDefault(); cancel(); }
      }}
      className={`nodrag nopan p2a-input rounded border p2a-b-aws px-1.5 py-0.5 p2a-sm font-semibold outline-none ${className}`}
    />
  );
};
