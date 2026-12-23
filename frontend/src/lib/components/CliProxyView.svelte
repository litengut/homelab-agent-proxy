<script lang="ts">
  import {
    fmtAge,
    fmtCountdown,
    fmtGB,
    fmtResetClock,
    fmtUptime,
    providerMeta,
    quotaBarColor,
  } from "../format";
  import type { CliProxySnapshot, CredentialView, GuestView, QuotaWindow } from "../types";

  let {
    cliproxy,
    ctGuest,
    searchQuery,
    nowSec,
    busyAction,
    onRefreshQuotas,
    onRefreshAllTokens,
    onToggleCredential,
    onRefreshCredential,
    onResetCooldown,
    onTunnelAction,
    onCtAction,
  }: {
    cliproxy: CliProxySnapshot;
    ctGuest?: GuestView;
    searchQuery: string;
    nowSec: number;
    busyAction: string | null;
    onRefreshQuotas: () => void;
    onRefreshAllTokens: () => void;
    onToggleCredential: (name: string, disabled: boolean) => void;
    onRefreshCredential: (name: string) => void;
    onResetCooldown: (name: string) => void;
    onTunnelAction: (action: "start" | "stop" | "restart") => void;
    onCtAction: (action: "start" | "stop" | "restart") => void;
  } = $props();

  const filteredCredentials = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return cliproxy.credentials;
    return cliproxy.credentials.filter((c) => {
      const hay = [
        c.provider,
        c.name,
        c.account,
        c.email,
        c.label,
        c.plan_type,
        c.status,
        ...c.windows.map((w) => `${w.group || ""} ${w.label}`),
      ]
        .filter(Boolean)
        .join(" ")
        .toLowerCase();
      return hay.includes(q);
    });
  });

  const hasUpdate = $derived(
    Boolean(
      cliproxy.version &&
        cliproxy.latest_version &&
        cliproxy.version.replace(/^v/, "") !== cliproxy.latest_version.replace(/^v/, ""),
    ),
  );

  interface WindowGroup {
    name: string | null;
    detail: string | null;
    windows: QuotaWindow[];
  }

  function groupWindows(windows: QuotaWindow[]): WindowGroup[] {
    const map = new Map<string, WindowGroup>();
    for (const w of windows) {
      const key = w.group || "__default__";
      let g = map.get(key);
      if (!g) {
        g = { name: w.group || null, detail: w.detail || null, windows: [] };
        map.set(key, g);
      }
      g.windows.push(w);
    }
    return Array.from(map.values());
  }

  function sparkMax(cred: CredentialView): number {
    let m = 1;
    for (const b of cred.recent_requests) {
      m = Math.max(m, b.success + b.failed);
    }
    return m;
  }

  function credBadge(c: CredentialView): { label: string; cls: string } {
    if (c.disabled) return { label: "Disabled", cls: "off" };
    if (c.unavailable || c.windows.some((w) => w.status === "limit_reached")) {
      return { label: "Limit Reached", cls: "limit" };
    }
    if (c.cooldowns.length > 0) return { label: "Cooldown", cls: "warn" };
    if (c.status === "active") return { label: "Active", cls: "ok" };
    return { label: c.status || "Unknown", cls: "warn" };
  }
</script>

<main class="proxy-shell">
  <div class="proxy-container">
    <section class="infra-grid">
      <!-- CLIProxyAPI Server Card -->
      <div class="infra-card">
        <div class="infra-head">
          <div class="infra-title-row">
            <span class="dot-live" class:err={!cliproxy.reachable}></span>
            <h2>CLIProxyAPI</h2>
            {#if cliproxy.version}
              <span class="mono-pill">v{cliproxy.version}</span>
            {/if}
            {#if hasUpdate}
              <span class="update-pill">v{cliproxy.latest_version} available</span>
            {/if}
          </div>
          <span class="infra-badge" class:ok={cliproxy.reachable} class:err={!cliproxy.reachable}>
            {cliproxy.reachable ? "Reachable" : "Unreachable"}
          </span>
        </div>

        <div class="infra-meta">
          <span>Endpoint</span>
          <code>{cliproxy.url}</code>
          <span>Models</span>
          <code>{cliproxy.models_count != null ? `${cliproxy.models_count} exposed` : "—"}</code>
          <span>Quotas</span>
          <code>
            {cliproxy.quota_updated_at ? fmtAge(cliproxy.quota_updated_at, nowSec) : "pending"}
          </code>
        </div>

        {#if cliproxy.error}
          <div class="inline-err">{cliproxy.error}</div>
        {/if}

        <div class="infra-actions">
          <button
            class="pill-btn primary sm"
            type="button"
            disabled={busyAction !== null}
            onclick={onRefreshQuotas}
          >
            {busyAction === "refresh-quotas" ? "Checking Quotas…" : "Refresh Usage Limits"}
          </button>
          {#if cliproxy.allow_manage}
            <button
              class="pill-btn sm"
              type="button"
              disabled={busyAction !== null || !cliproxy.reachable}
              onclick={onRefreshAllTokens}
            >
              {busyAction === "refresh-all" ? "Refreshing…" : "Refresh All Tokens"}
            </button>
          {/if}
        </div>
      </div>

      <!-- SSH Tunnel Card -->
      <div class="infra-card">
        <div class="infra-head">
          <div class="infra-title-row">
            <span class="dot-live" class:err={!cliproxy.tunnel.active}></span>
            <h2>SSH Tunnel</h2>
          </div>
          <span
            class="infra-badge"
            class:ok={cliproxy.tunnel.active}
            class:err={!cliproxy.tunnel.active}
          >
            {cliproxy.tunnel.active_state}
          </span>
        </div>

        <div class="infra-meta">
          <span>Unit</span>
          <code>{cliproxy.tunnel.service}</code>
          <span>State</span>
          <code>
            {cliproxy.tunnel.active_state} ({cliproxy.tunnel.sub_state}){cliproxy.tunnel.pid
              ? ` · pid ${cliproxy.tunnel.pid}`
              : ""}
          </code>
          <span>Since</span>
          <code>{cliproxy.tunnel.since || "—"}</code>
        </div>

        {#if cliproxy.allow_manage}
          <div class="infra-actions">
            <button
              class="pill-btn sm"
              type="button"
              disabled={busyAction !== null}
              onclick={() => onTunnelAction("restart")}
            >
              {busyAction === "tunnel-restart" ? "Restarting…" : "Restart Tunnel"}
            </button>
            {#if cliproxy.tunnel.active}
              <button
                class="pill-btn danger sm"
                type="button"
                disabled={busyAction !== null}
                onclick={() => onTunnelAction("stop")}
              >
                {busyAction === "tunnel-stop" ? "Stopping…" : "Stop"}
              </button>
            {:else}
              <button
                class="pill-btn ok sm"
                type="button"
                disabled={busyAction !== null}
                onclick={() => onTunnelAction("start")}
              >
                {busyAction === "tunnel-start" ? "Starting…" : "Start"}
              </button>
            {/if}
          </div>
        {/if}
      </div>

      <!-- Proxmox Container Card -->
      <div class="infra-card">
        <div class="infra-head">
          <div class="infra-title-row">
            <span
              class="dot-live"
              class:off={!ctGuest}
              class:err={Boolean(ctGuest && ctGuest.status !== "running")}
            ></span>
            <h2>
              {#if cliproxy.ct_vmid}
                CT {cliproxy.ct_vmid}{ctGuest ? ` · ${ctGuest.name}` : ""}
              {:else}
                Proxy Container
              {/if}
            </h2>
          </div>
          <span
            class="infra-badge"
            class:ok={ctGuest?.status === "running"}
            class:err={Boolean(ctGuest && ctGuest.status !== "running")}
          >
            {ctGuest ? ctGuest.status : cliproxy.ct_vmid ? "Unknown" : "Unlinked"}
          </span>
        </div>

        <div class="infra-meta">
          <span>Address</span>
          <code>{ctGuest?.ip || "—"}</code>
          <span>Resources</span>
          <code>
            {#if ctGuest}
              {ctGuest.cpu_pct.toFixed(1)}% CPU · {fmtGB(ctGuest.mem_used_mb)}/{fmtGB(
                ctGuest.memory_mb,
              )}
            {:else}
              Set cliproxy.ct_vmid in config.toml
            {/if}
          </code>
          <span>Uptime</span>
          <code>{ctGuest ? fmtUptime(ctGuest.uptime) : "—"}</code>
        </div>

        {#if cliproxy.allow_manage && cliproxy.ct_vmid}
          <div class="infra-actions">
            <button
              class="pill-btn sm"
              type="button"
              disabled={busyAction !== null}
              onclick={() => onCtAction("restart")}
            >
              {busyAction === "ct-restart" ? "Rebooting…" : "Restart CT"}
            </button>
            {#if ctGuest?.status === "running"}
              <button
                class="pill-btn danger sm"
                type="button"
                disabled={busyAction !== null}
                onclick={() => onCtAction("stop")}
              >
                {busyAction === "ct-stop" ? "Stopping…" : "Stop CT"}
              </button>
            {:else}
              <button
                class="pill-btn ok sm"
                type="button"
                disabled={busyAction !== null}
                onclick={() => onCtAction("start")}
              >
                {busyAction === "ct-start" ? "Starting…" : "Start CT"}
              </button>
            {/if}
          </div>
        {/if}
      </div>
    </section>

    <section class="section-header">
      <div>
        <h3>Provider Usage Limits &amp; Credentials</h3>
        <p class="section-sub">
          Live upstream quota windows across connected accounts, plus passive rate-limit signals,
          activity buckets, and credential controls.
        </p>
      </div>
      <div class="summary-chips">
        <span class="chip">{cliproxy.credentials.length} credentials</span>
        <span class="chip proc">
          {cliproxy.credentials.filter((c) => !c.disabled && !c.unavailable).length} available
        </span>
      </div>
    </section>

    {#if !cliproxy.reachable}
      <div class="empty-state">
        <strong>CLIProxyAPI is currently unreachable.</strong>
        <span>
          Check the SSH tunnel ({cliproxy.tunnel.service}) and container status above, or run
          <code>homelab-vm proxy status</code>.
        </span>
      </div>
    {:else if filteredCredentials.length === 0}
      <div class="empty-state">
        <strong>No matching credentials.</strong>
        <span>Try clearing your filter or add credentials to CLIProxyAPI.</span>
      </div>
    {:else}
      <div class="cred-grid">
        {#each filteredCredentials as cred (cred.id)}
          {@const meta = providerMeta(cred.provider)}
          {@const badge = credBadge(cred)}
          {@const groups = groupWindows(cred.windows)}
          {@const maxBucket = sparkMax(cred)}
          <article class="cred-card" class:disabled-card={cred.disabled}>
            <div class="card-head">
              <div class="card-id">
                <div
                  class="prov-icon"
                  style="color:{meta.accent};background:{meta.accentBg};border-color:{meta.accent}44"
                >
                  {meta.short}
                </div>
                <div class="card-titles">
                  <div class="title-line">
                    <h4>{meta.title}</h4>
                    {#if cred.plan_type}
                      <span class="plan-pill">{cred.plan_type}</span>
                    {/if}
                    <span class="src-pill">{cred.quota_source}</span>
                  </div>
                  <div class="acct-line" title={cred.name}>
                    {cred.account} <span class="sep">·</span> <span class="fname">{cred.name}</span>
                  </div>
                </div>
              </div>
              <span class="state-pill {badge.cls}">{badge.label}</span>
            </div>

            {#if cred.status_message}
              <div class="notice-banner err">{cred.status_message}</div>
            {/if}

            {#if cred.quota_error && cred.windows.length === 0}
              <div class="notice-banner warn">Quota check: {cred.quota_error}</div>
            {/if}

            <div class="windows-wrap">
              {#if groups.length === 0}
                <div class="no-windows">No quota windows reported for this credential.</div>
              {:else}
                {#each groups as grp}
                  <div class="window-group">
                    {#if grp.name}
                      <div class="wg-head">
                        <span class="wg-name">{grp.name}</span>
                        {#if grp.detail}
                          <span class="wg-detail" title={grp.detail}>{grp.detail}</span>
                        {/if}
                      </div>
                    {/if}

                    {#each grp.windows as w (w.id)}
                      {@const cd = fmtCountdown(w.reset_at_unix, nowSec)}
                      {@const clk = fmtResetClock(w.reset_at_unix, w.reset_at)}
                      <div class="window-row">
                        <div class="w-top">
                          <span class="w-label">{w.label}</span>
                          <div class="w-metrics">
                            <span class="w-pct" style="color:{quotaBarColor(w)}">
                              {w.used_pct.toFixed(1)}% used
                            </span>
                            <span class="w-rem">({w.remaining_pct.toFixed(1)}% left)</span>
                          </div>
                        </div>
                        <div class="progress-track">
                          <div
                            class="progress-fill"
                            style="width:{Math.min(100, Math.max(0, w.used_pct))}%;background:{quotaBarColor(w)}"
                          ></div>
                        </div>
                        <div class="w-foot">
                          {#if cd || clk}
                            <span>
                              Resets {#if cd}in <strong>{cd}</strong>{/if}{#if clk}
                                {" "}({clk})
                              {/if}
                            </span>
                          {:else}
                            <span>No active reset timer</span>
                          {/if}
                          {#if w.status === "limit_reached"}
                            <span class="w-flag">Limit reached</span>
                          {:else if w.detail && !grp.name}
                            <span>{w.detail}</span>
                          {/if}
                        </div>
                      </div>
                    {/each}
                  </div>
                {/each}
              {/if}
            </div>

            {#if cred.credits || cred.extra_usage}
              <div class="extras-row">
                {#if cred.credits}
                  <span class="extra-chip">
                    Credits:
                    {#if cred.credits.unlimited}
                      Unlimited
                    {:else if cred.credits.has_credits}
                      {cred.credits.balance || "Available"}
                    {:else}
                      None ({cred.credits.balance || "0"})
                    {/if}
                  </span>
                {/if}
                {#if cred.extra_usage}
                  <span class="extra-chip">
                    Extra usage: {cred.extra_usage.is_enabled ? "Enabled" : "Off"}
                    {#if cred.extra_usage.disabled_reason}
                      ({cred.extra_usage.disabled_reason.replace(/_/g, " ")})
                    {/if}
                  </span>
                {/if}
              </div>
            {/if}

            {#if cred.recent_requests.length > 0}
              <div class="activity-box">
                <div class="act-head">
                  <span class="act-label">Recent Requests</span>
                  <span class="act-stats">
                    <span class="ok-txt">{cred.success} ok</span>
                    {#if cred.failed > 0}
                      · <span class="err-txt">{cred.failed} err</span>
                    {/if}
                  </span>
                </div>
                <div class="sparkline" aria-label="Recent request buckets">
                  {#each cred.recent_requests as b}
                    {@const total = b.success + b.failed}
                    {@const okH = total > 0 ? Math.max(18, (b.success / maxBucket) * 100) : 0}
                    {@const errH = total > 0 ? Math.max(18, (b.failed / maxBucket) * 100) : 0}
                    <div
                      class="spark-col"
                      title="{b.time}: {b.success} ok, {b.failed} failed"
                    >
                      {#if b.failed > 0}
                        <div class="spark-bar err" style="height:{errH}%"></div>
                      {/if}
                      {#if b.success > 0}
                        <div class="spark-bar ok" style="height:{okH}%"></div>
                      {/if}
                      {#if total === 0}
                        <div class="spark-bar idle"></div>
                      {/if}
                    </div>
                  {/each}
                </div>
              </div>
            {/if}

            {#if cred.cooldowns.length > 0}
              <div class="cooldowns-box">
                <div class="cd-label">Active Cooldowns ({cred.cooldowns.length})</div>
                {#each cred.cooldowns as cd}
                  <div class="cd-item">
                    <span class="cd-model">{cd.model_key || cd.scope}</span>
                    <span class="cd-reason">
                      {cd.reason}{cd.http_status ? ` (${cd.http_status})` : ""}
                      {#if cd.remaining_seconds}
                        · {fmtUptime(cd.remaining_seconds)}
                      {/if}
                    </span>
                  </div>
                {/each}
              </div>
            {/if}

            {#if cliproxy.allow_manage}
              <div class="card-actions">
                <button
                  class="pill-btn sm {cred.disabled ? 'ok' : ''}"
                  type="button"
                  disabled={busyAction !== null}
                  onclick={() => onToggleCredential(cred.name, !cred.disabled)}
                >
                  {busyAction === `toggle-${cred.name}`
                    ? "Saving…"
                    : cred.disabled
                      ? "Enable"
                      : "Disable"}
                </button>
                <button
                  class="pill-btn sm"
                  type="button"
                  disabled={busyAction !== null}
                  onclick={() => onRefreshCredential(cred.name)}
                >
                  {busyAction === `refresh-${cred.name}` ? "Refreshing…" : "Refresh Token"}
                </button>
                {#if cred.cooldowns.length > 0 || cred.unavailable}
                  <button
                    class="pill-btn warn sm"
                    type="button"
                    disabled={busyAction !== null}
                    onclick={() => onResetCooldown(cred.name)}
                  >
                    {busyAction === `cooldown-${cred.name}` ? "Resetting…" : "Reset Cooldown"}
                  </button>
                {/if}
              </div>
            {/if}
          </article>
        {/each}
      </div>
    {/if}
  </div>
</main>

<style>
  .proxy-shell {
    position: fixed;
    inset: 0;
    overflow-y: auto;
    padding: 74px 20px 40px;
    background-color: var(--bg);
    background-image: radial-gradient(rgba(255, 255, 255, 0.06) 1px, transparent 1px);
    background-size: 24px 24px;
  }

  .proxy-container {
    max-width: 1340px;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    gap: 22px;
  }

  .infra-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(310px, 1fr));
    gap: 14px;
  }

  .infra-card {
    background: rgba(18, 19, 23, 0.94);
    border: 1px solid var(--border-strong);
    border-radius: 14px;
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.35);
  }

  .infra-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .infra-title-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .infra-title-row h2 {
    margin: 0;
    font-size: 15px;
    font-weight: 650;
  }

  .mono-pill {
    font-family: var(--mono);
    font-size: 11px;
    color: #cbd5e1;
    background: var(--surface-3);
    border: 1px solid var(--border);
    padding: 1px 7px;
    border-radius: 999px;
  }

  .update-pill {
    font-size: 11px;
    color: #93c5fd;
    background: rgba(59, 130, 246, 0.16);
    border: 1px solid rgba(59, 130, 246, 0.4);
    padding: 1px 7px;
    border-radius: 999px;
  }

  .infra-badge {
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    padding: 2px 8px;
    border-radius: 999px;
    background: rgba(148, 163, 184, 0.14);
    color: var(--muted);
  }

  .infra-badge.ok {
    background: rgba(16, 185, 129, 0.16);
    color: #6ee7b7;
  }

  .infra-badge.err {
    background: rgba(239, 68, 68, 0.18);
    color: #fca5a5;
  }

  .infra-meta {
    display: grid;
    grid-template-columns: 74px 1fr;
    gap: 5px 10px;
    font-size: 12.5px;
    align-items: baseline;
  }

  .infra-meta span {
    color: var(--muted);
  }

  .infra-meta code {
    font-family: var(--mono);
    font-size: 12px;
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .inline-err {
    font-size: 12px;
    color: #fca5a5;
    background: rgba(239, 68, 68, 0.12);
    border: 1px solid rgba(239, 68, 68, 0.35);
    border-radius: 8px;
    padding: 7px 10px;
  }

  .infra-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: auto;
  }

  .section-header {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 16px;
    flex-wrap: wrap;
  }

  .section-header h3 {
    margin: 0;
    font-size: 17px;
    font-weight: 650;
  }

  .section-sub {
    margin: 4px 0 0;
    font-size: 13px;
    color: var(--muted);
  }

  .summary-chips {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .empty-state {
    background: rgba(18, 19, 23, 0.9);
    border: 1px dashed var(--border-strong);
    border-radius: 14px;
    padding: 36px 24px;
    text-align: center;
    display: flex;
    flex-direction: column;
    gap: 6px;
    color: var(--muted);
  }

  .empty-state strong {
    color: var(--text);
    font-size: 15px;
  }

  .empty-state code {
    font-family: var(--mono);
    color: #cbd5e1;
  }

  .cred-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(380px, 1fr));
    gap: 16px;
  }

  .cred-card {
    background: rgba(18, 19, 23, 0.95);
    border: 1px solid var(--border-strong);
    border-radius: 15px;
    padding: 18px;
    display: flex;
    flex-direction: column;
    gap: 14px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.38);
  }

  .cred-card.disabled-card {
    opacity: 0.72;
    border-style: dashed;
  }

  .card-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
  }

  .card-id {
    display: flex;
    align-items: center;
    gap: 11px;
    min-width: 0;
  }

  .prov-icon {
    width: 38px;
    height: 38px;
    border-radius: 10px;
    border: 1px solid transparent;
    display: flex;
    align-items: center;
    justify-content: center;
    font-family: var(--mono);
    font-size: 11px;
    font-weight: 700;
    flex-shrink: 0;
  }

  .card-titles {
    min-width: 0;
  }

  .title-line {
    display: flex;
    align-items: center;
    gap: 7px;
    flex-wrap: wrap;
  }

  .title-line h4 {
    margin: 0;
    font-size: 16px;
    font-weight: 650;
  }

  .plan-pill {
    font-family: var(--mono);
    font-size: 10.5px;
    text-transform: uppercase;
    padding: 1px 7px;
    border-radius: 999px;
    background: rgba(168, 85, 247, 0.16);
    border: 1px solid rgba(168, 85, 247, 0.4);
    color: #e9d5ff;
  }

  .src-pill {
    font-family: var(--mono);
    font-size: 10px;
    text-transform: uppercase;
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--surface-3);
    color: var(--muted);
  }

  .acct-line {
    font-size: 12.5px;
    color: var(--muted);
    margin-top: 2px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .acct-line .sep {
    opacity: 0.5;
  }

  .acct-line .fname {
    font-family: var(--mono);
    font-size: 11.5px;
  }

  .state-pill {
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    padding: 3px 9px;
    border-radius: 999px;
    white-space: nowrap;
  }

  .state-pill.ok {
    background: rgba(16, 185, 129, 0.16);
    color: #6ee7b7;
  }

  .state-pill.warn {
    background: rgba(245, 158, 11, 0.18);
    color: #fcd34d;
  }

  .state-pill.limit {
    background: rgba(239, 68, 68, 0.2);
    color: #fca5a5;
  }

  .state-pill.off {
    background: rgba(148, 163, 184, 0.14);
    color: #94a3b8;
  }

  .notice-banner {
    font-size: 12px;
    line-height: 1.4;
    padding: 8px 10px;
    border-radius: 9px;
  }

  .notice-banner.err {
    background: rgba(239, 68, 68, 0.12);
    border: 1px solid rgba(239, 68, 68, 0.35);
    color: #fecaca;
  }

  .notice-banner.warn {
    background: rgba(245, 158, 11, 0.12);
    border: 1px solid rgba(245, 158, 11, 0.35);
    color: #fde68a;
  }

  .windows-wrap {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .no-windows {
    font-size: 12.5px;
    color: var(--muted);
    background: var(--surface-2);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 12px;
  }

  .window-group {
    background: #16181f;
    border: 1px solid var(--border);
    border-radius: 11px;
    padding: 12px 13px;
    display: flex;
    flex-direction: column;
    gap: 11px;
  }

  .wg-head {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-bottom: 6px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.06);
  }

  .wg-name {
    font-size: 12.5px;
    font-weight: 600;
    color: #e2e8f0;
  }

  .wg-detail {
    font-size: 11px;
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .window-row {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .w-top {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }

  .w-label {
    font-size: 13px;
    font-weight: 550;
    color: var(--text);
  }

  .w-metrics {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
    font-family: var(--mono);
    font-size: 12.5px;
  }

  .w-pct {
    font-weight: 650;
  }

  .w-rem {
    font-size: 11.5px;
    color: var(--muted);
  }

  .progress-track {
    width: 100%;
    height: 8px;
    border-radius: 999px;
    background: #252834;
    overflow: hidden;
  }

  .progress-fill {
    height: 100%;
    border-radius: 999px;
    transition: width 0.35s ease;
  }

  .w-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 11.5px;
    color: var(--muted);
  }

  .w-foot strong {
    color: #e5e7eb;
    font-family: var(--mono);
    font-weight: 600;
  }

  .w-flag {
    color: #fca5a5;
    font-weight: 600;
  }

  .extras-row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .extra-chip {
    font-size: 11.5px;
    color: var(--muted);
    background: var(--surface-2);
    border: 1px solid var(--border);
    border-radius: 7px;
    padding: 4px 8px;
  }

  .activity-box {
    background: #14161c;
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .act-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 11.5px;
  }

  .act-label {
    color: var(--muted);
    text-transform: uppercase;
    letter-spacing: 0.05em;
    font-weight: 600;
    font-size: 10.5px;
  }

  .act-stats {
    font-family: var(--mono);
    color: var(--muted);
  }

  .ok-txt {
    color: #6ee7b7;
  }

  .err-txt {
    color: #fca5a5;
  }

  .sparkline {
    display: flex;
    align-items: flex-end;
    gap: 3px;
    height: 28px;
  }

  .spark-col {
    flex: 1;
    height: 100%;
    display: flex;
    flex-direction: column;
    justify-content: flex-end;
    gap: 1px;
  }

  .spark-bar {
    width: 100%;
    border-radius: 2px;
  }

  .spark-bar.ok {
    background: rgba(16, 185, 129, 0.78);
  }

  .spark-bar.err {
    background: rgba(239, 68, 68, 0.85);
  }

  .spark-bar.idle {
    height: 2px;
    background: rgba(148, 163, 184, 0.16);
  }

  .cooldowns-box {
    background: rgba(245, 158, 11, 0.08);
    border: 1px solid rgba(245, 158, 11, 0.3);
    border-radius: 10px;
    padding: 9px 11px;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .cd-label {
    font-size: 10.5px;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    font-weight: 600;
    color: #fcd34d;
  }

  .cd-item {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    font-size: 11.5px;
    font-family: var(--mono);
  }

  .cd-model {
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .cd-reason {
    color: #fde68a;
    white-space: nowrap;
  }

  .card-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: auto;
    padding-top: 4px;
    border-top: 1px solid rgba(255, 255, 255, 0.06);
  }
</style>
