import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { ArchitectureDocument, TopologyNode } from "../api/types";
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
          containers: [],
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
