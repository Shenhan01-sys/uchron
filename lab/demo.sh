#!/usr/bin/env bash
# The whole story from nothing, on an x86-64 or arm64 Ubuntu 24.04 server you can throw away: with /dev/kvm, a kernel of
# 6.17 or later, sudo without a password, and 32 GiB of free disk. It installs virtax and what is missing to build, builds
# uchron and the shop, and plays `demo.py`, which takes the same arguments.
set -euo pipefail
cd "$(dirname "$0")/.."
work=${LAB_DIR:-$HOME/virtax-lab}
[ -c /dev/kvm ] || { echo "no /dev/kvm: this server cannot run virtual machines" >&2; exit 1; }

missing=()
for need in cc:build-essential curl:curl python3:python3; do
  command -v "${need%%:*}" >/dev/null || missing+=("${need#*:}")
done
if [ ${#missing[@]} -gt 0 ]; then
  sudo apt-get update -q && sudo apt-get install -yq "${missing[@]}"
fi
[ -f ~/.cargo/env ] && . ~/.cargo/env
if ! command -v cargo >/dev/null; then
  curl -fsSL --proto '=https' https://sh.rustup.rs | sh -s -- -y --profile minimal --no-modify-path
  . ~/.cargo/env
fi

echo "== uchron, the shop's parts and virtax"
lab/fetch.sh &
fetching=$!
cargo build --release
wait $fetching
[ -f "$work/env" ] || lab/install-virtax.sh
. "$work/env"
python3 lab/box.py build
python3 lab/demo.py "$@"
