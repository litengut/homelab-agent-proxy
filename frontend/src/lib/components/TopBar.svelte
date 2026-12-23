<script lang="ts">
  import { fmtGB, openInT3, t3BaseUrl } from "../format";
  import type { DashboardSnapshot, ViewMode } from "../types";

  let {
    data,
    viewMode = $bindable<ViewMode>("agents"),
    searchQuery = $bindable(""),
    autoRefresh = $bindable(true),
    nowSec,
    refreshing = false,
    onRefresh,
  }: {
    data: DashboardSnapshot | null;
    viewMode: ViewMode;
    searchQuery: string;
    autoRefresh: boolean;
    nowSec: number;
    refreshing: boolean;
    onRefresh: () => void;
  } = $props();

  const host = $derived(data?.host);
  const cliproxy = $derived(data?.cliproxy);

  const proxyHealthClass = $derived.by(() => {
    if (!cliproxy || !cliproxy.enabled) return "off";
    if (!cliproxy.reachable) return "err";
    const anyLimit = cliproxy.credentials.some(
      (c) =>
        !c.disabled &&
        (c.unavailable || c.windows.some((w) => w.status === "limit_reached" || w.used_pct >= 99.9)),
    );
    if (anyLimit) return "warn";
    return "";
  });

  const updatedLabel = $derived.by(() => {
    if (!autoRefresh) return "Paused";
    if (!data?.updated_at) return "Live";
    const age = Math.max(0, Math.round(nowSec - data.updated_at));
    return age <= 2 ? "Live" : `${age}s ago`;
  });

  const t3WebBase = $derived(host ? t3BaseUrl(host) : null);
</script>

<header class="topbar">
  <div class="search-box">
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
      <circle cx="11" cy="11" r="7"></circle>
      <path d="m20 20-3.5-3.5"></path>
    </svg>
    <input
      type="text"
      bind:value={searchQuery}
      placeholder={viewMode === "proxy" ? "Filter providers or accounts" : "Find a machine"}
      autocomplete="off"
    />
    {#if searchQuery}
      <button class="clear-btn" type="button" onclick={() => (searchQuery = "")} title="Clear">
        ×
      </button>
    {/if}
  </div>

  <div class="top-right">
    <div class="seg-group" role="tablist" aria-label="Dashboard view">
      <button
        class="seg-btn"
        class:active={viewMode === "agents"}
        type="button"
        onclick={() => (viewMode = "agents")}
      >
        Agent VMs
      </button>
      <button
        class="seg-btn"
        class:active={viewMode === "all"}
        type="button"
        onclick={() => (viewMode = "all")}
      >
        All Proxmox
      </button>
      {#if !cliproxy || cliproxy.enabled}
        <button
          class="seg-btn proxy-tab"
          class:active={viewMode === "proxy"}
          type="button"
          onclick={() => (viewMode = "proxy")}
        >
          <span class="dot-live {proxyHealthClass}"></span>
          <span>CLI Proxy</span>
        </button>
      {/if}
    </div>

    <div class="pill-btn stat">
      {#if host}
        RAM {fmtGB(host.mem_promised_mb)}/{fmtGB(host.mem_total_mb)} · {host.spare_slots_left} spare slots free · CPU {host.cpu_pct.toFixed(0)}%
      {:else}
        Loading…
      {/if}
    </div>

    <button
      class="pill-btn muted"
      type="button"
      onclick={() => (autoRefresh = !autoRefresh)}
      title="Toggle live auto-refresh"
    >
      <span class="dot-live" class:err={Boolean(data?.error)}></span>
      <span>{updatedLabel}</span>
    </button>

    <button class="pill-btn" type="button" disabled={refreshing} onclick={onRefresh}>
      {refreshing ? "Refreshing…" : "Refresh"}
    </button>

    {#if host && (host.t3_environment_id || host.t3_lan_port)}
      <a
        class="pill-btn"
        href="t3code://"
        onclick={(e) => openInT3(e, "t3code://", t3WebBase)}
      >
        T3 Code ↗
      </a>
    {/if}

    {#if host?.proxmox_ui_url}
      <a class="pill-btn" href={host.proxmox_ui_url} target="_blank" rel="noreferrer">
        Proxmox ↗
      </a>
    {/if}
  </div>
</header>

<style>
  .topbar {
    position: fixed;
    top: 14px;
    left: 16px;
    right: 16px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    z-index: 30;
    pointer-events: none;
  }

  .topbar > * {
    pointer-events: auto;
  }

  .search-box {
    display: flex;
    align-items: center;
    gap: 8px;
    background: rgba(18, 19, 23, 0.92);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 7px 12px;
    width: 248px;
    backdrop-filter: blur(8px);
  }

  .search-box:focus-within {
    border-color: var(--border-strong);
  }

  .search-box svg {
    width: 15px;
    height: 15px;
    color: var(--muted);
    flex-shrink: 0;
  }

  .search-box input {
    background: transparent;
    border: none;
    outline: none;
    color: var(--text);
    font-size: 13.5px;
    width: 100%;
  }

  .search-box input::placeholder {
    color: var(--muted);
  }

  .clear-btn {
    background: transparent;
    border: none;
    color: var(--muted);
    cursor: pointer;
    padding: 0 2px;
    font-size: 15px;
    line-height: 1;
  }

  .clear-btn:hover {
    color: var(--text);
  }

  .top-right {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    justify-content: flex-end;
  }

  .seg-group {
    padding: 3px;
    gap: 2px;
  }

  .seg-btn {
    background: transparent;
    border: none;
    color: var(--muted);
    padding: 4px 10px;
    border-radius: 7px;
    font-size: 12.5px;
    cursor: pointer;
    transition: background 0.15s, color 0.15s;
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .seg-btn:hover {
    color: var(--text);
  }

  .seg-btn.active {
    background: #262933;
    color: var(--text);
    font-weight: 500;
  }
</style>
