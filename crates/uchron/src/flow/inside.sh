# Lists what changed inside a machine since second $1: folders, files, programs, and the ports somebody listens on. It
# writes nothing. A file is told by the hour its node changed, which `touch` cannot set back. $2 is uchron's own folder.
export LC_ALL=C
nl='
'
for need in find stat sha256sum tr; do
  command -v $need >/dev/null || { echo "it has no $need"; exit 9; }
done
now=$(date +%s)
n=$(((now - $1) / 60 + 2))
[ $n -ge 2 ] || n=2
find / -maxdepth 0 -cmin -1 >/dev/null 2>&1 && by=-cmin || by=-mmin
set -f
roots=/
while read -r dev on kind rest; do
  case $kind in ext* | xfs | btrfs | overlay | vfat | tmpfs | f2fs) ;; *) continue ;; esac
  case $on in / | /dev | /run* | /sys* | /proc* | *\\*) continue ;; esac
  roots="$roots $on"
done </proc/mounts
own=$2
echo "== files"
# One walk for everything. What is larger than 8 MiB is told by its size alone.
find $roots -xdev \( -path /run -o -path /proc -o -path /sys -o -path "$own" \) -prune -o $by -$n \( \
  -name "*$nl*" -exec sh -c 'for f; do echo "!"; done' sh {} + \
  -o -path "*$nl*" \
  -o -type d -exec stat -c 'd %n' {} + \
  -o -type l -exec stat -c 'f %a:%u:%g:%s %n' {} + \
  -o -type f -exec stat -c 'f %a:%u:%g:%s %n' {} + -size -16385 -exec sha256sum {} + \) 2>/dev/null
echo "== programs"
set +f
for p in /proc/[0-9]*; do
  said=$(tr '\0\n' '  ' 2>/dev/null <"$p/cmdline") && [ -n "$said" ] && echo "$said"
done 2>/dev/null
echo "== ports"
for f in /proc/net/tcp /proc/net/tcp6; do
  [ -r $f ] && while read -r sl on far state rest; do
    [ "$state" = 0A ] && echo "${on##*:}"
  done <$f
done
echo "== end"
