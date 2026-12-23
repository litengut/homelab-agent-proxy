<script lang="ts">
  import { onMount } from "svelte";
  import {
    controlProxyCt,
    controlProxyTunnel,
    fetchStatus,
    refreshProxyCredential,
    refreshProxyQuotas,
    releaseVm,
    resetProxyCooldown,
    toggleProxyCredential,
  } from "./lib/api";
  import CliProxyView from "./lib/components/CliProxyView.svelte";
  import TopBar from "./lib/components/TopBar.svelte";
  import UsageDock from "./lib/components/UsageDock.svelte";
  import VmDrawer from "./lib/components/VmDrawer.svelte";
  import VmGraph from "./lib/components/VmGraph.svelte";
  import type { DashboardSnapshot, GuestView, ViewMode } from "./lib/types";

  let data = $state<DashboardSnapshot | null>(null);
  let viewMode = $state<ViewMode>("agents");
  let searchQuery = $state("");
  let autoRefresh = $state(true);
  let selectedVmid = $state<number | null>(null);
  let nowSec = $state(Math.floor(Date.now() / 1000));
  let refreshing = $state(false);
  let releasingVm = $state<string | null>(null);
  let busyProxyAction = $state<string | null>(null);
  let toast = $state<{ text: string; kind: "ok" | "err" } | null>(null);
  let toastTimer: ReturnType<typeof setTimeout> | null = null;

  function showToast(text: string, kind: "ok" | "err" = "ok") {
    toast = { text, kind };
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      toast = null;
    }, 3500);
  }

  const allGuests = $derived.by(() => {
    if (!data) return [];
    return [
      ...(data.spares || []),
      ...(data.spawned || []),
      ...(data.templates || []),
      ...(data.other || []),
    ];
  });

  const selectedVm = $derived<GuestView | null>(
    selectedVmid == null ? null : allGuests.find((g) => g.vmid === selectedVmid) ?? null,
  );

  const proxyCtGuest = $derived<GuestView | undefined>(
    data?.cliproxy?.ct_vmid != null
      ? allGuests.find((g) => g.vmid === data?.cliproxy?.ct_vmid)
      : undefined,
  );

  async function loadStatus(force = false) {
    if (force) refreshing = true;
    try {
      const snap = await fetchStatus(force);
      data = snap;
    } catch (e) {
      if (force) {
        showToast(`Refresh failed: ${(e as Error).message}`, "err");
      }
    } finally {
      if (force) refreshing = false;
    }
  }

  async function handleRefreshButton() {
    if (viewMode === "proxy") {
      await handleRefreshQuotas();
    } else {
      await loadStatus(true);
    }
  }

  async function handleRelease(name: string) {
    if (
      !confirm(
        `Release spare "${name}"?\n\nThis will stop, wipe, and reset ${name} to a clean free spare.`,
      )
    ) {
      return;
    }
    releasingVm = name;
    try {
      await releaseVm(name);
      showToast(`Released ${name}`);
      await loadStatus(false);
    } catch (e) {
      showToast(`Failed to release ${name}: ${(e as Error).message}`, "err");
    } finally {
      releasingVm = null;
    }
  }

  async function handleRefreshQuotas() {
    busyProxyAction = "refresh-quotas";
    try {
      data = await refreshProxyQuotas();
      showToast("Usage limits refreshed");
    } catch (e) {
      showToast(`Quota refresh failed: ${(e as Error).message}`, "err");
    } finally {
      busyProxyAction = null;
    }
  }

  async function handleToggleCred(name: string, disabled: boolean) {
    busyProxyAction = `toggle-${name}`;
    try {
      await toggleProxyCredential(name, disabled);
      showToast(`${disabled ? "Disabled" : "Enabled"} ${name}`);
      await loadStatus(false);
    } catch (e) {
      showToast(`Failed to update ${name}: ${(e as Error).message}`, "err");
    } finally {
      busyProxyAction = null;
    }
  }

  async function handleRefreshCred(name?: string) {
    busyProxyAction = name ? `refresh-${name}` : "refresh-all";
    try {
      await refreshProxyCredential(name);
      showToast(name ? `Refreshed token for ${name}` : "Refreshed all credentials");
      await loadStatus(false);
    } catch (e) {
      showToast(`Token refresh failed: ${(e as Error).message}`, "err");
    } finally {
      busyProxyAction = null;
    }
  }

  async function handleResetCooldown(name: string) {
    busyProxyAction = `cooldown-${name}`;
    try {
      await resetProxyCooldown(name);
      showToast(`Cooldown reset for ${name}`);
      await loadStatus(false);
    } catch (e) {
      showToast(`Cooldown reset failed: ${(e as Error).message}`, "err");
    } finally {
      busyProxyAction = null;
    }
  }

  async function handleTunnelAction(action: "start" | "stop" | "restart") {
    if (action === "stop" && !confirm("Stop the local CLIProxyAPI SSH tunnel?")) return;
    busyProxyAction = `tunnel-${action}`;
    try {
      await controlProxyTunnel(action);
      showToast(`Tunnel ${action} succeeded`);
      await loadStatus(false);
    } catch (e) {
      showToast(`Tunnel ${action} failed: ${(e as Error).message}`, "err");
    } finally {
      busyProxyAction = null;
    }
  }

  async function handleCtAction(action: "start" | "stop" | "restart") {
    if (
      (action === "stop" || action === "restart") &&
      !confirm(`${action === "stop" ? "Stop" : "Restart"} the CLIProxyAPI Proxmox container?`)
    ) {
      return;
    }
    busyProxyAction = `ct-${action}`;
    try {
      await controlProxyCt(action);
      showToast(`Container ${action} succeeded`);
      await loadStatus(false);
    } catch (e) {
      showToast(`Container ${action} failed: ${(e as Error).message}`, "err");
    } finally {
      busyProxyAction = null;
    }
  }

  onMount(() => {
    loadStatus(false);
    const tick = setInterval(() => {
      nowSec = Math.floor(Date.now() / 1000);
    }, 1000);
    const poll = setInterval(() => {
      if (autoRefresh) loadStatus(false);
    }, 5000);
    return () => {
      clearInterval(tick);
      clearInterval(poll);
    };
  });
</script>

<TopBar
  {data}
  bind:viewMode
  bind:searchQuery
  bind:autoRefresh
  {nowSec}
  refreshing={refreshing || busyProxyAction === "refresh-quotas"}
  onRefresh={handleRefreshButton}
/>

{#if !data || !data.ready || !data.host || !data.summary}
  <div class="loading-screen">
    <div class="loading-card">
      <span class="dot-live" class:err={Boolean(data?.error)}></span>
      <span>{data?.error || "Connecting to Proxmox & CLIProxyAPI…"}</span>
    </div>
  </div>
{:else if viewMode === "proxy" && data.cliproxy}
  <CliProxyView
    cliproxy={data.cliproxy}
    ctGuest={proxyCtGuest}
    {searchQuery}
    {nowSec}
    busyAction={busyProxyAction}
    onRefreshQuotas={handleRefreshQuotas}
    onRefreshAllTokens={() => handleRefreshCred(undefined)}
    onToggleCredential={handleToggleCred}
    onRefreshCredential={(name) => handleRefreshCred(name)}
    onResetCooldown={handleResetCooldown}
    onTunnelAction={handleTunnelAction}
    onCtAction={handleCtAction}
  />
{:else}
  <VmGraph
    {data}
    viewMode={viewMode === "all" ? "all" : "agents"}
    {searchQuery}
    {selectedVmid}
    drawerOpen={selectedVm !== null}
    onSelectVm={(vm) => (selectedVmid = vm.vmid)}
    onOpenProxy={() => {
      selectedVmid = null;
      viewMode = "proxy";
    }}
  />

  {#if data.cliproxy?.enabled}
    <UsageDock
      cliproxy={data.cliproxy}
      {nowSec}
      refreshingQuotas={busyProxyAction === "refresh-quotas"}
      onOpenProxy={() => {
        selectedVmid = null;
        viewMode = "proxy";
      }}
      onRefreshQuotas={handleRefreshQuotas}
    />
  {/if}

  {#if selectedVm}
    <VmDrawer
      vm={selectedVm}
      host={data.host}
      isCliProxyCt={data.cliproxy?.ct_vmid === selectedVm.vmid}
      releasing={releasingVm === selectedVm.name}
      onClose={() => (selectedVmid = null)}
      onRelease={handleRelease}
      onOpenProxy={() => {
        selectedVmid = null;
        viewMode = "proxy";
      }}
    />
  {/if}
{/if}

{#if toast}
  <div class="toast" class:err={toast.kind === "err"}>{toast.text}</div>
{/if}

<style>
  .loading-screen {
    position: fixed;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--bg);
  }

  .loading-card {
    background: var(--surface);
    border: 1px solid var(--border-strong);
    border-radius: 12px;
    padding: 14px 20px;
    display: inline-flex;
    align-items: center;
    gap: 10px;
    font-size: 13.5px;
    color: var(--muted);
  }

  .toast {
    position: fixed;
    left: 50%;
    bottom: 20px;
    transform: translateX(-50%);
    background: #14221c;
    border: 1px solid rgba(16, 185, 129, 0.55);
    color: #d1fae5;
    padding: 9px 16px;
    border-radius: 10px;
    font-size: 13px;
    font-weight: 500;
    z-index: 60;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.55);
  }

  .toast.err {
    background: #241316;
    border-color: rgba(239, 68, 68, 0.6);
    color: #fecaca;
  }
</style>
