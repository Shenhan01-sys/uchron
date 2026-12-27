# On a machine of your own

[Uchron](../README.md)

Uchron runs on the host, or anywhere that reaches the machine's address and virtax's API. The machine must answer plain
HTTP, and needs one small program of ours running in it, the clock helper. The best way to get it there is to let virtax
do it. Whoever runs the cluster offers it once, as a [guest service](https://docs.virtax.dev/setup/services.md):

```toml
[[cluster.guest_services]]
name = "uchron-clock"
image = "registry.example.com/uchron/clock:1"   # uchron-guest, built for musl; lab/offer-clock.sh does all of this
command = ["/uchron-guest"]
hooks = []
```

```console
$ export VIRTAX_API=… VIRTAX_API_KEY=…                    # the same two that vx reads
$ uchron watch shop --listen 0.0.0.0:8080                 # shop is the machine's name; a port below 1024 needs root
uchron: virtax starts the clock helper in shop, which answers nobody but this gate
```

`watch` asks virtax to run it in the machine, with a key that it draws, and nobody who cannot say the key hears a word from
it. It does not stand among the machine's processes, and virtax starts it again should it end. (Somebody who is root in
the machine can set its clock without any helper.) A twin is born with it and its key. Virtax sets the
clock of a new twin to today. The helper is woken by that and sets it back, before a job in a twin of last Tuesday can find
that a week has gone by. Should one have seen it all the same and wait for today to come again, it is let out.

Without that, or in an `efi` machine, which takes no guest services, put it in by hand:

```console
$ cargo build --release                                   # uchron and uchron-clock, in target/release
$ vx machine fs write "$ID" /usr/local/bin/uchron-clock --input target/release/uchron-clock --mode 755
$ vx machine fs write "$ID" /root/clock-key --input clock-key --mode 600
$ vx machine exec "$ID" -- setsid -f /usr/local/bin/uchron-clock --key-file /root/clock-key
$ uchron watch shop --listen 0.0.0.0:8080 --clock-key clock-key
```

Without a key whoever reaches port 9 can set the machine's clock. And let nothing but the gate reach the machine at all:
what comes in past it is not in the journal, and will be missing after a swap.

Two things `watch` cannot see for itself. Some applications write when a page is merely opened: OpenCart saves an order
that way. `--writes path:/index.php?route=checkout` names such pages, and they are treated as the writes they are. And
an application with a database server, MariaDB for one, need not hold up its readers while somebody saves: `--beside` lets
pages be read next to a write. Leave it off for SQLite: there, a page being read can make a write fail.

## Points

Nobody has to think of points beforehand. `watch` takes one as it starts and then every hour in which somebody came, and
keeps those of the last day and one a day for two weeks before that. When virtax's pool is nearly full it takes none,
because a full pool stops the machine itself; one that you ask for by hand is taken all the same. A shop must not stay
closed for a backup: when no first point can be taken, the gate opens without, and `uchron points` and `uchron status` say
why there is nothing to go back to yet. `--from` starts from the newest point from before the time it is given, and
`uchron points` shows them all.
