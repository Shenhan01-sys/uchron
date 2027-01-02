# Uchron

[![Patch today, effective before the break-in.](docs/uchron.jpg)](https://uchron.vercel.app)

## Somebody broke into your shop on Tuesday. You notice on Friday. Now what?

| You can | The hole | What the intruder did | Three days of orders |
|---|---|---|---|
| Patch the server today | closed | ❌ still there | kept |
| Go back to Monday's backup | ❌ open again | gone | ❌ lost |
| **Patch Monday, with Uchron** | **closed** | **gone** | **kept** |

**Uchron puts today's patch into last Monday.** It wakes up a copy of your whole running server from before the break-in,
patches it there, and plays every request since into it again. This time the intruder finds the door shut. Everybody
else's orders go through as they did. Then that copy takes over, while people keep shopping.

**[▶ Watch it happen, 2½ minutes](https://uchron.vercel.app/uchron-demo.mp4)** ·
[Click through a sample](https://uchron.vercel.app/console?sample) · [Website](https://uchron.vercel.app) · [Docs](https://uchron.vercel.app/docs) ·
[Every test log](docs/results.md) · [Try it with one command](#try-it)

We tried it three times on an online store with 300 shoppers in it, played by a program, for about ten minutes each. In
the longest, each copy lived through 64,638 requests again, and the whole repair took under six minutes. No order was
lost, and nobody waited more than 0.6 seconds for the new server. The copies catch up within 15 minutes, or nothing is
swapped: how far back that reaches depends on how busy your server is.

**What it needs:** to be in front of your server since before the break-in. **What you get:** a patched server, and a
report to read before you let it in, which judges the patch by what visitors got to see and names the files, programs and
open ports that it finds the intruder left. [Scope](#scope)

## Where it stands

**Everything above runs today, and trying it costs nothing.** The [sample console](https://uchron.vercel.app/console?sample)
needs no account, and [one command](#try-it) plays the whole story on a server of yours.

**After the hackathon we go live commercially.** The program, the website, the console and the nightly agent are built and
running. What changes is the money: today the console takes test money on a test network, by invitation, so nobody can spend
anything by mistake. Next the same plans open for real payments in USDC on BNB Chain, at the prices
[on the website](https://uchron.vercel.app/#price). [What is open today](https://uchron.vercel.app/docs/status)

## How it works, in four steps

1. **It remembers.** Uchron sits in front of your server and writes down every request. Now and then it has
   [virtax](https://virtax.dev) keep a *point*: the whole running machine, memory and disk.
2. **It goes back.** From the point before the break-in it wakes up three copies. The first lives
   through everything as it happened. The second never meets the intruder. The third gets your patch, and then meets
   the intruder.
3. **It lives those days again.** Every request since is played into them, in the same order, with their clocks set to
   the time it was then.
4. **It decides.** Does the patched copy answer as if nobody had ever broken in? If it does, and you said
   `--swap`, it takes your server's place. If it does not, Uchron refuses the patch and tells you why. Changed your mind?
   `uchron undo`.

**The judge is a server that was never attacked.** Nobody writes a test, and Uchron has no code made for your application.
It compares the patched copy with the one that never met the intruder. What that one answers is what your visitors
should have seen all along. ([What is new, and what is not](#what-is-new-and-what-is-not))

**Why it takes virtax.** A backup only keeps files. Virtax runs your server as a virtual machine, and can wake up a copy
of it from a moment in its past, with its memory, its programs running and everybody still logged in. Uchron needs three
of those from the very same moment. It talks to virtax's API, is written in Rust, and changes neither virtax nor your
application.

```console
# sit in front of the server and write down every request
$ uchron watch shop --listen 0.0.0.0:80
# which request put that on the page? It says 58
$ uchron blame shop --shows 'an intruder was here'
# a rehearsal, from the last point before Tuesday; with --swap it is the real thing
$ uchron patch shop --from 'last tuesday' --attack 58 --with fix.sh -- 'sh fix.sh'
$ uchron patch shop --from 'last tuesday' --attack 58 --with fix.sh --swap -- 'sh fix.sh'
# changed your mind? Or uchron keep shop, to make it final
$ uchron undo shop
```

## We tried to break it

| | |
|---|---|
| **An online store with 300 shoppers in it, while somebody set 300 prices to $1.00.** Three times | All 173 orders that anybody was promised were there, once, with the things they were for, and none at $1.00. Visitors waited 0.6 s at most. A backup from the same moment would have lost 40 to 56 orders each time |
| **30 kinds of rounds on clean servers**, three times each, with other visitors every time | 90 of 90 passed. 9,670 promised tasks, issues, commits and orders: none lost, none doubled |
| **A patched machine takes over from a live one**, 99 times | Visitors of the shop waited 0.026 s in the middle case. The longest wait of all, on GitHub's small servers, was 1.48 s |
| **The gate killed** right behind a swap, in the middle of an undo, and with a patch under way | The next gate knows which machine serves, and clears away the twins that were left |
| **The journal falsified on purpose**: one word of a write changed, or a write left out | Refused |
| **Patches that must not go in**: one that does nothing, one that only says no while a page shows what it still does, one that breaks a page, one that is gone after a restart (when you ask for that with `--restart`), an update Ubuntu pulled back | Refused, all of them |
| **An intruder leaves a program that no page shows**, and a patch only says no | Not refused, for every answer is right. The report names the file and the program, for they are in the patched twin and not in the one that was never attacked |

Every log is [public](docs/results.md), those of the series that failed on the way here as well, with
[what went wrong](docs/results.md#histories-drawn-by-lot).

**What it costs.** A request that writes has the gate to itself: one visitor waits 1 to 2.4 ms longer, and a server at its limit
gets through 7 to 24 percent fewer requests. [More](docs/costs.md)

## Under the hood

The same story once more, for those who want to know what was hard about it.

```mermaid
flowchart LR
  V([visitors]) --> G{{gate}} --> S[the shop]
  G -. every request and answer .-> J[(journal)]
  S -- memory, disk and all --> P[(point: Monday night)]
  P --> W["the witness<br>as it was"] & N["never attacked<br>as it was"] & C["the patched one"]
  J -. "replayed into all three, their clocks held at Monday, Tuesday, …" .-> W & N & C
  C == takes over ==> G
```

Everything rests on one thing virtax can do: carry on a running machine from an instant in its past, as often as you like.
Uchron uses it through the `virtax` crate.

1. **A point needs an instant in which nothing is half done.** Requests that write pass the gate one at a time, so there
   are such instants. There the gate shuts and virtax takes the point. It opens when the point is *ready*, not when the
   capture answers: a request in between could slip into the point, and would be replayed into it a second time.
2. **Twins do not boot, and cannot get out.** They wake up with the sessions, caches and worker processes of that night,
   each on a network of its own without egress. Uchron reads that back from the API before it goes on. So nothing
   that runs in a twin reaches another one, or the machine that answers visitors.
3. **Their clocks are held.** Virtax sets the clock of a new twin to today. A small helper in it, which virtax runs as a
   guest service, wakes at that moment, sets it back, and holds it at about where it was when each request came in. So sessions last
   as long as they did, and dates come out the same. Whoever saw today in that instant is let out of it again: MariaDB's
   timer thread, caught in the middle of a round, would go round for ever. Those moments are read from the machine, not
   from the gate, for a capture moves a machine's clock, by as much as 73 ms in our lab.
4. **Nobody writes a test.** The witness must answer every request as the machine did, or the replay cannot be trusted and
   nothing is swapped. The patched twin gets the attack as well, and must answer like the one that was never attacked. An
   empty patch is refused, because the hole is still open. One that says no and does the intruder's bidding all the same is
   refused as soon as an answer shows that work. One that breaks a page is refused, and blamed for that page alone.
5. **The patched one overtakes the visitors.** When it has caught up, the gate shuts for the last few requests and opens
   onto the new machine. That gets the old one's ways out, and the old one is shut in and waits: `undo` passes on to it
   what it missed, once each. Should virtax not shut it in, the report begins with that.

No two machines answer alike to the letter: session codes, page times, an order drawn anew for every answer, work done a
moment after it. One rule tells all of that from a real change, without a word about any application: **what an unpatched
twin does as well is the application's way, and what only the patched one does is the patch's doing.**
([How answers are judged](docs/judging.md))

## What else it does

- **[`uchron blame`](docs/blame.md) finds the request when all you know is what you see.** The journal has every answer, so it
  tells when the page was last clean. A twin then lives through the few requests after that, and another one without the
  suspect must never come to show it. In the store one request was found among 50,108 in 36 seconds, and no twin had to hear
  more than 768 of them again.
- **[`uchron audit`](docs/audit.md) asks the security updates about the past.** On Ubuntu and Debian it finds out which ones the
  machine lacks, puts them into a twin of yesterday, and sends yesterday's requests again. In the morning you know whether they change any answer,
  which one breaks a page, and whose request would have been told something else. That may have been a thief, or the only
  one who uses that page: uchron cannot tell, and you can. The line that puts them in is at the end of the report.
  With `--nightly` cron can ask that every night: what one night found stays open in the next. You hear of what is
  new, and else once a week.
- **[A look at what no answer tells](docs/judging.md#what-no-answer-shows).** Files, programs and open ports that the attack
  left and the patched twin still has; files that a swap would leave behind; [the keys](docs/judging.md#which-keys-to-change)
  that were in what the intruder was told. With [`--restart`](docs/judging.md#is-it-still-there-after-a-restart) uchron starts
  a copy of the patched disk from nothing: a patch that lived in memory only is refused.
- **[`uchron mend`](docs/agent.md) lets an agent of yours write the patch.** What it asks for is done on copies, never on the server
  that answers visitors. We gave the lab's shop to a real one, `claude -p`, six times. Every time its first patch deleted a
  page that a scanner in the warehouse still used. Nothing it found on the server told it so. The recorded traffic did, and
  uchron refused.
- **[An agent you do not trust](docs/agent.md#one-that-you-do-not-trust) gets a virtax machine without a network device.** All it
  can reach is its model, through uchron, which holds the key and passes on questions and nothing else. Such an agent may
  be somebody else's: you [hire](docs/agent.md#somebody-elses-for-hire) it for this server and until a day, and no longer.
- **[`--with db`](docs/two-machines.md) takes a database in another machine along:** points of both while the gate is shut, twins born
  as pairs, and both swapped and undone together.

- **For people who do not run servers,** there is the [Uchron Agent](https://uchron.vercel.app/agent): it checks the
  server every night. If it sees a break-in, the server repairs itself. If it cannot tell, a page asks
  you. ([Click through a sample](https://uchron.vercel.app/console?sample))

## Try it

The whole story, from nothing, on an Ubuntu 24.04 server you can throw away, with `/dev/kvm`, a kernel of 6.17 or later
(`linux-generic-hwe-24.04`), passwordless sudo and 32 GiB of free disk:

```console
$ git clone https://github.com/Shenhan01-sys/uchron && uchron/lab/demo.sh
$ uchron/lab/demo.sh --agent 'claude -p'     # the same, with an agent of your own
```

It installs virtax, builds a shop, lets five people and a scanner work in it and an intruder in, has an agent write the
patch, and puts it in while they go on. That agent is a script, which makes the same mistakes and the same patch every
time; `--agent` puts a real one in its place. With eight processors all of it takes about six minutes, with nothing to
type. For a machine of yours: [setup](docs/setup.md).

## What is new, and what is not

**The idea is not.** Brown and Patterson [rewound, repaired and
replayed](https://www.usenix.org/legacy/event/usenix03/tech/brown/brown_html/index.html) a mail server in 2003, and had
to teach their tool what every mail command means. [Warp](https://people.csail.mit.edu/nickolai/papers/chandra-warp.pdf)
patched a web application's past in 2011, and had to change PHP, the database and the browser for it. Two more papers
from the same lab, [Retroactive Auditing](https://apsys11.ucsd.edu/papers/apsys11-wang.pdf) in 2011 and
[Poirot](https://pdos.csail.mit.edu/papers/poirot%3Aosdi12.pdf) in 2012, ran old requests with a patch and without it,
to find out whether somebody had used its hole. Newer, and on virtax as well: [Rhod](https://github.com/Mahrez-cmd/rhod)
names the request that broke a server, with a health check of yours, tries fixes on forks, and can save several machines
in one moment; [MITOSIS](https://github.com/zalana28/mitosis) replays a history without its harmful request; and
[Hotfix](https://github.com/Oluwatimothy/hotfix) patches running kernels, from now on.

**New, as far as we know:** a patch goes into the past of a server whose application nobody prepared for it, and what comes out takes the
server's place while visitors keep coming. Nothing in the application is changed, and uchron has no code made for any one of
them: what it cannot see by itself, you say in a flag. And unpatched twins, born from the same point and asked the same, are
the judge.

## Scope

- **Uchron repairs the server.** Data that already left it stays out there, so with `--attack` the report lists the keys it
  recognizes in what the intruder was told, for you to change.
- **It reaches back as far as it watched:** to any point it kept before the break-in, with the journal since.
- **It judges by what visitors were answered.** A page that nobody asked for since is not in that, so read a patch before you
  put it in, an agent's above all.
- **It carries over what came in as a request.** What a cron job, or somebody over SSH, wrote since the point stays on the old
  machine. The report names such files: rehearse first, then say `--swap`.
- **It answers for one server and the machines you name.** Pages that ask somebody else's server cannot be replayed, and then
  nothing is swapped.
- **It speaks HTTP/1.1** behind whatever ends TLS for you today.

[All of it, in detail](docs/limits.md), and [what it costs](docs/costs.md) on an ordinary day.

---

In 1857 the philosopher Charles Renouvier coined *uchronia*, a utopia of past time: a history that never happened. Uchron
builds one for your server, the history in which the patch was there all along.

Music in the video: "Convergence" by Scott Buckley, released under [CC-BY 4.0](https://creativecommons.org/licenses/by/4.0/),
www.scottbuckley.com.au, shortened and equalised.

[Apache-2.0](LICENSE)
