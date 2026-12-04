import {
  AnalysisResponse,
  CreateAccountRequest,
  CreateAccountResponse,
  HealthResponse,
  ListAccountsResponse,
  ReplayVerifyResponse,
  StateHashResponse,
  TransferReceipt,
  TransferRequest,
} from "./types";

export interface ApiError {
  ok: false;
  status: number | null;
  statusText: string;
  body: string;
  message: string;
}

export interface ApiOk<T> {
  ok: true;
  status: number;
  statusText: string;
  data: T;
}

export type Result<T> = ApiOk<T> | ApiError;

const TIMEOUT_MS = 5000;

function ok<T>(status: number, statusText: string, data: T): ApiOk<T> {
  return { ok: true, status, statusText, data };
}

function error(
  status: number | null,
  statusText: string,
  body: string,
  message: string,
): ApiError {
  return { ok: false, status, statusText, body, message };
}

async function fetchJson<T>(
  url: string,
  init: RequestInit,
): Promise<Result<T>> {
  const controller = new AbortController();
  const timeoutId = setTimeout(() => controller.abort(), TIMEOUT_MS);

  let response: Response;
  let bodyText = "";
  try {
    response = await fetch(url, {
      ...init,
      signal: controller.signal,
      headers: {
        "Content-Type": "application/json",
        ...(init.headers || {}),
      },
    });
    bodyText = await response.text();
  } catch (err) {
    clearTimeout(timeoutId);
    if (err instanceof DOMException && err.name === "AbortError") {
      return error(null, "Gateway Timeout", "", "Request timed out after 5s");
    }
    return error(
      null,
      "Network Error",
      "",
      err instanceof Error ? err.message : String(err),
    );
  }
  clearTimeout(timeoutId);

  if (!response.ok) {
    return error(response.status, response.statusText, bodyText, bodyText);
  }

  let data: T;
  try {
    data = (await response.json()) as T;
  } catch (err) {
    return error(
      response.status,
      response.statusText,
      bodyText,
      err instanceof Error ? err.message : String(err),
    );
  }
  return ok(response.status, response.statusText, data);
}

export async function getHealth(baseUrl: string): Promise<Result<HealthResponse>> {
  return fetchJson<HealthResponse>(`${baseUrl}/health`, { method: "GET" });
}

export async function createAccount(
  baseUrl: string,
  body: CreateAccountRequest,
): Promise<Result<CreateAccountResponse>> {
  return fetchJson<CreateAccountResponse>(`${baseUrl}/v1/accounts`, {
    method: "POST",
    body: JSON.stringify(body),
  });
}

export async function listAccounts(
  baseUrl: string,
): Promise<Result<ListAccountsResponse>> {
  return fetchJson<ListAccountsResponse>(`${baseUrl}/v1/accounts`, {
    method: "GET",
  });
}

export async function createTransfer(
  baseUrl: string,
  body: TransferRequest,
): Promise<Result<TransferReceipt>> {
  return fetchJson<TransferReceipt>(`${baseUrl}/v1/transfers`, {
    method: "POST",
    body: JSON.stringify(body),
  });
}

export async function getStateHash(
  baseUrl: string,
): Promise<Result<StateHashResponse>> {
  return fetchJson<StateHashResponse>(`${baseUrl}/v1/ledger/state-hash`, {
    method: "GET",
  });
}

export async function replayVerify(
  baseUrl: string,
): Promise<Result<ReplayVerifyResponse>> {
  return fetchJson<ReplayVerifyResponse>(`${baseUrl}/v1/ledger/replay-verify`, {
    method: "POST",
  });
}

export async function forensicsHealth(
  baseUrl: string,
): Promise<Result<{ status: string; detector: string; seed: number }>> {
  return fetchJson<{ status: string; detector: string; seed: number }>(
    `${baseUrl}/health`,
    { method: "GET" },
  );
}

export async function analyzeSample(
  baseUrl: string,
  nTransfers?: number,
): Promise<Result<AnalysisResponse>> {
  const url = new URL(`${baseUrl}/analyze/sample`);
  if (nTransfers !== undefined) {
    url.searchParams.set("n_transfers", String(nTransfers));
  }
  return fetchJson<AnalysisResponse>(url.toString(), { method: "POST" });
}

export async function analyzeBatch(
  baseUrl: string,
  transfers: unknown[],
): Promise<Result<AnalysisResponse>> {
  return fetchJson<AnalysisResponse>(`${baseUrl}/analyze/batch`, {
    method: "POST",
    body: JSON.stringify({ transfers }),
  });
}
