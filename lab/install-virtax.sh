#!/usr/bin/env bash
# Installs one node of virtax on this server, for the lab. Use a server you can throw away: the installer adds kernel
# modules and systemd units. Checked against the release's own SHA256SUMS.
set -euo pipefail
releases=https://storage.googleapis.com/virtax-releases
version=${VIRTAX_VERSION:-0.1.29}
work=${LAB_DIR:-$HOME/virtax-lab}
here=$(cd "$(dirname "$0")" && pwd)
arch=$(uname -m)

pool=${POOL_SIZE:-12GiB}
[ -c /dev/kvm ] || { echo "no /dev/kvm: this server cannot run virtual machines" >&2; exit 1; }
# virtax builds a kernel module here, and its own memory needs a kernel that Ubuntu 24.04 does not start out with.
kernel=$(uname -r)
[ "$(printf '6.17\n%s\n' "$kernel" | sort -V | head -1)" = 6.17 ] || {
  echo "kernel $kernel: virtax needs 6.17 or later. On Ubuntu 24.04: sudo apt install linux-generic-hwe-24.04, and restart" >&2
  exit 1
}
# Below 20 GiB free, virtax holds back every write of its machines, and they stop at their first one without a word. The
# pool is a file that takes only the room it uses, and virtax keeps half of a small pool for itself.
free=$(df --output=avail -BG / | tail -1 | tr -dc 0-9)
[ "$free" -ge $((20 + ${pool%GiB} / 2)) ] || { echo "only $free GiB of the disk is free: virtax keeps 20, and the lab needs half of $pool" >&2; exit 1; }
sudo -n true
read -r card addr < <(ip -4 route get 1.1.1.1 | awk '{for(i=1;i<NF;i++){if($i=="dev")d=$(i+1);if($i=="src")s=$(i+1)}} END{print d,s}')

echo "== the installer reaches this server over ssh"
mkdir -p ~/.ssh "$work" && chmod 700 ~/.ssh
[ -f ~/.ssh/id_ed25519 ] || ssh-keygen -q -t ed25519 -N '' -f ~/.ssh/id_ed25519
grep -qxF "$(cat ~/.ssh/id_ed25519.pub)" ~/.ssh/authorized_keys 2>/dev/null || cat ~/.ssh/id_ed25519.pub >>~/.ssh/authorized_keys
chmod 600 ~/.ssh/authorized_keys
answers() { ssh-keyscan -H "$addr" 2>/dev/null | grep -q .; }
if ! answers; then
  command -v sshd >/dev/null || sudo apt-get install -yq openssh-server
  sudo systemctl start ssh && sleep 1
  answers || { echo "nothing answers ssh on $addr, port 22, and the installer of virtax comes in that way" >&2; exit 1; }
fi
ssh-keyscan -H "$addr" >>~/.ssh/known_hosts 2>/dev/null
ssh -o BatchMode=yes "$USER@$addr" 'sudo -n true'

echo "== machines may reach the network"
sudo sysctl -qw net.ipv4.conf.all.rp_filter=2
if command -v iptables >/dev/null; then
  sudo iptables -I FORWARD -s 10.64.0.0/10 -j ACCEPT
  sudo iptables -I FORWARD -d 10.64.0.0/10 -m conntrack --ctstate RELATED,ESTABLISHED -j ACCEPT
fi

echo "== virtax $version for $arch"
cd "$work"
installer=virtax-install-linux-$arch
# Where a server cannot reach them for a moment, it tries again.
get() { curl -fsSL --connect-timeout 20 --retry 5 --retry-all-errors -o "$1" "$releases/$2"; }
get SHA256SUMS "releases/$version/SHA256SUMS"
get "$installer" "releases/$version/$installer"
grep " $installer\$" SHA256SUMS | sha256sum -c -
chmod +x "$installer"
if [ ! -f cluster.toml ]; then
  "./$installer" init --example single-node
  sed -i -e "s/ubuntu@192\.0\.2\.10/$USER@$addr/" -e "s/192\.0\.2\.10/$addr/g" \
    -e "s/^version = \"latest\"/version = \"$version\"/" -e "s/^outside = .*/outside = \"$card\"/" -e "s/^size = .*/size = \"$pool\"/" cluster.toml
fi
[ -z "${OFFER_CLOCK:-}" ] || "$here/offer-clock.sh" before-up
"./$installer" up cluster.toml
get install-vx.sh install-vx.sh
for try in 1 2 3; do
  VIRTAX_VERSION=$version sh install-vx.sh && break
  [ "$try" -lt 3 ]
  sleep 10
done

umask 077
cat >env <<END
export PATH="\$HOME/.local/bin:\$PATH"
export VIRTAX_API=$addr
export VIRTAX_API_KEY="\$(cat $work/.virtax-state/api-key)"
END
. ./env
vx version
vx node list
