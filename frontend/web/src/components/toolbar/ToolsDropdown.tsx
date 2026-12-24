import React from "react";

import type { WorkbenchTab } from "../../api/types";
import { getWorkbenchToolTabs } from "../workbench/tabRegistry";

export const ToolsDropdown: React.FC<{
  activeTab: WorkbenchTab;
  onClose: () => void;
  onTabChange: (tab: WorkbenchTab) => void;
}> = ({ activeTab, onClose, onTabChange }) => (
  <div role="menu" data-testid="workbench-tools-menu" className="p2a-panel p2a-sh absolute left-0 z-50 mt-1 w-64 rounded-lg border py-1">
    <div className="p2a-sec-hdr px-3 pt-1 pb-0.5">Analysis &amp; Cloud Workbench</div>
    {getWorkbenchToolTabs().map(({ id, label, description, icon: Icon }) => (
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
          <span className="p2a-xs p2a-muted">{description}</span>
        </span>
      </button>
    ))}
  </div>
);

export default ToolsDropdown;
