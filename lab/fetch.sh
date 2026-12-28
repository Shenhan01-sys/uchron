#!/usr/bin/env bash
# Fetches what the lab's shop is made of: Kanboard, and three builds of Ubuntu's nginx. 7.15 has the hole, 7.16 is the
# update Ubuntu pulled back the same day because static files turned into 404s, 7.18 is the update that works.
# With `model`, a small open model and llama.cpp too. With `store`, a real online store: OpenCart. With `forge`, what the second application is made of: Gitea 28.4.0 and its security release 28.5.0.
set -euo pipefail
cd "$(dirname "$0")"
arch=$(dpkg --print-architecture)
mkdir -p parts
# A part gets its name once all of it is there: the clock's script fetches into the same folder at the same time, and
# whoever checks the sums would otherwise find half a file.
get() { [ -f "parts/$1" ] || { curl -fsSL --retry 3 -o "parts/$1.half" "$2" && mv "parts/$1.half" "parts/$1"; }; }
if [ "${1:-shop}" = forge ]; then
  for v in 28.4.0 28.5.0; do
    get "gitea-$v-linux-$arch" "https://github.com/go-gitea/gitea/releases/download/v$v/gitea-$v-linux-$arch" &
  done
  wait
  (cd parts && sha256sum --check --ignore-missing --strict ../SHA256SUMS)
  exit
fi
if [ "${1:-shop}" = model ]; then
  # A small open model, and what it runs in. The shop it is for is fetched as well.
  b=b13735
  get "llama-$b-bin-ubuntu-x64.tar.gz" "https://github.com/ggml-org/llama.cpp/releases/download/$b/llama-$b-bin-ubuntu-x64.tar.gz" &
  get Qwen3.5-9B-Q4_K_M.gguf https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/resolve/3885219b6810b007914f3a7950a8d1b469d598a5/Qwen3.5-9B-Q4_K_M.gguf &
  wait
  (cd parts && sha256sum --check --ignore-missing --strict ../SHA256SUMS && tar -xzf "llama-$b-bin-ubuntu-x64.tar.gz")
fi
if [ "${1:-shop}" = store ]; then
  get opencart-4.1.0.4.zip https://github.com/opencart/opencart/releases/download/4.1.0.4/opencart-4.1.0.4.zip
  (cd parts && sha256sum --check --ignore-missing --strict ../SHA256SUMS)
  exit
fi
get kanboard-1.2.60.zip https://github.com/kanboard/kanboard/archive/refs/tags/v1.2.60.zip &
lp=https://launchpad.net/ubuntu/+archive/primary/+files
for v in 7.15 7.16 7.18; do
  for part in "nginx_1.24.0-2ubuntu${v}_$arch.deb" "nginx-common_1.24.0-2ubuntu${v}_all.deb"; do get "$part" "$lp/$part" & done
done
wait
(cd parts && sha256sum --check --ignore-missing --strict ../SHA256SUMS)
