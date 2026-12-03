/**
 * Versioned /api/v1 DTO types and memory-only session client for prompt2aws-server.
 *
 * Security invariant (AGENTS.md §7.3 & §15):
 * - Session tokens and BYOK keys are NEVER stored in localStorage or sessionStorage.
 * - All writes carry expected_document_revision for optimistic concurrency.
 */

export type NetworkState =
  | "local-only"
  | "online-required"
  | "online-optional"
  | "pending-sync"
  | "failed-retryable"
  | "requires-approval";

export interface IntRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface IntPoint {
  x: number;
  y: number;
}

export interface ContainerGeometry {
  outer_rect: IntRect;
  header_rect: IntRect;
  content_rect: IntRect;
}

export interface NodeGeometry {
  body_rect: IntRect;
  label_rect: IntRect;
  label_lines: string[];
}

export interface EdgeRoute {
  points: IntPoint[];
  label_rect?: IntRect | null;
}

export interface LayoutResult {
  page_id: string;
  bounds: IntRect;
  topology_fingerprint: string;
  full_fingerprint: string;
  containers: Record<string, ContainerGeometry>;
  nodes: Record<string, NodeGeometry>;
  edges: Record<string, EdgeRoute>;
}

export interface DocumentSummary {
  id: string;
  title: string;
  document_revision: number;
  topology_fingerprint: string;
  full_fingerprint: string;
}

export interface VersionSummary {
  version_id: string;
  document_revision: number;
  actor: string;
  summary: string;
  created_at_epoch_secs: number;
}

export interface AiProposalDto {
  proposal_id: string;
  status: string;
  rounds_used: number;
  requires_approval: boolean;
  committed: boolean;
  provenance: {
    base_document_revision: number;
    base_topology_fingerprint: string;
    provider_id: string;
    model_id: string;
  };
  diff?: {
    patch_summary: string;
    bullet_lines: string[];
    has_destructive_deletes: boolean;
  };
}

export interface PinNodePatchPayload {
  expected_document_revision: number;
  patch: {
    patch_kind: "layout";
    patch_version: 1;
    target_page_id: string;
    base_full_fingerprint: string;
    source: { actor: "canvas"; request_id: string };
    operations: Array<{
      op: "pin_node";
      id: string;
      position: { x: number; y: number };
    }>;
  };
}

declare global {
  interface Window {
    __P2A_BOOTSTRAP__?: {
      apiVersion: string;
      token: string;
    };
  }
}

/** Builds a pure LayoutPatch command for dragging a node (never touches topology). */
export function buildPinNodeLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  nodeId: string,
  x: number,
  y: number,
  requestId: string
): PinNodePatchPayload {
  return {
    expected_document_revision: expectedRevision,
    patch: {
      patch_kind: "layout",
      patch_version: 1,
      target_page_id: pageId,
      base_full_fingerprint: baseFullFingerprint,
      source: { actor: "canvas", request_id: requestId },
      operations: [
        {
          op: "pin_node",
          id: nodeId,
          position: { x: Math.round(x), y: Math.round(y) }
        }
      ]
    }
  };
}

/** Memory-only local API client injecting X-P2A-Token without using browser storage. */
export class LocalCanvasApiClient {
  private readonly baseUrl: string;
  private readonly sessionToken: string;

  constructor(baseUrl = "", sessionToken?: string) {
    this.baseUrl = baseUrl.replace(/\/$/, "");
    this.sessionToken =
      sessionToken ??
      (typeof window !== "undefined" ? window.__P2A_BOOTSTRAP__?.token ?? "" : "");
  }

  private headers(): Record<string, string> {
    const h: Record<string, string> = { "Content-Type": "application/json" };
    if (this.sessionToken) {
      h["X-P2A-Token"] = this.sessionToken;
    }
    return h;
  }

  async getHealth(): Promise<{ status: string; network_state: NetworkState }> {
    const res = await fetch(`${this.baseUrl}/api/v1/health`, { headers: this.headers() });
    if (!res.ok) throw new Error(`Health check failed (${res.status})`);
    return (await res.json()) as { status: string; network_state: NetworkState };
  }

  async listDocuments(): Promise<DocumentSummary[]> {
    const res = await fetch(`${this.baseUrl}/api/v1/documents`, { headers: this.headers() });
    if (!res.ok) throw new Error(`Failed listing documents (${res.status})`);
    const body = (await res.json()) as { documents: DocumentSummary[] };
    return body.documents;
  }

  async getLayout(
    docId: string
  ): Promise<{ document_revision: number; layouts: LayoutResult[] }> {
    const res = await fetch(`${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/layout`, {
      headers: this.headers()
    });
    if (!res.ok) throw new Error(`Failed loading layout (${res.status})`);
    return (await res.json()) as { document_revision: number; layouts: LayoutResult[] };
  }

  async applyLayoutPatch(
    docId: string,
    payload: PinNodePatchPayload
  ): Promise<{ summary: DocumentSummary; layouts: LayoutResult[] }> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/layout-patch`,
      {
        method: "POST",
        headers: this.headers(),
        body: JSON.stringify(payload)
      }
    );
    if (!res.ok) {
      const err = (await res.json().catch(() => ({ message: res.statusText }))) as {
        code?: string;
        message?: string;
      };
      throw new Error(`${err.code ?? res.status}: ${err.message ?? res.statusText}`);
    }
    return (await res.json()) as { summary: DocumentSummary; layouts: LayoutResult[] };
  }

  async listVersions(docId: string): Promise<VersionSummary[]> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/versions`,
      { headers: this.headers() }
    );
    if (!res.ok) throw new Error(`Failed listing versions (${res.status})`);
    const body = (await res.json()) as { versions: VersionSummary[] };
    return body.versions;
  }

  async restoreVersion(docId: string, versionId: string, expectedRevision: number): Promise<void> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/versions/${encodeURIComponent(versionId)}/restore`,
      {
        method: "POST",
        headers: this.headers(),
        body: JSON.stringify({ expected_document_revision: expectedRevision, approved: true })
      }
    );
    if (!res.ok) throw new Error(`Restore failed (${res.status})`);
  }

  async proposeAiEdit(docId: string, prompt: string, provider = "mock"): Promise<AiProposalDto> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/ai/propose`,
      {
        method: "POST",
        headers: this.headers(),
        body: JSON.stringify({ prompt, provider })
      }
    );
    if (!res.ok) throw new Error(`AI propose failed (${res.status})`);
    return (await res.json()) as AiProposalDto;
  }

  async commitAiProposal(docId: string, proposal: AiProposalDto): Promise<void> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/ai/commit`,
      {
        method: "POST",
        headers: this.headers(),
        body: JSON.stringify({
          proposal_id: proposal.proposal_id,
          expected_document_revision: proposal.provenance.base_document_revision,
          expected_topology_fingerprint: proposal.provenance.base_topology_fingerprint,
          approved: true
        })
      }
    );
    if (!res.ok) throw new Error(`AI commit failed (${res.status})`);
  }

  async exportArtifact(
    docId: string,
    format: "svg" | "png" | "drawio" | "mermaid"
  ): Promise<{ format: string; mime_type: string; content: { encoding: string; data: string } }> {
    const res = await fetch(`${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/export`, {
      method: "POST",
      headers: this.headers(),
      body: JSON.stringify({ format })
    });
    if (!res.ok) throw new Error(`Export failed (${res.status})`);
    return (await res.json()) as {
      format: string;
      mime_type: string;
      content: { encoding: string; data: string };
    };
  }
}
