<script lang="ts">
  import {
    fmtGB,
    fmtIdle,
    fmtUptime,
    matchesVmSearch,
    openInT3,
    t3DesktopUrl,
    t3ThreadUrl,
    trunc,
  } from "../format";
  import type { DashboardSnapshot, GuestView } from "../types";

  let {
    data,
    viewMode,
    searchQuery,
    selectedVmid,
    drawerOpen,
    onSelectVm,
    onOpenProxy,
  }: {
    data: DashboardSnapshot;
    viewMode: "agents" | "all";
    searchQuery: string;
    selectedVmid: number | null;
    drawerOpen: boolean;
    onSelectVm: (vm: GuestView) => void;
    onOpenProxy: () => void;
  } = $props();

  let viewportEl: HTMLDivElement | undefined = $state();
  let scale = $state(1);
  let tx = $state(0);
  let ty = $state(0);
  let dragging = $state(false);
  let dragStartX = 0;
  let dragStartY = 0;
  let startTx = 0;
  let startTy = 0;
  let lastFittedMode = $state<string | null>(null);

  const leftX = 48;
  const originW = 228;
  const originH = 68;
  const rightX = 700;
  const cardW = 330;
  const cardH = 100;

  type LayoutItem =
    | { kind: "group"; label: string; x: number; y: number }
    | { kind: "empty"; text: string; x: number; y: number; h: number }
    | { kind: "vm"; vm: GuestView; x: number; y: number; h: number };

  interface OriginNode {
    id: string;
    kind: "mgmt" | "caller" | "proxy";
    hostKey?: string;
    title: string;
    sub: string;
    x: number;
    y: number;
    w: number;
    h: number;
    healthy?: boolean;
    warn?: boolean;
  }

  interface EdgeLine {
    d: string;
    stroke: string;
    strokeWidth: number;
    dash: string;
    opacity: number;
    pillX: number;
    pillY: number;
    pillText: string;
    isInUse: boolean;
    dimmed: boolean;
  }

  interface SshArrow {
    d: string;
    labelX: number;
    labelY: number;
    label: string;
  }

  const layout = $derived.by(() => {
    const h = data.host!;
    const s = data.summary!;
    const spares = data.spares || [];
    const spawned = data.spawned || [];
    const templates = data.templates || [];
    const other = data.other || [];

    const items: Array<
      | { kind: "group"; label: string }
      | { kind: "empty"; text: string }
      | { kind: "vm"; vm: GuestView }
    > = [];

    if (spares.length) {
      items.push({ kind: "group", label: `Spare Pool · ${s.spares_in_use}/${s.spares_total} in use` });
      for (const vm of spares) items.push({ kind: "vm", vm });
    }
    if (spawned.length) {
      items.push({ kind: "group", label: `Spawned Agent VMs · ${s.spawned_total}` });
      for (const vm of spawned) items.push({ kind: "vm", vm });
    } else if (viewMode === "agents") {
      items.push({ kind: "group", label: "Spawned Agent VMs · 0" });
      items.push({ kind: "empty", text: "No custom spawned VMs right now" });
    }
    if (viewMode === "all") {
      if (templates.length) {
        items.push({ kind: "group", label: `Templates · ${templates.length}` });
        for (const vm of templates) items.push({ kind: "vm", vm });
      }
      if (other.length) {
        items.push({ kind: "group", label: `Core & Other Machines · ${s.other_running} running` });
        for (const vm of other) items.push({ kind: "vm", vm });
      }
    }

    let y = 78;
    const positioned: LayoutItem[] = [];
    for (const it of items) {
      if (it.kind === "group") {
        y += positioned.length ? 16 : 0;
        positioned.push({ kind: "group", label: it.label, x: rightX, y });
        y += 24;
      } else if (it.kind === "empty") {
        positioned.push({ kind: "empty", text: it.text, x: rightX, y, h: 52 });
        y += 66;
      } else {
        positioned.push({ kind: "vm", vm: it.vm, x: rightX, y, h: cardH });
        y += cardH + 16;
      }
    }

    const totalH = Math.max(480, y + 40);
    const stageW = rightX + cardW + 60;
    const stageH = totalH;

    const mgmtName = h.mgmt_name || "mgmt";
    const externalCallers = new Map<string, string>();
    for (const p of positioned) {
      if (p.kind !== "vm") continue;
      for (const sess of p.vm.activity?.sessions || []) {
        if (sess.host && sess.host !== mgmtName && sess.host !== "local") {
          externalCallers.set(sess.host, sess.from);
        }
      }
    }

    const hasProxy = Boolean(data.cliproxy?.enabled);
    const extraCount = externalCallers.size + (hasProxy ? 1 : 0);
    const mgmtY = Math.max(88, Math.round((totalH - originH) / 2) - (extraCount > 0 ? 54 : 0));

    const origins: OriginNode[] = [
      {
        id: "origin-mgmt",
        kind: "mgmt",
        title: `${h.name} / ${mgmtName}`,
        sub: `${h.mgmt_ip || h.ip} · ${h.spare_slots_left} slots free`,
        x: leftX,
        y: mgmtY,
        w: originW,
        h: originH,
      },
    ];

    let nextLeftY = mgmtY + originH + 46;
    if (hasProxy && data.cliproxy) {
      const cp = data.cliproxy;
      const credCount = cp.credentials.length;
      const limitedCount = cp.credentials.filter(
        (c) => !c.disabled && (c.unavailable || c.windows.some((w) => w.status === "limit_reached")),
      ).length;
      const subText = cp.reachable
        ? `${credCount} provider${credCount === 1 ? "" : "s"}${cp.models_count ? ` · ${cp.models_count} models` : ""}${limitedCount ? ` · ${limitedCount} at limit` : ""}`
        : `Offline · tunnel ${cp.tunnel.active_state}`;
      origins.push({
        id: "origin-cliproxy",
        kind: "proxy",
        title: cp.version ? `CLIProxyAPI v${cp.version}` : "CLIProxyAPI",
        sub: subText,
        x: leftX,
        y: nextLeftY,
        w: originW,
        h: originH,
        healthy: cp.reachable,
        warn: cp.reachable && limitedCount > 0,
      });
      nextLeftY += originH + 34;
    }

    for (const [hostKey, label] of externalCallers.entries()) {
      origins.push({
        id: `origin-${hostKey}`,
        kind: "caller",
        hostKey,
        title: hostKey,
        sub: label,
        x: leftX,
        y: nextLeftY,
        w: originW,
        h: originH,
      });
      nextLeftY += originH + 26;
    }

    const mainOrigin = origins[0];
    const proxyOrigin = origins.find((o) => o.kind === "proxy");
    const proxyLink = proxyOrigin
      ? {
          x1: mainOrigin.x + mainOrigin.w / 2,
          y1: mainOrigin.y + mainOrigin.h,
          x2: proxyOrigin.x + proxyOrigin.w / 2,
          y2: proxyOrigin.y,
          stroke: proxyOrigin.healthy
            ? proxyOrigin.warn
              ? "#f59e0b"
              : "#10b981"
            : "#ef4444",
          dashed: !proxyOrigin.healthy,
        }
      : null;

    const edges: EdgeLine[] = [];
    const sshArrows: SshArrow[] = [];
    let sshArrowOffset = 0;

    for (const p of positioned) {
      if (p.kind !== "vm") continue;
      const vm = p.vm;
      const isActive = vm.is_busy || vm.status === "running";
      const isInUse = vm.is_agent && isActive;
      const matched = matchesVmSearch(vm, searchQuery);

      const x1 = mainOrigin.x + mainOrigin.w;
      const y1 = mainOrigin.y + mainOrigin.h / 2;
      const x2 = p.x;
      const y2 = p.y + p.h / 2;
      const dx = (x2 - x1) * 0.48;

      let stroke = "#3a3f4b";
      let dash = "5 5";
      let strokeWidth = 1.6;
      if (isInUse) {
        stroke = "#10b981";
        dash = "";
        strokeWidth = 2.4;
      } else if (isActive) {
        stroke = "#525866";
        dash = "";
        strokeWidth = 1.8;
      }

      let pillText = vm.is_spare ? "Free spare" : vm.is_template ? "Template" : "Off";
      if (isInUse) {
        if (vm.t3_thread?.title) {
          pillText = trunc(vm.t3_thread.title, 28);
        } else {
          const who = vm.claimed_by || vm.activity?.sessions?.[0]?.host || "agent";
          const shortPurpose = trunc(vm.purpose, 24);
          pillText = shortPurpose ? `${who} · ${shortPurpose}` : `In use · ${who}`;
        }
      } else if (isActive) {
        pillText = vm.ip ? `LAN · ${vm.ip}` : "Running";
      }

      const t = 0.42;
      const mt = 1 - t;
      const bx =
        mt * mt * mt * x1 +
        3 * mt * mt * t * (x1 + dx) +
        3 * mt * t * t * (x2 - dx) +
        t * t * t * x2;
      const by = mt * mt * mt * y1 + 3 * mt * mt * t * y1 + 3 * mt * t * t * y2 + t * t * t * y2;

      edges.push({
        d: `M ${x1} ${y1} C ${x1 + dx} ${y1}, ${x2 - dx} ${y2}, ${x2} ${y2}`,
        stroke,
        strokeWidth,
        dash,
        opacity: matched ? 1 : 0.16,
        pillX: Math.round(bx),
        pillY: Math.round(by),
        pillText,
        isInUse,
        dimmed: !matched,
      });

      const sessions = vm.activity?.sessions || [];
      if (isInUse && sessions.length > 0 && matched) {
        const s0 = sessions[0];
        const srcNode = origins.find((o) => o.hostKey === s0.host) || mainOrigin;
        const sx = srcNode.x + srcNode.w;
        const sy = srcNode.y + srcNode.h / 2 + 12;
        const ex = p.x - 4;
        const ey = p.y + p.h / 2 + 16;
        const elbowX = p.x - 96 - sshArrowOffset * 20;
        sshArrowOffset++;
        const labelY = Math.abs(sy - ey) < 42 ? Math.min(sy, ey) - 18 : Math.round((sy + ey) / 2);
        sshArrows.push({
          d: `M ${sx} ${sy} L ${elbowX} ${sy} L ${elbowX} ${ey} L ${ex} ${ey}`,
          labelX: elbowX,
          labelY,
          label: `SSH · ${s0.user}@${s0.host}`,
        });
      }
    }

    return {
      stageW,
      stageH: Math.max(stageH, nextLeftY + 40),
      positioned,
      origins,
      proxyLink,
      edges,
      sshArrows,
    };
  });

  export function fitView() {
    if (!viewportEl) return;
    const vw = viewportEl.clientWidth - (drawerOpen ? 360 : 0);
    const vh = viewportEl.clientHeight;
    const padX = 60;
    const padY = 90;
    const sx = (vw - padX * 2) / layout.stageW;
    const sy = (vh - padY * 2) / layout.stageH;
    scale = Math.max(0.45, Math.min(1.12, Math.min(sx, sy)));
    tx = Math.round((vw - layout.stageW * scale) / 2);
    ty = Math.round((vh - layout.stageH * scale) / 2) + 8;
  }

  $effect(() => {
    const modeKey = viewMode;
    if (viewportEl && lastFittedMode !== modeKey) {
      lastFittedMode = modeKey;
      fitView();
    }
  });

  function onPointerDown(e: PointerEvent) {
    const target = e.target as HTMLElement | null;
    if (target?.closest(".vm-node, .origin-node, button, a, input")) return;
    dragging = true;
    dragStartX = e.clientX;
    dragStartY = e.clientY;
    startTx = tx;
    startTy = ty;
  }

  function onPointerMove(e: PointerEvent) {
    if (!dragging) return;
    tx = startTx + (e.clientX - dragStartX);
    ty = startTy + (e.clientY - dragStartY);
  }

  function onPointerUp() {
    dragging = false;
  }

  function onWheel(e: WheelEvent) {
    e.preventDefault();
    if (!viewportEl) return;
    const rect = viewportEl.getBoundingClientRect();
    const mx = e.clientX - rect.left;
    const my = e.clientY - rect.top;
    const factor = e.deltaY < 0 ? 1.09 : 0.92;
    const next = Math.max(0.4, Math.min(2.0, scale * factor));
    tx = mx - (mx - tx) * (next / scale);
    ty = my - (my - ty) * (next / scale);
    scale = next;
  }

  function vmSubLine(vm: GuestView, isActive: boolean): string {
    if (isActive) return vm.purpose || vm.description || "Running";
    return vm.is_spare
      ? `Free · ${vm.cores}c · ${fmtGB(vm.memory_mb)}`
      : vm.purpose || "Off";
  }

  function vmMicroLine(vm: GuestView, isActive: boolean): string {
    if (isActive) {
      const bits: string[] = [];
      if (vm.ip) bits.push(vm.ip);
      bits.push(`${vm.cpu_pct.toFixed(0)}% CPU`);
      bits.push(`${fmtGB(vm.mem_used_mb)}/${fmtGB(vm.memory_mb)}`);
      if (vm.uptime) bits.push(`up ${fmtUptime(vm.uptime)}`);
      return bits.join(" · ");
    }
    return vm.disk_gb ? `VM ${vm.vmid} · ${vm.disk_gb} GB disk` : `${vm.type} ${vm.vmid}`;
  }
</script>

<svelte:window
  onpointermove={onPointerMove}
  onpointerup={onPointerUp}
  onresize={fitView}
/>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="viewport"
  class:dragging
  bind:this={viewportEl}
  onpointerdown={onPointerDown}
  onwheel={onWheel}
>
  <div
    class="stage"
    style="width:{layout.stageW}px;height:{layout.stageH}px;transform:translate({tx}px, {ty}px) scale({scale})"
  >
    <svg class="edges" width={layout.stageW} height={layout.stageH}>
      <defs>
        <marker
          id="arrow-white"
          viewBox="0 0 10 10"
          refX="7"
          refY="5"
          markerWidth="6"
          markerHeight="6"
          orient="auto-start-reverse"
        >
          <path d="M 0 1.5 L 8.5 5 L 0 8.5 z" fill="#f3f4f6" />
        </marker>
      </defs>

      {#if layout.proxyLink}
        <line
          x1={layout.proxyLink.x1}
          y1={layout.proxyLink.y1}
          x2={layout.proxyLink.x2}
          y2={layout.proxyLink.y2}
          stroke={layout.proxyLink.stroke}
          stroke-width="2"
          stroke-dasharray={layout.proxyLink.dashed ? "5 5" : undefined}
        />
      {/if}

      {#each layout.edges as edge}
        <path
          d={edge.d}
          fill="none"
          stroke={edge.stroke}
          stroke-width={edge.strokeWidth}
          stroke-dasharray={edge.dash || undefined}
          opacity={edge.opacity}
        />
      {/each}

      {#each layout.sshArrows as arrow}
        <path
          d={arrow.d}
          fill="none"
          stroke="#f3f4f6"
          stroke-width="2.6"
          stroke-linejoin="round"
          marker-end="url(#arrow-white)"
          opacity="0.92"
        />
      {/each}
    </svg>

    <div class="col-label" style="left:{leftX}px;top:24px;">Control &amp; Proxy</div>
    <div class="col-label" style="left:{rightX}px;top:24px;">
      {viewMode === "agents" ? "Spare & Spawned VMs" : "Proxmox Environments"}
    </div>

    {#each layout.origins as o (o.id)}
      {#if o.kind === "proxy"}
        <button
          class="origin-node proxy-origin"
          class:proxy-warn={o.warn}
          class:proxy-err={!o.healthy}
          type="button"
          style="left:{o.x}px;top:{o.y}px;width:{o.w}px;height:{o.h}px;"
          onclick={onOpenProxy}
        >
          <svg class="origin-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8">
            <path d="M12 2v4M12 18v4M4.93 4.93l2.83 2.83M16.24 16.24l2.83 2.83M2 12h4M18 12h4M4.93 19.07l2.83-2.83M16.24 7.76l2.83-2.83"></path>
            <circle cx="12" cy="12" r="3"></circle>
          </svg>
          <div class="origin-text">
            <div class="origin-title">
              <span>{o.title}</span>
              <span
                class="dot-live"
                class:warn={o.warn}
                class:err={!o.healthy}
              ></span>
            </div>
            <div class="origin-sub">{o.sub}</div>
          </div>
        </button>
      {:else}
        <div
          class="origin-node"
          style="left:{o.x}px;top:{o.y}px;width:{o.w}px;height:{o.h}px;"
        >
          {#if o.kind === "mgmt"}
            <svg class="origin-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8">
              <rect x="3" y="4" width="18" height="16" rx="2"></rect>
              <path d="M3 9h18M8 14l2 2-2 2M13 18h3"></path>
            </svg>
          {:else}
            <svg class="origin-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8">
              <rect x="2" y="4" width="20" height="13" rx="2"></rect>
              <path d="M2 20h20"></path>
            </svg>
          {/if}
          <div class="origin-text">
            <div class="origin-title">{o.title}</div>
            <div class="origin-sub">{o.sub}</div>
          </div>
        </div>
      {/if}
    {/each}

    {#each layout.edges as edge}
      <div
        class="edge-pill"
        class:active={edge.isInUse}
        class:dimmed={edge.dimmed}
        style="left:{edge.pillX}px;top:{edge.pillY}px;"
      >
        {#if edge.isInUse}
          <span class="bars-ico">
            <i style="height:4px"></i>
            <i style="height:6px"></i>
            <i style="height:8px"></i>
            <i style="height:10px"></i>
          </span>
        {/if}
        <span>{edge.pillText}</span>
      </div>
    {/each}

    {#each layout.sshArrows as arrow}
      <div
        class="edge-pill ssh-badge"
        style="left:{arrow.labelX}px;top:{arrow.labelY}px;"
      >
        <span class="bars-ico">
          <i style="height:4px"></i>
          <i style="height:6px"></i>
          <i style="height:8px"></i>
          <i style="height:10px"></i>
        </span>
        <span>{arrow.label}</span>
      </div>
    {/each}

    {#each layout.positioned as p}
      {#if p.kind === "group"}
        <div class="group-label" style="left:{p.x}px;top:{p.y}px;">{p.label}</div>
      {:else if p.kind === "empty"}
        <div
          class="vm-node offline empty-node"
          style="left:{p.x}px;top:{p.y}px;width:{cardW}px;height:{p.h}px;"
        >
          <div class="vm-info">
            <div class="vm-sub" style="margin:0">{p.text}</div>
          </div>
        </div>
      {:else}
        {@const vm = p.vm}
        {@const isActive = vm.is_busy || vm.status === "running"}
        {@const matched = matchesVmSearch(vm, searchQuery)}
        {@const threadWeb = vm.t3_thread ? t3ThreadUrl(data.host, vm.t3_thread) : null}
        {@const threadApp = vm.t3_thread ? t3DesktopUrl(data.host, vm.t3_thread) : ""}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div
          class="vm-node"
          class:offline={!isActive}
          class:selected={selectedVmid === vm.vmid}
          class:dimmed={!matched}
          style="left:{p.x}px;top:{p.y}px;width:{cardW}px;height:{p.h}px;"
          onclick={() => onSelectVm(vm)}
        >
          <div class="vm-icon-wrap">
            {#if vm.is_template}
              <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8">
                <rect x="3" y="3" width="18" height="18" rx="3" stroke-dasharray="3 2"></rect>
                <path d="M8 12h8M12 8v8"></path>
              </svg>
            {:else if vm.type === "CT"}
              <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8">
                <path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z"></path>
                <path d="m3.3 7 8.7 5 8.7-5M12 22V12"></path>
              </svg>
            {:else}
              <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8">
                <rect x="2" y="3" width="20" height="8" rx="2"></rect>
                <rect x="2" y="13" width="20" height="8" rx="2"></rect>
                <line x1="6" y1="7" x2="6.01" y2="7"></line>
                <line x1="6" y1="17" x2="6.01" y2="17"></line>
              </svg>
            {/if}
            <span class="status-dot" class:on={isActive}></span>
          </div>

          <div class="vm-info">
            <div class="vm-head">
              <span class="vm-name">{vm.name}</span>
              {#if vm.latin}
                <span class="vm-latin">{vm.latin}</span>
              {/if}
              {#if data.cliproxy?.ct_vmid === vm.vmid}
                <span class="tag-mini proxy">Proxy</span>
              {/if}
              {#if vm.is_idle_stale}
                <span class="tag-mini idle">Idle {fmtIdle(vm.idle_seconds)}</span>
              {/if}
              {#if vm.has_gpu}
                <span class="tag-mini gpu">GPU</span>
              {/if}
              {#if vm.is_temp}
                <span class="tag-mini temp">Temp</span>
              {/if}
              {#if vm.is_template}
                <span class="tag-mini tpl">Tpl</span>
              {/if}
            </div>
            <div class="vm-sub">{vmSubLine(vm, isActive)}</div>
            <div class="vm-micro">{vmMicroLine(vm, isActive)}</div>
            {#if vm.t3_thread}
              <div class="vm-thread-row">
                <a
                  class="vm-thread-pill"
                  href={threadApp || threadWeb || "#"}
                  onclick={(e) => openInT3(e, threadApp, threadWeb)}
                  title="Open in T3 Code desktop app (or browser): {vm.t3_thread.title}"
                >
                  <span>{trunc(vm.t3_thread.title, 28)}</span>
                  <span>↗</span>
                </a>
              </div>
            {/if}
          </div>

          <button class="vm-action" type="button" title="Inspect {vm.name}">+</button>
        </div>
      {/if}
    {/each}
  </div>
</div>

<div class="legend">
  <span class="legend-item"><span class="line-swatch inuse"></span> In use</span>
  <span class="legend-item"><span class="line-swatch standby"></span> Running</span>
  <span class="legend-item"><span class="line-swatch offline"></span> Free / Off</span>
  <span class="legend-item"><span class="line-swatch link"></span> Active SSH</span>
</div>

<div class="zoom-controls">
  <button type="button" title="Zoom out" onclick={() => (scale = Math.max(0.4, scale / 1.15))}>
    −
  </button>
  <button type="button" title="Zoom in" onclick={() => (scale = Math.min(2.0, scale * 1.15))}>
    +
  </button>
  <button type="button" title="Fit to screen" onclick={fitView}>⛶</button>
</div>

<style>
  .viewport {
    position: fixed;
    inset: 0;
    background-color: var(--bg);
    background-image: radial-gradient(rgba(255, 255, 255, 0.085) 1px, transparent 1px);
    background-size: 24px 24px;
    cursor: grab;
    overflow: hidden;
    user-select: none;
  }

  .viewport.dragging {
    cursor: grabbing;
  }

  .stage {
    position: absolute;
    left: 0;
    top: 0;
    transform-origin: 0 0;
    will-change: transform;
  }

  .edges {
    position: absolute;
    left: 0;
    top: 0;
    overflow: visible;
    pointer-events: none;
  }

  .col-label {
    position: absolute;
    font-size: 13.5px;
    font-weight: 500;
    color: var(--muted);
    letter-spacing: 0.01em;
  }

  .origin-node {
    position: absolute;
    background: #141519;
    border: 1px solid var(--border-strong);
    border-radius: 999px;
    padding: 14px 20px;
    display: flex;
    align-items: center;
    gap: 12px;
    box-shadow: 0 8px 28px rgba(0, 0, 0, 0.45);
    color: var(--text);
    text-align: left;
    transition: border-color 0.15s, background 0.15s;
  }

  .origin-node.proxy-origin {
    cursor: pointer;
    border-color: rgba(16, 185, 129, 0.5);
  }

  .origin-node.proxy-origin:hover {
    border-color: rgba(16, 185, 129, 0.85);
    background: #161b1d;
  }

  .origin-node.proxy-warn {
    border-color: rgba(245, 158, 11, 0.55);
  }

  .origin-node.proxy-err {
    border-color: rgba(239, 68, 68, 0.55);
  }

  .origin-icon {
    width: 22px;
    height: 22px;
    color: #d1d5db;
    flex-shrink: 0;
  }

  .origin-text {
    min-width: 0;
    flex: 1;
  }

  .origin-title {
    font-size: 14px;
    font-weight: 600;
    line-height: 1.2;
    display: flex;
    align-items: center;
    gap: 7px;
    white-space: nowrap;
  }

  .origin-sub {
    font-size: 11.5px;
    color: var(--muted);
    font-family: var(--mono);
    margin-top: 2px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .group-label {
    position: absolute;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: #5b6170;
    font-weight: 600;
  }

  .vm-node {
    position: absolute;
    background: #121317;
    border: 1px solid var(--border-strong);
    border-radius: 14px;
    padding: 14px 16px;
    display: flex;
    align-items: center;
    gap: 13px;
    cursor: pointer;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.35);
    transition: border-color 0.15s, background 0.15s, opacity 0.2s;
  }

  .vm-node:hover {
    border-color: #555c6d;
    background: #16181e;
  }

  .vm-node.empty-node {
    cursor: default;
  }

  .vm-node.selected {
    border-color: var(--blue);
    box-shadow: 0 0 0 1px var(--blue), 0 10px 28px rgba(0, 0, 0, 0.45);
  }

  .vm-node.offline {
    border-style: dashed;
    border-color: #2b2e37;
    background: rgba(18, 19, 23, 0.72);
  }

  .vm-node.offline:hover {
    border-color: #444957;
  }

  .vm-node.dimmed {
    opacity: 0.22;
  }

  .vm-icon-wrap {
    position: relative;
    width: 34px;
    height: 34px;
    display: flex;
    align-items: center;
    justify-content: center;
    color: #cbd5e1;
    flex-shrink: 0;
  }

  .vm-node.offline .vm-icon-wrap {
    color: var(--dim);
  }

  .status-dot {
    position: absolute;
    right: 1px;
    bottom: 1px;
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: var(--dim);
    border: 2px solid #121317;
  }

  .status-dot.on {
    background: var(--green);
    box-shadow: 0 0 8px rgba(16, 185, 129, 0.7);
  }

  .vm-info {
    flex: 1;
    min-width: 0;
  }

  .vm-head {
    display: flex;
    align-items: baseline;
    gap: 6px;
    flex-wrap: nowrap;
    overflow: hidden;
  }

  .vm-name {
    font-size: 15px;
    font-weight: 600;
    color: var(--text);
    white-space: nowrap;
  }

  .vm-node.offline .vm-name {
    color: #b4b9c5;
  }

  .vm-latin {
    font-size: 12px;
    color: var(--muted);
    font-style: italic;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .tag-mini {
    font-size: 10px;
    font-weight: 600;
    padding: 1px 6px;
    border-radius: 999px;
    text-transform: uppercase;
    letter-spacing: 0.03em;
    flex-shrink: 0;
  }

  .tag-mini.proxy {
    background: rgba(6, 182, 212, 0.18);
    color: #67e8f9;
  }

  .tag-mini.gpu {
    background: rgba(168, 85, 247, 0.18);
    color: #d8b4fe;
  }

  .tag-mini.temp {
    background: rgba(245, 158, 11, 0.18);
    color: #fcd34d;
  }

  .tag-mini.idle {
    background: rgba(245, 158, 11, 0.2);
    color: #fcd34d;
  }

  .tag-mini.tpl {
    background: rgba(148, 163, 184, 0.14);
    color: #94a3b8;
  }

  .vm-sub {
    font-size: 12.5px;
    color: var(--muted);
    margin-top: 2px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .vm-micro {
    font-size: 11px;
    color: #6b7280;
    font-family: var(--mono);
    margin-top: 3px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .vm-thread-row {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 4px;
    min-width: 0;
  }

  .vm-thread-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 100%;
    padding: 2px 8px;
    border-radius: 999px;
    background: rgba(59, 130, 246, 0.14);
    border: 1px solid rgba(59, 130, 246, 0.4);
    color: #bfdbfe;
    font-size: 11.5px;
    font-weight: 500;
    text-decoration: none;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .vm-thread-pill:hover {
    background: rgba(59, 130, 246, 0.28);
    border-color: rgba(96, 165, 250, 0.75);
    color: #fff;
  }

  .vm-thread-pill span {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .vm-action {
    width: 28px;
    height: 28px;
    border-radius: 50%;
    background: var(--blue);
    color: #fff;
    border: none;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 17px;
    line-height: 1;
    cursor: pointer;
    flex-shrink: 0;
  }

  .vm-action:hover {
    background: var(--blue-hover);
  }

  .vm-node.offline .vm-action {
    background: #232630;
    color: var(--muted);
  }

  .edge-pill {
    position: absolute;
    transform: translate(-50%, -50%);
    background: #0d0f13;
    border: 1px solid var(--border);
    border-radius: 999px;
    padding: 4px 12px;
    font-size: 12px;
    font-weight: 500;
    color: var(--muted);
    white-space: nowrap;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    pointer-events: none;
    max-width: 230px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .edge-pill.active {
    border-color: rgba(16, 185, 129, 0.65);
    color: #e2fbe8;
    background: #0b1411;
  }

  .edge-pill.ssh-badge {
    border-color: rgba(255, 255, 255, 0.22);
    background: #17191f;
    color: #f3f4f6;
    font-size: 11.5px;
    padding: 3px 10px;
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.5);
  }

  .edge-pill.dimmed {
    opacity: 0.18;
  }

  .bars-ico {
    display: inline-flex;
    align-items: flex-end;
    gap: 1.5px;
    height: 10px;
  }

  .bars-ico i {
    display: block;
    width: 2px;
    background: #cbd5e1;
    border-radius: 1px;
  }

  .legend {
    position: fixed;
    left: 18px;
    bottom: 14px;
    display: flex;
    align-items: center;
    gap: 16px;
    font-size: 12px;
    color: var(--muted);
    background: rgba(8, 9, 12, 0.82);
    padding: 6px 12px;
    border-radius: 8px;
    backdrop-filter: blur(6px);
    z-index: 20;
  }

  .legend-item {
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }

  .line-swatch {
    width: 18px;
    height: 2px;
    display: inline-block;
    border-radius: 2px;
  }

  .line-swatch.inuse {
    background: var(--green);
  }

  .line-swatch.standby {
    background: #525866;
  }

  .line-swatch.offline {
    border-top: 2px dashed #474d5a;
    height: 0;
  }

  .line-swatch.link {
    width: 0;
    height: 0;
    border-top: 4px solid transparent;
    border-bottom: 4px solid transparent;
    border-right: 12px solid #e5e7eb;
  }

  .zoom-controls {
    position: fixed;
    right: 18px;
    bottom: 14px;
    display: flex;
    align-items: center;
    background: rgba(18, 19, 23, 0.92);
    border: 1px solid var(--border);
    border-radius: 10px;
    overflow: hidden;
    z-index: 20;
    backdrop-filter: blur(8px);
  }

  .zoom-controls button {
    background: transparent;
    border: none;
    color: var(--muted);
    width: 34px;
    height: 32px;
    font-size: 15px;
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .zoom-controls button:hover {
    background: var(--surface-2);
    color: var(--text);
  }

  .zoom-controls button + button {
    border-left: 1px solid var(--border);
  }
</style>
