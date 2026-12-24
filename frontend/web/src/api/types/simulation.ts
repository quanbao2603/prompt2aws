export type SimulationRoutingMode = "fan_out" | "single_path";

export interface SimulationNodeOverride {
  enabled?: boolean;
  latency_ms?: number;
  failure_rate_pct?: number;
  concurrency_limit?: number;
  cache_hit_rate_pct?: number;
  queue_max_depth?: number;
  cold_start_enabled?: boolean;
  requests_per_second?: number;
}

export interface SimulationRequestConfig {
  page_id?: string;
  seed?: number;
  initial_requests?: number;
  max_events?: number;
  target_rps?: number;
  burst_multiplier?: number;
  include_control_flow?: boolean;
  routing_mode?: SimulationRoutingMode;
  node_overrides?: Record<string, SimulationNodeOverride>;
}

export interface SimulationNodeStat {
  node_id: string;
  visits: number;
  errors: number;
  throttles: number;
  queue_drops: number;
  cache_hits: number;
  max_queue_depth: number;
  avg_queue_wait_ms: number;
  p50_latency_ms: number;
  p95_latency_ms: number;
  bottleneck_score: number;
  is_bottleneck: boolean;
  bottleneck_reason?: string | null;
}

export interface SimulationRun {
  run_id: string;
  document_id: string;
  document_revision: number;
  mode: string;
  status: string;
  started_at: string;
  finished_at?: string | null;
  metrics: {
    engine_version?: string;
    seed?: number;
    initial_requests?: number;
    routing_mode?: SimulationRoutingMode;
    events_processed?: number;
    completed_requests?: number;
    unique_requests_completed?: number;
    unique_requests_failed?: number;
    branch_completions?: number;
    fan_out_factor?: number;
    errors?: number;
    throttles?: number;
    queue_drops?: number;
    control_edges_skipped?: number;
    effective_rps?: number;
    burst_multiplier?: number;
    cache_hits?: number;
    cycle_drops?: number;
    limit_hit?: boolean;
    p50_latency_ms?: number;
    p95_latency_ms?: number;
    p99_latency_ms?: number;
    bottleneck_node_ids?: string[];
    node_stats?: SimulationNodeStat[];
    resolved_node_profiles?: Record<string, SimulationNodeOverride>;
    [key: string]: unknown;
  };
  traces: Array<{
    request_id?: number;
    node_id?: string;
    hop?: number;
    outcome?: string;
    latency_ms?: number;
  }>;
  errors: string[];
}
