#!/bin/sh
# Who runs old code after an update, when the application is the first process of its machine: first.sh [DOCKER] [SCRIPT]
#
# An application at 1.0 is updated to 2.0 by uchron-update.sh while it runs. As the first process, and answering, it must
# end with 75, for only another machine runs the new code. One that serves nobody is let be, and named.
set -eu
docker=${1:-docker}; here=$(cd "$(dirname "$0")/.." && pwd); work=$(mktemp -d); image=ubuntu:24.04
trap 'rm -rf "$work"' EXIT
cp "${2:-$here/crates/uchron/src/uchron-update.sh}" "$work/uchron-update.sh"
cat >"$work/run" <<'IN'
set -eu; cd /root/u
for v in 1.0 2.0; do
  mkdir -p "/b$v/DEBIAN" "/b$v/usr/bin"; cp /usr/bin/perl "/b$v/usr/bin/shop-app"; echo "$v" >>"/b$v/usr/bin/shop-app"
  printf 'Package: shop-app\nVersion: %s\nArchitecture: all\nMaintainer: lab <lab@example.com>\nDescription: an application\n' "$v" >"/b$v/DEBIAN/control"
  dpkg-deb -b "/b$v" "/shop-app_$v.deb" >/dev/null
done
dpkg -i /shop-app_1.0.deb >/dev/null; cp /shop-app_2.0.deb .
# The update goes in beside this shell, which becomes the application meanwhile.
(sleep 1; code=0; sh ./uchron-update.sh || code=$?; echo "ended with $code"; touch /over) &
rest='until (-e "/over") { select(undef, undef, undef, 0.2) }'
tcp="use Socket; socket(S,PF_INET,SOCK_STREAM,0); bind(S,sockaddr_in(8080,INADDR_ANY)) or die; listen(S,5) or die; $rest"
unix="use Socket; socket(S,PF_UNIX,SOCK_STREAM,0); bind(S,sockaddr_un('/run/a')) or die; listen(S,5) or die; $rest"
case $1 in
  tcp) exec shop-app -e "$tcp" ;;
  unix) exec shop-app -e "$unix" ;;
  quiet) exec shop-app -e "$rest" ;;
  beside) shop-app -e "$tcp" & wait $! ;;
esac
IN
failed=0
while read -r how code word; do
  said=$($docker run --rm -v "$work:/root/in:ro" "$image" sh -c "mkdir /root/u && cp /root/in/* /root/u && exec sh /root/u/run $how" 2>&1 </dev/null) || true
  if echo "$said" | grep -q "ended with $code" && echo "$said" | grep -q "$word"; then echo "  ok  $how: $code"
  else echo "  NO  $how: not $code with \"$word\":"; echo "$said" | tail -n 12; failed=1; fi
done <<'E2'
tcp 75 STILL.OLD:.shop-app.*first.process
unix 75 STILL.OLD:.shop-app.*first.process
quiet 0 still.run.by:.shop-app
beside 75 STILL.OLD:.shop-app
E2
exit $failed
