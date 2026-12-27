#!/bin/bash
# Runs once inside the store's machine: OpenCart as its makers publish it, with MariaDB, nginx and PHP, a catalogue of
# 1,200 things, and uchron's clock helper beside it.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
cd "$(dirname "$0")"
# A name that cannot be looked up for a moment is no error to apt, and then it finds no package at all.
for _ in 1 2 3 4 5; do apt-get update -qq -o APT::Update::Error-Mode=any && break; sleep 5; done
apt-get install -y -qq -o Acquire::Retries=5 --no-install-recommends nginx-light mariadb-server php8.3-fpm php8.3-mysql php8.3-gd php8.3-curl \
  php8.3-mbstring php8.3-xml php8.3-zip python3 unzip iproute2 procps >/dev/null
mkdir -p /var/www /run/php && unzip -q opencart-*.zip 'upload/*' -d /var/www && mv /var/www/upload /var/www/store
cd /var/www/store
mv config-dist.php config.php && mv admin/config-dist.php admin/config.php
# The menu alone asks the database the same questions again for every page. The query cache halves what a page costs.
printf '%s\n' '[mysqld]' skip-name-resolve innodb_buffer_pool_size=512M innodb_flush_log_at_trx_commit=1 max_connections=200 \
  query_cache_type=1 query_cache_size=64M >/etc/mysql/mariadb.conf.d/90-store.cnf
install -d -o mysql -g mysql /run/mysqld
setsid mariadbd-safe >/dev/null 2>&1 </dev/null &
for i in $(seq 120); do mariadb-admin ping >/dev/null 2>&1 && break; sleep 0.5; done
mariadb -e "CREATE DATABASE store; CREATE USER store@localhost IDENTIFIED BY 'lab-only'; GRANT ALL ON store.* TO store@localhost"
php install/cli_install.php install --username admin --email admin@store.lab --password lab-only-1 --http_server http://store.lab/ \
  --language en-gb --db_driver mysqli --db_hostname localhost --db_username store --db_password lab-only --db_database store \
  --db_port 3306 --db_prefix oc_ | tail -1
# As it comes, it tidies the table of sessions after one request in five, and locks everybody out while it does.
sed -i "s/^\(\$_\['session_divisor'\] *= \).*/\11000;/" system/config/default.php && grep -q "session_divisor'\] *= 1000;" system/config/default.php
# "You need to change this to false on a live site", it says itself. Until then whatever goes wrong behind a page is printed
# into the page, and two people who look at one thing at once are enough: each of them writes its empty list of related
# things into a file and takes the other's away.
sed -i "s/^\(\$_\['error_display'\] *= \)true;/\1false;/" system/config/default.php && grep -q "error_display'\] *= false;" system/config/default.php
rm -rf install && mkdir old && cp "$OLDPWD/price.php" old/
mkdir image/catalog/lab && cp "$OLDPWD"/*.webp image/catalog/lab/
python3 "$OLDPWD/catalogue.py" | mariadb store
mariadb -N store -e "SELECT image FROM oc_product WHERE image LIKE 'catalog/lab/%'" | php "$OLDPWD/pictures.php"
chown -R www-data:www-data /var/www/store
cp "$OLDPWD/store.conf" /etc/nginx/sites-available/default
# One for every two processors: no more than two or three are ever busy at once. More of them take turns, so more memory is
# in use, and all of that is copied once after a point.
workers=$((($(nproc) + 1) / 2))
sed -i "s/^pm = .*/pm = static/; s/^pm.max_children = .*/pm.max_children = $workers/" /etc/php/8.3/fpm/pool.d/www.conf
printf 'opcache.memory_consumption=256\nopcache.max_accelerated_files=20000\nopcache.revalidate_freq=2\n' >/etc/php/8.3/fpm/conf.d/90-store.ini
php-fpm8.3 -D && nginx
cd "$OLDPWD" && setsid ./uchron-clock >/dev/null 2>&1 </dev/null &
sleep 1
nginx -v && php -v | head -1 && mariadb --version
