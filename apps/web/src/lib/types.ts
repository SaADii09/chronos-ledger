export interface HealthResponse {
  status: string;
  db_backend: string;
  cache_backend: string;
  wal_seq: number;
  state_hash: string;
}

export interface Account {
  account_id: string;
  currency: string;
  kind: string;
  balance_minor: number;
  version: number;
}

export interface CreateAccountRequest {
  account_id: string;
  currency: string;
  kind: string;
  balance_minor?: number;
}

export interface CreateAccountResponse {
  account_id: string;
  version: number;
}

export interface TransferRequest {
  idempotency_key: string;
  debit_account_id: string;
  credit_account_id: string;
  amount_minor: number;
  currency: string;
  metadata?: unknown;
}

export interface TransferReceipt {
  transfer_id: string;
  sequence: number;
  idempotent_replay: boolean;
}

export interface ListAccountsResponse {
  accounts: Account[];
  invariant_ok: boolean;
  net_sum_minor: number;
}

export interface StateHashResponse {
  state_hash_sha256: string;
  wal_seq: number;
}

export interface ReplayVerifyResponse {
  shadow_hash_sha256: string;
  live_hash_sha256: string;
  match: boolean;
  wal_seq: number;
}

export interface Alert {
  transfer_id: string;
  risk_score: number;
  severity: "low" | "medium" | "high";
  reasons: string[];
}

export interface Summary {
  total: number;
  flagged: number;
  by_severity: Record<"low" | "medium" | "high", number>;
  by_rule: Record<string, number>;
}

export interface AnalysisResponse {
  summary: Summary;
  alerts: Alert[];
  detector: string;
  seed: number;
}

export interface BenchCell {
  accounts: number;
  batch_config: Record<string, unknown> | null;
  concurrency: number;
  db_backend_label: string;
  errors: number;
  mode: string;
  p50_ms: number;
  p95_ms: number;
  p99_ms: number;
  runs: number;
  tps_mean: number;
  tps_median: number;
  tps_stdev: number;
  transfers: number;
  workload: string;
}

export interface BenchData {
  run_id: string;
  environment: Record<string, unknown>;
  baselines_reference: {
    source: string;
    postgres_oltp_tps_range: string;
    tigerbeetle_local_tps_range: string;
    tigerbeetle_skew_multiplier: string;
  };
  measured: {
    /** Uniform 10,000-account workload cells (one per mode x concurrency x batch config). */
    uniform: BenchCell[];
    /** Zipfian hot-account skew workload cells. */
    zipfian_skew: BenchCell[];
    /** 100,000-transfer cold WAL crash-replay measurements (NOT a cell array). */
    wal_replay: WalReplayResult;
  };
}

export interface WalReplayResult {
  commit_ms_per_run: number[];
  hashes: string[];
  replay_ms_per_run: number[];
  replay_tps: number[];
  runs: number;
  sha256_match: boolean;
  transfers_per_run: number;
}
