<script lang="ts">
  import { fmtCountdown, providerMeta, quotaBarColor } from "../format";
  import type { CliProxySnapshot, CredentialView, QuotaWindow } from "../types";

  let {
    cliproxy,
    nowSec,
    refreshingQuotas = false,
    onOpenProxy,
    onRefreshQuotas,
  }: {
    cliproxy: CliProxySnapshot;
    nowSec: number;
    refreshingQuotas: boolean;
    onOpenProxy: () => void;
    onRefreshQuotas: () => void;
  } = $props();

  let collapsed = $state(false);

  function summarizeWindows(cred: CredentialView): QuotaWindow[] {
    if (cred.windows.length <= 2) return cred.windows;
    // Show the tightest (highest used_pct) windows first, keeping 5h + weekly visible
    const sorted = [...cred.windows].sort((a, b) => b.used_pct - a.used_pct);
    return sorted.slice(0, 2);
  }

  function shortWindowLabel(w: QuotaWindow): string {
    const base =
      w.window_minutes === 300
        ? "5h"
        : w.window_minutes === 10080
          ? "7d"
          : w.label.replace(/\s*(Limit|Window|Session)/gi, "").trim();
    if (w.group) {
      const shortG = w.group.split(" ")[0];
      return `${shortG} ${base}`;
    }
    return base;
  }
</script>

<section class="usage-dock" class:collapsed>
  <div class="dock-head">
    <button
      class="dock-title-btn"
      type="button"
      onclick={() => (collapsed = !collapsed)}
      title={collapsed ? "Expand usage limits" : "Collapse usage limits"}
    >
      <span
        class="dot-live"
        class:err={!cliproxy.reachable}
        class:warn={cliproxy.reachable &&
          cliproxy.credentials.some(
            (c) =>
              !c.disabled &&
              (c.unavailable || c.windows.some((w) => w.status === "limit_reached")),
          )}
      ></span>
      <span class="dock-title">CLI Proxy Limits</span>
      {#if cliproxy.version}
        <span class="dock-ver">v{cliproxy.version}</span>
      {/if}
      <span class="chevron">{collapsed ? "▸" : "▾"}</span>
    </button>

    <div class="dock-actions">
      <button
        class="icon-btn"
        type="button"
        disabled={refreshingQuotas}
        onclick={onRefreshQuotas}
        title="Refresh live upstream usage limits"
      >
        {refreshingQuotas ? "…" : "↻"}
      </button>
      <button class="manage-link" type="button" onclick={onOpenProxy}>
        Manage →
      </button>
    </div>
  </div>

  {#if !collapsed}
    {#if !cliproxy.reachable}
      <div class="dock-empty err">
        Proxy unreachable · tunnel {cliproxy.tunnel.active ? "up" : cliproxy.tunnel.active_state}
      </div>
    {:else if cliproxy.credentials.length === 0}
      <div class="dock-empty">No credentials configured</div>
    {:else}
      <div class="cred-list">
        {#each cliproxy.credentials as cred (cred.id)}
          {@const meta = providerMeta(cred.provider)}
          {@const wins = summarizeWindows(cred)}
          <button class="cred-row" type="button" onclick={onOpenProxy}>
            <div class="cred-top">
              <div class="cred-left">
                <span
                  class="prov-pill"
                  style="color:{meta.accent};background:{meta.accentBg};border-color:{meta.accent}44"
                >
                  {meta.title}
                </span>
                {#if cred.plan_type}
                  <span class="plan-chip">{cred.plan_type}</span>
                {/if}
              </div>
              {#if cred.disabled}
                <span class="state-badge off">Disabled</span>
              {:else if cred.unavailable || cred.windows.some((w) => w.status === "limit_reached")}
                <span class="state-badge limit">Limit</span>
              {:else if cred.cooldowns.length > 0}
                <span class="state-badge warn">Cooldown</span>
              {:else}
                <span class="state-badge ok">Ready</span>
              {/if}
            </div>

            {#if wins.length > 0}
              <div class="mini-bars">
                {#each wins as w (w.id)}
                  {@const cd = fmtCountdown(w.reset_at_unix, nowSec)}
                  <div class="mini-bar-item">
                    <div class="mini-bar-meta">
                      <span class="mini-lbl">{shortWindowLabel(w)}</span>
                      <span class="mini-val">
                        {w.used_pct.toFixed(0)}%{#if cd}
                          <span class="mini-cd"> · {cd}</span>
                        {/if}
                      </span>
                    </div>
                    <div class="bar-track">
                      <div
                        class="bar-fill"
                        style="width:{Math.min(100, Math.max(0, w.used_pct))}%;background:{quotaBarColor(w)}"
                      ></div>
                    </div>
                  </div>
                {/each}
              </div>
            {:else}
              <div class="no-win">No usage windows</div>
            {/if}
          </button>
        {/each}
      </div>
    {/if}
  {/if}
</section>

<style>
  .usage-dock {
    position: fixed;
    left: 18px;
    bottom: 54px;
    width: 318px;
    max-width: calc(100vw - 36px);
    background: rgba(16, 17, 22, 0.92);
    border: 1px solid var(--border-strong);
    border-radius: 13px;
    padding: 10px 12px;
    z-index: 22;
    backdrop-filter: blur(10px);
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.5);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .usage-dock.collapsed {
    width: auto;
  }

  .dock-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .dock-title-btn {
    background: transparent;
    border: none;
    color: var(--text);
    padding: 0;
    display: inline-flex;
    align-items: center;
    gap: 7px;
    cursor: pointer;
    font-size: 12.5px;
    font-weight: 600;
  }

  .dock-ver {
    font-family: var(--mono);
    font-size: 10.5px;
    color: var(--muted);
    font-weight: 400;
  }

  .chevron {
    color: var(--muted);
    font-size: 11px;
  }

  .dock-actions {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .icon-btn {
    background: transparent;
    border: 1px solid var(--border);
    color: var(--muted);
    width: 24px;
    height: 22px;
    border-radius: 6px;
    cursor: pointer;
    font-size: 12px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .icon-btn:hover:not(:disabled) {
    color: var(--text);
    border-color: var(--border-strong);
  }

  .manage-link {
    background: rgba(59, 130, 246, 0.14);
    border: 1px solid rgba(59, 130, 246, 0.4);
    color: #bfdbfe;
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 11px;
    font-weight: 500;
    cursor: pointer;
  }

  .manage-link:hover {
    background: rgba(59, 130, 246, 0.28);
    color: #fff;
  }

  .dock-empty {
    font-size: 12px;
    color: var(--muted);
    padding: 4px 2px;
  }

  .dock-empty.err {
    color: #fca5a5;
  }

  .cred-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .cred-row {
    width: 100%;
    text-align: left;
    background: rgba(24, 26, 32, 0.78);
    border: 1px solid var(--border);
    border-radius: 9px;
    padding: 7px 9px;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 6px;
    transition: border-color 0.15s, background 0.15s;
  }

  .cred-row:hover {
    border-color: var(--border-strong);
    background: #1a1d25;
  }

  .cred-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .cred-left {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .prov-pill {
    font-size: 11px;
    font-weight: 600;
    padding: 1px 7px;
    border-radius: 999px;
    border: 1px solid transparent;
  }

  .plan-chip {
    font-size: 10px;
    font-family: var(--mono);
    text-transform: uppercase;
    color: var(--muted);
  }

  .state-badge {
    font-size: 10px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.03em;
    padding: 1px 6px;
    border-radius: 999px;
  }

  .state-badge.ok {
    background: rgba(16, 185, 129, 0.16);
    color: #6ee7b7;
  }

  .state-badge.warn {
    background: rgba(245, 158, 11, 0.18);
    color: #fcd34d;
  }

  .state-badge.limit {
    background: rgba(239, 68, 68, 0.2);
    color: #fca5a5;
  }

  .state-badge.off {
    background: rgba(148, 163, 184, 0.14);
    color: #94a3b8;
  }

  .mini-bars {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px;
  }

  .mini-bar-item {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .mini-bar-meta {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 4px;
    font-size: 10.5px;
    font-family: var(--mono);
  }

  .mini-lbl {
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .mini-val {
    color: var(--text);
    white-space: nowrap;
  }

  .mini-cd {
    color: var(--muted);
  }

  .bar-track {
    width: 100%;
    height: 5px;
    border-radius: 999px;
    background: #252832;
    overflow: hidden;
  }

  .bar-fill {
    height: 100%;
    border-radius: 999px;
    transition: width 0.3s ease;
  }

  .no-win {
    font-size: 11px;
    color: var(--muted);
  }
</style>
