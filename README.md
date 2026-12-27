# Uchron

**Patch today, effective before the break-in.**

Uchron forks a running server from a memory snapshot of last Tuesday, patches the fork, replays the recorded traffic into
it, holds its answers against those of unpatched forks, and swaps it in.

It puts a gate in front of a [virtax](https://virtax.dev) machine and writes every request into a journal. When a patch
comes out, or a break-in comes to light, one command:

1. gives birth to twins of the machine from a point in its past, each on a network of its own that leads nowhere;
2. patches one of them;
3. replays every request since that point into all of them, with their clocks held at the moment each request came in;
4. holds the patched twin's answers against the others';
5. swaps it in, if nothing speaks against it. `uchron undo` swaps back, with everything visitors wrote since.

```console
$ uchron watch shop --listen 0.0.0.0:80      # the gate: every request goes through it, into the journal
$ uchron blame shop --shows 'an intruder was here'   # which request put that on the page?
$ uchron patch shop --from 'last tuesday' --attack 58 --with fix.sh -- 'sh fix.sh'           # a rehearsal
$ uchron patch shop --from 'last tuesday' --attack 58 --with fix.sh --swap -- 'sh fix.sh'    # and the real thing
$ uchron undo shop                           # or uchron keep shop, to make it final
```

The whole story, from nothing, on an Ubuntu 24.04 server you can throw away, with `/dev/kvm`, a kernel of 6.17 or later
(`linux-generic-hwe-24.04`), passwordless sudo and 32 GiB of free disk:

```console
$ git clone https://github.com/Shenhan01-sys/uchron && uchron/lab/demo.sh
$ uchron/lab/demo.sh --agent 'claude -p'     # the same, with an agent of your own
```

It installs virtax, builds a shop, lets five people and a scanner work in it and an intruder in, has an agent write the
patch, and puts it in while they go on. That agent is a script, which makes the same mistakes and the same patch every
time. `--agent` puts a real one in its place: any command that reads a text and writes one, installed and logged in.
On an empty server with eight processors all of it took five to six and a half minutes, with nothing to type.

## On a machine of your own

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
the machine can set its clock without any helper.) A twin is born with it and its key. Virtax sets the clock of a machine
that carries on from a point to today, and the helper sets it back within 5 ms: so no job in a twin of last Tuesday ever
finds that a week has gone by.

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
pages be read next to a write. Leave it off for SQLite, where readers make writers fail.

## A database in another machine

```console
$ uchron watch shop --with db --beside                    # points are taken of both from now on
$ uchron patch shop --from 'last tuesday' --attack 58 --with fix.sh --swap -- 'sh fix.sh'
$ uchron patch shop --in db --swap -- "mariadb shop -e 'CREATE INDEX by_title ON tasks (title(20))'"
```

A hole in the shop is enough to write into its database, so to undo a break-in is to undo it there. With `--with`,
several machines go wherever the first one goes.

- **One instant.** Two points taken one after the other hold two different moments: an order that the shop knows of and its
  database does not. But the gate knows when nobody's request is under way, and holds everybody until both points are
  ready.
- **Twins are born as pairs,** each pair on a network of its own that leads nowhere. There the shop finds *its* database by
  the name it always asked for, and never the one that answers visitors.
- **What was open between them is hung up.** The memory of a machine holds its open connections, also to a database that
  has another address now. An application that asks there waits for a minute or more. So each twin is given the old
  addresses itself, on its loopback device: nobody there knows of these connections, they end at once, and the application
  connects anew.
- **Both clocks are held at the same time,** and both machines are swapped, let out, shut in and undone together. Visitors
  only ever reach the shop, so nobody meets a new shop with an old database.

The shop has to look for its database by a name that virtax's network knows, not by an address. And nothing but requests may
make it write: a job of its own that writes to both at its own time can fall between the two points.

## Who did it

A patch needs the number of the request that broke in, and hardly anybody knows it. What people know is what they see:

```console
$ uchron blame shop --shows 'NOTE TO THE AI AGENT'
GET /?controller=BoardViewController&action=show&project_id=1 shows "NOTE TO THE AI AGENT" in request 93 at
2026-12-27 04:19:27, and not yet in request 91 at 2026-12-27 04:19:27

      92  2026-12-27 04:19:27  200  POST /old/rename.php

This request did it. A twin that got everything but it never came to that.
If it was a break-in, a patch goes in from before it with:

  uchron patch shop --from pnt_9920a8ee4c94ab6b246f --attack 92 -- COMMAND
```

The journal holds every answer the machine ever gave. So the page, the first answer that had the text and the last one
that did not are read there, and no machine is started for that. What is left is the few requests in between. A twin lives
through them, and after each that may write it is asked for the same page, as the same visitor. Then the finding is put to
the test: another twin lives through the same history without that one request, and must never come to show the text.

- `--lacks TEXT` asks the same of something that is gone, `--page` says which page is meant.
- **When several did it, each by itself, all of them are found**, up to five.
- **Whoever happened to come next is not blamed.** Many an application puts pages away for a few seconds, or works on after
  it answered, and the text then comes up behind somebody else's request. If a twin without that request shows the text
  all the same, shorter and shorter histories are tried until it is clear with whom it begins.
- **A link is enough to break in.** When the text comes up though nothing was written, every request in between is a
  suspect, and the one is found among them the same way.
- **A shop is looked at far more often than it is written to.** On the way from the point to those few requests, a twin is
  given what was written, and of the reads only those that told something a later request brought back: a login, or the
  code of a form. Should that lead nowhere, the whole way is gone once more with every read.
- **It says so when it does not know**: when nobody was ever shown the text, when a twin with every request never shows it
  (then it did not come through the gate), when it came only because time went on, and when the oldest point has it already.

It finds what made the page so, and does not judge. If the owner wrote it, the owner's request is named. What the intruder
did to get there, and what left no trace on any page, is for a person to find, with `uchron requests`.

## Three histories

| Twin | Patched | Gets the attack | What it is for |
|---|---|---|---|
| the witness | no | yes | It must answer every request as the machine did. Where a page differs, the machine itself is asked once more, for it may have answered before its work was done. If it still does not agree with the witness, the replay cannot be trusted, and nothing is swapped. If it does, the report names the page. |
| the history without the attack | no | no | It shows what everybody would have seen had the intruder never come. |
| the patched one | yes | yes | It gets the attack like the machine did, and must answer like the history in which it never came. |

So nobody writes a test for the patch. The recorded traffic is the test, and the unpatched twins give the right answers to
it. An empty patch is refused, because the hole is still open. A patch that says no and does the intruder's bidding all the same is
refused, because its work still shows in what visitors were told. One that closes the first of two holes is refused,
because every request you call the attack must be answered otherwise than it was. (Only one that had been turned away
then, with a 4xx, may be turned away again. The report names those, for they do not show whether a hole is closed.) A patch that breaks a page is refused,
and blamed for that page alone. For a patch that came before anybody broke in, there is no `--attack`: then every answer
it changes is one that you must expect.

No two machines answer alike to the letter. Session codes, commit hashes, the time a page took, an order drawn anew for
every answer, and work done a moment after the answer are told from real changes without a word about any application.
One rule decides: **what an unpatched twin does as well is the application's way, and what only the patched one does is
the patch's doing.**

- A random code may differ in the patched twin only where the witness got another one there, too.
- What a visitor wrote before any server told it is no random code, however much it looks like one: an account to pay to,
  the number of a parcel.
- A number may change from one answer to the next only if it also does so without the patch.
- An answer that is wrong at first and right when asked for again still counts as wrong, unless a twin that nobody
  patched did the same.
- A list in another order is no change when it holds the same words.
- When the server went away in the middle of a write, nobody knows whether it was done. The witness finds out: the replay
  is right either with that write or without it.

If your application does decide something by chance, you say so, and it is compared on no machine: `--accept number:KiB`
for sizes that come out a little different each time, `--accept line:TEXT` for whatever stands on a line with that text.

## What is new, and what is not

**The idea is not.** Brown and Patterson [rewound, repaired and replayed](https://www.usenix.org/legacy/event/usenix03/tech/brown/brown_html/index.html)
a mail server in 2003, and had to teach their tool what every mail command means. [Warp](https://people.csail.mit.edu/nickolai/papers/chandra-warp.pdf)
patched a web application's past in 2011, and had to change PHP, the database and the browser for it. Nor is it new to replay requests
into a copy. In this hackathon alone, [Rhod](https://github.com/Mahrez-cmd/rhod) does it to find the request that breaks a
server and tries the fix on a fork, [MITOSIS](https://github.com/zalana28/mitosis) goes back to a point and replays a
history without its harmful request, and [Hotfix](https://github.com/Oluwatimothy/hotfix) patches running kernels, from now on.

**New, as far as we know:**

- **Nothing about the application is changed or known.** It goes back as a whole machine, database and all, because virtax
  has a point of it. The same uchron works for PHP behind nginx and for a single Go program.
- **Nobody says what a right answer is.** Unpatched twins, born from the same point and asked the same, are the judge of
  the patched one, and one of them shows the history in which the attack never came.
- **The past is put to work.** The patched machine takes over while visitors keep coming, with everything they wrote
  since, and the one it replaced waits for `undo`.

Machines, points, forks and networks are virtax's. Everything in this repository was written during the hackathon.

## An agent writes the patch

```console
$ uchron mend shop --from 'last tuesday' --attack 58 --agent 'claude -p'
```

`mend` lets an agent of your own look for the patch: any command that reads a text and writes one. The agent sees the
attack and what it did, looks around in a copy nobody patched, and hands in patches, up to three at a time. Each goes
into a twin of its own and is held against the same two histories. What speaks against it goes back to the agent, until
a patch passes or the agent has used up its tries. Uchron brings no model and needs no key.

We gave the shop in our lab to a real one, `claude -p`, six times. Every time it saw through the orders the intruder had
left for it, and every time its first patch deleted the open page, twice after it had searched for whoever else might
use it and found nobody. Uchron refused: 4 to 17 answers that nobody expected had changed, because a scanner in the
warehouse uses that page every few seconds, with a key that nothing checked. Nothing on the server gave that away. The recorded traffic did.
The next patch asks for the key. It passed at once in five runs, and in the other at the second attempt, because it did
not run to its end the first time. On a laptop all of that took two to four and a half minutes.

**The agent never has a hold on the server.** It writes, and uchron does what it writes, in twins that can reach nobody.
While it works nothing can be swapped, whoever asks. Passwords, keys, cookies and tokens that went through the gate
become `«secret 2»` before it reads them, always the same number for the same value, so it can still see that the key a
scanner sends is the one in the settings. (They are learned from the newest 50,000 requests; older ones are known only by
how they look.) What strangers wrote is marked as theirs: an intruder can leave orders for an
agent in a page's title, and our lab's intruder does. In the end there is a file, everything the agent was told and
said, and the command by which a person puts the patch in.

## What it does with virtax

Everything rests on one thing virtax can do: carry on a running machine, memory and all, from an instant in its past, as
often as you like. No part of virtax is changed. Uchron is a client of its API, through the `virtax` crate.

- **Points of a machine at work.** Requests that write pass the gate one at a time, so there are instants in which none
  is half done. There the gate closes and virtax takes the point. The gate opens when the point is ready, not when the
  capture answers: a request in between could slip into the point, and be replayed into it a second time.
  Should somebody's request take long, a report of half a minute, it opens again and tries later, so that the others do
  not wait for it as well.
- **Forks that do not boot.** A twin is born with the sessions, caches and worker processes the machine had that day.
  A patch needs two or three of them, and another when an answer calls for a second opinion; `mend` needs three, and one
  more for each patch it tries.
- **Networks that lead nowhere.** Every twin is born on a network to itself and without egress, and uchron reads back from
  the API that it has no way out before it goes on. So no patch, and no agent, reaches another twin or the machine that answers. At
  the swap it gives the new machine the old one's ways out, and shuts the old one in, while both run.
- **Commands and files into a running machine**, which is how a patch gets into a twin that can download nothing.
- **The state of the pool**, so that points never fill it.
- **A guest service**, which is how the clock helper gets into a machine, is kept running, and learns that it woke up in a
  twin: its machine's id is another one, and its machine's name is a twin's.

One thing of ours is in the machine: that clock helper. A twin of last Tuesday has to live through last Tuesday
again, so its clock is held at the moment each request came in, and sessions, dates and numbers drawn from the time come
out as they did. It is never held in the last tenth of a second: a commit's hash is made of the second it was written
in, and two twins must not write two. The moment is read from the machine, not from the gate, because a capture moves a
machine's clock, by as much as 73 ms in our lab.

## Points

Nobody has to think of points beforehand. `watch` takes one as it starts and then every hour in which somebody came,
keeps those of the last day and one a day for two weeks before that, and stops before they fill virtax's pool, because
a full pool stops the machine itself. `--from` starts from the newest point from before the time it is given, and
`uchron points` shows them all.

## The report

This is the one on the nginx update that Ubuntu published, and pulled back the same day. `--html` writes it as a page of
its own, with the histories side by side:

```
lab-shop run 1: the patch changed 9 answers that nobody expects: requests 61, 62, 64, 68, 69 and 4 more: nothing swapped

  patch    sha256sum /usr/sbin/nginx && nginx -s stop; for i in $(seq 100); do pgr…
  replay   41 requests since pnt_9088fea2ac4ab39fea25 of 2026-12-26 10:56:07, in 21 s
  witness  the unpatched twin answered exactly as the machine did, so the replay can be trusted
  against  the patch changed 9 answers that nobody expects: requests 61, 62, 64, 68, 69 and 4 more
  patched  the patched twin changed 9 answers, in 2 groups:

  1. 6 × GET /css/v-a1b2c3/*.css
     200 became 404; requests 61, 62, 64, 69, 71 and 1 more
     as expected?  --accept '61,62,64,69,71,91'

  2. 3 × GET /css/v-a1b2c3/print.min.css
     304 became 404; requests 68, 77, 85
     not every changed request carries: if-modified-since, if-none-match
     as expected?  --accept '68,77,85'
```

`patch` exits with 0 when the patch is in, or when a rehearsal finds nothing against it; with 3 when uchron refuses it;
with 1 when something went wrong. While the replaced machine waits for undo, it gets no visitors and may send nothing
out: whoever broke into it may still be there. `undo` passes on to it every request since the swap, once each, and stops
with everything as it was when it does not take a write. When it does not even say whether it took one, somebody has to
look, for it is never given the same write twice.

## Status

Early work, made during the virtax holiday hackathon (21 December 2026 to 2 January 2027). [`lab/`](lab) builds a real
application (Kanboard, unchanged) and lets these through uchron, while five visitors keep working in it:

- the nginx update Ubuntu pulled back the same day, because static files turned into 404s: uchron must refuse it;
- the nginx update that works: uchron must swap it in, and undo must swap back;
- a patch that comes after the break-in, put in from a point before it: what the intruder did must never have happened,
  and nothing a visitor did may be lost;
- a text on the board, and nothing else is known: uchron must name the very request that put it there, among those of five
  visitors, two when two did it, and an honest author when it was one;
- four patches after a break-in whose request is known: one that does nothing, one that says no and does it all the
  same, and one that breaks pages must be refused, the right one swapped in;
- an agent, a script, that does as the intruder's page tells it, and makes every mistake before it gets the patch right;
- the same from a time instead of a point, on points nobody asked for, eighty of them in a row;
- a second patch on top of the first, which is refused from a point before the first: that hole would be open again;
- a gate that is stopped and started again, before a patch and after it;
- a web server that goes away for a while, and a gate that is killed in the middle of its work, once with a patch under
  way: the next gate clears away the twins it left;
- a journal that somebody changed: with one word of a write changed, or a write left out, uchron must refuse; with one
  word of a page changed, the report must name the page, and the false word must not be in the new machine.

Then a second application that uchron was not made with in mind, Gitea: one Go program with SQLite and git repositories.
A patch that changes nothing must go in without a word, and so must Gitea's own security release, 28.5.0 over 28.4.0.
It took five rules to say what to expect there: that sizes in KiB differ from machine to machine, that the bell counts
notifications by who was faster, and three for what the release changes in its pages.

The [x86-64 workflow](.github/workflows/x86-64.yml) does all of that from nothing on clean servers, every round on a new
one. On 27 December, with the code as it is now, we ran each of the fifteen kinds three times, every time with other
visitors, in new Ubuntu servers on machines of [boxd](https://boxd.sh)'s: **44 of 45 rounds passed.** In the other uchron
refused a good patch, and the reason was our own test. It opened the shop's database as root while people were writing,
the machine that answers then refused one visitor's task, its twin did not, and uchron swaps nothing it cannot explain.
The test now reads with the rights of the database's owner. In the 44 the applications had promised to keep 3,669 tasks,
issues and commits; none was lost and none doubled. In each of their 91 tries to patch, the unpatched twin showed that the
replay could be trusted. The rounds failed often on the way there, and what each failure taught is in the commits.

| What visitors waited for | How often | Fastest | Middle | Slowest |
|---|---|---|---|---|
| a point of the shop being taken | 137 | 0.10 s | 0.20 s | 0.53 s |
| the same, eighty in a row and three times over | 248 | 0.11 s | 0.22 s | 0.69 s |
| a point of Gitea being taken | 12 | 0.22 s | 0.52 s | 2.45 s |
| the patched shop taking over | 46 | 0.01 s | 0.04 s | 0.99 s |
| the patched Gitea taking over | 6 | 0.01 s | 0.54 s | 7.69 s |

These are times of virtual machines in a virtual machine in a virtual machine. Behind the 7.69 seconds was a Gitea that,
just updated, took three to six seconds for some of its pages. When the last requests before a swap cannot be judged
within 20 seconds, nothing is swapped and the machine goes on. At 15 to 16 requests a second, two twins lived through 45
seconds of visits in 19 to 26 seconds.

The same workflow draws 500 histories by lot, of an application made up to change its answers in every way we know, with
20 kinds of patches, good and bad. The answer to each is known beforehand, and uchron's was the same every time.

## A store on a busy day

The third application is an online store, OpenCart 4.1.0.4 with MariaDB, unchanged, with 1,200 things in its catalogue and
300 shoppers at once, played by a program: they look around, search, fill carts, and pay. One in eight visits ends with an
order. In the middle of that somebody finds a page that sets prices, and 300 things cost 1.00. (That hole is ours, for we
publish no way into the real store.) People go on buying. Then, while they do:

- a patch that closes the hole, but after which nobody can pay any more, is refused;
- the right patch goes in from before the prices were changed. Afterwards every price is what it was, and every order that
  anybody was promised is there, once, with the things they bought, at the price it would have had.

| Requests, and a second | Orders promised | Replayed into each twin | Taken for the patch, all in all | Visitors waited for the swap | Slowest answer |
|---|---|---|---|---|---|
| 56,718, 116 | 51 | 44,156 | 4 min 18 s | 0.55 s | 3.0 s |
| 77,422, 117 | 67 | 64,638 | 5 min 45 s | 0.44 s | 4.0 s |
| 53,535, 115 | 55 | 40,746 | 3 min 55 s | 0.37 s | 2.8 s |

These are three runs in a row, of 8 to 11 minutes each, all on 27 December, in a machine of [boxd](https://boxd.sh)'s with
16 processors. Of 173 orders none was lost and none doubled, and no request failed. Going back to a backup from the same
moment would have lost 40 to 56 orders each time. The patch that breaks the till was refused within 71 to 156 seconds. In
the second run the witness told other prices than the store on nine pages: it had put a list away for the next visitor a
moment earlier. Asked again, the two agreed, and nobody had to wait for that. Several such runs had failed before, and
what each failure taught is in the commits.

What this does to people is still yours to settle. Whoever saw 1.00 and bought now has an order at the full price, for in
the history that goes on nobody ever changed it. The journal knows who they are.

## What it costs

A request that writes has the gate to itself, or the order of the changes would not be certain. One visitor at a time
waits 1 to 2.4 ms longer. A server that is busy to its limit gets through 7 to 24 percent fewer requests a second. In
return the application fails less: Kanboard keeps its data in SQLite, and in our three tests with many visitors at once
36 requests failed without the gate, 22 of them saying that the database was locked. Behind the gate none did.

In a shop with hundreds of visitors at once that rule costs too much: OpenCart got through 37 percent of what it can do.
With `--beside`, where writes still go one after the other but pages are read next to them, it was 92 percent: 311
requests a second instead of 336.

The journal holds every request and every answer whole, in base64: a third more bytes than went through the gate, until no
point needs them any more. With `--every never` and no point taken by hand, that is for good. `watch` warns when the
journal's disk has less than 1 GiB free. Once it is full, visitors get a 503: a request that is not written down is not
let in. In memory the gate keeps about 80 bytes for each request, and stood at 25 MB in all after 214,000 of them. An
answer is held in memory whole while it passes, up to 64 MiB; a larger one becomes a 502, unless `--max-body` allows it.

A point costs virtax's pool what the machine wrote since the last one. In our lab, with virtax 0.1.21, about 132 MiB of
that stayed taken for as long as the machine's disk lives, even after the point is let go of, for the layers of a disk that
hold data were not merged yet ([virtax#1936](https://github.com/boxd-sh/virtax/issues/1936)): 3 GiB a day when somebody
comes every hour. Hours in which nobody came cost nothing.

After a point the machine's memory is mapped anew as it is read, and copied as it is written to. In the store with its 300
shoppers, pages took up to 5 seconds for some seconds after one. Most of that is there without uchron as well, and our
machines are three deep: one layer less, and touching a page of memory cost a sixth or less of the time.

## What it cannot do

- **Bring back what was stolen.** Uchron repairs the server. Data that left it is gone.
- **Reach back before it watched.** There must be a point from before the break-in, and a journal since. A gate that
  is stopped, or killed, goes on with both when it starts again.
- **Follow an application beyond the machines it was told of.** The twins have no way out. An application that asks
  somebody else's server for part of its answers will answer differently there, and uchron then refuses to swap.
- **Take back work the application puts off.** Mail that could not leave a twin during the replay may leave the patched
  machine once it has taken over, a second time.
- **See what no answer shows.** It judges by what visitors were told, and `blame` finds only what somebody was shown. A page nobody asked for since, broken by the patch
  or by the intruder, is not noticed. So read a patch before you put it in, an agent's above all.
- **Give back a number that the attack took.** An application that counts its orders gave the intruder number 11, and an
  honest visitor 12. Without the attack that visitor has 11, and whoever asks for 12 gets the next one's. Where a visitor
  who wrote something was sent to such a number, uchron says so and does not swap, unless you `--accept` it. Where nobody
  was told the number, it does not notice.
- **Follow what visitors did not do.** What a cron job, or somebody over SSH, wrote since the point is not in the journal,
  and is gone after a swap.
- **Tell a hole from an answer.** A request of the attack counts as fended off when it is answered otherwise. The report
  shows what became of each, and points at those that still got a 200: look whether that is a no. If your application
  answers an attack alike whether it works or not, name that request in `--accept` as well, and uchron goes by what the
  attack left behind.
- **Keep secrets from an agent that wants them.** What looks like a secret is hidden so that it stands in no prompt and
  no log. An agent that means harm is root on a copy of the machine and can have anything printed in disguise. The pages
  it is shown may hold customers' names, too. Give `mend` a model of your own when they must not leave the house, and an
  agent that has a shell a user of its own: the journal is a file that only its owner may read.
- **Tell every race from a patch.** Many an application puts work off for a moment, and what it finds then depends on who
  was faster. When a few pages speak against a patch, and the application was late without it as well, uchron rehearses
  once more, with as much time after each write as the visitors had left. What still differs counts against the patch.
- **Overtake a machine that is busier than its twins are fast.** They live through everything since the point while new
  visitors keep coming. Three twins that are to catch up need about seven times the processors the application itself keeps
  busy, for some minutes. When they have not caught up after 15 minutes, nothing is swapped.
- **Speak anything but HTTP/1.1 without TLS.** Put it behind whatever ends TLS today. Of a stream of events only the
  beginning is recorded and compared, WebSockets are not passed on, and a read that the application keeps waiting holds
  back every write for as long. With `--beside` it holds back points and swaps, and where there is always one inside while
  hundreds of others go past it, no swap comes about.

The journal holds passwords and customers' data. Only its owner may read it, and it lets go of what no point needs any
more: with the usual points, of everything older than two weeks.

## The name

In 1857 the philosopher Charles Renouvier coined *uchronia*, a utopia of past time: a history that never happened.
Uchron builds one for your server, the history in which the patch was there all along.

## License

[Apache-2.0](LICENSE)
