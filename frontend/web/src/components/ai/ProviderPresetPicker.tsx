import React from "react";

import { CUSTOM_PRESETS, POPULAR_PRESETS } from "./providerPresets";

interface ProviderPresetPickerProps {
  value: string;
  onChange: (presetLabel: string) => void;
}

export const ProviderPresetPicker: React.FC<ProviderPresetPickerProps> = ({ value, onChange }) => (
  <div>
    <label
      htmlFor="p2a-model-provider"
      className="mb-1 block text-[11px] font-medium text-[var(--p2a-text-secondary)]"
    >
      Provider
    </label>
    <select
      id="p2a-model-provider"
      aria-label="Provider"
      data-testid="model-provider-select"
      value={value}
      onChange={(e) => onChange(e.target.value)}
      className="p2a-input w-full rounded-lg border px-2.5 py-1.5 text-xs"
    >
      <optgroup label="Popular" className="p2a-option">
        {POPULAR_PRESETS.map((preset) => (
          <option key={preset.label} value={preset.label} className="p2a-option">
            {preset.label}
          </option>
        ))}
      </optgroup>
      <optgroup label="Custom" className="p2a-option">
        {CUSTOM_PRESETS.map((preset) => (
          <option key={preset.label} value={preset.label} className="p2a-option">
            {preset.label}
          </option>
        ))}
      </optgroup>
    </select>
  </div>
);
