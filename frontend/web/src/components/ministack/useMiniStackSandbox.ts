/**
 * State and action controller for `MiniStackSandboxDrawer` (plan, connection test,
 * idempotent deploy/teardown, hybrid loopback probe, and canvas badge projection).
 */

import { useCallback, useEffect, useMemo, useState } from "react";

import type { CanvasMinistackNodeBadge } from "../canvas/canvasContext";
import type {
  MinistackHealthResult,
  MiniStackDeployReport,
  MiniStackHybridResponse,
  MiniStackPlanReport,
  SandboxResourceOutcome
} from "../../api/types";
import type { WorkbenchApiPort } from "../../api/services/workbenchApi";

export type MiniStackSandboxApi = Pick<
  WorkbenchApiPort,
  | "testMinistackConnection"
  | "planMinistackSandbox"
  | "deployMinistackSandbox"
  | "teardownMinistackSandbox"
  | "simulateMinistackHybrid"
>;

function outcomesToBadges(
  outcomes: readonly SandboxResourceOutcome[]
): Map<string, CanvasMinistackNodeBadge> {
  const map = new Map<string, CanvasMinistackNodeBadge>();
  for (const o of outcomes) {
    if (!o.service_kind) continue;
    if (o.status === "deployed" || o.status === "already_exists" || o.status === "failed") {
      map.set(o.node_id, {
        status: o.status,
        resourceName: o.resource_name,
        serviceKind: o.service_kind
      });
    }
  }
  return map;
}

export function useMiniStackSandbox(
  docId: string,
  activePageId: string,
  endpoint: string,
  region: string,
  api: MiniStackSandboxApi,
  onConfigChange: (endpoint: string, region: string) => void,
  onBadgesChange: (badges: ReadonlyMap<string, CanvasMinistackNodeBadge> | null) => void
) {
  const [endpointDraft, setEndpointDraft] = useState(endpoint);
  const [regionDraft, setRegionDraft] = useState(region);
  const [plan, setPlan] = useState<MiniStackPlanReport | null>(null);
  const [outcomesByNode, setOutcomesByNode] = useState<Record<string, SandboxResourceOutcome>>({});
  const [deployReport, setDeployReport] = useState<MiniStackDeployReport | null>(null);
  const [hybrid, setHybrid] = useState<MiniStackHybridResponse | null>(null);
  const [health, setHealth] = useState<MinistackHealthResult | null>(null);
  const [busy, setBusy] = useState<"plan" | "deploy" | "teardown" | "hybrid" | "test" | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setEndpointDraft(endpoint);
    setRegionDraft(region);
  }, [endpoint, region]);

  const loadPlan = useCallback(async () => {
    if (!api.planMinistackSandbox) return;
    setBusy("plan");
    setError(null);
    try {
      const res = await api.planMinistackSandbox(docId, {
        page_id: activePageId,
        endpoint: endpointDraft.trim() || undefined,
        region: regionDraft.trim() || undefined
      });
      setPlan(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to plan MiniStack sandbox.");
    } finally {
      setBusy(null);
    }
  }, [activePageId, api, docId, endpointDraft, regionDraft]);

  useEffect(() => {
    void loadPlan();
  }, [docId, activePageId]);

  const applyOutcomes = (outcomes: readonly SandboxResourceOutcome[]) => {
    const nextMap: Record<string, SandboxResourceOutcome> = {};
    for (const o of outcomes) nextMap[o.node_id] = o;
    setOutcomesByNode((prev) => ({ ...prev, ...nextMap }));
    onBadgesChange(outcomesToBadges(outcomes));
  };

  const handleTestConnection = async () => {
    if (!api.testMinistackConnection) return;
    setBusy("test");
    setError(null);
    try {
      const trimmed = endpointDraft.trim() || "http://127.0.0.1:4566";
      onConfigChange(trimmed, regionDraft.trim() || "us-east-1");
      const res = await api.testMinistackConnection(trimmed);
      setHealth(res);
    } catch (err) {
      setHealth(null);
      setError(err instanceof Error ? err.message : "MiniStack connection test failed.");
    } finally {
      setBusy(null);
    }
  };

  const handleDeployAll = async () => {
    if (!api.deployMinistackSandbox) return;
    setBusy("deploy");
    setError(null);
    try {
      const trimmed = endpointDraft.trim() || "http://127.0.0.1:4566";
      const reg = regionDraft.trim() || "us-east-1";
      onConfigChange(trimmed, reg);
      const report = await api.deployMinistackSandbox(docId, {
        page_id: activePageId,
        endpoint: trimmed,
        region: reg
      });
      setDeployReport(report);
      applyOutcomes(report.outcomes);
    } catch (err) {
      setError(err instanceof Error ? err.message : "MiniStack deploy failed.");
    } finally {
      setBusy(null);
    }
  };

  const handleTeardownAll = async () => {
    if (!api.teardownMinistackSandbox) return;
    setBusy("teardown");
    setError(null);
    try {
      const trimmed = endpointDraft.trim() || "http://127.0.0.1:4566";
      const reg = regionDraft.trim() || "us-east-1";
      onConfigChange(trimmed, reg);
      const report = await api.teardownMinistackSandbox(docId, {
        page_id: activePageId,
        endpoint: trimmed,
        region: reg
      });
      setDeployReport(report);
      applyOutcomes(report.outcomes);
    } catch (err) {
      setError(err instanceof Error ? err.message : "MiniStack teardown failed.");
    } finally {
      setBusy(null);
    }
  };

  const handleHybridSimulation = async () => {
    if (!api.simulateMinistackHybrid) return;
    setBusy("hybrid");
    setError(null);
    try {
      const trimmed = endpointDraft.trim() || "http://127.0.0.1:4566";
      const reg = regionDraft.trim() || "us-east-1";
      onConfigChange(trimmed, reg);
      const res = await api.simulateMinistackHybrid(docId, {
        page_id: activePageId,
        endpoint: trimmed,
        region: reg
      });
      setHybrid(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Hybrid simulation failed.");
    } finally {
      setBusy(null);
    }
  };

  const metrics = hybrid?.simulation.metrics;
  const supportedList = plan?.supported ?? [];
  const unsupportedList = plan?.unsupported ?? [];

  const resLabel = useMemo(() => {
    if (!deployReport) return null;
    return `${deployReport.deployed_count} deployed · ${deployReport.failed_count} failed · ${deployReport.unsupported_count} skipped`;
  }, [deployReport]);

  return {
    endpointDraft, setEndpointDraft,
    regionDraft, setRegionDraft,
    outcomesByNode, health, busy, error,
    hybrid, metrics, supportedList, unsupportedList, resLabel,
    loadPlan, handleTestConnection, handleDeployAll, handleTeardownAll, handleHybridSimulation
  };
}
