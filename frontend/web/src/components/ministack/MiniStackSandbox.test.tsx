import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { LocalCanvasApiPort } from "../../api/client";
import type {
  CanvasMinistackNodeBadge
} from "../canvas/canvasContext";
import type {
  MiniStackDeployReport,
  MiniStackHybridResponse,
  MiniStackPlanReport,
  SandboxConsoleResponse
} from "../../api/types";
import { MiniStackConsoleModal } from "./MiniStackConsoleModal";
import { MiniStackSandboxDrawer } from "./MiniStackSandboxDrawer";
import type { MiniStackConsoleTarget } from "./consoleSchemas";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const MOCK_PLAN: MiniStackPlanReport = {
  page_id: "page_main",
  supported: [
    {
      node_id: "bucket_1",
      label: "Data Bucket",
      service_kind: "s3",
      resource_name: "p2a-demo-bucket-1",
      config: {}
    },
    {
      node_id: "queue_1",
      label: "Events Queue",
      service_kind: "sqs",
      resource_name: "p2a-demo-queue-1",
      config: {}
    },
    {
      node_id: "fn_1",
      label: "Worker Lambda",
      service_kind: "lambda",
      resource_name: "p2a-demo-fn-1",
      config: {}
    },
    {
      node_id: "cw_1",
      label: "CloudWatch Logs",
      service_kind: "cloud_watch_logs",
      resource_name: "p2a-demo-cw-1",
      config: {}
    }
  ],
  unsupported: [
    {
      node_id: "alb_1",
      label: "Application LB",
      service_kind: null,
      resource_name: "alb-1",
      status: "unsupported",
      message: "Not supported in local MiniStack emulation",
      duration_ms: 0
    }
  ]
};

const MOCK_DEPLOY: MiniStackDeployReport = {
  page_id: "page_main",
  endpoint: "http://127.0.0.1:4566",
  region: "us-east-1",
  deployed_count: 4,
  failed_count: 0,
  unsupported_count: 1,
  outcomes: [
    {
      node_id: "bucket_1",
      label: "Data Bucket",
      service_kind: "s3",
      resource_name: "p2a-demo-bucket-1",
      status: "deployed",
      message: "Created bucket",
      duration_ms: 12
    },
    {
      node_id: "queue_1",
      label: "Events Queue",
      service_kind: "sqs",
      resource_name: "p2a-demo-queue-1",
      status: "deployed",
      message: "Created queue",
      duration_ms: 8
    }
  ]
};

const MOCK_TEARDOWN: MiniStackDeployReport = {
  page_id: "page_main",
  endpoint: "http://127.0.0.1:4566",
  region: "us-east-1",
  deployed_count: 0,
  failed_count: 0,
  unsupported_count: 1,
  outcomes: [
    {
      node_id: "bucket_1",
      label: "Data Bucket",
      service_kind: "s3",
      resource_name: "p2a-demo-bucket-1",
      status: "deleted",
      message: "Deleted bucket",
      duration_ms: 9
    }
  ]
};

const MOCK_HYBRID: MiniStackHybridResponse = {
  api_version: "1",
  probes: [
    {
      node_id: "bucket_1",
      service_kind: "s3",
      resource_name: "p2a-demo-bucket-1",
      reachable: true,
      latency_ms: 4.5,
      status_code: 200
    }
  ],
  simulation: {
    run_id: "sim_hybrid_1",
    document_id: "doc_1",
    document_revision: 1,
    mode: "hybrid",
    status: "completed",
    started_at: "2026-12-23T00:00:00Z",
    metrics: {
      p50_latency_ms: 18.2,
      p95_latency_ms: 42.7,
      completed_requests: 250,
      errors: 1
    }
  }
};

function makeMockApi(overrides: Partial<LocalCanvasApiPort> = {}): LocalCanvasApiPort {
  return {
    testMinistackConnection: vi.fn().mockResolvedValue({
      api_version: "1",
      reachable: true,
      endpoint: "http://127.0.0.1:4566",
      status_code: 200,
      latency_ms: 3,
      message: "MiniStack reachable"
    }),
    planMinistackSandbox: vi.fn().mockResolvedValue(MOCK_PLAN),
    deployMinistackSandbox: vi.fn().mockResolvedValue(MOCK_DEPLOY),
    teardownMinistackSandbox: vi.fn().mockResolvedValue(MOCK_TEARDOWN),
    simulateMinistackHybrid: vi.fn().mockResolvedValue(MOCK_HYBRID),
    runMinistackConsole: vi.fn().mockResolvedValue({
      ok: true,
      status_code: 200,
      latency_ms: 5,
      data: { bucket: "p2a-demo-bucket-1", objects: ["sample.txt"] },
      message: "Listed objects"
    } satisfies SandboxConsoleResponse),
    ...overrides
  } as unknown as LocalCanvasApiPort;
}

describe("MiniStackSandboxDrawer", () => {
  it("loads plan, tests connection, deploys, tears down, and runs hybrid simulation", async () => {
    const api = makeMockApi();
    const onBadgesChange = vi.fn<(b: ReadonlyMap<string, CanvasMinistackNodeBadge> | null) => void>();
    const onOpenConsole = vi.fn();

    render(
      <MiniStackSandboxDrawer
        docId="doc_1"
        activePageId="page_main"
        endpoint="http://127.0.0.1:4566"
        region="us-east-1"
        api={api}
        onConfigChange={vi.fn()}
        onBadgesChange={onBadgesChange}
        onOpenConsole={onOpenConsole}
        onClose={vi.fn()}
      />
    );

    await waitFor(() => {
      expect(screen.getByTestId("ministack-resource-bucket_1")).toBeTruthy();
    });
    expect(screen.getByText(/Supported Resources \(4\)/)).toBeTruthy();
    expect(screen.getByText(/Unsupported Nodes \(1\)/)).toBeTruthy();

    fireEvent.click(screen.getByTestId("ministack-test-conn"));
    await waitFor(() => {
      expect(screen.getByTestId("ministack-conn-status").textContent).toContain("Reachable");
    });

    fireEvent.click(screen.getByTestId("ministack-deploy-all"));
    await waitFor(() => {
      expect(screen.getByTestId("ministack-status-bucket_1").textContent).toBe("deployed");
    });
    expect(api.deployMinistackSandbox).toHaveBeenCalledWith("doc_1", {
      page_id: "page_main",
      endpoint: "http://127.0.0.1:4566",
      region: "us-east-1"
    });
    expect(onBadgesChange).toHaveBeenCalled();
    const badges = onBadgesChange.mock.calls[0]?.[0];
    expect(badges?.get("bucket_1")?.status).toBe("deployed");
    expect(badges?.get("bucket_1")?.serviceKind).toBe("s3");

    fireEvent.click(screen.getByTestId("ministack-teardown-all"));
    await waitFor(() => {
      expect(screen.getByTestId("ministack-status-bucket_1").textContent).toBe("deleted");
    });
    expect(api.teardownMinistackSandbox).toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("ministack-hybrid-sim"));
    await waitFor(() => {
      expect(screen.getByTestId("ministack-hybrid-result")).toBeTruthy();
    });
    expect(screen.getByTestId("ministack-probe-bucket_1").textContent).toContain("4.5 ms");

    fireEvent.click(screen.getByTestId("ministack-open-console-bucket_1"));
    expect(onOpenConsole).toHaveBeenCalledWith({
      nodeId: "bucket_1",
      label: "Data Bucket",
      serviceKind: "s3",
      resourceName: "p2a-demo-bucket-1"
    });
  });
});

describe("MiniStackConsoleModal", () => {
  it("runs S3 put_object and invokes Lambda with JSON payload", async () => {
    const runMinistackConsole = vi
      .fn()
      .mockResolvedValueOnce({
        ok: true,
        status_code: 200,
        latency_ms: 6,
        data: { bucket: "p2a-demo-bucket-1", key: "hello.txt", bytes: 3 },
        message: "Uploaded object"
      })
      .mockResolvedValueOnce({
        ok: true,
        status_code: 200,
        latency_ms: 11,
        data: { function: "p2a-demo-fn-1", response: '{"ok":true}' },
        message: "Invoked function"
      });
    const api = makeMockApi({ runMinistackConsole } as unknown as Partial<LocalCanvasApiPort>);

    const s3Target: MiniStackConsoleTarget = {
      nodeId: "bucket_1",
      label: "Data Bucket",
      serviceKind: "s3",
      resourceName: "p2a-demo-bucket-1"
    };
    const { rerender } = render(
      <MiniStackConsoleModal
        target={s3Target}
        endpoint="http://127.0.0.1:4566"
        region="us-east-1"
        api={api}
        onClose={vi.fn()}
      />
    );

    fireEvent.click(screen.getByTestId("ministack-action-put_object"));
    fireEvent.change(screen.getByTestId("ministack-field-key"), { target: { value: "hello.txt" } });
    fireEvent.change(screen.getByTestId("ministack-field-content"), { target: { value: "abc" } });
    fireEvent.click(screen.getByTestId("ministack-console-run"));

    await waitFor(() => {
      expect(screen.getByTestId("ministack-console-output").textContent).toContain("hello.txt");
    });
    expect(runMinistackConsole).toHaveBeenCalledWith({
      endpoint: "http://127.0.0.1:4566",
      region: "us-east-1",
      service_kind: "s3",
      resource_name: "p2a-demo-bucket-1",
      action: "put_object",
      payload: { key: "hello.txt", content: "abc" }
    });

    const lambdaTarget: MiniStackConsoleTarget = {
      nodeId: "fn_1",
      label: "Worker Lambda",
      serviceKind: "lambda",
      resourceName: "p2a-demo-fn-1"
    };
    rerender(
      <MiniStackConsoleModal
        target={lambdaTarget}
        endpoint="http://127.0.0.1:4566"
        region="us-east-1"
        api={api}
        onClose={vi.fn()}
      />
    );

    await waitFor(() => {
      expect(screen.getByTestId("ministack-action-invoke")).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId("ministack-action-invoke"));
    fireEvent.click(screen.getByTestId("ministack-console-run"));

    await waitFor(() => {
      expect(screen.getByTestId("ministack-console-output").textContent).toContain("p2a-demo-fn-1");
    });
    expect(runMinistackConsole).toHaveBeenLastCalledWith(
      expect.objectContaining({
        service_kind: "lambda",
        resource_name: "p2a-demo-fn-1",
        action: "invoke",
        payload: { event: { source: "p2a-console", ping: true } }
      })
    );
  });

  it("supports CloudWatch Logs live polling and cleans up on toggle off", async () => {
    vi.useFakeTimers();
    const runMinistackConsole = vi.fn().mockResolvedValue({
      ok: true,
      status_code: 200,
      latency_ms: 4,
      data: { events: [{ message: "log line" }] },
      message: "Fetched log events"
    });
    const api = makeMockApi({ runMinistackConsole } as unknown as Partial<LocalCanvasApiPort>);

    const cwTarget: MiniStackConsoleTarget = {
      nodeId: "cw_1",
      label: "CloudWatch Logs",
      serviceKind: "cloud_watch_logs",
      resourceName: "p2a-demo-cw-1"
    };
    render(
      <MiniStackConsoleModal
        target={cwTarget}
        endpoint="http://127.0.0.1:4566"
        region="us-east-1"
        api={api}
        onClose={vi.fn()}
      />
    );

    fireEvent.click(screen.getByTestId("ministack-action-get_events"));
    fireEvent.click(screen.getByTestId("ministack-logs-live-poll"));

    await act(async () => {
      await Promise.resolve();
    });
    expect(runMinistackConsole).toHaveBeenCalledTimes(1);
    expect(runMinistackConsole).toHaveBeenCalledWith(
      expect.objectContaining({
        service_kind: "cloud_watch_logs",
        action: "get_events"
      })
    );

    await act(async () => {
      vi.advanceTimersByTime(2000);
      await Promise.resolve();
    });
    expect(runMinistackConsole).toHaveBeenCalledTimes(2);

    fireEvent.click(screen.getByTestId("ministack-logs-live-poll"));
    await act(async () => {
      vi.advanceTimersByTime(6000);
      await Promise.resolve();
    });
    expect(runMinistackConsole).toHaveBeenCalledTimes(2);
  });
});
