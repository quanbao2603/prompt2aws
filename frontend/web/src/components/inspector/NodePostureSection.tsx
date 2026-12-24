import React, { useEffect, useId, useMemo, useState } from "react";

import type { TopologyContainer, TopologyNode } from "../../api/types";
import {
  applyPostureFieldUpdate,
  buildPostureDraftMap,
  countConfiguredPostureFields,
  formatPostureInputValue,
  parsePostureInputValue,
  readPostureMetadataValue,
  resolvePostureFields,
  resolveContainerPostureFields,
  type PostureFieldDef,
  type PostureFieldKind
} from "./postureRegistry";
import { IcoChevron, IcoShield } from "../SvgIcon";

export { resolvePostureFields, resolveContainerPostureFields, type PostureFieldDef, type PostureFieldKind };

export interface NodePostureSectionProps {
  node?: TopologyNode;
  container?: TopologyContainer;
  busy: boolean;
  onUpdateMetadata: (metadata: Record<string, unknown>) => void;
}

const CTL_CLS = "p2a-input w-full rounded border px-2 py-1 text-xs";
const TRISTATE_OPTIONS: ReadonlyArray<readonly [string, string]> = [
  ["true", "True"],
  ["false", "False"]
];

export const NodePostureSection: React.FC<NodePostureSectionProps> = ({ node, container, busy, onUpdateMetadata }) => {
  const idPrefix = useId();
  const target = node ?? container;
  const fields = useMemo(() => node ? resolvePostureFields(node) : resolveContainerPostureFields(container?.kind), [node, container]);
  const [open, setOpen] = useState(true);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [invalidFields, setInvalidFields] = useState<Record<string, boolean>>({});

  useEffect(() => {
    setDrafts(buildPostureDraftMap(target?.metadata, fields));
    setInvalidFields({});
  }, [target?.id, target?.metadata, fields]);

  if (!target || fields.length === 0) return null;

  const setCount = countConfiguredPostureFields(target.metadata, fields);

  const commitRawValue = (field: PostureFieldDef, raw: string) => {
    const parsed = parsePostureInputValue(raw, field);
    setInvalidFields((prev) => ({ ...prev, [field.key]: !parsed.valid }));
    if (!parsed.valid) return;
    const nextMeta = applyPostureFieldUpdate(target.metadata, field, parsed.value);
    if (nextMeta) onUpdateMetadata(nextMeta);
  };

  const invalidMessage = (field: PostureFieldDef): string => {
    if (field.allowedValues) return `Choose one of: ${field.allowedValues.join(", ")}.`;
    if (field.integer) return `Enter a whole number${field.min !== undefined ? ` at least ${field.min}` : ""}.`;
    return `Enter a finite number${field.min !== undefined ? ` at least ${field.min}` : ""}.`;
  };

  return (
    <div data-testid="node-posture-section" className="rounded border p2a-bdr p2a-bg-s p-2">
      <button
        type="button"
        data-testid="node-posture-toggle"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="flex w-full items-center justify-between text-left"
      >
        <span className="inline-flex items-center gap-1 p2a-sec-hdr">
          <IcoShield className="h-3 w-3 p2a-tinf" /> AWS Posture
        </span>
        <span className="inline-flex items-center gap-1 p2a-xs p2a-muted">
          {setCount}/{fields.length}
          <IcoChevron className={`h-3 w-3 transition-transform ${open ? "" : "-rotate-90"}`} />
        </span>
      </button>
      {open ? (
        <div className="p2a-s2 mt-2">
          {fields.map((field) => {
            const inputId = `${idPrefix}-${field.key}`;
            const curValue = formatPostureInputValue(readPostureMetadataValue(target.metadata, field), field.kind);
            if (field.kind === "tristate" || field.kind === "select") {
              const options =
                field.kind === "tristate"
                  ? TRISTATE_OPTIONS
                  : (field.options ?? []).map((opt) => [opt, opt] as const);
              return (
                <div key={field.key}>
                  <label htmlFor={inputId} className="p2a-lbl">{field.label}</label>
                  <select
                    id={inputId}
                    aria-label={field.label}
                    data-testid={`posture-field-${field.key}`}
                    disabled={busy}
                    value={curValue}
                    onChange={(e) => commitRawValue(field, e.target.value)}
                    className={CTL_CLS}
                  >
                    <option value="" className="p2a-option">Unset</option>
                    {options.map(([val, text]) => (
                      <option key={val} value={val} className="p2a-option">{text}</option>
                    ))}
                  </select>
                </div>
              );
            }
            return (
              <div key={field.key}>
                <label htmlFor={inputId} className="p2a-lbl">{field.label}</label>
                <input
                  id={inputId}
                  type={field.kind === "number" ? "number" : "text"}
                  min={field.kind === "number" ? String(field.min ?? 0) : undefined}
                  max={field.kind === "number" && field.max !== undefined ? String(field.max) : undefined}
                  step={field.kind === "number" ? (field.integer ? "1" : "any") : undefined}
                  aria-label={field.label}
                  aria-invalid={invalidFields[field.key] || undefined}
                  data-testid={`posture-field-${field.key}`}
                  disabled={busy}
                  placeholder={field.placeholder}
                  value={drafts[field.key] ?? ""}
                  onChange={(e) => setDrafts((prev) => ({ ...prev, [field.key]: e.target.value }))}
                  onBlur={() => commitRawValue(field, drafts[field.key] ?? "")}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      commitRawValue(field, drafts[field.key] ?? "");
                    }
                  }}
                  className={CTL_CLS}
                />
                {invalidFields[field.key] ? (
                  <p role="alert" className="p2a-xs p2a-terr">{invalidMessage(field)}</p>
                ) : null}
              </div>
            );
          })}
        </div>
      ) : null}
    </div>
  );
};

export default NodePostureSection;
