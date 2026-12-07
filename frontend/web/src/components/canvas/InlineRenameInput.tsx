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

  return (
    <input
      type="text"
      autoFocus
      value={draft}
      aria-label={ariaLabel}
      data-testid={testId}
      style={style}
      onChange={(e) => setDraft(e.target.value)}
      onMouseDown={(e) => e.stopPropagation()}
      onPointerDown={(e) => e.stopPropagation()}
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onBlur={commit}
      onKeyDown={(e) => {
        if (
          e.key === "Backspace" ||
          e.key === "Delete" ||
          e.key === "Enter" ||
          e.key === "Escape"
        ) {
          e.stopPropagation();
        }
        if (e.key === "Enter") {
          e.preventDefault();
          commit();
        } else if (e.key === "Escape") {
          e.preventDefault();
          cancel();
        }
      }}
      className={`nodrag nopan p2a-input rounded border border-[#FF9900] px-1.5 py-0.5 text-[11px] font-semibold outline-none ${className}`}
    />
  );
};
