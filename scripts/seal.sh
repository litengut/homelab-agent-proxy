#!/usr/bin/env bash
# Last step before turning a VM into a template: removes everything that must differ between copies.
set -e
sudo docker system prune -af >/dev/null
sudo apt-get clean; rm -rf ~/.cache ~/.npm ~/.bun/install/cache ~/.cargo/registry
sudo rm -f /etc/ssh/ssh_host_* ; rm -f ~/.bash_history ~/.ssh/known_hosts
sudo cloud-init clean --logs --machine-id
sudo fstrim / ; sudo systemctl poweroff
