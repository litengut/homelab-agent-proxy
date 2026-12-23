# Homelab Agent Proxy

A Rust toolkit for running coding agents on a lightweight Proxmox management VM (`mgmt`) while isolating all project builds, tests, containers, and untrusted code on disposable Proxmox worker VMs.

## Components

This Cargo workspace provides two binaries backed by a shared `homelab-core` library and a Svelte 5 frontend embedded into `homelab-overview`:

- **`homelab-vm`** (`crates/homelab-vm`): CLI for managing a pool of spare worker VMs, forwarding commands over SSH, and managing the local CLIProxyAPI instance.
  - `list` — live table of Proxmox VMs/containers, IPs, RAM, tags, and purposes (claim codes stripped).
  - `claim` — atomically reserves a free spare VM (using `flock`), verifies host RAM headroom, boots it, clears stale SSH host keys, waits for `cloud-init`, and prints a private claim code.
  - `exec` — validates the reservation (`busy` tag + `[claim CODE]` + non-essential + worker subnet IP != `mgmt`) and `exec`s into `ssh` (`BatchMode=yes`, `StrictHostKeyChecking=yes`, `ForwardAgent=no`) in `~/work`.
  - `release` — stops, purges, and re-clones a clean linked copy of the spare from the template (preserving its MAC address).
  - `create` / `remove` / `add-spare` / `update-image` / `init-config` — full lifecycle management for Debian cloud-init VMs.
  - `proxy` — manage CLIProxyAPI end-to-end: `status`, `limits` (live upstream usage quotas), `credentials`, `enable`/`disable`, `refresh`, `reset-cooldown`, `tunnel <status|start|stop|restart|install>`, `ct <status|start|stop|restart>`, and `sync-clients`.
- **`homelab-overview`** (`crates/homelab-overview` + `frontend/`): Axum web dashboard with an embedded Svelte 5 + Vite + TypeScript frontend displaying an interactive node-graph of the management proxy, CLIProxyAPI node & live usage-limits dock, active SSH callers, spare pool, spawned VMs, host RAM/CPU/storage headroom, and a dedicated CLI Proxy management & usage-limits view. Never exposes Proxmox tokens, claim codes, or CLIProxyAPI keys/`auth_index`.

Also included:
- `scripts/pve` — minimal Proxmox API shell helper.
- `scripts/dev-setup.sh` & `scripts/seal.sh` — worker template provisioning and sealing scripts.
- `systemd/homelab-overview.service` — user systemd unit for the dashboard.
- `systemd/cliproxyapi-tunnel.service` — user systemd unit for the local CLIProxyAPI SSH tunnel.
- `skills/homelab/` — drop-in agent skill and rule snippets for Claude Code, Codex, and other agent harnesses.

## Configuration

1. Create `~/.config/proxmox/token.env` (`chmod 600`):
   ```bash
   PVE_URL=https://192.168.1.2:8006/api2/json
   PVE_TOKEN=user@pam!token-name=xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx
   ```
   Optionally place your Proxmox cluster CA certificate at `~/.config/proxmox/ca.pem`.

2. Copy [`config.example.toml`](config.example.toml) to `~/.config/homelab/config.toml` and fill in your subnet, management VM IP, SSH user, template name, and essential VM IDs. (You can also run `homelab-vm init-config > ~/.config/homelab/config.toml`.)

3. Place the SSH public keys allowed on newly created VMs in `~/.config/homelab/authorized_keys`.

## Build

Build the Svelte frontend first (embedded into `homelab-overview` at compile time via `rust-embed`), then compile the Rust workspace:

```bash
npm --prefix frontend ci
npm --prefix frontend run build
cargo build --release
```

For frontend development against a running `homelab-overview` backend on port `3774`:

```bash
npm --prefix frontend run dev
```

Compiled binaries are output to:
- `target/release/homelab-vm`
- `target/release/homelab-overview`

Install them on your management VM:
```bash
install -m 0755 target/release/homelab-vm ~/.local/bin/homelab-vm
install -m 0755 target/release/homelab-overview ~/.local/bin/homelab-overview
```

## Managing CLIProxyAPI

Configure `[cliproxy]` in `~/.config/homelab/config.toml` (keys stay in `~/.config/cliproxyapi/{management-key,key,tunnel}` with `0600` permissions), then:

```bash
homelab-vm proxy status                 # CT, SSH tunnel, version, and live usage limits
homelab-vm proxy limits                 # Live usage windows & reset times (or --json)
homelab-vm proxy credentials            # Credential health, request stats, cooldowns
homelab-vm proxy disable <name>         # Toggle credentials on/off
homelab-vm proxy enable <name>
homelab-vm proxy refresh [name]         # Refresh OAuth token(s)
homelab-vm proxy reset-cooldown <name>  # Clear active routing cooldowns
homelab-vm proxy tunnel install         # Generate & enable cliproxyapi-tunnel.service
homelab-vm proxy tunnel restart         # start | stop | restart | status
homelab-vm proxy ct restart             # Manage Proxmox LXC container (ct_vmid)
homelab-vm proxy sync-clients           # Sync ~/.claude/settings.json & ~/.codex/config.toml
```

## Typical Agent Proxy Workflow

```bash
# 1. Claim a free spare VM
homelab-vm claim --purpose "Build and test my-project"
# => Claimed lumen (VM 122), claim code a1b2c3

# 2. Forward source & commands (never run project code on mgmt)
worker() { homelab-vm exec --claim a1b2c3 lumen "$@"; }
tar -cf - Cargo.toml Cargo.lock src | worker tar -xf -
worker cargo test

# 3. Retrieve artifacts and verify before releasing
worker cat target/release/my-app > ./my-app

# 4. Wipe and return the spare to the pool
homelab-vm release lumen --claim a1b2c3
```

## Running the Overview Dashboard

```bash
homelab-overview
# or via systemd --user:
cp systemd/homelab-overview.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now homelab-overview.service
```

Environment overrides: `HOMELAB_CONFIG`, `OVERVIEW_BIND`, `OVERVIEW_PORT`, `OVERVIEW_POLL_SECONDS`.
