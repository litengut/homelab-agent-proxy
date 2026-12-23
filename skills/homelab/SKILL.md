---
name: homelab
description: Routes Linux project builds, tests, containers, and untrusted code from a lightweight Proxmox management VM (mgmt) to disposable spare worker VMs via homelab-vm. Use at the start of any task that builds, compiles, renders, tests, hosts, or runs project commands.
---

# Homelab Agent Proxy

A Proxmox host runs a lightweight management VM (`mgmt`) plus a pool of disposable spare worker VMs cloned from a prebuilt template (`forma`).

- **`mgmt`** is a management proxy only. It runs the agent harness, `homelab-overview` dashboard, and holds a limited Proxmox API token (`~/.config/proxmox/token.env`).
- **Spare worker VMs** are switched off until claimed, then wiped and re-cloned from the template on release.
- Machine-specific details belong in `references/machines.md` (see `references/machines.example.md`).

## Live state

Run `homelab-vm list` to inspect live VM status, IPs, RAM, tags, and purposes.

## Routing rules

1. **Management only on `mgmt`:** choose workers, inspect state, transfer reviewed source, and retrieve results. Never execute project builds, tests, installers, containers, or project scripts on `mgmt`.
2. **Spare VM by default** for Linux project work: builds, tests, Docker, headless renders, and untrusted code.
3. **New VM (`homelab-vm create`)** for services that must keep running or require custom sizing. Use `--temp` for throwaway VMs.

## Forwarding project commands

```bash
homelab-vm claim --purpose "Build and test project"
# Note NAME and CODE from the claim output
worker() { homelab-vm exec --claim "$CODE" "$NAME" "$@"; }

# Transfer reviewed source (exclude secrets and build artifacts)
tar -cf - Cargo.toml Cargo.lock src | worker tar -xf -
worker cargo test

# Retrieve outputs and verify before releasing
worker cat target/release/app > ./app
homelab-vm release "$NAME" --claim "$CODE"
```

Commands start in `~/work` on the worker. Never release a spare claimed by another task without explicit user approval.

## Creating and removing VMs

```bash
homelab-vm create NAME --purpose "what it is for" [--temp] [--cores 2] [--memory 4096] [--disk 32] [--autostart]
homelab-vm remove ID NAME                    # temporary VMs tagged temp
homelab-vm remove ID NAME --user-confirmed   # non-temporary VMs (ask user first)
```

Essential VM IDs configured in `~/.config/homelab/config.toml` are protected from removal and `exec`.

## Managing CLIProxyAPI

```bash
homelab-vm proxy status                 # CT, SSH tunnel, API version, and live usage limits
homelab-vm proxy limits                 # Provider usage limits and reset countdowns
homelab-vm proxy tunnel restart         # start | stop | restart | status | install
homelab-vm proxy ct restart             # Manage the CLIProxyAPI Proxmox container
homelab-vm proxy refresh [name]         # Refresh OAuth token(s)
homelab-vm proxy reset-cooldown <name>  # Clear active cooldowns
homelab-vm proxy sync-clients           # Sync Claude Code & Codex proxy configs
```
