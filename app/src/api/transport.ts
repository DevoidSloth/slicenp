import { invoke, isTauri } from "@tauri-apps/api/core";

export type Transport = (method: string, params: unknown) => Promise<unknown>;
export type TransportKind = "app" | "http" | "mock";

let current: Transport | null = null;

const http: Transport = async (method, params) => {
  const r = await fetch("/rpc", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ method, params }),
  });
  const text = await r.text();
  let body: { ok?: unknown; error?: string };
  try {
    body = JSON.parse(text);
  } catch {
    throw new Error(`The slicing engine did not answer (HTTP ${r.status}).`);
  }
  if (body.error !== undefined) throw new Error(body.error);
  return body.ok;
};

/** Picks the desktop bridge, then a local `slicenp serve`, then (development builds only) the mock. */
export async function connect(): Promise<TransportKind> {
  if (isTauri()) {
    current = (method, params) => invoke("rpc", { method, params });
    return "app";
  }
  const wantMock = import.meta.env.DEV && new URLSearchParams(location.search).has("mock");
  if (!wantMock) {
    try {
      await http("progress", {});
      current = http;
      return "http";
    } catch (e) {
      if (!import.meta.env.DEV) throw e;
    }
  }
  if (import.meta.env.DEV) {
    const { mockTransport } = await import("../mock/backend");
    current = mockTransport;
    return "mock";
  }
  throw new Error("No slicing engine is available.");
}

export async function call<T>(method: string, params: unknown = {}): Promise<T> {
  if (!current) throw new Error("The slicing engine is not connected yet.");
  try {
    return (await current(method, params)) as T;
  } catch (e) {
    throw e instanceof Error ? e : new Error(String(e));
  }
}
