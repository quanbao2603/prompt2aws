import React, { Suspense, lazy } from "react";
import { ChevronDown } from "lucide-react";

import type { SampleId } from "../../api/types";

const SampleDropdown = lazy(() =>
  import("./SampleDropdown").then((m) => ({ default: m.SampleDropdown }))
);

interface SampleMenuProps {
  busy: boolean;
  open: boolean;
  onToggle: () => void;
  onClose: () => void;
  onCreateSample: (sampleId: SampleId, title?: string) => void;
}

export const SampleMenu: React.FC<SampleMenuProps> = ({
  busy,
  open,
  onToggle,
  onClose,
  onCreateSample
}) => (
  <div className="relative shrink-0">
    <button
      type="button"
      disabled={busy}
      onClick={onToggle}
      className="inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded bg-slate-700 px-2.5 text-xs font-medium text-slate-100 hover:bg-slate-600 disabled:opacity-50"
    >
      <span>+ Sample</span>
      <ChevronDown className="h-3 w-3 shrink-0" />
    </button>
    {open ? (
      <Suspense fallback={null}>
        <SampleDropdown onClose={onClose} onCreateSample={onCreateSample} />
      </Suspense>
    ) : null}
  </div>
);
