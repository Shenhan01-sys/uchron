#!/bin/sh
# What security updates a machine lacks, by its own apt. Runs in a copy of the machine that has no way out, so whatever
# apt needs is carried in: `ask` tells what that is, `count` works with it, and `ordinary`, `with` and `open` tell more.
set -eu
export LC_ALL=C
here=$(pwd) etc=${ETC:-/etc}

# Settings of ours alone. The machine's own could allow lists that nobody signed, or run something after an update. Its
# keys, its pins and what it has installed are its own. The clock may stand in the past, where today's list is "not valid
# yet": whoever fetched the list looks at its date instead.
settings() {
  mkdir -p "$1/none" "$1/lists/partial" "$1/cache/archives/partial" "$1/log"
  cat >"$1/conf" <<CONF
Dir::Etc::main "/dev/null";
Dir::Etc::parts "$1/none";
Dir::Etc::sourcelist "$here/$2";
Dir::Etc::sourceparts "$1/none";
Dir::State::lists "$1/lists";
Dir::Cache "$1/cache";
Dir::Cache::srcpkgcache "";
Dir::Log "$1/log";
Acquire::Check-Date "false";
Acquire::Languages "none";
Acquire::AllowInsecureRepositories "false";
Acquire::AllowWeakRepositories "false";
APT::Get::AllowUnauthenticated "false";
APT::Update::Error-Mode "any";
APT::Sandbox::User "root";
APT::Install-Recommends "false";
APT::Get::Always-Include-Phased-Updates "true";
CONF
  export APT_CONFIG="$1/conf"
}

# Reads the lists named in the file $2. An apt that is too old to know an error mode goes on without a list it could not
# read or did not believe, and then finds nothing missing. So every one of them has to be there.
read_lists() {
  sed -i "s,file:HERE/,file:$here/," "$here/$2"
  settings "$here/$1" "$2"
  apt-get -q update >"$here/$1/said" 2>&1 || { cat "$here/$1/said"; exit 1; }
  has=$(apt-get indextargets --format '$(FILENAME)' 'Created-By: Packages' | wc -l)
  wants=$(grep -c '^deb ' "$here/$2") # a line for each
  [ "$has" -ge "$wants" ] || { cat "$here/$1/said"; echo "apt read $has lists of $wants"; exit 1; }
}

# Never takes anything off the machine, but puts in what an update newly needs.
upgrade() { apt-get -s -o Debug::NoLocking=1 "$@" upgrade --with-new-pkgs; }

case $1 in
ask)
  command -v apt-get >/dev/null && command -v dpkg-query >/dev/null || { echo "this machine has no apt"; exit 1; }
  . "$etc/os-release"
  echo "system ${ID:-unknown} ${VERSION_CODENAME:-unknown}"
  mkdir -p "$here/nothing/partial"
  # Without a list at hand apt names all it would fetch, whichever way its sources are written. A password stays here.
  apt-get -o Dir::State::lists="$here/nothing" update --print-uris >"$here/uris"
  sed -n "s/^'\([^']*\)'.*/\1/p" "$here/uris" | sort -u | sed -n '
    /^[a-z+]*:\/\/[^/]*@/!{s/^/from /p;d;}
    s/.*\/dists\/\(.*\)\/InRelease$/private \1/p; t
    s/.*\/InRelease$/private/p'
  # Which key a source asks for, by its address and its suite, in both ways that sources are written.
  {
  for f in "$etc"/apt/sources.list "$etc"/apt/sources.list.d/*.list; do
    [ -f "$f" ] && sed -n 's/^[[:space:]]*deb[[:space:]]*\[[^]]*signed-by=\([^] ]*\)[^]]*\][[:space:]]\{1,\}\([^@[:space:]]*\)[[:space:]]\{1,\}\([^[:space:]]*\).*/key \2 \3 \1/p' "$f"
  done
  for f in "$etc"/apt/sources.list.d/*.sources; do
    [ -f "$f" ] && sed 's/^#.*//; /^[^[:space:]]/!s/^[[:space:]]\{1,\}$//' "$f" | awk '
      function tell(   i, j, n, m, s, u) {
        n = split(suites, s, " "); m = split(uris, u, " ")
        for (i = 1; i <= n && key != ""; i++) for (j = 1; j <= m; j++) if (u[j] !~ /@/) print "key", u[j], s[i], key
        suites = uris = key = "" }
      /^$/ { tell(); next }
      { at = index($0, ":"); name = tolower(substr($0, 1, at - 1)); value = substr($0, at + 1)
        gsub(/^[ \t]+|[ \t]+$/, "", value) }
      name == "suites" { suites = value }
      name == "uris" { uris = value }
      name == "signed-by" { gsub(/[ \t]+/, ",", value); key = value == "" ? "inside" : value }
      END { tell() }'
  done
  } >"$here/keys"
  cat "$here/keys"
  # And what is in them, and in those that apt believes for every source that names none.
  sed 's/^key [^ ]* [^ ]* //' "$here/keys" | tr ',' '\n' | sed -n 's/^\//only \//p' >"$here/named"
  for f in "$etc"/apt/trusted.gpg "$etc"/apt/trusted.gpg.d/*; do echo "all $f"; done >>"$here/named"
  sort -u "$here/named" | while read -r of f; do
    [ ! -f "$f" ] || echo "sum $of $(sha256sum <"$f" | cut -d' ' -f1) $f"
  done
  ;;
count)
  # What came as single files goes where a repository has it.
  while read -r file path; do
    mkdir -p "$here/repo/$(dirname "$path")"
    mv "$here/$file" "$here/repo/$path"
  done <"$here/places"
  read_lists security security.list
  # Again without the machine's holds and pins: what is only missing here, somebody keeps back.
  upgrade >"$here/now"
  upgrade --ignore-hold -o Dir::Etc::preferences=/dev/null -o Dir::Etc::preferencesparts="$here/security/none" >"$here/all"
  sed -n 's/^Inst /now /p' "$here/now"
  sed -n 's/^Inst /all /p' "$here/all"
  sed -n '/kept back:$/,/^[^ ]/s/^  //p' "$here/all" | tr -s ' ' '\n' >"$here/back"
  sed 's/^/back /' "$here/back"
  apt-mark showhold | sed 's/^/hold /'
  apt-get -y --print-uris upgrade --with-new-pkgs | sed -n "s/^'/uri '/p"
  each=$(sed -n 's/^Inst \([^ ]*\) .*/\1/p' "$here/all" | cat - "$here/back")
  [ -z "$each" ] || dpkg-query -W -f 'had ${binary:Package} ${Architecture} ${Version} ${source:Package} ${source:Version}\n' $each 2>/dev/null || true
  which=$(sed -n 's/^Inst \([^ ]*\) \(\[[^]]*\] \)\{0,1\}(\([^ ]*\) .*/\1=\3/p' "$here/all")
  [ -z "$which" ] || apt-cache show $which | sed -n 's/^\(Package\|Architecture\|Version\|Source\|SHA256\|Size\|Filename\): /show &/p; s/^$/show/p'
  ;;
ordinary)
  # The last question. It takes the room of the first, which is a hundred megabytes and more.
  rm -rf "$here/security"
  read_lists ordinary ordinary.list
  upgrade | sed -n 's/^Inst \([^ ]*\) \[.*/other \1/p'
  ;;
with)
  # All that has to go in with these packages.
  shift
  settings "$here/security" security.list
  apt-get -s -o Debug::NoLocking=1 install "$@" | sed -n 's/^Inst \([^ ]*\) .*/with \1/p'
  ;;
open)
  # Of which of these packages a program that runs has a file open, by what it runs and has mapped. Read by the shell
  # itself, so that nothing of ours runs meanwhile.
  shift
  for p in /proc/[0-9]*; do
    [ "${p#/proc/}" = $$ ] || [ "${p#/proc/}" = "$PPID" ] ||
      while read -r _ _ _ _ _ file; do
        case $file in /*) echo "${file% (deleted)}" ;; esac
      done 2>/dev/null <"$p/maps" || true
  done >"$here/mapped"
  sort -u "$here/mapped" | sed 's,^/usr/,/,' >"$here/files"
  for p in "$@"; do
    dpkg-query -L "$p" 2>/dev/null | sed 's,^/usr/,/,' | grep -qxF -f "$here/files" && echo "open $p"
  done
  ;;
*) echo "missing.sh knows ask, count, ordinary, with and open, not $1"; exit 1 ;;
esac
exit 0 # what failed ended it before, and a last package that nothing uses is no failure
