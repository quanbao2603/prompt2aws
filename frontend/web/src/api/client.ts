/**
 * Typed memory-only `/api/v1` client for `prompt2aws-server`.
 *
 * Security invariants (`AGENTS.md` §7.3, §10, §15):
 * - Ephemeral `X-P2A-Token` is read strictly from `window.__P2A_BOOTSTRAP__` (volatile JS memory).
 * - Never writes tokens or BYOK keys to browser storage and never passes tokens in query strings.
 * - Authenticated SVG icons and SSE streams send `X-P2A-Token` via HTTP headers only.
 */

import type {
  AiImageAttachment,
  AiProgressEvent,
  AiProposalDto,
  AiSelectionPayload,
  ArchitectureDocument,
  ArchitectureReviewBundle,
  ByokProvider,
  ByokStatusMap,
  ByokTestResult,
  CatalogSearchResponse,
  CatalogSyncResponse,
  DiscoveryPreviewResponse,
  DocumentLayoutResponse,
  DocumentSummary,
  ExportArtifactResponse,
  ExportFormat,
  HclValidationReport,
  HealthResponse,
  LayoutPatchRequestPayload,
  LayoutResult,
  ModelProtocol,
  PricingReport,
  SampleId,
  SaveSessionModelInput,
  SessionModelProfile,
  SimulationRun,
  SourceComparisonBundle,
  SseEnvelope,
  TerraformBundle,
  TestSessionModelInput,
  ThemePreset,
  TopologyPatchRequestPayload,
  ValidationReport,
  VersionSummary
} from "./types";

export class ApiClientError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(status: number, code: string, message: string) {
    super(`${code}: ${message}`);
    this.name = "ApiClientError";
    this.status = status;
    this.code = code;
  }
}

export function isTauriDesktopRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof (window as unknown as { __TAURI_INTERNALS__?: { invoke?: unknown } })
      .__TAURI_INTERNALS__?.invoke === "function"
  );
}

async function invokeTauriCommand<T>(
  command: string,
  args: Record<string, unknown> = {}
): Promise<T> {
  const internals = (
    window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, payload?: Record<string, unknown>) => Promise<{
          ok: boolean;
          data?: T;
          error_code?: string;
          error_message?: string;
        }>;
      };
    }
  ).__TAURI_INTERNALS__;
  const env = await internals.invoke(command, args);
  if (!env.ok || env.data === undefined) {
    throw new ApiClientError(
      400,
      env.error_code ?? "IPC_ERROR",
      env.error_message ?? `Tauri IPC command '${command}' failed`
    );
  }
  return env.data;
}

export class LocalCanvasApiClient {
  private readonly baseUrl: string;
  private readonly sessionToken: string;
  private readonly iconCache = new Map<string, string>();

  constructor(baseUrl = "", sessionToken?: string) {
    this.baseUrl = baseUrl.replace(/\/$/, "");
    this.sessionToken =
      sessionToken ??
      (typeof window !== "undefined" ? window.__P2A_BOOTSTRAP__?.token ?? "" : "");
  }

  private headers(includeJsonContentType = true): Record<string, string> {
    const h: Record<string, string> = {};
    if (includeJsonContentType) {
      h["Content-Type"] = "application/json";
    }
    if (this.sessionToken) {
      h["X-P2A-Token"] = this.sessionToken;
    }
    return h;
  }

  private async parseOrThrow<T>(res: Response): Promise<T> {
    if (!res.ok) {
      const err = (await res.json().catch(() => ({
        code: `HTTP_${res.status}`,
        message: res.statusText || "Request failed"
      }))) as { code?: string; message?: string };
      throw new ApiClientError(
        res.status,
        err.code ?? `HTTP_${res.status}`,
        err.message ?? res.statusText
      );
    }
    return (await res.json()) as T;
  }

  async getHealth(): Promise<HealthResponse> {
    const res = await fetch(`${this.baseUrl}/api/v1/health`, {
      headers: this.headers()
    });
    return this.parseOrThrow<HealthResponse>(res);
  }

  async listDocuments(): Promise<DocumentSummary[]> {
    if (isTauriDesktopRuntime()) {
      const data = await invokeTauriCommand<{ documents: DocumentSummary[] }>("cmd_list_documents");
      return data.documents;
    }
    const res = await fetch(`${this.baseUrl}/api/v1/documents`, {
      headers: this.headers()
    });
    const body = await this.parseOrThrow<{ documents: DocumentSummary[] }>(res);
    return body.documents;
  }

  async getDocument(docId: string): Promise<ArchitectureDocument> {
    const res = await fetch(`${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}`, {
      headers: this.headers()
    });
    const body = await this.parseOrThrow<{ document: ArchitectureDocument }>(res);
    return body.document;
  }

  async saveDocument(
    document: ArchitectureDocument,
    expectedDocumentRevision: number | null,
    summary?: string
  ): Promise<{ document: DocumentSummary; version: VersionSummary }> {
    const res = await fetch(`${this.baseUrl}/api/v1/documents`, {
      method: "POST",
      headers: this.headers(),
      body: JSON.stringify({
        expected_document_revision: expectedDocumentRevision,
        document,
        summary
      })
    });
    return this.parseOrThrow<{ document: DocumentSummary; version: VersionSummary }>(res);
  }

  async createFromSample(
    sampleId: SampleId,
    options?: { documentId?: string; title?: string }
  ): Promise<{
    document: ArchitectureDocument;
    topology_fingerprint: string;
    full_fingerprint: string;
    summary: DocumentSummary;
    version: VersionSummary;
    validation: ValidationReport;
    layouts: LayoutResult[];
  }> {
    const res = await fetch(`${this.baseUrl}/api/v1/documents/from-sample`, {
      method: "POST",
      headers: this.headers(),
      body: JSON.stringify({
        sample_id: sampleId,
        document_id: options?.documentId,
        title: options?.title
      })
    });
    return this.parseOrThrow(res);
  }

  async resetSample(docId: string): Promise<{
    document: ArchitectureDocument;
    topology_fingerprint: string;
    full_fingerprint: string;
    summary: DocumentSummary;
    version: VersionSummary;
    validation: ValidationReport;
    layouts: LayoutResult[];
    reset: boolean;
  }> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/reset-sample`,
      {
        method: "POST",
        headers: this.headers()
      }
    );
    return this.parseOrThrow(res);
  }

  async saveCopy(docId: string): Promise<{
    document: ArchitectureDocument;
    topology_fingerprint: string;
    full_fingerprint: string;
    summary: DocumentSummary;
    version: VersionSummary;
    validation: ValidationReport;
    layouts: LayoutResult[];
  }> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/save-copy`,
      {
        method: "POST",
        headers: this.headers()
      }
    );
    return this.parseOrThrow(res);
  }

  async importYaml(
    content: string,
    options?: { format?: "yaml" | "json"; save?: boolean; documentIdOverride?: string }
  ): Promise<{
    document: ArchitectureDocument;
    validation: ValidationReport;
    summary?: DocumentSummary | null;
    saved: boolean;
  }> {
    const res = await fetch(`${this.baseUrl}/api/v1/documents/import-yaml`, {
      method: "POST",
      headers: this.headers(),
      body: JSON.stringify({
        content,
        format: options?.format ?? "yaml",
        save: options?.save ?? true,
        document_id_override: options?.documentIdOverride
      })
    });
    return this.parseOrThrow(res);
  }

  async importDrawio(
    xml: string,
    options?: { documentId?: string; pageName?: string }
  ): Promise<{
    requires_approval: boolean;
    fidelity: string;
    warnings: Array<{ code?: string; message: string } | string>;
    validation: ValidationReport;
    document: ArchitectureDocument;
  }> {
    const res = await fetch(`${this.baseUrl}/api/v1/import/drawio`, {
      method: "POST",
      headers: this.headers(),
      body: JSON.stringify({
        xml,
        document_id: options?.documentId,
        page_name: options?.pageName
      })
    });
    return this.parseOrThrow(res);
  }

  async getLayout(docId: string): Promise<DocumentLayoutResponse> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/layout`,
      { headers: this.headers() }
    );
    return this.parseOrThrow<DocumentLayoutResponse>(res);
  }

  async applyLayoutPatch(
    docId: string,
    payload: LayoutPatchRequestPayload
  ): Promise<{
    document: ArchitectureDocument;
    topology_fingerprint: string;
    full_fingerprint: string;
    summary: DocumentSummary;
    version: VersionSummary;
    layouts: LayoutResult[];
  }> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/layout-patch`,
      {
        method: "POST",
        headers: this.headers(),
        body: JSON.stringify(payload)
      }
    );
    return this.parseOrThrow(res);
  }

  async applyTopologyPatch(
    docId: string,
    payload: TopologyPatchRequestPayload
  ): Promise<{
    document: ArchitectureDocument;
    topology_fingerprint: string;
    full_fingerprint: string;
    summary: DocumentSummary;
    version: VersionSummary;
    validation: ValidationReport;
    layouts: LayoutResult[];
  }> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/topology-patch`,
      {
        method: "POST",
        headers: this.headers(),
        body: JSON.stringify(payload)
      }
    );
    return this.parseOrThrow(res);
  }

  async listVersions(docId: string): Promise<VersionSummary[]> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/versions`,
      { headers: this.headers() }
    );
    const body = await this.parseOrThrow<{ versions: VersionSummary[] }>(res);
    return body.versions;
  }

  async restoreVersion(
    docId: string,
    versionId: string,
    expectedRevision: number
  ): Promise<{ document: ArchitectureDocument; version: VersionSummary }> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/versions/${encodeURIComponent(versionId)}/restore`,
      {
        method: "POST",
        headers: this.headers(),
        body: JSON.stringify({
          expected_document_revision: expectedRevision,
          approved: true
        })
      }
    );
    return this.parseOrThrow(res);
  }

  private normalizeProposal(raw: AiProposalDto): AiProposalDto {
    const previewLayout = raw.preview_layout ?? raw.layout_preview ?? null;
    const diff = raw.diff
      ? {
          ...raw.diff,
          summary: raw.diff.summary ?? raw.diff.patch_summary
        }
      : raw.diff;
    return {
      ...raw,
      ...(previewLayout !== null ? { preview_layout: previewLayout } : {}),
      ...(diff !== undefined ? { diff } : {})
    };
  }

  private mergeByokStatus(body: {
    providers: ByokStatusMap;
    openai_compatible_base_url?: string | null;
  }): ByokStatusMap {
    const baseUrl =
      body.openai_compatible_base_url !== undefined
        ? body.openai_compatible_base_url
        : body.providers.openai_compatible_base_url;
    return baseUrl !== undefined
      ? { ...body.providers, openai_compatible_base_url: baseUrl }
      : body.providers;
  }

  async proposeAiEdit(
    docId: string,
    prompt: string,
    provider = "mock",
    model?: string,
    opts?: {
      requestId?: string;
      selection?: AiSelectionPayload;
      image?: AiImageAttachment | null;
      model_profile_id?: string;
    }
  ): Promise<AiProposalDto> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/ai/propose`,
      {
        method: "POST",
        headers: this.headers(),
        body: JSON.stringify({
          prompt,
          provider,
          model: model && model.trim() ? model.trim() : undefined,
          ...(opts?.model_profile_id && opts.model_profile_id.trim()
            ? { model_profile_id: opts.model_profile_id.trim() }
            : {}),
          ...(opts?.requestId && opts.requestId.trim()
            ? { request_id: opts.requestId.trim() }
            : {}),
          ...(opts?.selection
            ? {
                selection: {
                  selected_nodes: opts.selection.selected_nodes ?? [],
                  selected_containers: opts.selection.selected_containers ?? []
                }
              }
            : {}),
          ...(opts?.image ? { image: opts.image } : {})
        })
      }
    );
    return this.normalizeProposal(await this.parseOrThrow<AiProposalDto>(res));
  }

  async generateAiArchitecture(
    prompt: string,
    options?: {
      provider?: string;
      model?: string;
      model_profile_id?: string;
      documentId?: string;
      documentTitle?: string;
      requestId?: string;
      image?: AiImageAttachment | null;
    }
  ): Promise<AiProposalDto> {
    const res = await fetch(`${this.baseUrl}/api/v1/documents/generate`, {
      method: "POST",
      headers: this.headers(),
      body: JSON.stringify({
        prompt,
        provider: options?.provider ?? "mock",
        model: options?.model && options.model.trim() ? options.model.trim() : undefined,
        ...(options?.model_profile_id && options.model_profile_id.trim()
          ? { model_profile_id: options.model_profile_id.trim() }
          : {}),
        document_id: options?.documentId,
        document_title: options?.documentTitle,
        ...(options?.requestId && options.requestId.trim()
          ? { request_id: options.requestId.trim() }
          : {}),
        ...(options?.image ? { image: options.image } : {})
      })
    });
    return this.normalizeProposal(await this.parseOrThrow<AiProposalDto>(res));
  }

  async commitAiProposal(
    docId: string,
    proposal: AiProposalDto
  ): Promise<{ document: ArchitectureDocument; version: VersionSummary }> {
    const targetDocId = proposal.document_id ?? proposal.provenance.document_id ?? docId;
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(targetDocId)}/ai/commit`,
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
    return this.parseOrThrow(res);
  }

  async exportArtifact(
    docId: string,
    format: ExportFormat,
    options?: { theme?: ThemePreset; scale?: number; strictAws?: boolean }
  ): Promise<ExportArtifactResponse> {
    const backendTheme = options?.theme === "light" ? "aws_official" : "dark";
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/export`,
      {
        method: "POST",
        headers: this.headers(),
        body: JSON.stringify({
          format,
          theme: backendTheme,
          scale: options?.scale ?? 1.0,
          strict_aws: options?.strictAws ?? false
        })
      }
    );
    return this.parseOrThrow<ExportArtifactResponse>(res);
  }

  async getTerraformBundle(docId: string): Promise<TerraformBundle> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/workbench/terraform`,
      { headers: this.headers() }
    );
    const body = await this.parseOrThrow<{ bundle: TerraformBundle }>(res);
    return body.bundle;
  }

  async getPricingReport(docId: string): Promise<PricingReport> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/workbench/pricing`,
      { headers: this.headers() }
    );
    const body = await this.parseOrThrow<{ pricing: PricingReport }>(res);
    return body.pricing;
  }

  async runSimulation(
    docId: string,
    config: { seed?: number; initial_requests?: number; max_events?: number }
  ): Promise<SimulationRun> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/workbench/simulate`,
      {
        method: "POST",
        headers: this.headers(),
        body: JSON.stringify(config)
      }
    );
    const body = await this.parseOrThrow<{ simulation: SimulationRun }>(res);
    return body.simulation;
  }

  async runDiscoveryPreview(options: {
    target?: "mock" | "ministack";
    region?: string;
    documentId?: string;
    mergeIntoDocumentId?: string;
  }): Promise<DiscoveryPreviewResponse> {
    const res = await fetch(`${this.baseUrl}/api/v1/discovery/preview`, {
      method: "POST",
      headers: this.headers(),
      body: JSON.stringify({
        target: options.target ?? "mock",
        region: options.region ?? "us-east-1",
        document_id: options.documentId,
        merge_into_document_id: options.mergeIntoDocumentId
      })
    });
    return this.parseOrThrow<DiscoveryPreviewResponse>(res);
  }

  async searchCatalog(q: string, limit = 30): Promise<CatalogSearchResponse> {
    const params = new URLSearchParams({ q, limit: String(limit) });
    const res = await fetch(`${this.baseUrl}/api/v1/catalog/search?${params.toString()}`, {
      headers: this.headers()
    });
    return this.parseOrThrow<CatalogSearchResponse>(res);
  }

  async getByokStatus(): Promise<ByokStatusMap> {
    const res = await fetch(`${this.baseUrl}/api/v1/session/byok`, {
      headers: this.headers()
    });
    const body = await this.parseOrThrow<{
      providers: ByokStatusMap;
      openai_compatible_base_url?: string | null;
    }>(res);
    return this.mergeByokStatus(body);
  }

  async setByokKey(
    provider: ByokProvider,
    apiKey: string | null,
    baseUrl?: string | null
  ): Promise<ByokStatusMap> {
    const res = await fetch(`${this.baseUrl}/api/v1/session/byok`, {
      method: "POST",
      headers: this.headers(),
      body: JSON.stringify({
        provider,
        api_key: apiKey,
        ...(baseUrl !== undefined ? { base_url: baseUrl } : {})
      })
    });
    const body = await this.parseOrThrow<{
      providers: ByokStatusMap;
      openai_compatible_base_url?: string | null;
    }>(res);
    return this.mergeByokStatus(body);
  }

  async testByokProvider(provider: string, model?: string): Promise<ByokTestResult> {
    const res = await fetch(`${this.baseUrl}/api/v1/session/byok/test`, {
      method: "POST",
      headers: this.headers(),
      body: JSON.stringify({
        provider,
        ...(model && model.trim() ? { model: model.trim() } : {})
      })
    });
    return this.parseOrThrow<ByokTestResult>(res);
  }

  async listSessionModels(): Promise<SessionModelProfile[]> {
    const res = await fetch(`${this.baseUrl}/api/v1/session/models`, {
      headers: this.headers()
    });
    const body = await this.parseOrThrow<{ models: SessionModelProfile[] }>(res);
    return body.models ?? [];
  }

  async saveSessionModel(
    input: SaveSessionModelInput
  ): Promise<{ model: SessionModelProfile; models: SessionModelProfile[] }> {
    const res = await fetch(`${this.baseUrl}/api/v1/session/models`, {
      method: "POST",
      headers: this.headers(),
      body: JSON.stringify({
        ...(input.id ? { id: input.id } : {}),
        provider_preset: input.provider_preset,
        protocol: input.protocol as ModelProtocol,
        model_id: input.model_id,
        ...(input.api_key !== undefined ? { api_key: input.api_key } : {}),
        ...(input.base_url !== undefined ? { base_url: input.base_url } : {})
      })
    });
    return this.parseOrThrow<{ model: SessionModelProfile; models: SessionModelProfile[] }>(res);
  }

  async deleteSessionModel(
    id: string
  ): Promise<{ deleted_id: string; models: SessionModelProfile[] }> {
    const res = await fetch(`${this.baseUrl}/api/v1/session/models/${encodeURIComponent(id)}`, {
      method: "DELETE",
      headers: this.headers()
    });
    return this.parseOrThrow<{ deleted_id: string; models: SessionModelProfile[] }>(res);
  }

  async testSessionModel(input: TestSessionModelInput): Promise<ByokTestResult> {
    const res = await fetch(`${this.baseUrl}/api/v1/session/models/test`, {
      method: "POST",
      headers: this.headers(),
      body: JSON.stringify({
        ...(input.profile_id ? { profile_id: input.profile_id } : {}),
        protocol: input.protocol,
        ...(input.model_id && input.model_id.trim() ? { model_id: input.model_id.trim() } : {}),
        ...(input.api_key !== undefined ? { api_key: input.api_key } : {}),
        ...(input.base_url !== undefined ? { base_url: input.base_url } : {})
      })
    });
    return this.parseOrThrow<ByokTestResult>(res);
  }

  /**
   * Fetches an authenticated SVG icon via `X-P2A-Token` header and caches its data URI in RAM.
   */
  async fetchIconDataUrl(assetPath: string): Promise<string | null> {
    const cleaned = assetPath.replace(/^\/+/, "");
    if (!cleaned) return null;
    const cached = this.iconCache.get(cleaned);
    if (cached) return cached;

    try {
      const encoded = cleaned
        .split("/")
        .map((seg) => encodeURIComponent(seg))
        .join("/");
      const res = await fetch(`${this.baseUrl}/api/v1/catalog/icons/${encoded}`, {
        headers: this.headers(false)
      });
      if (!res.ok) return null;
      const svgText = await res.text();
      if (!svgText.includes("<svg")) return null;
      const dataUrl = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svgText)}`;
      this.iconCache.set(cleaned, dataUrl);
      return dataUrl;
    } catch {
      return null;
    }
  }

  clearIconCache(): void {
    this.iconCache.clear();
  }

  async syncCatalog(): Promise<CatalogSyncResponse> {
    const res = await fetch(`${this.baseUrl}/api/v1/catalog/sync`, {
      method: "POST",
      headers: this.headers()
    });
    this.iconCache.clear();
    return this.parseOrThrow<CatalogSyncResponse>(res);
  }

  async getReview(
    docId: string,
    options?: { budget?: number; strict?: boolean }
  ): Promise<{ document_id: string; document_revision: number; bundle: ArchitectureReviewBundle }> {
    const qs = new URLSearchParams();
    if (options?.budget !== undefined && Number.isFinite(options.budget) && options.budget > 0) {
      qs.set("budget", String(options.budget));
    }
    if (options?.strict) {
      qs.set("strict", "true");
    }
    const suffix = qs.toString() ? `?${qs.toString()}` : "";
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/review${suffix}`,
      { headers: this.headers() }
    );
    return this.parseOrThrow(res);
  }

  async validateIac(
    docId: string,
    files?: Record<string, string>
  ): Promise<{ document_id: string; files_validated: number; report: HclValidationReport }> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/iac/validate`,
      {
        method: "POST",
        headers: this.headers(),
        body: JSON.stringify(files ? { files } : {})
      }
    );
    return this.parseOrThrow(res);
  }

  async compareDrift(
    docId: string,
    req: { source_kind: string; source_id?: string; content: string; policy?: string }
  ): Promise<{
    document_id: string;
    document_revision: number;
    requires_approval: boolean;
    comparison: SourceComparisonBundle;
  }> {
    const res = await fetch(
      `${this.baseUrl}/api/v1/documents/${encodeURIComponent(docId)}/drift/compare`,
      {
        method: "POST",
        headers: this.headers(),
        body: JSON.stringify(req)
      }
    );
    return this.parseOrThrow(res);
  }

  /**
   * Subscribes to `/api/v1/events` using `fetch` streaming with `X-P2A-Token` header
   * (never puts session tokens in query strings). Returns a cleanup unsubscribe function.
   */
  subscribeEvents(
    onEvent: (envelope: SseEnvelope) => void,
    options?: {
      onAiProgress?: (event: AiProgressEvent) => void;
    }
  ): () => void {
    const controller = new AbortController();
    let active = true;

    const run = async () => {
      try {
        const res = await fetch(`${this.baseUrl}/api/v1/events`, {
          headers: {
            ...this.headers(false),
            Accept: "text/event-stream"
          },
          signal: controller.signal
        });
        if (!res.ok || !res.body) return;

        const reader = res.body.getReader();
        const decoder = new TextDecoder();
        let buffer = "";

        while (active) {
          const { value, done } = await reader.read();
          if (done) break;
          buffer += decoder.decode(value, { stream: true });
          const frames = buffer.split(/\r?\n\r?\n/);
          buffer = frames.pop() ?? "";
          for (const frame of frames) {
            const lines = frame.split(/\r?\n/);
            let sseEvent = "";
            const dataLines: string[] = [];
            for (const line of lines) {
              if (line.startsWith("event:")) {
                sseEvent = line.slice(6).trim();
              } else if (line.startsWith("data:")) {
                dataLines.push(line.slice(5).trim());
              }
            }
            if (dataLines.length === 0) continue;
            try {
              const parsed = JSON.parse(dataLines.join("\n")) as Record<string, unknown>;
              const envelope: SseEnvelope =
                typeof parsed.event === "string" &&
                parsed.data &&
                typeof parsed.data === "object"
                  ? (parsed as unknown as SseEnvelope)
                  : {
                      schema_version: 1,
                      event: sseEvent || "message",
                      data: parsed
                    };
              onEvent(envelope);
              if (envelope.event === "ai_progress" && options?.onAiProgress) {
                options.onAiProgress(envelope.data as unknown as AiProgressEvent);
              }
            } catch {
              // Ignore heartbeat/keep-alive frames.
            }
          }
        }
      } catch {
        // Closed or aborted cleanly.
      }
    };

    void run();
    return () => {
      active = false;
      controller.abort();
    };
  }
}

/** Triggers a real browser file download from an `ExportArtifactResponse`. */
export function triggerArtifactDownload(docId: string, artifact: ExportArtifactResponse): void {
  const extMap: Record<string, string> = {
    svg: "svg",
    png: "png",
    drawio: "drawio",
    mermaid: "mmd"
  };
  const ext = extMap[artifact.format.toLowerCase()] ?? "txt";
  const fileName = `${docId}.${ext}`;

  let blob: Blob;
  if (artifact.content.encoding === "base64") {
    const binary = atob(artifact.content.data);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) {
      bytes[i] = binary.charCodeAt(i);
    }
    blob = new Blob([bytes], { type: artifact.mime_type });
  } else {
    blob = new Blob([artifact.content.data], { type: artifact.mime_type });
  }

  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = fileName;
  document.body.appendChild(a);
  a.click();
  a.remove();
  URL.revokeObjectURL(url);
}
