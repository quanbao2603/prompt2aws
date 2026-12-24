import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { ArchitectureDocument, TopologyNode } from "../../api/types";
import {
  applyPostureFieldUpdate,
  countConfiguredPostureFields,
  parsePostureInputValue,
  POSTURE_SERVICE_REGISTRY,
  resolvePostureFields,
  type PostureFieldDef,
  type PostureServiceProfile
} from "./postureRegistry";
import { PropertiesPanel } from "./PropertiesPanel";

afterEach(() => {
  cleanup();
});

function makeDoc(): ArchitectureDocument {
  return {
    schema_version: 2,
    document_revision: 5,
    meta: { id: "doc_posture", title: "Posture Test" },
    pages: [
      {
        id: "p1",
        name: "Main",
        topology: {
          containers: [
            { id: "sg_app", kind: "security_group", label: "App SG", metadata: { owner: "net" } }
          ],
          nodes: [
            {
              id: "s3_data",
              kind: "service",
              label: "Data Bucket",
              catalog_ref: { slug: "amazon-simple-storage-service" },
              metadata: { owner: "secops", storage_encrypted: true }
            },
            {
              id: "rds_main",
              kind: "database",
              label: "Primary RDS",
              catalog_ref: { slug: "amazon-rds" },
              metadata: { owner: "dba", backup_retention_days: 7 }
            },
            {
              id: "ssm_cfg",
              kind: "service",
              label: "App Secret",
              catalog_ref: { slug: "aws-systems-manager" },
              metadata: { owner: "platform" }
            },
            {
              id: "cw_logs",
              kind: "service",
              label: "Application Logs",
              catalog_ref: { slug: "amazon-cloudwatch" },
              iac: { resource_type: "aws_cloudwatch_log_group" },
              metadata: { owner: "platform" }
            },
            {
              id: "users_actor",
              kind: "actor",
              label: "Users",
              catalog_ref: { slug: "users" }
            },
            {
              id: "alb_edge",
              kind: "service",
              label: "Public ALB",
              catalog_ref: { slug: "application-load-balancer" },
              metadata: { owner: "edge" }
            },
            {
              id: "apigw_edge",
              kind: "service",
              label: "API Gateway",
              catalog_ref: { slug: "amazon-api-gateway" },
              metadata: { owner: "edge" }
            },
            {
              id: "bedrock_llm",
              kind: "service",
              label: "Bedrock Model",
              catalog_ref: { slug: "amazon-bedrock" },
              metadata: { owner: "ai" }
            }
          ],
          edges: []
        }
      }
    ]
  };
}

describe("PropertiesPanel AWS Posture section (Wave G1)", () => {
  it("updates S3 tri-state posture keys, preserves unrelated metadata, and removes key on Unset", () => {
    const onUpdateNode = vi.fn();
    render(
      <PropertiesPanel
        document={makeDoc()}
        activePageId="p1"
        selected={{ type: "node", id: "s3_data" }}
        busy={false}
        onClose={vi.fn()}
        onUpdateNode={onUpdateNode}
        onUpdateContainer={vi.fn()}
        onDelete={vi.fn()}
      />
    );

    expect(screen.getByTestId("node-posture-section")).toBeTruthy();
    const pab = screen.getByTestId("posture-field-public_access_block") as HTMLSelectElement;
    const enc = screen.getByTestId("posture-field-encrypted") as HTMLSelectElement;
    expect(pab.value).toBe("");
    expect(enc.value).toBe("true");

    fireEvent.change(pab, { target: { value: "true" } });
    expect(onUpdateNode).toHaveBeenLastCalledWith("s3_data", {
      metadata: { owner: "secops", storage_encrypted: true, public_access_block: true }
    });

    fireEvent.change(pab, { target: { value: "false" } });
    expect(onUpdateNode).toHaveBeenLastCalledWith("s3_data", {
      metadata: { owner: "secops", storage_encrypted: true, public_access_block: false }
    });

    // Clearing encrypted also removes legacy alias storage_encrypted while preserving owner
    fireEvent.change(enc, { target: { value: "" } });
    expect(onUpdateNode).toHaveBeenLastCalledWith("s3_data", {
      metadata: { owner: "secops" }
    });
  });

  it("handles RDS numeric backup retention and SSM select posture controls", () => {
    const onUpdateNode = vi.fn();
    const { rerender } = render(
      <PropertiesPanel
        document={makeDoc()}
        activePageId="p1"
        selected={{ type: "node", id: "rds_main" }}
        busy={false}
        onClose={vi.fn()}
        onUpdateNode={onUpdateNode}
        onUpdateContainer={vi.fn()}
        onDelete={vi.fn()}
      />
    );

    const retention = screen.getByTestId("posture-field-backup_retention_days") as HTMLInputElement;
    expect(retention.value).toBe("7");
    fireEvent.change(retention, { target: { value: "14" } });
    fireEvent.blur(retention);
    expect(onUpdateNode).toHaveBeenLastCalledWith("rds_main", {
      metadata: { owner: "dba", backup_retention_days: 14 }
    });

    onUpdateNode.mockClear();
    fireEvent.change(retention, { target: { value: "14.5" } });
    fireEvent.blur(retention);
    expect(onUpdateNode).not.toHaveBeenCalled();
    expect(screen.getByRole("alert").textContent).toContain("whole number");

    fireEvent.change(retention, { target: { value: "" } });
    fireEvent.blur(retention);
    expect(onUpdateNode).toHaveBeenLastCalledWith("rds_main", {
      metadata: { owner: "dba" }
    });

    rerender(
      <PropertiesPanel
        document={makeDoc()}
        activePageId="p1"
        selected={{ type: "node", id: "ssm_cfg" }}
        busy={false}
        onClose={vi.fn()}
        onUpdateNode={onUpdateNode}
        onUpdateContainer={vi.fn()}
        onDelete={vi.fn()}
      />
    );
    const paramType = screen.getByTestId("posture-field-parameter_type") as HTMLSelectElement;
    fireEvent.change(paramType, { target: { value: "SecureString" } });
    expect(onUpdateNode).toHaveBeenLastCalledWith("ssm_cfg", {
      metadata: { owner: "platform", parameter_type: "SecureString" }
    });

    onUpdateNode.mockClear();
    rerender(
      <PropertiesPanel
        document={makeDoc()}
        activePageId="p1"
        selected={{ type: "node", id: "cw_logs" }}
        busy={false}
        onClose={vi.fn()}
        onUpdateNode={onUpdateNode}
        onUpdateContainer={vi.fn()}
        onDelete={vi.fn()}
      />
    );
    const retentionDays = screen.getByTestId("posture-field-retention_in_days") as HTMLInputElement;
    fireEvent.change(retentionDays, { target: { value: "2" } });
    fireEvent.blur(retentionDays);
    expect(onUpdateNode).not.toHaveBeenCalled();
    expect(screen.getByRole("alert").textContent).toContain("Choose one of");

    fireEvent.change(retentionDays, { target: { value: "30" } });
    fireEvent.blur(retentionDays);
    expect(onUpdateNode).toHaveBeenLastCalledWith("cw_logs", {
      metadata: { owner: "platform", retention_in_days: 30 }
    });
  });

  it("omits AWS Posture section for non-matching actor nodes", () => {
    render(
      <PropertiesPanel
        document={makeDoc()}
        activePageId="p1"
        selected={{ type: "node", id: "users_actor" }}
        busy={false}
        onClose={vi.fn()}
        onUpdateNode={vi.fn()}
        onUpdateContainer={vi.fn()}
        onDelete={vi.fn()}
      />
    );
    expect(screen.queryByTestId("node-posture-section")).toBeNull();
  });

  it("renders and saves WAF WebACL ID for load-balancer and API Gateway, and token budget for Bedrock", () => {
    const onUpdateNode = vi.fn();
    const renderSelected = (id: string) => (
      <PropertiesPanel
        document={makeDoc()}
        activePageId="p1"
        selected={{ type: "node", id }}
        busy={false}
        onClose={vi.fn()}
        onUpdateNode={onUpdateNode}
        onUpdateContainer={vi.fn()}
        onDelete={vi.fn()}
      />
    );

    const { rerender } = render(renderSelected("alb_edge"));
    expect(screen.queryByTestId("posture-field-waf_enabled")).toBeTruthy();
    const albAcl = screen.getByTestId("posture-field-waf_web_acl_id") as HTMLInputElement;
    fireEvent.change(albAcl, { target: { value: "acl-prod" } });
    fireEvent.blur(albAcl);
    expect(onUpdateNode).toHaveBeenLastCalledWith("alb_edge", {
      metadata: { owner: "edge", waf_web_acl_id: "acl-prod" }
    });

    onUpdateNode.mockClear();
    rerender(renderSelected("apigw_edge"));
    expect(screen.queryByTestId("posture-field-waf_enabled")).toBeTruthy();
    const apigwAcl = screen.getByTestId("posture-field-waf_web_acl_id") as HTMLInputElement;
    fireEvent.change(apigwAcl, { target: { value: "acl-api" } });
    fireEvent.blur(apigwAcl);
    expect(onUpdateNode).toHaveBeenLastCalledWith("apigw_edge", {
      metadata: { owner: "edge", waf_web_acl_id: "acl-api" }
    });

    onUpdateNode.mockClear();
    rerender(renderSelected("bedrock_llm"));
    const budget = screen.getByTestId("posture-field-max_tokens_budget") as HTMLInputElement;
    fireEvent.change(budget, { target: { value: "1000000" } });
    fireEvent.blur(budget);
    expect(onUpdateNode).toHaveBeenLastCalledWith("bedrock_llm", {
      metadata: { owner: "ai", max_tokens_budget: 1000000 }
    });
  });

  it("renders AWS Posture for security_group container and saves metadata via onUpdateContainer", () => {
    const onUpdateContainer = vi.fn();
    const onUpdateNode = vi.fn();
    const renderSg = (doc: ArchitectureDocument) => (
      <PropertiesPanel
        document={doc}
        activePageId="p1"
        selected={{ type: "container", id: "sg_app" }}
        busy={false}
        onClose={vi.fn()}
        onUpdateNode={onUpdateNode}
        onUpdateContainer={onUpdateContainer}
        onDelete={vi.fn()}
      />
    );
    const { rerender } = render(renderSg(makeDoc()));

    expect(screen.getByTestId("node-posture-section")).toBeTruthy();
    const cidr = screen.getByTestId("posture-field-ingress_cidr") as HTMLInputElement;
    fireEvent.change(cidr, { target: { value: "10.0.0.0/16" } });
    fireEvent.blur(cidr);
    expect(onUpdateContainer).toHaveBeenLastCalledWith("sg_app", {
      metadata: { owner: "net", ingress_cidr: "10.0.0.0/16" }
    });
    expect(onUpdateNode).not.toHaveBeenCalled();

    onUpdateContainer.mockClear();
    const docWithCidr = makeDoc();
    docWithCidr.pages[0].topology.containers[0].metadata = { owner: "net", ingress_cidr: "10.0.0.0/16" };
    rerender(renderSg(docWithCidr));
    const port = screen.getByTestId("posture-field-ingress_port") as HTMLInputElement;
    fireEvent.change(port, { target: { value: "443" } });
    fireEvent.blur(port);
    expect(onUpdateContainer).toHaveBeenLastCalledWith("sg_app", {
      metadata: { owner: "net", ingress_cidr: "10.0.0.0/16", ingress_port: 443 }
    });
    expect(onUpdateNode).not.toHaveBeenCalled();
  });

  it("matches EventBridge rules and IAM roles without false-positive alarms or authorizers", () => {
    const node = (slug: string, resourceType: string): TopologyNode => ({
      id: slug,
      kind: "service",
      label: slug,
      catalog_ref: { slug },
      iac: { resource_type: resourceType }
    });

    expect(resolvePostureFields(node("amazon-eventbridge", "aws_cloudwatch_event_rule")).map((field) => field.key)).toEqual([
      "delivery_dlq_arn", "retry_attempts"
    ]);
    expect(resolvePostureFields(node("aws-iam", "aws_iam_role")).map((field) => field.key)).toEqual(["policy"]);
    expect(resolvePostureFields(node("amazon-cloudwatch", "aws_cloudwatch_metric_alarm"))).toEqual([]);
    expect(resolvePostureFields(node("amazon-api-gateway-authorizer", "aws_apigatewayv2_authorizer"))).toEqual([]);
    expect(resolvePostureFields(node("iamagination-service", "custom_resource"))).toEqual([]);
  });

  it("supports OCP extension via postureRegistry and enforces pure codec invariants", () => {
    const customRegistry: readonly PostureServiceProfile[] = [
      ...POSTURE_SERVICE_REGISTRY,
      {
        id: "sqs-custom",
        match: /simple-queue-service/i,
        fields: [{ key: "kms_master_key_id", label: "KMS Key ID", kind: "text", aliases: ["kms_key"] }]
      }
    ];
    const sqsNode: TopologyNode = {
      id: "sqs_1",
      kind: "service",
      label: "Orders Queue",
      catalog_ref: { slug: "amazon-simple-queue-service" }
    };
    const fields = resolvePostureFields(sqsNode, customRegistry);
    expect(fields).toHaveLength(1);
    expect(fields[0].key).toBe("kms_master_key_id");

    const tristateField: PostureFieldDef = { key: "enabled", label: "Enabled", kind: "tristate" };
    const numberField: PostureFieldDef = { key: "count", label: "Count", kind: "number", integer: true, min: 0 };
    expect(parsePostureInputValue("true", tristateField)).toEqual({ valid: true, value: true });
    expect(parsePostureInputValue("", tristateField)).toEqual({ valid: true, value: undefined });
    expect(parsePostureInputValue("14", numberField)).toEqual({ valid: true, value: 14 });
    expect(parsePostureInputValue("-3", numberField)).toEqual({ valid: false });
    expect(parsePostureInputValue("abc", numberField)).toEqual({ valid: false });

    const field = fields[0];
    expect(applyPostureFieldUpdate({ owner: "ops" }, field, undefined)).toBeNull();
    expect(applyPostureFieldUpdate({ owner: "ops", kms_key: "alias/old" }, field, "alias/new")).toEqual({
      owner: "ops",
      kms_master_key_id: "alias/new"
    });
    expect(countConfiguredPostureFields({ kms_key: "alias/old" }, fields)).toBe(1);
  });
});
