import type { DashboardSnapshot } from "./types";

async function postJson<T = { ok: boolean; error?: string; message?: string }>(
  url: string,
  payload?: unknown,
): Promise<T> {
  const res = await fetch(url, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    cache: "no-store",
    body: payload === undefined ? "{}" : JSON.stringify(payload),
  });
  const data = await res.json();
  if (!res.ok) {
    throw new Error(data?.error || res.statusText || `HTTP ${res.status}`);
  }
  return data as T;
}

export async function fetchStatus(force = false): Promise<DashboardSnapshot> {
  const res = await fetch(force ? "/api/refresh" : "/api/status", {
    method: force ? "POST" : "GET",
    cache: "no-store",
  });
  return (await res.json()) as DashboardSnapshot;
}

export async function releaseVm(name: string): Promise<{ ok: boolean; message?: string }> {
  return postJson("/api/release", { name });
}

export async function refreshProxyQuotas(): Promise<DashboardSnapshot> {
  return postJson<DashboardSnapshot>("/api/proxy/refresh-quotas");
}

export async function toggleProxyCredential(
  name: string,
  disabled: boolean,
): Promise<{ ok: boolean }> {
  return postJson("/api/proxy/credentials/toggle", { name, disabled });
}

export async function refreshProxyCredential(name?: string): Promise<{ ok: boolean }> {
  return postJson("/api/proxy/credentials/refresh", { name: name ?? null });
}

export async function resetProxyCooldown(name: string): Promise<{ ok: boolean }> {
  return postJson("/api/proxy/credentials/reset-cooldown", { name });
}

export async function controlProxyTunnel(
  action: "start" | "stop" | "restart",
): Promise<{ ok: boolean }> {
  return postJson("/api/proxy/tunnel", { action });
}

export async function controlProxyCt(
  action: "start" | "stop" | "restart",
): Promise<{ ok: boolean }> {
  return postJson("/api/proxy/ct", { action });
}
