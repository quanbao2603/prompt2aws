import React from "react";
import { ChevronDown } from "lucide-react";

import type { SampleId } from "../../api/types";

interface SampleMenuProps {
  busy: boolean;
  open: boolean;
  onToggle: () => void;
  onClose: () => void;
  onCreateSample: (sampleId: SampleId, title?: string) => void;
}

const EXAMPLE_ITEMS: ReadonlyArray<{ id: Exclude<SampleId, "blank">; title: string; subtitle: string }> = [
  {
    id: "aws_workload_discovery",
    title: "AWS Workload (VPC + ALB + ECS + RDS)",
    subtitle: "Multi-tier production discovery sample"
  },
  {
    id: "ha_three_tier",
    title: "3-Tier HA Web App (ALB + ECS + RDS)",
    subtitle: "CloudFront + WAF + ALB + Fargate + Multi-AZ RDS + Redis"
  },
  {
    id: "event_driven_eda",
    title: "Event-Driven Microservices",
    subtitle: "API GW + EventBridge + SQS + SNS + Lambda + DynamoDB"
  },
  {
    id: "logical_architecture",
    title: "Serverless Logical Architecture",
    subtitle: "CloudFront + API GW + Lambda + DynamoDB"
  },
  {
    id: "shorthand_single_page",
    title: "Minimal Single-Page Starter",
    subtitle: "Compact starter for quick prototyping"
  }
];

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
      <div className="p2a-panel absolute left-0 z-50 mt-1 w-72 rounded-lg border py-1 shadow-lg">
        <div className="px-3 pt-1 pb-0.5 text-[10px] font-bold uppercase tracking-wider text-[var(--p2a-success-text)]">
          My Project (Saved on Reload)
        </div>
        <button
          type="button"
          onClick={() => {
            onClose();
            onCreateSample("blank");
          }}
          className="flex w-full flex-col px-3 py-1.5 text-left text-xs hover:bg-[var(--p2a-success-bg)]"
        >
          <span className="font-semibold text-[var(--p2a-success-text)]">+ New Blank Canvas</span>
          <span className="text-[10px] text-[var(--p2a-text-muted)]">
            Empty AWS Cloud workspace — persists all edits across reload
          </span>
        </button>
        <div className="my-1 border-t border-[var(--p2a-border-subtle)]" />
        <div className="px-3 pt-0.5 pb-0.5 text-[10px] font-bold uppercase tracking-wider text-[var(--p2a-accent-text)]">
          AWS Examples (Auto-reset on Reload)
        </div>
        {EXAMPLE_ITEMS.map((item) => (
          <button
            key={item.id}
            type="button"
            onClick={() => {
              onClose();
              onCreateSample(item.id);
            }}
            className="flex w-full flex-col px-3 py-1.5 text-left text-xs hover:bg-[var(--p2a-accent-bg)]"
          >
            <span className="font-semibold text-[var(--p2a-text)]">{item.title}</span>
            <span className="text-[10px] text-[var(--p2a-text-muted)]">{item.subtitle}</span>
          </button>
        ))}
      </div>
    ) : null}
  </div>
);
