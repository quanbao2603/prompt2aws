import React, { useEffect, useState } from "react";
import { Save, Trash2, X } from "lucide-react";

import type { ArchitectureDocument } from "../api/types";
import type { SelectedElement } from "./ArchitectureCanvas";

interface PropertiesPanelProps {
  document: ArchitectureDocument | null;
  selected: SelectedElement | null;
  busy: boolean;
  onClose: () => void;
  onUpdateNode: (
    nodeId: string,
    changes: { label?: string; subtitle?: string | null; parent?: string | null }
  ) => void;
  onUpdateContainer: (
    containerId: string,
    changes: { label?: string; subtitle?: string | null; parent?: string | null }
  ) => void;
  onDelete: (type: "node" | "container", id: string) => void;
}

export const PropertiesPanel: React.FC<PropertiesPanelProps> = ({
  document,
  selected,
  busy,
  onClose,
  onUpdateNode,
  onUpdateContainer,
  onDelete
}) => {
  const page = document?.pages?.[0] ?? null;
  const pageContainers = page?.topology?.containers ?? [];
  const pageNodes = page?.topology?.nodes ?? [];
  const node =
    selected?.type === "node"
      ? pageNodes.find((n) => n.id === selected.id) ?? null
      : null;
  const container =
    selected?.type === "container"
      ? pageContainers.find((c) => c.id === selected.id) ?? null
      : null;

  const [label, setLabel] = useState("");
  const [subtitle, setSubtitle] = useState("");
  const [parent, setParent] = useState("");
  const [confirmDelete, setConfirmDelete] = useState(false);

  useEffect(() => {
    setConfirmDelete(false);
    if (node) {
      setLabel(node.label);
      setSubtitle(node.subtitle ?? "");
      setParent(node.parent ?? "");
    } else if (container) {
      setLabel(container.label);
      setSubtitle(container.subtitle ?? "");
      setParent(container.parent ?? "");
    }
  }, [node, container]);

  if (!selected || (!node && !container) || !page) {
    return null;
  }

  const commitIfDirty = (nextLabel: string, nextSubtitle: string, nextParent: string) => {
    const trimmedLabel = nextLabel.trim();
    if (!trimmedLabel) return;
    const normalizedSub = nextSubtitle.trim() ? nextSubtitle.trim() : null;
    const normalizedParent = nextParent ? nextParent : null;

    if (node) {
      const currentSub = node.subtitle ?? null;
      const currentParent = node.parent ?? null;
      if (
        trimmedLabel === node.label &&
        normalizedSub === currentSub &&
        normalizedParent === currentParent
      ) {
        return;
      }
      onUpdateNode(node.id, {
        label: trimmedLabel,
        subtitle: normalizedSub,
        ...(normalizedParent !== currentParent ? { parent: normalizedParent } : {})
      });
    } else if (container) {
      const currentSub = container.subtitle ?? null;
      const currentParent = container.parent ?? null;
      if (
        trimmedLabel === container.label &&
        normalizedSub === currentSub &&
        normalizedParent === currentParent
      ) {
        return;
      }
      onUpdateContainer(container.id, {
        label: trimmedLabel,
        subtitle: normalizedSub,
        ...(normalizedParent !== currentParent ? { parent: normalizedParent } : {})
      });
    }
  };

  const handleSave = (e: React.FormEvent) => {
    e.preventDefault();
    commitIfDirty(label, subtitle, parent);
  };

  // Prevent selecting self or any descendant container as parent (avoids cycle errors).
  const disallowedParentIds = new Set<string>();
  if (container) {
    disallowedParentIds.add(container.id);
    let added = true;
    while (added) {
      added = false;
      for (const c of pageContainers) {
        if (c.parent && disallowedParentIds.has(c.parent) && !disallowedParentIds.has(c.id)) {
          disallowedParentIds.add(c.id);
          added = true;
        }
      }
    }
  }
  const availableParents = pageContainers.filter((c) => !disallowedParentIds.has(c.id));

  return (
    <div className="border-b border-slate-200 bg-white p-3 text-xs">
      <div className="mb-2 flex items-center justify-between">
        <div>
          <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] font-bold uppercase text-slate-600">
            {selected.type}
          </span>
          <span className="ml-1.5 font-mono text-[11px] font-semibold text-slate-800">
            {selected.id}
          </span>
        </div>
        <button
          type="button"
          onClick={onClose}
          aria-label="Close inspector"
          className="rounded p-0.5 text-slate-400 hover:bg-slate-100 hover:text-slate-700"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>

      <form onSubmit={handleSave} className="space-y-2">
        <div>
          <label className="mb-0.5 block text-[11px] font-medium text-slate-600">Label</label>
          <input
            type="text"
            aria-label="Label"
            value={label}
            onChange={(e) => setLabel(e.target.value)}
            onBlur={() => commitIfDirty(label, subtitle, parent)}
            className="w-full rounded border border-slate-300 px-2 py-1 text-xs focus:border-[#FF9900] focus:outline-none"
          />
        </div>

        <div>
          <label className="mb-0.5 block text-[11px] font-medium text-slate-600">Subtitle</label>
          <input
            type="text"
            aria-label="Subtitle"
            value={subtitle}
            onChange={(e) => setSubtitle(e.target.value)}
            onBlur={() => commitIfDirty(label, subtitle, parent)}
            placeholder="Optional CIDR, port, tier..."
            className="w-full rounded border border-slate-300 px-2 py-1 text-xs focus:border-[#FF9900] focus:outline-none"
          />
        </div>

        <div>
          <label className="mb-0.5 block text-[11px] font-medium text-slate-600">
            Parent Container
          </label>
          <select
            aria-label="Parent Container"
            value={parent}
            onChange={(e) => {
              const nextParent = e.target.value;
              setParent(nextParent);
              commitIfDirty(label, subtitle, nextParent);
            }}
            className="w-full rounded border border-slate-300 bg-white px-2 py-1 text-xs focus:border-[#FF9900] focus:outline-none"
          >
            <option value="">(Top-level)</option>
            {availableParents.map((c) => (
              <option key={c.id} value={c.id}>
                {c.label} ({c.kind})
              </option>
            ))}
          </select>
        </div>

        <div className="flex flex-wrap items-center gap-1.5 pt-1">
          <button
            type="submit"
            disabled={busy || !label.trim()}
            className="inline-flex items-center gap-1 rounded bg-[#232F3E] px-2.5 py-1 text-[11px] font-semibold text-white hover:bg-slate-700 disabled:opacity-40"
          >
            <Save className="h-3 w-3" /> Save
          </button>

          {!confirmDelete ? (
            <button
              type="button"
              disabled={busy}
              onClick={() => setConfirmDelete(true)}
              className="ml-auto inline-flex items-center gap-1 rounded border border-red-200 px-2 py-1 text-[11px] font-medium text-red-700 hover:bg-red-50"
            >
              <Trash2 className="h-3 w-3" /> Delete
            </button>
          ) : null}
        </div>

        {confirmDelete ? (
          <div className="rounded-md border border-red-200 bg-red-50 p-2 text-[11px] text-red-800">
            <p className="font-semibold">Confirm destructive delete (cascade edges/children)?</p>
            <div className="mt-1.5 flex gap-1.5">
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  setConfirmDelete(false);
                  onDelete(selected.type, selected.id);
                }}
                className="rounded bg-red-600 px-2 py-0.5 font-semibold text-white hover:bg-red-700"
              >
                Confirm Delete
              </button>
              <button
                type="button"
                onClick={() => setConfirmDelete(false)}
                className="rounded border border-slate-300 bg-white px-2 py-0.5 text-slate-700 hover:bg-slate-50"
              >
                Cancel
              </button>
            </div>
          </div>
        ) : null}
      </form>
    </div>
  );
};
