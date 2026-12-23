#!/usr/bin/env bash
# Turns a fresh Debian 13 VM into an agent worker template. Safe to run again.
set -euo pipefail
BLENDER=${BLENDER:-5.3.1}
NODE_MAJOR=${NODE_MAJOR:-26}
W=$(mktemp -d /var/tmp/devsetup.XXXX); trap 'rm -rf "$W"' EXIT; cd "$W"
sudo DEBIAN_FRONTEND=noninteractive apt-get -qq -o DPkg::Lock::Timeout=120 update
sudo DEBIAN_FRONTEND=noninteractive apt-get -qq -y install --no-install-recommends \
  build-essential clang mold cmake pkg-config libssl-dev python3-venv python3-dev git git-lfs gh jq ripgrep fd-find \
  tmux rsync unzip zip xz-utils sqlite3 htop ffmpeg imagemagick chromium xvfb \
  libgl1 libegl1 libgl1-mesa-dri libxi6 libxxf86vm1 libxfixes3 libxrender1 libxkbcommon0 libsm6 libice6 libgomp1 >/dev/null

rust() {
  curl -fsSL https://sh.rustup.rs -o rustup.sh
  sh rustup.sh -y -q --no-modify-path --default-toolchain stable --profile minimal -c clippy,rustfmt,rust-src
  ~/.cargo/bin/rustup -q toolchain install nightly --profile minimal -c clippy,rustfmt
}
bun() { curl -fsSL https://bun.sh/install -o bun.sh; SHELL=/bin/sh bash bun.sh; }
uv() { curl -fsSL https://astral.sh/uv/install.sh -o uv.sh; UV_NO_MODIFY_PATH=1 sh uv.sh; }
node() {
  local b=https://nodejs.org/dist/latest-v$NODE_MAJOR.x f
  curl -fsSL $b/SHASUMS256.txt -o node.sums
  f=$(grep -oE 'node-v[0-9.]+-linux-x64\.tar\.xz' node.sums | head -1)
  curl -fsSLO "$b/$f"; grep " $f\$" node.sums | sha256sum -c -
  sudo rm -rf /opt/node; sudo mkdir /opt/node; sudo tar -xJf "$f" -C /opt/node --strip-components=1
}
blender() {
  local f=blender-$BLENDER-linux-x64.tar.xz b=https://download.blender.org/release/Blender${BLENDER%.*}
  curl -fsSLO "$b/$f"; curl -fsSL "$b/blender-$BLENDER.sha256" | grep " $f\$" | sha256sum -c -
  sudo rm -rf /opt/blender; sudo mkdir /opt/blender; sudo tar -xJf "$f" -C /opt/blender --strip-components=1
}
pids=(); names=(rust bun uv node blender)
for n in "${names[@]}"; do ( set -e; $n ) > "$n.log" 2>&1 & pids+=($!); done
bad=0; for i in "${!pids[@]}"; do wait "${pids[$i]}" || { bad=1; echo "FAILED: ${names[$i]}"; tail -5 "${names[$i]}.log"; }; done
[ $bad = 0 ]
# Links in /usr/local/bin make everything work over plain "ssh host command" too.
sudo ln -sf ~/.cargo/bin/* ~/.bun/bin/bun ~/.bun/bin/bunx ~/.local/bin/uv ~/.local/bin/uvx ~/.local/bin/claude \
  /opt/node/bin/node /opt/node/bin/npm /opt/node/bin/npx /opt/blender/blender /usr/local/bin/
sudo ln -sf /usr/bin/fdfind /usr/local/bin/fd
mkdir -p ~/work
echo "setup done"
