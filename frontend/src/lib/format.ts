import type { GuestView, HostInfo, QuotaWindow, T3ThreadInfo } from "./types";

export function fmtGB(mb: number): string {
  return (mb / 1024).toFixed(1) + " GB";
}

export function fmtUptime(sec?: number | null): string {
  if (!sec || sec <= 0) return "—";
  const d = Math.floor(sec / 86400);
  const h = Math.floor((sec % 86400) / 3600);
  const m = Math.floor((sec % 3600) / 60);
  if (d > 0) return `${d}d ${h}h`;
  if (h > 0) return `${h}h ${m}m`;
  return `${m}m`;
}

export function fmtIdle(sec?: number | null): string {
  if (sec == null || sec < 60) return "Active";
  return fmtUptime(sec);
}

export function fmtCountdown(resetUnix?: number | null, nowSec?: number): string {
  if (!resetUnix) return "";
  const now = nowSec ?? Math.floor(Date.now() / 1000);
  const diff = Math.floor(resetUnix - now);
  if (diff <= 0) return "now";
  const d = Math.floor(diff / 86400);
  const h = Math.floor((diff % 86400) / 3600);
  const m = Math.floor((diff % 3600) / 60);
  if (d > 0) return `${d}d ${h}h`;
  if (h > 0) return `${h}h ${m}m`;
  return `${Math.max(1, m)}m`;
}

export function fmtResetClock(resetUnix?: number | null, resetIso?: string | null): string {
  const d = resetUnix
    ? new Date(resetUnix * 1000)
    : resetIso
      ? new Date(resetIso)
      : null;
  if (!d || Number.isNaN(d.getTime())) return "";
  const sameDay = d.toDateString() === new Date().toDateString();
  if (sameDay) {
    return d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  }
  return d.toLocaleString([], {
    weekday: "short",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function fmtAge(unixSec?: number | null, nowSec?: number): string {
  if (!unixSec) return "—";
  const now = nowSec ?? Math.floor(Date.now() / 1000);
  const age = Math.max(0, Math.round(now - unixSec));
  if (age <= 2) return "just now";
  if (age < 60) return `${age}s ago`;
  if (age < 3600) return `${Math.floor(age / 60)}m ago`;
  return `${Math.floor(age / 3600)}h ago`;
}

export function trunc(s: string | null | undefined, n: number): string {
  if (!s) return "";
  return s.length > n ? s.slice(0, n - 1) + "…" : s;
}

export function quotaBarColor(w: QuotaWindow): string {
  if (w.status === "limit_reached" || w.used_pct >= 95) return "var(--red)";
  if (w.status === "critical" || w.used_pct >= 88) return "#f97316";
  if (w.status === "warning" || w.used_pct >= 72) return "var(--amber)";
  return "var(--green)";
}

export interface ProviderMeta {
  title: string;
  short: string;
  accent: string;
  accentBg: string;
}

export function providerMeta(provider: string): ProviderMeta {
  switch (provider.toLowerCase()) {
    case "claude":
    case "anthropic":
      return {
        title: "Claude",
        short: "CLD",
        accent: "#fb923c",
        accentBg: "rgba(251, 146, 60, 0.14)",
      };
    case "codex":
    case "openai":
      return {
        title: "Codex",
        short: "CDX",
        accent: "#34d399",
        accentBg: "rgba(52, 211, 153, 0.14)",
      };
    case "antigravity":
      return {
        title: "Antigravity",
        short: "AGY",
        accent: "#60a5fa",
        accentBg: "rgba(96, 165, 250, 0.15)",
      };
    case "gemini":
    case "gemini-cli":
      return {
        title: "Gemini",
        short: "GEM",
        accent: "#a855f7",
        accentBg: "rgba(168, 85, 247, 0.15)",
      };
    default:
      return {
        title: provider.charAt(0).toUpperCase() + provider.slice(1),
        short: provider.slice(0, 3).toUpperCase(),
        accent: "#94a3b8",
        accentBg: "rgba(148, 163, 184, 0.14)",
      };
  }
}

export function matchesVmSearch(vm: GuestView, query: string): boolean {
  if (!query) return true;
  const q = query.toLowerCase();
  const hay = [
    vm.name,
    vm.latin,
    String(vm.vmid),
    vm.ip,
    vm.purpose,
    vm.claimed_by,
    vm.t3_thread?.title,
    vm.t3_thread?.id,
    vm.t3_thread?.provider,
    ...(vm.tags || []),
    ...(vm.activity?.sessions || []).map((s) => s.from),
    ...(vm.activity?.work_items || []),
  ]
    .filter(Boolean)
    .join(" ")
    .toLowerCase();
  return hay.includes(q);
}

export function t3BaseUrl(host?: HostInfo): string {
  if (window.location.protocol === "https:") {
    return (host?.t3_https_url || `https://${window.location.hostname}`).replace(/\/+$/, "");
  }
  const port = host?.t3_lan_port || 3773;
  return `http://${window.location.hostname}:${port}`;
}

export function t3ThreadUrl(host: HostInfo | undefined, thread: T3ThreadInfo): string | null {
  if (!thread?.id) return null;
  const envId = thread.environment_id || host?.t3_environment_id;
  if (!envId) return t3BaseUrl(host);
  return `${t3BaseUrl(host)}/${encodeURIComponent(envId)}/${encodeURIComponent(thread.id)}`;
}

export function t3DesktopUrl(host: HostInfo | undefined, thread: T3ThreadInfo): string {
  if (!thread?.id) return "t3code://";
  const envId = thread.environment_id || host?.t3_environment_id;
  if (!envId) return "t3code://";
  return `t3code://threads/${encodeURIComponent(envId)}/${encodeURIComponent(thread.id)}`;
}

export function openInT3(event: MouseEvent | null, desktopUrl: string, webUrl: string | null): void {
  if (event) {
    event.preventDefault();
    event.stopPropagation();
  }
  if (!desktopUrl) {
    if (webUrl) window.open(webUrl, "_blank", "noopener,noreferrer");
    return;
  }
  let opened = false;
  const cleanup = () => {
    window.removeEventListener("blur", markOpened);
    document.removeEventListener("visibilitychange", onVis);
  };
  const markOpened = () => {
    opened = true;
    cleanup();
  };
  const onVis = () => {
    if (document.hidden) markOpened();
  };
  window.addEventListener("blur", markOpened);
  document.addEventListener("visibilitychange", onVis);

  window.location.href = desktopUrl;

  setTimeout(() => {
    cleanup();
    if (!opened && webUrl) {
      window.open(webUrl, "_blank", "noopener,noreferrer");
    }
  }, 900);
}
