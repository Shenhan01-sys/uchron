#!/bin/bash
# Runs once inside the shop's machine: installs an unchanged application, and starts uchron's clock helper beside it.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
cd "$(dirname "$0")"
# A name that cannot be looked up for a moment is no error to apt, and then it finds no package at all.
for _ in 1 2 3 4 5; do apt-get update -qq -o APT::Update::Error-Mode=any && break; sleep 5; done
apt-get install -y -qq -o Acquire::Retries=5 --no-install-recommends php8.3-fpm php8.3-sqlite3 php8.3-gd php8.3-mbstring php8.3-xml \
  php8.3-curl php8.3-zip python3 unzip iproute2 procps >/dev/null
apt-get install -y -qq -o Acquire::Retries=5 --no-install-recommends ./nginx-common_*7.15_all.deb ./nginx_*7.15_*.deb >/dev/null
mkdir -p /var/www && unzip -q kanboard-*.zip -d /var/www && mv /var/www/kanboard-* /var/www/app
printf "<?php\ndefine('API_AUTHENTICATION_TOKEN', 'lab-only-key');\n" >/var/www/app/config.php
mkdir /var/www/app/old && cp rename.php /var/www/app/old/
chown -R www-data:www-data /var/www/app
cp site.conf /etc/nginx/sites-available/default
sed -i 's/^pm = .*/pm = static/; s/^pm.max_children = .*/pm.max_children = 2/' /etc/php/8.3/fpm/pool.d/www.conf
mkdir -p /run/php && php-fpm8.3 -D && nginx
setsid ./uchron-clock >/dev/null 2>&1 </dev/null &
sleep 1
nginx -v && php -v | head -1
