import React, { Suspense, lazy } from "react";

import type { IconLoaderPort } from "../../api/client";
import type { SampleId, SampleTemplateCatalogEntry } from "../../api/types";
import { IcoPanel } from "../SvgIcon";

const SampleDropdown = lazy(() =>
  import("./SampleDropdown").then((m) => ({ default: m.SampleDropdown }))
);

interface SampleMenuProps {
  busy: boolean;
  open: boolean;
  onToggle: () => void;
  onClose: () => void;
  onCreateSample: (sampleId: SampleId, title?: string) => void;
  iconLoader?: IconLoaderPort | null;
  catalogRevision?: number;
  listSamples?: () => Promise<SampleTemplateCatalogEntry[]>;
}

export const SampleMenu: React.FC<SampleMenuProps> = ({
  busy,
  open,
  onToggle,
  onClose,
  onCreateSample,
  iconLoader,
  catalogRevision,
  listSamples
}) => (
  <div className="relative shrink-0">
    <button
      type="button"
      disabled={busy}
      onClick={onToggle}
      data-testid="templates-trigger-btn"
      title="Browse AWS architecture templates"
      className="p2a-tbtn p2a-tbtn-slate"
    >
      <IcoPanel className="h-3.5 w-3.5 shrink-0" />
      <span>Templates</span>
    </button>
    {open ? (
      <Suspense fallback={null}>
        <SampleDropdown
          onClose={onClose}
          onCreateSample={onCreateSample}
          iconLoader={iconLoader}
          catalogRevision={catalogRevision}
          listSamples={listSamples}
        />
      </Suspense>
    ) : null}
  </div>
);
