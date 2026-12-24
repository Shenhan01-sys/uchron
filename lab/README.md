# The lab

A real shop, real updates, and visitors who keep coming. Everything is built from nothing, so anybody can run it on a
throwaway x86-64 or arm64 Ubuntu 24.04 server with `/dev/kvm`, passwordless sudo and 32 GiB of free disk:

```console
$ cargo build --release
$ lab/fetch.sh                # Kanboard and three builds of Ubuntu's nginx, checked against SHA256SUMS
$ lab/install-virtax.sh       # one node of virtax; it adds kernel modules, so use a server you can throw away
$ . ~/virtax-lab/env
$ python3 lab/box.py build    # the shop: an unchanged Kanboard, with people and boards, kept as a virtax point
$ python3 lab/round.py broken # nginx 7.16, which Ubuntu pulled back: uchron must refuse it
$ python3 lab/round.py good   # nginx 7.18, which works: uchron must swap it in, and undo must swap back
$ python3 lab/speed.py        # how fast twins catch up with ten requests a second
```

Each prints what it checked, exits with 1 when a check failed, and adds its result to `results.jsonl`.

What the checks rest on:

- **Promises.** A visitor writes down every task the server said it had saved. Afterwards each must be in the database of
  the machine that serves, exactly once.
- **The witness.** The twin nobody patched must answer every request exactly as the shop did.
- **A second opinion.** That the twins have no way out is read from virtax's API by the test too, not taken from uchron.
- **The update really went in.** The patch prints nginx's fingerprint before and after, and the two must differ.

The shop has one processor and 640 MB. Its clock helper, `uchron-clock`, is the only thing added to it.
