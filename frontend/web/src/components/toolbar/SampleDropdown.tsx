import React, { useEffect, useState } from "react";
import type { IconLoaderPort } from "../../api/client";
import type {
  SampleIconSummary,
  SampleId,
  SampleTemplateCatalogEntry
} from "../../api/types";
import { useAwsIcon } from "../../hooks/useAwsIcon";
import { IcoPanel, IcoX } from "../SvgIcon";

type TplId = Exclude<SampleId, "blank">;
type TplCat = "Web & App" | "Serverless" | "Containers" | "Data & AI" | "Enterprise";

export interface TemplateItem {
  id: TplId;
  t?: string;
  c: TplCat;
  l: 1 | 2 | 3;
}

const CATS = ["All", "Web & App", "Serverless", "Containers", "Data & AI", "Enterprise"] as const;
type CatFilter = (typeof CATS)[number];
const LEVELS: ReadonlyArray<{ v: 0 | 1 | 2 | 3; t: string; a?: string }> = [
  { v: 0, t: "All levels" },
  { v: 1, t: "★", a: "Beginner templates" },
  { v: 2, t: "★★", a: "Intermediate templates" },
  { v: 3, t: "★★★", a: "Advanced templates" }
];
const LVL_LABEL = ["", "Beginner", "Intermediate", "Advanced"] as const;

export const EXAMPLE_ITEMS: ReadonlyArray<TemplateItem> = [
  // Web & App (10)
  { id: "aws_static_website", c: "Web & App", l: 1 },
  { id: "aws_ec2_web_rds", c: "Web & App", l: 1 },
  { id: "aws_amplify_fullstack", c: "Web & App", l: 1 },
  { id: "aws_app_runner_web", c: "Web & App", l: 2 },
  { id: "ha_three_tier", t: "3-Tier HA Web App (ALB + ECS + RDS)", c: "Web & App", l: 2 },
  { id: "aws_appsync_graphql_api", c: "Web & App", l: 2 },
  { id: "aws_ec2_efs_cms", c: "Web & App", l: 2 },
  { id: "aws_documentdb_web_app", c: "Web & App", l: 2 },
  { id: "aws_global_accelerator_app", c: "Web & App", l: 3 },
  { id: "aws_gamelift_multiplayer", c: "Web & App", l: 3 },
  // Serverless (10)
  { id: "aws_serverless_api", c: "Serverless", l: 1 },
  { id: "shorthand_single_page", c: "Serverless", l: 1 },
  { id: "logical_architecture", c: "Serverless", l: 1 },
  { id: "aws_s3_thumbnail_pipeline", c: "Serverless", l: 1 },
  { id: "aws_ses_email_notifications", c: "Serverless", l: 2 },
  { id: "event_driven_eda", c: "Serverless", l: 2 },
  { id: "aws_webhook_ingestion", c: "Serverless", l: 2 },
  { id: "aws_scheduled_cron_jobs", c: "Serverless", l: 2 },
  { id: "aws_step_functions_saga", c: "Serverless", l: 3 },
  { id: "aws_serverless_cqrs", c: "Serverless", l: 3 },
  // Containers (10)
  { id: "aws_ecs_scheduled_worker", c: "Containers", l: 1 },
  { id: "aws_fargate_queue_worker", c: "Containers", l: 1 },
  { id: "aws_ecs_fargate_app", c: "Containers", l: 2 },
  { id: "aws_cicd_container_pipeline", c: "Containers", l: 2 },
  { id: "aws_ecs_blue_green_deploy", c: "Containers", l: 2 },
  { id: "aws_ecs_efs_shared_storage", c: "Containers", l: 2 },
  { id: "aws_batch_hpc_containers", c: "Containers", l: 2 },
  { id: "aws_eks_microservices", c: "Containers", l: 3 },
  { id: "aws_eks_observability_mesh", c: "Containers", l: 3 },
  { id: "aws_eks_gitops_security", c: "Containers", l: 3 },
  // Data & AI (10)
  { id: "aws_redshift_bi_warehouse", c: "Data & AI", l: 1 },
  { id: "aws_data_lake", c: "Data & AI", l: 2 },
  { id: "aws_realtime_streaming", c: "Data & AI", l: 2 },
  { id: "aws_iot_telemetry", c: "Data & AI", l: 2 },
  { id: "aws_msk_kafka_analytics", c: "Data & AI", l: 2 },
  { id: "aws_emr_spark_lakehouse", c: "Data & AI", l: 2 },
  { id: "aws_bedrock_rag_genai", c: "Data & AI", l: 3 },
  { id: "aws_ml_training_pipeline", c: "Data & AI", l: 3 },
  { id: "serverless_incident_remediation", c: "Data & AI", l: 3 },
  { id: "aws_digital_twin_iot", c: "Data & AI", l: 3 },
  // Enterprise (10)
  { id: "aws_sftp_file_transfer", c: "Enterprise", l: 1 },
  { id: "aws_centralized_backup", c: "Enterprise", l: 1 },
  { id: "aws_database_migration_dms", c: "Enterprise", l: 2 },
  { id: "aws_hybrid_transit_network", c: "Enterprise", l: 2 },
  { id: "aws_privatelink_saas_provider", c: "Enterprise", l: 2 },
  { id: "aws_saas_appflow_integration", c: "Enterprise", l: 2 },
  { id: "aws_secops_hub_compliance", c: "Enterprise", l: 3 },
  { id: "aws_multi_region_dr", c: "Enterprise", l: 3 },
  { id: "aws_security_landing_zone", c: "Enterprise", l: 3 },
  { id: "aws_workload_discovery", t: "AWS Workload (VPC + ALB + ECS + RDS)", c: "Enterprise", l: 3 }
];

const fallbackTitle = (item: TemplateItem): string =>
  item.t ?? item.id.replace(/^aws_/, "").replace(/_/g, " ");

const MiniAwsIcon: React.FC<{
  icon: SampleIconSummary;
  iconLoader: IconLoaderPort | null;
  rev: number;
}> = ({ icon, iconLoader, rev }) => {
  const url = useAwsIcon(iconLoader, icon.asset, rev);
  return (
    <span className="p2a-tpl-ico" title={icon.label}>
      {url ? (
        <img src={url} alt={icon.label} className="p2a-tpl-ico-img" />
      ) : (
        <span className="p2a-tpl-ico-txt" aria-label={icon.label}>
          {icon.label.slice(0, 4)}
        </span>
      )}
    </span>
  );
};

interface SampleDropdownProps {
  onClose: () => void;
  onCreateSample: (sampleId: SampleId, title?: string) => void;
  iconLoader?: IconLoaderPort | null;
  catalogRevision?: number;
  listSamples?: () => Promise<SampleTemplateCatalogEntry[]>;
}

export const SampleDropdown: React.FC<SampleDropdownProps> = ({
  onClose,
  onCreateSample,
  iconLoader = null,
  catalogRevision = 0,
  listSamples
}) => {
  const [cat, setCat] = useState<CatFilter>("All");
  const [lvl, setLvl] = useState<0 | 1 | 2 | 3>(0);
  const [metaById, setMetaById] = useState<Record<string, SampleTemplateCatalogEntry>>({});

  useEffect(() => {
    if (!listSamples) return undefined;
    let active = true;
    void listSamples()
      .then((entries) => {
        if (!active || !Array.isArray(entries)) return;
        const map: Record<string, SampleTemplateCatalogEntry> = {};
        for (const entry of entries) map[entry.id] = entry;
        setMetaById(map);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, [listSamples]);

  const filtered = EXAMPLE_ITEMS.filter(
    (item) => (cat === "All" || item.c === cat) && (lvl === 0 || item.l === lvl)
  );

  return (
    <div className="p2a-backdrop" onClick={onClose}>
      <div className="p2a-tpl-dlg" role="dialog" aria-modal="true" aria-label="Templates" onClick={(e) => e.stopPropagation()}>
        <div className="p2a-tpl-hdr">
          <div className="p2a-tpl-top">
            <IcoPanel className="p2a-aws h-4 w-4 shrink-0" />
            <h2 className="text-sm font-bold">Templates</h2>
          </div>
          <div className="p2a-tpl-acts">
            <button
              type="button"
              title="Empty AWS Cloud workspace — persists all edits across reload"
              onClick={() => { onClose(); onCreateSample("blank"); }}
              className="p2a-tbtn p2a-btn-emerald h-7"
            >
              + New Blank Canvas
            </button>
            <button type="button" aria-label="Close templates" onClick={onClose} className="p2a-close flex h-7 w-7 items-center justify-center">
              <IcoX className="h-4 w-4" />
            </button>
          </div>
        </div>

        <div className="p2a-tpl-bar">
          {CATS.map((c) => (
            <button key={c} type="button" aria-pressed={cat === c} onClick={() => setCat(c)} className={`p2a-tpl-pill${cat === c ? " p2a-tpl-pill-on" : ""}`}>
              {c}
            </button>
          ))}
          <span className="p2a-tpl-sep" aria-hidden="true" />
          {LEVELS.map((lv) => (
            <button
              key={lv.v}
              type="button"
              aria-label={lv.a}
              aria-pressed={lvl === lv.v}
              onClick={() => setLvl(lv.v)}
              className={`p2a-tpl-pill${lvl === lv.v ? " p2a-tpl-pill-on" : ""}${lv.v > 0 ? " p2a-tpl-pill-stars" : ""}`}
            >
              {lv.v === 0 ? (
                lv.t
              ) : (
                <span className="tracking-tight" aria-hidden="true">
                  <span className="p2a-tpl-star-on">{lv.t}</span>
                  <span className="p2a-tpl-star-off">{"★".repeat(3 - lv.v)}</span>
                </span>
              )}
            </button>
          ))}
        </div>

        <div className="p2a-tpl-grid">
          {filtered.length === 0 ? (
            <div className="p2a-tpl-empty">
              <span>No AWS templates match these filters.</span>
              <button type="button" onClick={() => { setCat("All"); setLvl(0); }} className="p2a-tpl-pill p2a-tpl-pill-on">
                Reset filters
              </button>
            </div>
          ) : (
            filtered.map((item) => {
              const meta = metaById[item.id];
              const icons = meta?.primary_icons?.slice(0, 4) ?? [];
              const extra = meta && meta.node_count > icons.length ? meta.node_count - icons.length : 0;
              const title = meta?.title || fallbackTitle(item);
              const subtitle = meta?.subtitle ?? "";
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => { onClose(); onCreateSample(item.id); }}
                  className="p2a-tpl-card"
                >
                  {icons.length > 0 ? (
                    <div className="p2a-tpl-dots">
                      {icons.map((ic) => (
                        <MiniAwsIcon key={ic.asset} icon={ic} iconLoader={iconLoader} rev={catalogRevision} />
                      ))}
                      {extra > 0 ? <span className="p2a-muted text-[11px] font-medium">+{extra}</span> : null}
                    </div>
                  ) : null}
                  <div className="p2a-tpl-name">{title}</div>
                  {subtitle ? <div className="p2a-tpl-desc">{subtitle}</div> : null}
                  <div className="p2a-tpl-meta">
                    <div className="p2a-tpl-meta-l">
                      <span className="p2a-tpl-aws">AWS</span>
                      <span className="shrink-0" aria-hidden="true">
                        <span className="p2a-tpl-star-on">{"★".repeat(item.l)}</span>
                        <span className="p2a-tpl-star-off">{"★".repeat(3 - item.l)}</span>
                      </span>
                      <span className="p2a-muted truncate">{LVL_LABEL[item.l]}</span>
                    </div>
                    <span className="p2a-tpl-count">
                      {meta ? `${meta.node_count}n · ${meta.edge_count}e` : `${item.c}`}
                    </span>
                  </div>
                </button>
              );
            })
          )}
        </div>

        <div className="p2a-tpl-foot">
          <span>Showing {filtered.length} of {EXAMPLE_ITEMS.length} AWS templates</span>
        </div>
      </div>
    </div>
  );
};
