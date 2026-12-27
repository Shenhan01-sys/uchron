#!/bin/bash
# Runs once inside the machine of the database, when the shop has one of its own.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
cd "$(dirname "$0")"
for _ in 1 2 3 4 5; do apt-get update -qq -o APT::Update::Error-Mode=any && break; sleep 5; done
apt-get install -y -qq -o Acquire::Retries=5 --no-install-recommends mariadb-server iproute2 procps python3 >/dev/null
printf '%s\n' '[mysqld]' bind-address=0.0.0.0 innodb_buffer_pool_size=64M performance_schema=off >/etc/mysql/mariadb.conf.d/90-lab.cnf
install -d -o mysql -g mysql /run/mysqld
setsid mariadbd-safe >/dev/null 2>&1 </dev/null &
for _ in $(seq 120); do mariadb-admin ping >/dev/null 2>&1 && break; sleep 0.5; done
mariadb -e "CREATE DATABASE kanboard CHARACTER SET utf8mb4; CREATE USER shop@'%' IDENTIFIED BY 'lab-only'; GRANT ALL ON kanboard.* TO shop@'%'"
setsid ./uchron-clock >/dev/null 2>&1 </dev/null &
sleep 1
mariadb --version
