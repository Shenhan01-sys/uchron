#!/usr/bin/env bash
# Fetches what the lab's shop is made of: Kanboard, and three builds of Ubuntu's nginx. 7.15 has the hole, 7.16 is the
# update Ubuntu pulled back the same day because static files turned into 404s, 7.18 is the update that works.
set -euo pipefail
cd "$(dirname "$0")"
arch=$(dpkg --print-architecture 2>/dev/null || echo "${1:?give amd64 or arm64}")
mkdir -p parts
get() { [ -f "parts/$1" ] || curl -fsSL --retry 3 -o "parts/$1" "$2"; }
get kanboard-1.2.60.zip https://github.com/kanboard/kanboard/archive/refs/tags/v1.2.60.zip &
lp=https://launchpad.net/ubuntu/+archive/primary/+files
get nginx-common_1.24.0-2ubuntu7.15_all.deb "$lp/nginx-common_1.24.0-2ubuntu7.15_all.deb" &
for v in 7.15 7.16 7.18; do get "nginx_1.24.0-2ubuntu${v}_$arch.deb" "$lp/nginx_1.24.0-2ubuntu${v}_$arch.deb" & done
wait
(cd parts && sha256sum --check --ignore-missing --strict ../SHA256SUMS)
