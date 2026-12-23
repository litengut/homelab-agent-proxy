# Homelab Project Routing (Drop-in Snippet for CLAUDE.md / AGENTS.md)

Use the `homelab` skill for project execution. The management VM (`mgmt`) is a management proxy only. It can manage Proxmox, reservations, source transfers, and result retrieval. Never run project code, installers, builds, tests, containers, dev servers, or quick project scripts on `mgmt`. Do not install project toolchains there.

For Linux project work, route through `homelab-vm`:
1. Reuse only your own active task reservation or claim a free spare with a descriptive `--purpose`.
2. Transfer reviewed source to the worker and execute via `homelab-vm exec --claim <CODE> <NAME> ...`.
3. Verify results and retrieve needed outputs before releasing your spare with `homelab-vm release <NAME> --claim <CODE>`.
4. Report the worker you used. If routing fails, stop and explain—never silently fall back to `mgmt`.
5. Never print, commit, or copy `~/.config/proxmox/token.env`.
