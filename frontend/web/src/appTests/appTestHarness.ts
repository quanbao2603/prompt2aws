import { cleanup, fireEvent, screen } from "@testing-library/react";
import { afterEach, beforeEach, vi } from "vitest";

import { LocalCanvasApiClient } from "../api/client";
import type { ArchitectureDocument, LayoutResult, SessionModelProfile } from "../api/types";

class MockResizeObserver {
  observe() {}
  unobserve() {}
  disconnect() {}
}

export function registerAppTestHooks(): void {
  beforeEach(() => {
    vi.stubGlobal("ResizeObserver", MockResizeObserver);
  });

  afterEach(() => {
    cleanup();
    window.history.replaceState(null, "", "/");
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
}

export async function openDockPanelItem(testId: string): Promise<HTMLElement> {
  fireEvent.click(screen.getByTestId("dock-panel"));
  return screen.findByTestId(testId);
}

export const MOCK_DOC: ArchitectureDocument = {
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
          }
        ],
        edges: []
      }
    }
  ]
};

export const MOCK_LAYOUT: LayoutResult = {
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
    alb: {
      body_rect: { x: 100, y: 90, w: 120, h: 76 },
      label_rect: { x: 100, y: 170, w: 120, h: 20 },
      label_lines: ["Application LB"]
    }
  },
  edges: {}
};

export const TEST_MOCK_MODEL: SessionModelProfile = {
  id: "m_test_mock",
  provider_preset: "Mock",
  protocol: "mock",
  model_id: "mock-v1",
  has_api_key: true,
  storage_mode: "memory"
};

export function createStubClient(
  hasInitialDoc = false,
  initialModels: SessionModelProfile[] = []
): LocalCanvasApiClient {
  const client = new LocalCanvasApiClient({
    json: {
      requestJson: vi.fn().mockRejectedValue(new Error("Unexpected unmocked requestJson in App.test.tsx"))
    },
    binary: {
      requestArrayBuffer: vi.fn().mockRejectedValue(new Error("Unexpected unmocked requestArrayBuffer in App.test.tsx"))
    },
    events: {
      subscribeEvents: vi.fn(() => () => undefined)
    },
    icons: {
      fetchIconDataUrl: vi.fn().mockResolvedValue(null)
    }
  });
  vi.spyOn(client, "subscribeEvents").mockReturnValue(() => undefined);
  vi.spyOn(client, "getHealth").mockResolvedValue({
    api_version: "1",
    status: "ok",
    network_state: "local-only",
    catalog_asset_mode: "metadata-only"
  });
  vi.spyOn(client, "listSessionModels").mockResolvedValue(initialModels);
  vi.spyOn(client, "listChatMessages").mockResolvedValue([]);
  vi.spyOn(client, "clearChatMessages").mockResolvedValue({
    document_id: "aws_sample",
    cleared: 0
  });
  vi.spyOn(client, "getCatalogMetadata").mockResolvedValue({
    api_version: "1",
    container_allowed_parents: { aws_cloud: [], vpc: ["aws_cloud", "region"] },
    services: [
      {
        entry_id: "aws:service:lambda",
        slug: "lambda",
        name: "AWS Lambda",
        scope: "Regional",
        short_label: "Lambda",
        description: "Serverless compute for event-driven functions.",
        semantic_tags: ["compute"]
      }
    ],
    quick_connect_slugs: ["lambda"],
    builtin_containers: [
      {
        id: "group:aws-cloud-logo",
        kind: "aws_cloud",
        name: "AWS Cloud",
        slug: "aws-cloud-logo",
        asset: "icons/groups/aws-cloud-logo_dark.svg",
        asset_dark: "icons/groups/aws-cloud-logo.svg"
      }
    ]
  });
  vi.spyOn(client, "searchCatalog").mockResolvedValue({
    api_version: "1",
    asset_mode: "metadata-only",
    results: [
      {
        id: "aws:service:lambda",
        kind: "service",
        name: "AWS Lambda",
        slug: "lambda",
        asset: "icons/lambda.svg"
      }
    ]
  });
  vi.spyOn(client, "listDocuments").mockResolvedValue(
    hasInitialDoc
      ? [
          {
            id: "aws_sample",
            title: "AWS Sample Architecture",
            document_revision: 1,
            topology_fingerprint: "sha256:topo-1",
            full_fingerprint: "sha256:full-1"
          }
        ]
      : []
  );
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
      summary: "Loaded AWS sample",
      created_at_epoch_secs: 1700000000
    }
  ]);
  vi.spyOn(client, "listMcpProposals").mockResolvedValue({
    api_version: "1",
    schema_version: 1,
    proposals: []
  });
  vi.spyOn(client, "checkAppUpdate").mockResolvedValue({
    current_version: "0.1.0",
    latest_version: "v0.1.0",
    update_available: false,
    disabled: false,
    offline: false,
    can_self_update: true,
    rollback_available: false,
    repo: "quanbao2603/prompt2aws",
    target: "x86_64-pc-windows-msvc",
    install_dir: null,
    release_url: null,
    release_notes: null,
    published_at: null,
    checked_at_epoch_secs: 1700000000,
    status_message: "Up to date (0.1.0)"
  });
  return client;
}

