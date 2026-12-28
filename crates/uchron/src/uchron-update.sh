#!/bin/sh
# Puts the packages that lie beside it in and has every service run what they brought. An update is only on the disk until
# whoever runs the old code is started again, and until then a machine answers as if nothing had been done.
#
#   sh uchron-update.sh                    puts in ./*.deb, starts the services again that still run the old code, and ends
#                                          with 75 when something goes on running it
#   sh uchron-update.sh again [UNIT...]    puts nothing in, and only starts the same again
#
# UCHRON_RESTART is the command that starts the services again on a machine without systemd.
set -u
cd "$(dirname "$0")" || exit 1
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1 LC_ALL=C
log=$(mktemp)
trap 'rm -f "$log"' EXIT
systemd() { [ -d /run/systemd/system ]; }

fail() {
  tail -n 15 "$log"
  echo "uchron-update: $1"
  exit 1
}

# What a process is to the kernel: its parent, or the terminal it belongs to, 0 for none.
parent() { sed 's/.*) //' "/proc/$1/stat" 2>/dev/null | awk '{ print $2 }'; }
terminal() { sed 's/.*) //' "/proc/$1/stat" 2>/dev/null | awk '{ print $5 }'; }

# The shells that wait for this script to end. They began before the update and end with it, so they run nothing old for long.
waiting=" $$ "
p=$PPID
while [ "${p:-0}" -gt 1 ]; do
  case $(cat "/proc/$p/comm" 2>/dev/null) in
    sh | dash | bash | env | timeout | sudo) waiting="$waiting$p " p=$(parent "$p") ;;
    *) break ;;
  esac
done

# Every process that runs a file which is not there any more: its number, its name, its service, its terminal, and the file.
old() {
  for p in /proc/[0-9]*; do
    case $waiting in *" ${p#/proc/} "*) continue ;; esac
    file=$(readlink "$p/exe" 2>/dev/null) || continue # the kernel's own, or gone by now
    case $file in
      *' (deleted)') ;;
      *) file=$(awk '$2 ~ /x/ && / \(deleted\)$/ && $6 ~ /^\// && $6 !~ /^\/(dev\/|run\/|tmp\/|memfd:|SYSV|anon_hugepage)/ { print $6; exit }' "$p/maps" 2>/dev/null) ;;
    esac
    [ -n "$file" ] || continue
    unit=$(sed -n 's/.*\/\([^/]*\.service\)$/\1/p' "$p/cgroup" 2>/dev/null | head -n 1)
    echo "${p#/proc/} $(tr ' ' _ <"$p/comm" 2>/dev/null) ${unit:--} $(terminal "${p#/proc/}") ${file%% *}"
  done
}

# Whether somebody waits for visitors: with a socket that listens, or one that takes whatever comes. Who may not be looked
# at is taken for one that does.
serves() {
  ls "/proc/$1/fd/" >/dev/null 2>&1 || return 0
  for at in $(awk 'FNR > 1 && (FILENAME ~ /tcp/ ? $4 == "0A" : FILENAME ~ /udp/) { print $10 }
      FNR > 1 && FILENAME ~ /unix/ && $4 == "00010000" { print $7 }' \
      "/proc/$1/net/tcp" "/proc/$1/net/tcp6" "/proc/$1/net/udp" "/proc/$1/net/udp6" "/proc/$1/net/unix" 2>/dev/null); do
    for fd in "/proc/$1/fd/"*; do
      [ "$(readlink "$fd" 2>/dev/null)" != "socket:[$at]" ] || return 0
    done
  done
  return 1
}

# In a machine made from an image the first process may be the application itself. It is as old as any, and only gone with
# the machine.
first=1
case $(cat /proc/1/comm 2>/dev/null) in
  systemd | init) ;;
  *) if serves 1; then first=0; fi ;;
esac

# Who is better left alone, and named in the end: the first process, unless visitors get their answers from it, the bus the
# services meet on, uchron's own clock, and whoever is logged in, with the shell that waits for them to type. Of sshd only the service itself is started again, which
# no session notices.
others() {
  awk -v first=$first '$1 != first && $2 !~ /^(systemd|systemd-logind|\(sd-pam\)|dbus-daemon|dbus-broker|dbus-broker-lau|agetty|login|su|sudo|screen|tmux.*|uchron-clock)$/ \
    && !($2 ~ /^(sh|dash|bash|zsh|fish)$/ && $4 > 0) && !($2 ~ /^sshd/ && $3 !~ /^sshd?\.service$/)'
}
names() { awk '{ print $2 }' | sort -u | tr '\n' ' '; }

# Every service that runs, with its first process: one that has another afterwards was started again.
running() {
  systemd || return 0
  systemctl list-units --type=service --state=running --no-legend --plain | while read -r unit _; do
    echo "$unit $(systemctl show -p MainPID --value "$unit")"
  done | sort
}

restart() {
  if [ -n "$*" ]; then systemctl restart "$@" >>"$log" 2>&1 || fail "$* did not start again"; fi
  if [ -n "${UCHRON_RESTART:-}" ]; then sh -c "$UCHRON_RESTART" </dev/null >>"$log" 2>&1 || fail "it ended with $?: $UCHRON_RESTART"; fi
}

if [ "${1:-}" = again ]; then
  shift
  restart "$@"
  echo "uchron-update: only started again: ${*:-by command}"
  exit 0
fi

if [ "${1:-}" = settle ]; then
  put_in=$UCHRON_PUT_IN before=$UCHRON_BEFORE
  unset UCHRON_PUT_IN UCHRON_BEFORE
  units=
  if systemd; then
    systemctl daemon-reload >>"$log" 2>&1
    units=$(old | others | awk '$3 != "-" { print $3 }' | sort -u)
  fi
  # shellcheck disable=SC2086 # one word for each service
  restart $units
  # Whoever ends takes a moment.
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    left=$(old | others)
    [ -n "$left" ] || break
    sleep 1
  done
  again=
  if systemd; then
    again=$(running | while read -r unit pid; do echo "$before" | grep -qxF "$unit $pid" || echo "$unit"; done | tr '\n' ' ')
  fi
  echo "uchron-update: put in: ${put_in#, }"
  let_be=$(old | names)
  if [ -n "$let_be" ] && [ -z "$left" ]; then
    echo "uchron-update: until the machine starts again, the old code is still run by: $let_be"
  fi
  [ -z "$again${UCHRON_RESTART:-}" ] || echo "uchron-update: started again: ${again:-by command}"
  if [ -n "$left" ]; then
    only=
    case "$left" in "1 "*) only="(the first process of this machine, which only another machine replaces) " ;; esac
    echo "uchron-update: STILL OLD: $(echo "$left" | names)$only"
    exit 75
  fi
  exit 0
fi

put_in=
for deb in ./*.deb; do
  [ -f "$deb" ] || fail "no package lies beside it"
  package=$(dpkg-deb -f "$deb" Package) && version=$(dpkg-deb -f "$deb" Version) || fail "$deb is no package"
  had=$(dpkg-query -W -f '${Version}' "$package" 2>/dev/null)
  dpkg --compare-versions "${had:-0~}" ge "$version" || put_in="$put_in, $package ${had:-none} -> $version"
done
before=$(running)
if [ -z "$put_in" ]; then
  if [ -z "$(old | others)" ]; then
    echo "uchron-update: nothing to put in, and nothing that answers runs old code"
    let_be=$(old | names)
    [ -z "$let_be" ] || echo "uchron-update: until the machine starts again, the old code is still run by: $let_be"
    exit 0
  fi
  # Somebody put them in, and never started again what they are for.
  rm -f "$log"
  exec env UCHRON_PUT_IN="nothing new" UCHRON_BEFORE="$before" sh "$PWD/uchron-update.sh" settle
fi
by_hand=$(apt-mark showmanual)
# Without the lists that the machine has of other places: where they know the same packages apt would fetch them there, and
# a twin has no way out. What lies here is only for root to read.
apt-get -y -o DPkg::Lock::Timeout=60 -o Dir::Etc::sourcelist=/dev/null -o Dir::Etc::sourceparts=/dev/null \
  -o APT::Sandbox::User=root -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold \
  install ./*.deb </dev/null >>"$log" 2>&1 || fail "the packages did not go in"
# Naming a package makes apt believe that somebody wanted it.
for package in $(apt-mark showmanual); do
  case " $(echo $by_hand) " in *" $package "*) ;; *) apt-mark auto "$package" >>"$log" 2>&1 ;; esac
done

rm -f "$log"
# From here on by a shell that has the new files itself: this one may still hold on to the old C library.
exec env UCHRON_PUT_IN="$put_in" UCHRON_BEFORE="$before" sh "$PWD/uchron-update.sh" settle
