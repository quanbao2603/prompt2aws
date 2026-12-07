import React from "react";

import { CUSTOM_PRESETS, POPULAR_PRESETS } from "./providerPresets";

interface ProviderPresetPickerProps {
  value: string;
  onChange: (presetLabel: string) => void;
}

export const ProviderPresetPicker: React.FC<ProviderPresetPickerProps> = ({ value, onChange }) => (
  <div>
    <label htmlFor="p2a-model-provider" className="p2a-lbl mb-1">Provider</label>
    <select id="p2a-model-provider" aria-label="Provider" data-testid="model-provider-select" value={value} onChange={(e) => onChange(e.target.value)} className="p2a-input w-full rounded-lg border px-2.5 py-1.5 text-xs">
      {([["Popular", POPULAR_PRESETS], ["Custom", CUSTOM_PRESETS]] as const).map(([grp, list]) => (
        <optgroup key={grp} label={grp} className="p2a-option">
          {list.map((p) => <option key={p.label} value={p.label} className="p2a-option">{p.label}</option>)}
        </optgroup>
      ))}
    </select>
  </div>
);
