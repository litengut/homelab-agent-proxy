<script lang="ts">
  import {
    fmtGB,
    fmtIdle,
    fmtUptime,
    openInT3,
    t3DesktopUrl,
    t3ThreadUrl,
  } from "../format";
  import type { GuestView, HostInfo } from "../types";

  let {
    vm,
    host,
    isCliProxyCt = false,
    releasing = false,
    onClose,
    onRelease,
    onOpenProxy,
  }: {
    vm: GuestView;
    host?: HostInfo;
    isCliProxyCt?: boolean;
    releasing?: boolean;
    onClose: () => void;
    onRelease: (name: string) => void;
    onOpenProxy: () => void;
  } = $props();

  let copied = $state(false);

  const sshUser = $derived(host?.ssh_user || "agent");
  const sshCmd = $derived(vm.ip ? `ssh ${sshUser}@${vm.ip}` : "");
  const threadWebUrl = $derived(vm.t3_thread ? t3ThreadUrl(host, vm.t3_thread) : null);
  const threadAppUrl = $derived(vm.t3_thread ? t3DesktopUrl(host, vm.t3_thread) : "");

  async function copySsh() {
    if (!sshCmd) return;
    try {
      await navigator.clipboard.writeText(sshCmd);
      copied = true;
      setTimeout(() => (copied = false), 1400);
    } catch {
      // Clipboard unavailable in insecure context
    }
  }
</script>

<aside class="drawer">
  <div class="drawer-head">
    <div>
      <div class="drawer-title">
        {vm.name}{vm.latin ? ` (${vm.latin})` : ""}
      </div>
      <div class="drawer-sub">
        {vm.type} {vm.vmid} · {vm.status}{vm.ip ? ` · ${vm.ip}` : ""}
      </div>
    </div>
    <button class="drawer-close" type="button" onclick={onClose} title="Close">×</button>
  </div>

  <div class="drawer-body">
    {#if isCliProxyCt}
      <button class="pill-btn primary full" type="button" onclick={onOpenProxy}>
        Open CLI Proxy &amp; Usage Limits →
      </button>
    {/if}

    {#if vm.t3_thread}
      <div class="d-section">
        <div class="d-label">T3 Code Thread</div>
        <div class="d-box thread-box">
          <div class="thread-head">
            <span class="thread-title">{vm.t3_thread.title}</span>
            {#if vm.t3_thread.provider}
              <span class="chip user">{vm.t3_thread.provider}</span>
            {/if}
          </div>
          <div class="thread-id">{vm.t3_thread.id}</div>
          <a
            class="pill-btn primary full"
            href={threadAppUrl}
            onclick={(e) => openInT3(e, threadAppUrl, threadWebUrl)}
          >
            Open in T3 Code ↗
          </a>
          {#if threadWebUrl}
            <a
              class="pill-btn muted full sm"
              href={threadWebUrl}
              target="_blank"
              rel="noreferrer"
            >
              Open in Browser ↗
            </a>
          {/if}
        </div>
      </div>
    {/if}

    {#if vm.purpose}
      <div class="d-section">
        <div class="d-label">Task / Purpose</div>
        <div class="d-box">{vm.purpose}</div>
      </div>
    {/if}

    <div class="d-section">
      <div class="d-label">Specs &amp; State</div>
      <div class="d-box d-kv">
        <span>Status</span>
        <span>{vm.status}{vm.is_busy ? " (claimed)" : ""}</span>

        <span>Claimed by</span>
        <span>{vm.claimed_by || vm.activity?.sessions?.[0]?.host || "—"}</span>

        <span>Since</span>
        <span>{vm.since || "—"}</span>

        <span>Idle</span>
        <span>
          {#if vm.is_spare && vm.is_busy}
            {fmtIdle(vm.idle_seconds)}{#if host?.auto_release_idle_minutes}
              {" "}(auto at {host.auto_release_idle_minutes}m)
            {/if}
          {:else}
            —
          {/if}
        </span>

        <span>Uptime</span>
        <span>{fmtUptime(vm.uptime)}</span>

        <span>CPU</span>
        <span>
          {vm.status === "running" ? `${vm.cpu_pct.toFixed(1)}% · ` : ""}{vm.cores} cores
        </span>

        <span>RAM</span>
        <span>
          {vm.status === "running" ? `${fmtGB(vm.mem_used_mb)} / ` : ""}{fmtGB(vm.memory_mb)}
        </span>

        <span>Disk</span>
        <span>{vm.disk_gb ? `${vm.disk_gb} GB` : "—"}</span>

        <span>GPU</span>
        <span>{vm.has_gpu ? `Attached (${vm.gpu_count})` : "None"}</span>

        <span>Tags</span>
        <span>{vm.tags.length ? vm.tags.join(", ") : "—"}</span>
      </div>
    </div>

    {#if vm.activity?.reachable}
      <div class="d-section">
        <div class="d-label">Who is connected (SSH)</div>
        <div class="d-box">
          <div class="chips">
            {#if vm.activity.sessions.length > 0}
              {#each vm.activity.sessions as s}
                <span class="chip user">{s.user} @ {s.from}</span>
              {/each}
            {:else}
              <span class="empty-note">No active SSH shell right now</span>
            {/if}
          </div>
        </div>
      </div>

      {#if vm.activity.tmux.length > 0}
        <div class="d-section">
          <div class="d-label">tmux sessions</div>
          <div class="d-box">
            <div class="chips">
              {#each vm.activity.tmux as t}
                <span class="chip">{t}</span>
              {/each}
            </div>
          </div>
        </div>
      {/if}

      {#if vm.activity.processes.length > 0}
        <div class="d-section">
          <div class="d-label">Active Processes</div>
          <div class="d-box">
            <div class="chips">
              {#each vm.activity.processes as p}
                <span class="chip proc">{p.name} {p.cpu.toFixed(0)}%</span>
              {/each}
            </div>
          </div>
        </div>
      {/if}

      {#if vm.activity.work_items.length > 0}
        <div class="d-section">
          <div class="d-label">~/work contents</div>
          <div class="d-box">
            <div class="chips">
              {#each vm.activity.work_items as w}
                <span class="chip">{w}</span>
              {/each}
            </div>
          </div>
        </div>
      {/if}
    {/if}

    {#if vm.ip && vm.is_agent}
      <button class="pill-btn full mono" type="button" onclick={copySsh}>
        {copied ? `Copied: ${sshCmd}` : `Copy: ${sshCmd}`}
      </button>
    {/if}

    {#if vm.is_spare && vm.is_busy && host?.allow_release}
      <button
        class="pill-btn danger full"
        type="button"
        disabled={releasing}
        onclick={() => onRelease(vm.name)}
      >
        {releasing ? `Releasing ${vm.name}…` : `Release / Declaim ${vm.name}`}
      </button>
    {/if}
  </div>
</aside>

<style>
  .drawer {
    position: fixed;
    top: 64px;
    right: 16px;
    bottom: 58px;
    width: 344px;
    max-width: calc(100vw - 32px);
    background: rgba(16, 17, 22, 0.96);
    border: 1px solid var(--border-strong);
    border-radius: 14px;
    padding: 16px;
    z-index: 35;
    display: flex;
    flex-direction: column;
    gap: 12px;
    overflow-y: auto;
    backdrop-filter: blur(12px);
    box-shadow: 0 18px 48px rgba(0, 0, 0, 0.6);
    user-select: text;
  }

  .drawer-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--border);
  }

  .drawer-title {
    font-size: 17px;
    font-weight: 650;
  }

  .drawer-sub {
    font-size: 12px;
    color: var(--muted);
    font-family: var(--mono);
    margin-top: 2px;
  }

  .drawer-close {
    background: transparent;
    border: 1px solid var(--border);
    color: var(--muted);
    border-radius: 8px;
    width: 28px;
    height: 28px;
    cursor: pointer;
    font-size: 16px;
    line-height: 1;
    flex-shrink: 0;
  }

  .drawer-close:hover {
    color: var(--text);
    border-color: var(--border-strong);
  }

  .drawer-body {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .d-section {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .d-label {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    font-weight: 600;
  }

  .d-box {
    background: #1b1d24;
    border: 1px solid var(--border);
    border-radius: 9px;
    padding: 9px 11px;
    font-size: 13px;
    line-height: 1.45;
  }

  .thread-box {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .thread-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .thread-title {
    font-weight: 600;
  }

  .thread-id {
    font-family: var(--mono);
    font-size: 11px;
    color: var(--muted);
    word-break: break-all;
  }

  .d-kv {
    display: grid;
    grid-template-columns: 92px 1fr;
    gap: 5px 10px;
    font-size: 12.5px;
  }

  .d-kv span:nth-child(odd) {
    color: var(--muted);
  }

  .d-kv span:nth-child(even) {
    font-family: var(--mono);
    color: var(--text);
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }

  .empty-note {
    color: var(--muted);
    font-size: 12.5px;
  }

  .full {
    width: 100%;
    justify-content: center;
    padding: 8px 12px;
  }

  .mono {
    font-family: var(--mono);
    font-size: 12px;
  }
</style>
