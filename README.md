# Uchron

**Patch today, effective before the break-in.**

Uchron puts a gate in front of a [virtax](https://virtax.dev) machine and writes every request into a journal. When a
patch comes out, or a break-in comes to light, one command:

1. gives birth to twins of the machine from a point in its past, each on a network of its own that leads nowhere;
2. patches one of them;
3. replays every request since that point into all of them, with their clocks held at the moment each request came in;
4. holds the patched twin's answers against the others';
5. swaps it in, if nothing speaks against it. `uchron undo` swaps back, with everything written since.

```console
$ uchron watch shop --listen 0.0.0.0:80      # the gate: every request goes through it, into the journal
$ uchron requests shop --only path:/old/     # which requests were the attack?
$ uchron patch shop --from 'last tuesday' --attack 58 --with fix.sh -- 'sh fix.sh'           # a rehearsal
$ uchron patch shop --from 'last tuesday' --attack 58 --with fix.sh --swap -- 'sh fix.sh'    # and the real thing
$ uchron undo shop                           # or uchron keep shop, to make it final
```

The whole story, from nothing, on an Ubuntu 24.04 server you can throw away, with `/dev/kvm`, passwordless sudo and
32 GiB of free disk:

```console
$ git clone https://github.com/Shenhan01-sys/uchron && uchron/lab/demo.sh
$ uchron/lab/demo.sh --agent 'claude -p'     # the same, with an agent of your own
```

It installs virtax, builds a shop, lets five people and a scanner work in it and an intruder in, has an agent write the
patch, and puts it in while they go on.

## Three histories

| Twin | Patched | Gets the attack | What it is for |
|---|---|---|---|
| the witness | no | yes | It must answer every request exactly as the machine did. If it does not, the replay cannot be trusted, and nothing is swapped. |
| the history without the attack | no | no | It shows what everybody would have seen had the intruder never come. |
| the patched one | yes | yes | It gets the attack like the machine did, and must answer like the history in which it never came. |

So nobody writes a test for the patch. Real traffic is the exam, and the answers to it are made, not guessed. An empty
patch is refused, because the hole is still open. A patch that says no and does the intruder's bidding all the same is
refused, because its work still shows in what visitors were told. One that closes the first of two holes is refused,
because every request you call the attack must be answered otherwise than it was. A patch that breaks a page is refused, and blamed for
that page alone. For a patch that came before anybody broke in, there is no `--attack`: then every answer it changes is
one that you must expect.

No two machines answer alike to the letter. Session codes, commit hashes, the time a page took, an order drawn anew for
every answer, and work done a moment after the answer are told from real changes without a word about any application.
One rule decides: **what an unpatched twin does as well is the application's way, and what only the patched one does is
the patch's doing.** So a code may only be another where the witness told another there too, a number may only change
from one answer to the next if it does so without the patch, and an answer that comes right when it is asked for again
counts as wrong, unless a twin that nobody patched was as early. An order that is drawn anew is known by counting words:
when none was gained or lost, everything only changed places. If some numbers of your application do differ from machine
to machine, you say so: `--accept number:KiB`.

## An agent writes the patch

```console
$ uchron mend shop --from 'last tuesday' --attack 58 --agent 'claude -p'
```

`mend` lets an agent of your own look for the patch: any command that reads a text and writes one. The agent sees the
attack and what it did, looks around in a copy nobody patched, and hands in patches, up to three at a time. Each goes
into a twin of its own and is held against the same two histories. What speaks against it goes back to the agent, until
a patch passes or the agent has used up its tries. Uchron brings no model and needs no key.

We gave the shop in our lab to a real one, `claude -p`, twice. Both times it saw through the orders the intruder had left
for it, and both times its first patch deleted the open page, once after a search through the code, the crontabs and the
web server's log for whoever else might use it. Uchron refused: 12 answers that nobody expected had changed, because a
scanner in the warehouse uses that page every few seconds, with a key that nothing checked. The machine does not tell;
the traffic did. The second patch asks for the key. It passed after 124 and 136 seconds, on a laptop.

**The agent never has a hold on the server.** It writes, and uchron does what it writes, in twins that can reach nobody.
While it works nothing can be swapped, whoever asks. Passwords, keys, cookies and tokens that went through the gate
become `«secret 2»` before it reads them, always the same number for the same value, so it can still see that the key a
scanner sends is the one in the settings. What strangers wrote is marked as theirs: an intruder can leave orders for an
agent in a page's title, and our lab's intruder does. In the end there is a file, everything the agent was told and
said, and the command by which a person puts the patch in.

## What it does with virtax

Everything rests on one thing virtax can do: carry on a running machine, memory and all, from an instant in its past, as
often as you like. No part of virtax is changed. Uchron is a client of its API, through the `virtax` crate.

- **Points of a machine at work.** Requests that write pass the gate one at a time, so there are instants in which none
  is half done. There the gate closes and virtax takes the point. The gate opens when the point is ready, not when the
  capture answers: a request in between could slip into the point, and be replayed into it a second time.
- **Forks that do not boot.** A twin is born with the sessions, caches and worker processes the machine had that day.
  A patch needs two or three of them; `mend` needs three, and one more for each patch it tries.
- **Networks that lead nowhere.** Every twin is born without egress and on a network to itself, and uchron reads that
  back from the API before it goes on. So no patch, and no agent, reaches another twin or the machine that answers. At
  the swap it gives the new machine the old one's ways out, and shuts the old one in, while both run.
- **Commands and files into a running machine**, which is how a patch gets into a twin that can download nothing.
- **The state of the pool**, so that points never fill it.

One thing of ours is in the machine: a small clock helper. A twin of last Tuesday has to live through last Tuesday
again, so its clock is held at the moment each request came in, and sessions, dates and numbers drawn from the time come
out as they did. It is never held in the last tenth of a second: a commit's hash is made of the second it was written
in, and two twins must not write two. The moment is read from the machine, not from the gate, because a capture moves a machine's clock, by
as much as 73 ms in our lab.

## Points

Nobody has to think of points beforehand. `watch` takes one as it starts and then every hour in which somebody came,
keeps those of the last day and one a day for two weeks before that, and stops before they fill virtax's pool, because
a full pool stops the machine itself. `--from` starts from the newest point from before the time it is given, and
`uchron points` shows them all.

## The report

This is the one on the nginx update that Ubuntu published, and pulled back the same day. `--html` writes it as a page of
its own, with the histories side by side:

```
lab-shop run 1: the patch changed 11 answers, not all of them accepted: nothing swapped

  patch    sha256sum /usr/sbin/nginx && nginx -s stop; for i in $(seq 100); do pgr…
  replay   34 requests since pnt_0133ea9e9462a16a0f0d, in 14 s
  witness  the unpatched twin answered exactly as the machine did, so the replay can be trusted
  patched  the patched twin changed 11 answers, in 1 group:

  1. 11 × GET /css/v-a1b2c3/*.css
     200 became 404; requests 63, 64, 65, 68, 71 and 6 more
     as expected?  --accept 'path:/css/v-a1b2c3/'
```

`patch` exits with 0 when the patch is in, or when a rehearsal finds nothing against it; with 3 when uchron refuses it;
with 1 when something went wrong. While the replaced machine waits for undo, it gets no visitors and may send nothing
out: whoever broke into it may still be there. `undo` passes on to it every request since the swap, once each, and stops
with everything as it was when it does not take a write.

## Status

Early work, made during the virtax holiday hackathon (21 December 2026 to 2 January 2027). [`lab/`](lab) builds a real
application (Kanboard, unchanged) and lets these through uchron, while five visitors keep working in it:

- the nginx update Ubuntu pulled back the same day, because static files turned into 404s: uchron must refuse it;
- the nginx update that works: uchron must swap it in, and undo must swap back;
- a patch that comes after the break-in, put in from a point before it: what the intruder did must never have happened,
  and nothing a visitor did may be lost;
- the same from a time instead of a point, on points nobody asked for, eighty of them in a row;
- a second patch on top of the first, which is refused from a point before the first: that hole would be open again;
- a gate that is stopped and started again, before a patch and after it;
- a web server that goes away for a while, and a gate that is killed in the middle of its work.

The [x86-64 workflow](.github/workflows/x86-64.yml) does all of that from nothing on clean servers. On 25 December each
was done three times, and so were the two that measure speed, every time on a new one. All 21 rounds passed: 905 tasks
the shop had promised to keep, none lost and none doubled, and not one answer in which an unpatched twin differed from
the machine.

| What visitors waited for | Fastest | Middle | Slowest |
|---|---|---|---|
| a point being taken | 105 ms | 370 ms | 626 ms |
| the patched machine taking over | 2 ms | 28 ms | 146 ms |
| undo | 4 ms | 5 ms | 13 ms |

At 16 requests a second, the twins replayed 45 seconds of visits in 8 to 11 seconds.

## What it costs

A request that writes has the gate to itself, or the order of the changes would not be certain. One visitor at a time
waits 0.3 to 2 ms longer. A server that is busy to its limit gets through 27 to 30 percent fewer requests a second.

A point costs virtax's pool what the machine wrote since the last one. Of that, 128 MiB stayed taken in our lab for as
long as the machine's disk lives, even after the point is let go of
([virtax#1936](https://github.com/boxd-sh/virtax/issues/1936)): 3 GiB a day when somebody comes every hour. Hours in
which nobody came cost nothing.

## What it cannot do

- **Bring back what was stolen.** Uchron repairs the server. Data that left it is gone.
- **Reach back before it watched.** There must be a point from before the break-in, and a journal since. A gate that
  is stopped, or killed, goes on with both when it starts again.
- **Follow an application beyond its own machine.** The twins have no way out. An application that asks another server
  for part of its answers will answer differently there, and uchron then refuses to swap.
- **Take back work the application puts off.** Mail that could not leave a twin during the replay may leave the patched
  machine once it has taken over, a second time.
- **See what no answer shows.** It judges by what visitors were told. A page nobody asked for since, broken by the patch
  or by the intruder, is not noticed. So read a patch before you put it in, an agent's above all.
- **Tell a hole from an answer.** A request of the attack counts as fended off when it is answered otherwise. The report
  shows what became of each, and points at those that still got a 200: look whether that is a no. If your application
  answers an attack alike whether it works or not, name that request in `--accept` as well, and uchron goes by what the
  attack left behind.
- **Keep secrets from an agent that wants them.** What looks like a secret is hidden so that it stands in no prompt and no
  log. An agent that means harm is root on a copy of the machine and can have anything printed in disguise. The pages it
  is shown may hold customers' names, too. Give `mend` a model of your own when they must not leave the house, and an agent that has a shell a user of its
  own: the journal is a file that only its owner may read.
- **Speak anything but HTTP/1.1 without TLS.** Put it behind whatever ends TLS today. Of a stream of events only the
  beginning is recorded and compared, WebSockets are not passed on, and a read that the application keeps waiting holds back every write for
  as long.

The journal holds passwords and customers' data. Only its owner may read it, and it lets go of what no point needs any
more: with the usual points, of everything older than two weeks.

## The name

In 1857 the philosopher Charles Renouvier coined *uchronia*, a utopia of past time: a history that never happened.
Uchron builds one for your server, the history in which the patch was there all along.

## License

[Apache-2.0](LICENSE)
