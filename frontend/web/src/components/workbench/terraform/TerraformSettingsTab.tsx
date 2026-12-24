import React, { useEffect, useState } from "react";

import type { IacEmitSettings, IacTargetFormat } from "../../../api/types";
import { IcoCheck, IcoRefresh } from "../../SvgIcon";

const REGION_OPTIONS = ["us-east-1", "us-west-2", "eu-west-1", "ap-southeast-1", "ap-northeast-1"];
const ENV_OPTIONS = ["dev", "staging", "production"];
const PROVIDER_VERSIONS = ["~> 5.0", "~> 5.80", ">= 5.0, < 6.0"];

export interface TerraformSettingsTabProps {
  initial: IacEmitSettings;
  active: IacEmitSettings;
  isCustomized: boolean;
  busy: boolean;
  format: IacTargetFormat;
  onApply: (next: IacEmitSettings) => void;
  onReset: () => void;
}

export const TerraformSettingsTab: React.FC<TerraformSettingsTabProps> = ({
  initial,
  active,
  isCustomized,
  busy,
  format,
  onApply,
  onReset
}) => {
  const [draft, setDraft] = useState<IacEmitSettings>(active);
  const [tagRows, setTagRows] = useState<Array<{ key: string; value: string }>>([]);

  useEffect(() => {
    setDraft(active);
    setTagRows(Object.entries(active.extra_tags).map(([key, value]) => ({ key, value })));
  }, [active]);

  const apply = () => {
    const extra_tags: Record<string, string> = {};
    for (const row of tagRows) {
      const k = row.key.trim();
      const v = row.value.trim();
      if (k && v) extra_tags[k] = v;
    }
    onApply({ ...draft, extra_tags });
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-auto p-3" data-testid="terraform-settings-tab">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <div className="font-semibold p2a-sm p2a-txt">Generator Settings</div>
          <div className="p2a-xs p2a-muted">
            Override project, region, environment and tags without hand-editing variables.tf.
          </div>
        </div>
        <div className="flex items-center gap-2">
          {isCustomized ? (
            <button
              type="button"
              data-testid="terraform-settings-reset-btn"
              disabled={busy}
              onClick={onReset}
              className="p2a-btn-card p2a-xs"
            >
              <IcoRefresh className="h-3.5 w-3.5" /> Reset Defaults
            </button>
          ) : null}
          <button
            type="button"
            data-testid="terraform-settings-apply-btn"
            disabled={busy}
            onClick={apply}
            className="p2a-btn-amber p2a-xs"
          >
            <IcoCheck className="h-3.5 w-3.5" /> Apply &amp; Regenerate
          </button>
        </div>
      </div>

      <div className="grid grid-cols-1 gap-3 rounded border p2a-bdr p2a-bg-s p-3 sm:grid-cols-2">
        <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
          Project Name
          <input
            type="text"
            data-testid="tf-setting-project"
            value={draft.project_name}
            placeholder={initial.project_name}
            onChange={(e) => setDraft((d) => ({ ...d, project_name: e.target.value }))}
            className="p2a-input rounded border px-2 py-1.5 font-mono text-xs font-normal"
          />
        </label>

        <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
          AWS Region
          <div className="flex gap-1.5">
            <input
              type="text"
              data-testid="tf-setting-region"
              value={draft.region}
              placeholder={initial.region}
              onChange={(e) => setDraft((d) => ({ ...d, region: e.target.value }))}
              className="p2a-input min-w-0 flex-1 rounded border px-2 py-1.5 font-mono text-xs font-normal"
            />
            <select
              aria-label="Region preset"
              value={REGION_OPTIONS.includes(draft.region) ? draft.region : ""}
              onChange={(e) => e.target.value && setDraft((d) => ({ ...d, region: e.target.value }))}
              className="p2a-ctl font-mono"
            >
              <option value="">Preset...</option>
              {REGION_OPTIONS.map((r) => (
                <option key={r} value={r}>{r}</option>
              ))}
            </select>
          </div>
        </label>

        <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
          Environment
          <select
            data-testid="tf-setting-environment"
            value={draft.environment}
            onChange={(e) => setDraft((d) => ({ ...d, environment: e.target.value }))}
            className="p2a-input rounded border px-2 py-1.5 font-mono text-xs font-normal"
          >
            <option value="">Default (none)</option>
            {ENV_OPTIONS.map((env) => (
              <option key={env} value={env}>{env}</option>
            ))}
          </select>
        </label>

        <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
          AWS Provider Version {format !== "terraform" ? "(Terraform)" : ""}
          <select
            data-testid="tf-setting-provider-version"
            value={draft.provider_version || "~> 5.0"}
            onChange={(e) => setDraft((d) => ({ ...d, provider_version: e.target.value }))}
            className="p2a-input rounded border px-2 py-1.5 font-mono text-xs font-normal"
          >
            {PROVIDER_VERSIONS.map((v) => (
              <option key={v} value={v}>{v}</option>
            ))}
          </select>
        </label>
      </div>

      <div className="rounded border p2a-bdr p2a-bg-s p-3">
        <label className="flex cursor-pointer items-center gap-2 p2a-sm p2a-txt">
          <input
            type="checkbox"
            data-testid="tf-setting-default-tags"
            checked={draft.include_default_tags}
            onChange={(e) => setDraft((d) => ({ ...d, include_default_tags: e.target.checked }))}
          />
          <span className="font-semibold">Emit provider default_tags block</span>
        </label>
        <p className="mt-1 p2a-xs p2a-muted">
          Adds <code className="font-mono">default_tags</code> with <code className="font-mono">Project</code>,{" "}
          <code className="font-mono">Environment</code>, and <code className="font-mono">ManagedBy</code> to{" "}
          <code className="font-mono">providers.tf</code> + <code className="font-mono">variable &quot;environment&quot;</code>.
        </p>

        <div className="mt-3 flex items-center justify-between gap-2">
          <span className="p2a-xs font-semibold p2a-sub">Custom Tags ({tagRows.length})</span>
          <button
            type="button"
            onClick={() => setTagRows((rows) => [...rows, { key: "", value: "" }])}
            className="p2a-cbtn"
          >
            + Add Tag
          </button>
        </div>
        {tagRows.length > 0 ? (
          <div className="mt-2 flex flex-col gap-1.5">
            {tagRows.map((row, idx) => (
              <div key={idx} className="flex items-center gap-2">
                <input
                  type="text"
                  aria-label={`Tag key ${idx + 1}`}
                  value={row.key}
                  placeholder="Key (e.g. Owner)"
                  onChange={(e) =>
                    setTagRows((rows) =>
                      rows.map((r, i) => (i === idx ? { ...r, key: e.target.value } : r))
                    )
                  }
                  className="p2a-input min-w-0 flex-1 rounded border px-2 py-1 font-mono p2a-xs"
                />
                <input
                  type="text"
                  aria-label={`Tag value ${idx + 1}`}
                  value={row.value}
                  placeholder="Value"
                  onChange={(e) =>
                    setTagRows((rows) =>
                      rows.map((r, i) => (i === idx ? { ...r, value: e.target.value } : r))
                    )
                  }
                  className="p2a-input min-w-0 flex-1 rounded border px-2 py-1 font-mono p2a-xs"
                />
                <button
                  type="button"
                  aria-label={`Remove tag ${idx + 1}`}
                  onClick={() => setTagRows((rows) => rows.filter((_, i) => i !== idx))}
                  className="p2a-ibtn"
                >
                  ✕
                </button>
              </div>
            ))}
          </div>
        ) : null}
      </div>
    </div>
  );
};
