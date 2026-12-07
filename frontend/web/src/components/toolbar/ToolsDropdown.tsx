import React from "react";

import type { WorkbenchTab } from "../../api/types";
import { IcoCode, IcoCompare, IcoPulse, IcoSearch, IcoShield } from "../SvgIcon";

const IcoDollar: React.FC<{ className?: string }> = ({ className }) => (
  <span aria-hidden="true" className={`${className ?? ""} inline-flex items-center justify-center font-bold leading-none`}>$</span>
);

const TAB_ROWS: ReadonlyArray<readonly [Exclude<WorkbenchTab, "canvas">, string, string, React.FC<{ className?: string }>]> = [
  ["findings", "Findings", "Well-Architected & guardrails", IcoShield],
  ["drift", "Drift", "Compare IaC drift", IcoCompare],
  ["terraform", "Terraform", "Offline HCL baseline", IcoCode],
  ["pricing", "Pricing", "Monthly AWS cost estimate", IcoDollar],
  ["simulation", "Simulation", "Traffic & bottleneck flow", IcoPulse],
  ["discovery", "Discovery", "AWS / MiniStack preview", IcoSearch]
];

export const ToolsDropdown: React.FC<{
  activeTab: WorkbenchTab;
  onClose: () => void;
  onTabChange: (tab: WorkbenchTab) => void;
}> = ({ activeTab, onClose, onTabChange }) => (
  <div role="menu" className="p2a-panel p2a-sh absolute left-0 z-50 mt-1 w-64 rounded-lg border py-1">
    <div className="p2a-sec-hdr px-3 pt-1 pb-0.5">Analysis &amp; Cloud Workbench</div>
    {TAB_ROWS.map(([id, label, desc, Icon]) => (
      <button
        key={id} type="button" role="menuitem"
        onClick={() => { onClose(); onTabChange(id); }}
        className={`p2a-tr flex w-full items-start gap-2.5 px-3 py-1.5 text-left text-xs ${
          activeTab === id ? "p2a-acc p2a-twarn" : "p2a-txt p2a-hov"
        }`}
      >
        <span className="mt-0.5 p2a-sub"><Icon className="h-3.5 w-3.5 shrink-0" /></span>
        <span className="flex flex-col">
          <span className="font-semibold">{label}</span>
          <span className="p2a-xs p2a-muted">{desc}</span>
        </span>
      </button>
    ))}
  </div>
);

export default ToolsDropdown;
