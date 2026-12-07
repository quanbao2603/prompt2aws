import React, { Suspense, lazy } from "react";

import type { SampleId } from "../../api/types";
import { IcoChevron } from "../SvgIcon";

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
      className="p2a-tbtn p2a-tbtn-slate"
    >
      <span>+ Sample</span>
      <IcoChevron className="h-3 w-3 shrink-0" />
    </button>
    {open ? (
      <Suspense fallback={null}>
        <SampleDropdown onClose={onClose} onCreateSample={onCreateSample} />
      </Suspense>
    ) : null}
  </div>
);
