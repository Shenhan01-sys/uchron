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
$ python3 lab/mend.py         # an agent writes the patch, while the intruder's page tells it to swap in nothing
$ python3 lab/restart.py      # a gate stopped and started again: points, logins, the swap and undo must stay good
$ python3 lab/outage.py       # the web server goes away for a while, and the gate is killed, twice: the journal must survive
$ python3 lab/tamper.py       # somebody changed the journal: a write must be noticed and refused, a page named in the report
$ python3 lab/points.py unasked  # points nobody asked for, and a patch from a time instead of a point's number
$ python3 lab/points.py second   # a second patch: on top of the first, and refused from before it
$ python3 lab/points.py many     # eighty points in a row, of which only a few stay: install virtax with POOL_SIZE=40GiB
$ python3 lab/speed.py        # how fast twins catch up with ten requests a second and more
$ python3 lab/gate.py         # what the gate costs on an ordinary day
```

The same for another application, in another language and with another kind of database, that uchron was not made with
in mind:

```console
$ lab/fetch.sh forge          # Gitea 28.4.0, and 28.5.0, its security release of 17 December 2026
$ python3 lab/forge.py build
$ python3 lab/forge.py same   # nothing is patched, so nothing may differ: five people open issues, comment and commit
$ python3 lab/forge.py update # the release goes in under them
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
hole of our own. It renames any task for anybody who asks, which is all the intruder does. The forge is as it was released.
