# Machines (Example)

Copy to `machines.md` (gitignored if kept private) and document your local homelab inventory. Run `homelab-vm list` for live state.

## Core

| ID | Name | Address | Role |
|---|---|---|---|
| VM 106 | `mgmt` | 192.168.1.10 | Management proxy: agent harness, `homelab-vm`, `homelab-overview` |
| CT 110 | `tailscale` | 192.168.1.11 | Optional Tailscale subnet router |

## Spare Worker Pool

| ID | Name | Role |
|---|---|---|
| VM 111 | `forma` | Linked-clone template (never started or removed while spares exist) |
| VM 121 | `faber` | Spare worker VM |
| VM 122 | `lumen` | Spare worker VM |
| VM 123 | `silva` | Spare worker VM |
