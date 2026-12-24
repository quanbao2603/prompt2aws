import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ApiClientError,
  isAlreadyDecidedProposalError,
  isRevisionConflictError,
  LocalCanvasApiClient
} from "../../api/client";
import type { ArchitectureDocument, LayoutResult } from "../../api/types";
import { App } from "../../App";
import { useConflictRecovery } from "../../hooks/ai/useConflictRecovery";
import { ConflictResolutionModal } from "./ConflictResolutionModal";

class MockResizeObserver {
  observe() {}
  unobserve() {}
  disconnect() {}
}

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", MockResizeObserver);
});

afterEach(() => {
  cleanup();
  window.history.replaceState(null, "", "/");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const MOCK_DOC: ArchitectureDocument = {
  schema_version: 2,
  document_revision: 1,
  meta: { id: "aws_sample", title: "AWS Sample Architecture" },
  pages: [
    {
      id: "page_main",
      name: "Main",
      topology: {
        containers: [{ id: "vpc_1", kind: "vpc", label: "Main VPC" }],
        nodes: [
          {
            id: "alb",
            kind: "aws_service",
            label: "Application LB",
            parent: "vpc_1",
            catalog_ref: { slug: "elb_application_load_balancer" }
          },
          {
            id: "ecs",
            kind: "aws_service",
            label: "ECS Service",
            parent: "vpc_1",
            catalog_ref: { slug: "ecs" }
          }
        ],
        edges: []
      }
    }
  ]
};

const MOCK_LAYOUT: LayoutResult = {
  page_id: "page_main",
  bounds: { x: 0, y: 0, w: 600, h: 400 },
  topology_fingerprint: "sha256:topo-1",
  full_fingerprint: "sha256:full-1",
  containers: {
    vpc_1: {
      outer_rect: { x: 20, y: 20, w: 400, h: 240 },
      header_rect: { x: 20, y: 20, w: 400, h: 28 },
      content_rect: { x: 32, y: 56, w: 376, h: 192 }
    }
  },
  nodes: {
    alb: { body_rect: { x: 80, y: 90, w: 72, h: 64 }, label_rect: { x: 80, y: 158, w: 72, h: 20 }, label_lines: ["ALB"] },
    ecs: { body_rect: { x: 240, y: 90, w: 72, h: 64 }, label_rect: { x: 240, y: 158, w: 72, h: 20 }, label_lines: ["ECS"] }
  },
  edges: {}
};

function createStubClient(): LocalCanvasApiClient {
  const client = new LocalCanvasApiClient("http://127.0.0.1:47831", "test-token");
  vi.spyOn(client, "subscribeEvents").mockReturnValue(() => undefined);
  vi.spyOn(client, "getHealth").mockResolvedValue({
    api_version: "1",
    status: "ok",
    network_state: "local-only",
    catalog_asset_mode: "metadata-only"
  });
  vi.spyOn(client, "listSessionModels").mockResolvedValue([
    {
      id: "m_test_mock",
      provider_preset: "Mock",
      protocol: "mock",
      model_id: "mock-v1",
      has_api_key: true,
      storage_mode: "memory"
    }
  ]);
  vi.spyOn(client, "listChatMessages").mockResolvedValue([]);
  vi.spyOn(client, "getCatalogMetadata").mockResolvedValue({
    api_version: "1",
    container_allowed_parents: { aws_cloud: [], vpc: ["aws_cloud"] },
    services: [],
    quick_connect_slugs: [],
    builtin_containers: []
  });
  vi.spyOn(client, "searchCatalog").mockResolvedValue({
    api_version: "1",
    asset_mode: "metadata-only",
    results: []
  });
  vi.spyOn(client, "listDocuments").mockResolvedValue([
    {
      id: "aws_sample",
      title: "AWS Sample Architecture",
      document_revision: 1,
      topology_fingerprint: "sha256:topo-1",
      full_fingerprint: "sha256:full-1"
    }
  ]);
  vi.spyOn(client, "getLayout").mockResolvedValue({
    api_version: "1",
    document_revision: 1,
    topology_fingerprint: "sha256:topo-1",
    full_fingerprint: "sha256:full-1",
    document: MOCK_DOC,
    validation: { issues: [] },
    layouts: [MOCK_LAYOUT]
  });
  vi.spyOn(client, "listVersions").mockResolvedValue([
    {
      version_id: "ver_1",
      document_revision: 1,
      actor: "web-user",
      summary: "Initial",
      created_at_epoch_secs: 1700000000
    }
  ]);
  vi.spyOn(client, "listMcpProposals").mockResolvedValue({
    api_version: "1",
    schema_version: 1,
    proposals: []
  });
  return client;
}

describe("WLP-5 Stale-Revision Error Allowlist", () => {
  it.each<{ label: string; err: unknown; expectedConflict: boolean; expectedDecided: boolean }>([
    { label: "APP_REVISION_CONFLICT", err: new ApiClientError(409, "APP_REVISION_CONFLICT", "stale"), expectedConflict: true, expectedDecided: false },
    { label: "APP_EDIT_GATE_CONFLICT", err: new ApiClientError(409, "APP_EDIT_GATE_CONFLICT", "stale"), expectedConflict: true, expectedDecided: false },
    { label: "EDIT_GATE_CONFLICT", err: new ApiClientError(409, "EDIT_GATE_CONFLICT", "stale"), expectedConflict: true, expectedDecided: false },
    { label: "PERSISTENCE_CONFLICT", err: new ApiClientError(409, "PERSISTENCE_CONFLICT", "stale"), expectedConflict: true, expectedDecided: false },
    { label: "PORT_CONFLICT", err: new ApiClientError(409, "PORT_CONFLICT", "stale"), expectedConflict: true, expectedDecided: false },
    { label: "PROPOSAL_STALE", err: new ApiClientError(409, "PROPOSAL_STALE", "stale"), expectedConflict: true, expectedDecided: false },
    { label: "CONFLICT", err: new ApiClientError(409, "CONFLICT", "stale"), expectedConflict: true, expectedDecided: false },
    { label: "shape-only {status, code}", err: { status: 409, code: "APP_EDIT_GATE_CONFLICT", message: "stale" }, expectedConflict: true, expectedDecided: false },
    { label: "409 APP_DUPLICATE_EDGE (excluded)", err: new ApiClientError(409, "APP_DUPLICATE_EDGE", "dup"), expectedConflict: false, expectedDecided: false },
    { label: "409 PROPOSAL_ALREADY_COMMITTED (excluded)", err: new ApiClientError(409, "PROPOSAL_ALREADY_COMMITTED", "done"), expectedConflict: false, expectedDecided: true },
    { label: "409 PROPOSAL_ALREADY_DECIDED (excluded)", err: new ApiClientError(409, "PROPOSAL_ALREADY_DECIDED", "done"), expectedConflict: false, expectedDecided: true },
    { label: "409 arbitrary status-only code", err: new ApiClientError(409, "SOME_OTHER_409", "other"), expectedConflict: false, expectedDecided: false },
    { label: "500 INTERNAL", err: new ApiClientError(500, "INTERNAL", "boom"), expectedConflict: false, expectedDecided: false },
    { label: "generic Error", err: new Error("409 CONFLICT"), expectedConflict: false, expectedDecided: false },
    { label: "null", err: null, expectedConflict: false, expectedDecided: false }
  ])("classifies $label correctly", ({ err, expectedConflict, expectedDecided }) => {
    expect(isRevisionConflictError(err)).toBe(expectedConflict);
    expect(isAlreadyDecidedProposalError(err)).toBe(expectedDecided);
  });
});

describe("WLP-5 useConflictRecovery & ConflictResolutionModal", () => {
  it("strips secret fields from retryAiInput, shows image warning when unavailable, and hides Re-run AI for non-AI sources", () => {
    const refreshAll = vi.fn().mockResolvedValue(undefined);
    const clearStalePreviews = vi.fn();
    const rerunAiProposal = vi.fn().mockResolvedValue(undefined);

    const Probe = () => {
      const rec = useConflictRecovery({ refreshAll, clearStalePreviews, rerunAiProposal });
      return (
        <div>
          <button
            type="button"
            onClick={() =>
              rec.captureConflict(new ApiClientError(409, "APP_EDIT_GATE_CONFLICT", "Rev mismatch"), {
                source: "ai_commit",
                docId: "doc_1",
                expectedRevision: 3,
                imageLostOnRetry: true,
                retryAiInput: {
                  mode: "patch",
                  prompt: "Add WAF",
                  provider: "openai",
                  api_key: "sk-secret-must-strip",
                  token: "tok-secret"
                } as unknown as Parameters<typeof rec.captureConflict>[1]["retryAiInput"]
              })
            }
          >
            Trigger AI Conflict
          </button>
          <button
            type="button"
            onClick={() =>
              rec.captureConflict(new ApiClientError(409, "PORT_CONFLICT", "Canvas edited"), {
                source: "canvas_mutation",
                docId: "doc_1",
                expectedRevision: 3
              })
            }
          >
            Trigger Canvas Conflict
          </button>
          <pre data-testid="serialized-ctx">{JSON.stringify(rec.conflict)}</pre>
          <ConflictResolutionModal
            conflict={rec.conflict}
            busy={rec.resolving}
            onReloadLatest={rec.reloadLatest}
            onReloadAndRerunAi={rec.reloadAndRerunAi}
            onDismiss={rec.clearConflict}
          />
        </div>
      );
    };

    render(<Probe />);
    fireEvent.click(screen.getByText("Trigger AI Conflict"));
    const serialized = screen.getByTestId("serialized-ctx").textContent ?? "";
    expect(serialized).not.toContain("sk-secret-must-strip");
    expect(serialized).not.toContain("tok-secret");
    expect(screen.getByTestId("conflict-image-warning")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Reload & Re-run AI Prompt/i })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /Dismiss & Keep Inspecting/i }));
    expect(screen.queryByTestId("conflict-resolution-modal")).toBeNull();

    fireEvent.click(screen.getByText("Trigger Canvas Conflict"));
    expect(screen.getByTestId("conflict-resolution-modal")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Reload & Re-run AI Prompt/i })).toBeNull();
  });

  it("handles 409 APP_EDIT_GATE_CONFLICT on commitAiProposal -> Reload Latest Canvas & Reload & Re-run AI Prompt (awaits refreshAll first)", async () => {
    const client = createStubClient();
    const callOrder: string[] = [];

    let rev = 1;
    const getLayoutSpy = vi.spyOn(client, "getLayout").mockImplementation(async () => {
      callOrder.push(`getLayout:r${rev}`);
      return {
        api_version: "1",
        document_revision: rev,
        topology_fingerprint: `sha256:topo-${rev}`,
        full_fingerprint: `sha256:full-${rev}`,
        document: { ...MOCK_DOC, document_revision: rev },
        validation: { issues: [] },
        layouts: [MOCK_LAYOUT]
      };
    });

    const proposeSpy = vi.spyOn(client, "proposeAiEdit").mockImplementation(async () => {
      callOrder.push(`proposeAiEdit:r${rev}`);
      return {
        proposal_id: `prop_${rev}`,
        document_id: "aws_sample",
        status: "ready_for_approval",
        rounds_used: 1,
        requires_approval: true,
        committed: false,
        provenance: {
          document_id: "aws_sample",
          base_document_revision: rev,
          base_topology_fingerprint: `sha256:topo-${rev}`,
          provider_id: "mock",
          model_id: "mock-v1"
        },
        diff: { patch_summary: "Add CloudFront", bullet_lines: ["+ add_node cloudfront"] }
      };
    });

    const commitSpy = vi
      .spyOn(client, "commitAiProposal")
      .mockRejectedValueOnce(new ApiClientError(409, "APP_EDIT_GATE_CONFLICT", "Expected revision 1, current is 2"))
      .mockRejectedValueOnce(new ApiClientError(409, "APP_EDIT_GATE_CONFLICT", "Expected revision 2, current is 3"));

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-panel"));
    fireEvent.click(await screen.findByTestId("dock-ai"));
    fireEvent.change(await screen.findByLabelText("AI Prompt"), { target: { value: "Retry conflict test" } });
    fireEvent.click(screen.getByText("Propose Semantic Patch"));
    await screen.findByTestId("ai-proposal-card");

    // 1) Commit hits 409 -> opens modal -> click Reload & Re-run AI Prompt -> awaits refreshAll BEFORE proposeAiEdit.
    rev = 2;
    callOrder.length = 0;
    fireEvent.click(screen.getByText("Approve & Commit"));
    const modal1 = await screen.findByTestId("conflict-resolution-modal");
    expect(modal1.textContent).toContain("APP_EDIT_GATE_CONFLICT");
    expect(modal1.textContent).toContain("expected r1");

    const layoutCallsBeforeRerun = getLayoutSpy.mock.calls.length;
    fireEvent.click(within(modal1).getByRole("button", { name: /Reload & Re-run AI Prompt/i }));

    await waitFor(() => expect(proposeSpy).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(getLayoutSpy.mock.calls.length).toBeGreaterThan(layoutCallsBeforeRerun));
    expect(callOrder.indexOf("getLayout:r2")).toBeLessThan(callOrder.indexOf("proposeAiEdit:r2"));
    expect(screen.queryByTestId("conflict-resolution-modal")).toBeNull();

    // 2) Second commit hits 409 -> click Reload Latest Canvas -> refreshes & clears stale proposal.
    rev = 3;
    const layoutCallsBeforeReload = getLayoutSpy.mock.calls.length;
    fireEvent.click(await screen.findByText("Approve & Commit"));
    const modal2 = await screen.findByTestId("conflict-resolution-modal");
    fireEvent.click(within(modal2).getByRole("button", { name: /Reload Latest Canvas/i }));

    await waitFor(() => expect(getLayoutSpy.mock.calls.length).toBeGreaterThan(layoutCallsBeforeReload));
    await waitFor(() => expect(screen.queryByTestId("conflict-resolution-modal")).toBeNull());
    expect(screen.queryByTestId("ai-proposal-card")).toBeNull();
    expect(commitSpy).toHaveBeenCalledTimes(2);
  });

  it("does NOT open ConflictResolutionModal for 409 PROPOSAL_ALREADY_COMMITTED or 409 APP_DUPLICATE_EDGE", async () => {
    const client = createStubClient();
    vi.spyOn(client, "proposeAiEdit").mockResolvedValue({
      proposal_id: "prop_done",
      document_id: "aws_sample",
      status: "ready_for_approval",
      rounds_used: 1,
      requires_approval: true,
      committed: false,
      provenance: {
        document_id: "aws_sample",
        base_document_revision: 1,
        base_topology_fingerprint: "sha256:topo-1",
        provider_id: "mock",
        model_id: "mock-v1"
      },
      diff: { patch_summary: "Add S3" }
    });
    vi.spyOn(client, "commitAiProposal").mockRejectedValue(
      new ApiClientError(409, "PROPOSAL_ALREADY_COMMITTED", "Already committed")
    );
    vi.spyOn(client, "applyTopologyPatch").mockRejectedValue(
      new ApiClientError(409, "APP_DUPLICATE_EDGE", "Duplicate edge")
    );

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    // PROPOSAL_ALREADY_COMMITTED -> clear banner, NO conflict modal
    fireEvent.click(screen.getByTestId("dock-panel"));
    fireEvent.click(await screen.findByTestId("dock-ai"));
    fireEvent.change(await screen.findByLabelText("AI Prompt"), { target: { value: "Already committed test" } });
    fireEvent.click(screen.getByText("Propose Semantic Patch"));
    fireEvent.click(await screen.findByText("Approve & Commit"));

    const banner = await screen.findByTestId("status-banner");
    expect(banner.textContent).toContain("Proposal was already committed/decided");
    expect(screen.queryByTestId("conflict-resolution-modal")).toBeNull();

    // APP_DUPLICATE_EDGE -> error banner, NO conflict modal
    fireEvent.click(screen.getByTestId("dock-panel"));
    fireEvent.click(await screen.findByTestId("panel-menu-outline"));
    fireEvent.click(await screen.findByRole("button", { name: /Application LB/i }));
    fireEvent.click(screen.getByTestId("dock-delete"));
    await waitFor(() => expect(screen.getByTestId("status-banner").textContent).toContain("APP_DUPLICATE_EDGE"));
    expect(screen.queryByTestId("conflict-resolution-modal")).toBeNull();
  });
});
