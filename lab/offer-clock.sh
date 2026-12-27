#!/usr/bin/env bash
# Has this cluster offer uchron's clock helper as a guest service, as whoever runs a cluster would: a program in an image,
# the image in a registry, and five lines in cluster.toml. The registry is a small one on this server; a real one does as
# well. install-virtax.sh runs this before it brings the cluster up. Running it by itself brings a cluster up to date.
set -euo pipefail
cd "$(dirname "$0")/.."
work=${LAB_DIR:-$HOME/virtax-lab}
arch=$(uname -m)
case $arch in x86_64) tool=x86_64 ;; aarch64) tool=arm64 ;; *) echo "no virtax for $arch" >&2; exit 1 ;; esac
addr=$(ip -4 route get 1.1.1.1 | awk '{for(i=1;i<NF;i++) if($i=="src") print $(i+1)}' | tail -1)
registry=$addr:5000

# It runs in whatever machine it is given to, so it brings all it needs.
program=target/$arch-unknown-linux-musl/release/uchron-guest
if [ ! -f "$program" ]; then
  rustup target add "$arch-unknown-linux-musl"
  cargo build --release -p uchron-guest --target "$arch-unknown-linux-musl"
fi

archive=go-containerregistry_Linux_$tool.tar.gz
mkdir -p lab/parts "$work/registry"
# It gets its name once all of it is there, as fetch.sh checks the sums of this folder at the same time.
[ -f "lab/parts/$archive" ] || { curl -fsSL --retry 3 -o "lab/parts/$archive.half" \
  "https://github.com/google/go-containerregistry/releases/download/v0.20.2/$archive" && mv "lab/parts/$archive.half" "lab/parts/$archive"; }
(cd lab/parts && grep " $archive\$" ../SHA256SUMS | sha256sum --check --strict)
tar -C "$work/registry" -xzf "lab/parts/$archive" crane
crane=$work/registry/crane
if ! curl -sf "http://$registry/v2/" >/dev/null; then
  setsid "$crane" registry serve --address "$registry" --disk "$work/registry" >"$work/registry/log" 2>&1 </dev/null &
  for _ in $(seq 50); do curl -sf "http://$registry/v2/" >/dev/null && break; sleep 0.2; done
fi

packed=$(mktemp)
trap 'rm -f "$packed"' EXIT
tar --owner=0 --group=0 -C "$(dirname "$program")" -cf "$packed" uchron-guest
tag=$(sha256sum "$program" | cut -c1-12)
"$crane" append --insecure -f "$packed" -t "$registry/uchron/clock:$tag" >/dev/null
"$crane" mutate --insecure "$registry/uchron/clock:$tag" --entrypoint=/uchron-guest -t "$registry/uchron/clock:$tag" >/dev/null

cd "$work"
if grep -q '^name = "uchron-clock"' cluster.toml; then
  sed -i "s|^image = \".*/uchron/clock:.*\"|image = \"$registry/uchron/clock:$tag\"|" cluster.toml
else
  cat >>cluster.toml <<END

[[cluster.guest_services]]
name = "uchron-clock"
image = "$registry/uchron/clock:$tag"
command = ["/uchron-guest"]
hooks = []
END
fi
[ "${1:-}" = before-up ] || "./virtax-install-linux-$arch" up cluster.toml
