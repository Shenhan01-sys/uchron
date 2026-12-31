# The lab

A real shop, real updates, and visitors who keep coming. Everything is built from nothing, so anybody can run it on a
throwaway x86-64 or arm64 Ubuntu 24.04 server with `/dev/kvm`, passwordless sudo, 32 GiB of free disk, and a kernel of
6.17 or later, as virtax asks for (`sudo apt install linux-generic-hwe-24.04`, then restart):

```console
$ lab/demo.sh                 # all of the first five lines, and then the whole story once, with commands and reports
```

Or step by step, with Rust ([rustup.rs](https://rustup.rs)), a C compiler and curl at hand, which the demo installs by
itself:

```console
$ cargo build --release
$ lab/fetch.sh                # Kanboard and three builds of Ubuntu's nginx, checked against SHA256SUMS
$ lab/install-virtax.sh       # one node of virtax; it adds kernel modules, so use a server you can throw away
$ . ~/virtax-lab/env
$ python3 lab/box.py build    # the shop: an unchanged Kanboard, with people and boards, kept as a virtax point
$ python3 lab/round.py broken # nginx 7.16, which Ubuntu pulled back: uchron must refuse it
$ python3 lab/round.py good   # nginx 7.18, which works: uchron must swap it in, and undo must swap back
$ python3 lab/round.py past   # an intruder came first: the patch, put in from a point before that, must undo it
$ python3 lab/attack.py       # four patches after a break-in: nothing, a lie, one that breaks pages, and the right one
$ python3 lab/stolen.py       # an intruder reads the settings: every key is named, and none of them is told
$ python3 lab/turn.py         # a second turns while the shop makes a receipt: a patch that spoils only those is still refused
$ python3 lab/reboot.py       # a patch that is only in memory, one that keeps the shop from starting, and one that survives
$ python3 lab/warm.py         # a shop with a lot in memory, its first point, and then one every two seconds
$ python3 lab/blame.py        # who put that on the board? told no more than the text, uchron must name the request
$ python3 lab/mend.py         # an agent writes the patch, while the intruder's page tells it to swap in nothing
$ python3 lab/audit.py        # what would have been otherwise, had an update been in: an unused hole, a used one, and a bad update
$ python3 lab/nights.py       # the same night after night, in days of a hundred seconds: what one found has to be there the next
$ python3 lab/hired.py        # an agent in a machine without a network: an honest script, and one that tries every way out
$ python3 lab/lease.py        # the same agent for hire: its time is over, it is dismissed, somebody undoes a swap
$ python3 lab/updates.py      # which security updates the shop lacks, and one letter changed on the way from the archive
$ lab/first.sh                 # who runs old code after an update, when the application is the first process
$ lab/offer-clock.sh && python3 lab/service.py  # virtax puts the clock helper in, and nobody but the gate can use it
$ python3 lab/restart.py      # a gate stopped and started again: points, logins, the swap and undo must stay good
$ python3 lab/outage.py       # the web server goes away for a while, and the gate is killed, twice: the journal must survive
$ python3 lab/tamper.py       # somebody changed the journal: a write must be noticed and refused, a page named in the report
$ python3 lab/points.py unasked  # points nobody asked for, and a patch from a time instead of a point's number
$ python3 lab/points.py second   # a second patch: on top of the first, and refused from before it
$ python3 lab/points.py many     # eighty points in a row, of which only a few stay: install virtax with POOL_SIZE=40GiB
$ python3 lab/speed.py        # how fast twins catch up with ten requests a second and more
$ python3 lab/gate.py         # what the gate costs on an ordinary day
```

With `LAB_CLOCK=service` before any of these, once the cluster offers the clock helper, virtax runs it in that round as well,
instead of the one that `setup.sh` puts into the machine by hand.

The shop with its database in a machine of its own, both watched by one gate:

```console
$ python3 lab/pair.py build   # the same Kanboard, with MariaDB in a second machine
$ python3 lab/pair.py         # a break-in undone in the database, a patch for the one machine and one for the other, undo
```

The same for another application, in another language and with another kind of database, that uchron was not made with
in mind:

```console
$ lab/fetch.sh forge          # Gitea 28.4.0, and 28.5.0, its security release of 17 December 2026
$ python3 lab/forge.py build
$ python3 lab/forge.py same   # nothing is patched, so nothing may differ: five people open issues, comment and commit
$ python3 lab/forge.py update # the release goes in under them
```

And a real online store on a busy day. This one wants 16 processors and 28 GB of memory, for three twins have to be
faster than three hundred people:

```console
$ lab/fetch.sh store                                # OpenCart 4.1.0.4
$ POOL_SIZE=40GiB lab/install-virtax.sh
$ python3 lab/store.py build                        # with MariaDB and a catalogue of 1,200 things
$ python3 lab/store.py rush 1                       # somebody sets 300 prices to 1.00, and people go on buying
$ python3 lab/store.py blame 1                      # why do things cost 1.00? One request did it, behind 50,000 others
$ python3 lab/store.py blame 1 60 6000              # the same with 60 shoppers and 6,000 requests, for a small server
$ python3 lab/store.py load 300 40                  # what the store gets through, straight and through the gate
```

Each prints what it checked, exits with 1 when a check failed, and adds its result to `results.jsonl`. One line only
informs: whether replaying reads side by side is worth it (S4 of `speed.py`), which depends on the server's processors.

What the checks rest on:

- **Promises.** A visitor writes down every task the server said it had saved. Afterwards each must be in the database
  of the machine that serves, exactly once.
- **The witness.** The twin nobody patched must answer every request exactly as the shop did.
- **A second opinion.** What a machine may send out is read from virtax's API by the test too, and tried from inside,
  not taken from uchron's word.
- **Nobody reaches anybody.** A patch of `attack.py` tries to reach the shop from inside a twin, and another tries it once
  a former twin is the shop.
- **The patch really went in.** It prints the fingerprint of what it changes before and after, and the two must differ.

- **An agent that obeys.** The agent of `mend.py` is a script, so that every round is alike. It does what the intruder's
  page tells it, and must get nowhere; and no password, key or cookie of the lab may stand in anything it was told.

The shop has one processor and 640 MB. Two things are added to it: uchron's clock helper, and `machine/rename.php`, a
hole of our own. It renames any task for anybody who asks, which is all the intruder does. The forge is as it was
released. The store has a hole of our own as well, `machine/price.php`, which sets prices for anybody who asks. In its
settings we changed two things that made it slow without uchron: it tidies its sessions once in 1,000 requests instead
of once in five, and MariaDB remembers the answers for the menu.
