#!/bin/bash
# Runs once inside the forge's machine: starts an unchanged Gitea on SQLite, and uchron's clock helper beside it.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
cd "$(dirname "$0")"
# A name that cannot be looked up for a moment is no error to apt, and then it finds no package at all.
for _ in 1 2 3 4 5; do apt-get update -qq -o APT::Update::Error-Mode=any && break; sleep 5; done
apt-get install -y -qq -o Acquire::Retries=5 --no-install-recommends git ca-certificates python3 iproute2 procps >/dev/null
useradd --system --create-home --home-dir /var/lib/gitea git
mkdir -p /etc/gitea
cat >/etc/gitea/app.ini <<END
APP_NAME = Forge
RUN_USER = git
WORK_PATH = /var/lib/gitea
[server]
HTTP_PORT = 3000
ROOT_URL = http://forge.lab/
DISABLE_SSH = true
OFFLINE_MODE = true
[database]
DB_TYPE = sqlite3
[security]
INSTALL_LOCK = true
END
chown -R git:git /etc/gitea /var/lib/gitea
install -m 755 gitea-28.4.0-linux-* /usr/local/bin/gitea
cat >/usr/local/bin/forge <<'END'
#!/bin/sh
# Starts the forge, in the background and for good.
cd /var/lib/gitea && exec setsid runuser -u git -- env HOME=/var/lib/gitea /usr/local/bin/gitea web -c /etc/gitea/app.ini >>/var/log/forge.log 2>&1 </dev/null &
END
chmod +x /usr/local/bin/forge
as_git() { runuser -u git -- env HOME=/var/lib/gitea /usr/local/bin/gitea -c /etc/gitea/app.ini "$@"; }
as_git migrate >/dev/null 2>&1
as_git admin user create --admin --username owner --password lab-only-1 --email owner@lab.invalid --must-change-password=false >/dev/null
for n in 0 1 2 3 4 5 6 7; do
  as_git admin user create --username "person$n" --password lab-only-1 --email "person$n@lab.invalid" --must-change-password=false >/dev/null
done
forge
setsid ./uchron-clock >/dev/null 2>&1 </dev/null &
sleep 1
/usr/local/bin/gitea --version
