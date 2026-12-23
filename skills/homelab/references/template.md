# Updating the Spare VM Template

Spares are linked clones of the configured template (default: `forma`). To update the tools baked into all spares when all spares are free:

1. Edit `scripts/dev-setup.sh`.
2. `homelab-vm create forma-next --purpose "Template for spare agent VMs" --cores 6 --memory 6144 --disk 60`
3. `ssh <ssh_user>@<ADDRESS> 'bash -s' < scripts/dev-setup.sh` and verify the installed tools.
4. `ssh <ssh_user>@<ADDRESS> 'bash -s' < scripts/seal.sh` to strip SSH host keys, machine-id, and caches, then power off.
5. Convert to a template via `pve POST /nodes/<node>/qemu/<NEWID>/template`, rename the old template to `forma-old`, and rename the new one to `forma` with `protection=1`.
6. Claim and release each spare once to re-clone from the new template.
7. Remove `forma-old` once verified.
