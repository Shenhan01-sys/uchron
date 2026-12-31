# What would have been otherwise

[Uchron](../README.md)

Most break-ins are never seen by anybody. What everybody does see is that a security update is waiting. `uchron audit` asks it
about the past: had it been in since yesterday, which answers would have been otherwise?

```console
$ uchron audit shop
```

It finds out by itself which updates are missing, puts them into a twin, and sends every request since the point again. In
the end there is one of these:

| It says | When | Exit code |
|---|---|---|
| **put them in** | no answer in the journal would have been otherwise, but for those that you accept: they are counted | 0 |
| **nothing to do** | the machine has all of them | 0 |
| **look first** | some would, and all of it follows from a few requests: three at most for one update | 3 |
| **they break something**, or **pages change** | what changed does not come down to so few | 3 |
| any of these, and **what is left out** | somebody holds an update back, or an archive wants a password: a hole may be open, and nothing here tells | 3 |
| **not known**, and why | the replay cannot be trusted, or the old code still runs, or nobody came | 1 |

It never swaps. "Put them in" ends with the command that does so. So does "look first", unless it is not enough to leave
those requests out, and then they go in from before them. An update that the command leaves out is named, with the reason. With `--updates FOLDER` it takes the `.deb`
files that are in there instead.

## Every night

```console
$ uchron audit shop --nightly --tell 'mail -s "uchron: shop" me@example.com'
$ uchron seen shop                  # what earlier nights found and is still open
$ uchron seen shop 31877            # I have looked at that one
$ uchron seen shop nginx            # and at what this update does to those pages
```

An audit starts a day back. Asked every night, it would tell of a break-in once: the night after starts behind it, with the
thief's work in every twin, finds nothing, and says to put the updates in on top of that. `--nightly` is for this.

- **A request that a night named stays open and comes first,** until the machine that answers is one that never got it. The gate
  has it in its own reports whether it is: a swap left the request out, or the machine comes from one that did. An undo opens
  it again. An update that went in by itself closes the hole, and undoes nothing, so it closes nothing here.
- **Or until somebody has looked:** `uchron seen` closes the requests that it names, and no update with them.
- **As long as something is open there is no command that puts updates in on top of it.** The one that is given leaves out every
  request that is open. When that was never rehearsed together it comes without `--swap`, and says so. While an update is open
  there is none at all, from the night on that found it, for which requests to leave out nobody knows. Once you have looked and
  said so, `uchron seen` gives the command for the others. Where an update changes a page that somebody opens every day it is
  open again each night: give `--accept` with that page to the nightly audit once you know that the change is right.
- **An update that changed more than comes down to a few requests** stays open as well, with the pages, for whoever used a hole
  four times or more looks just like that. It closes when another night had those requests again and they came out as they were,
  or named the few that it begins with, or when `uchron seen` names the update. That it went in closes nothing.
- **When a night is broken off,** or cannot tell for another reason, what it had seen by then stays open in the same way.
- **`--tell` gets the report when it holds something new:** another verdict on an update, also "put them in", another request,
  another kind of page among the first five of each update, a request without an answer, another reason why nothing is known,
  something that was closed or opened. Otherwise it gets one a week. Whoever hears nothing for longer than that has no audit any more.
- **It exits with** 1 when this night could not tell, whatever is open besides, with 3 when something is open or to be looked at,
  and else with 0.

Told means that the command ended with 0 within a minute. `curl` does so for an answer of 500 as well, unless it is called with
`--fail`, and `mail` when the letter is queued. What the command leaves running then may run on, but a `systemd` service like the
one below ends that with itself, so there it has to wait until it is through, as `curl` does. Of one that failed or took longer
nothing is left. Then the next night tells what is still open. What only this one had to say, a request without an answer or
one that was in no audit, is in its folder under `audits`. The report tells how to get into your server: send it only to who may
know.

With systemd, `/etc/systemd/system/uchron-audit.service` and `uchron-audit.timer`:

```ini
[Service]
Type=oneshot
ExecStart=/usr/local/bin/uchron audit shop --nightly --data /var/lib/uchron/shop --tell 'curl --fail -sS --data-binary @- https://…'
SuccessExitStatus=3

[Timer]
OnCalendar=03:00
Persistent=true

[Install]
WantedBy=timers.target
```

`[Service]` goes into the first, the rest into the second. `Persistent=true` catches up on a night that the computer slept
through. Cron does not.

What it does not do:

- **It starts at the newest point that is a day old,** and looks no further back, be that point a day and an hour old or two
  days. What was done before the first night, or shows its effect only later than that, is not found by it. Give `--from` by day
  for that.
- **It does not try an update that went in between two nights,** for then nothing is missing. Whoever came through that hole
  before is not seen. On a server that puts its updates in by itself that is most of them. Fetch what came out, and audit from
  before it went in: `uchron audit shop --updates FOLDER --from TIME`.
- **It cannot replay across what did not come in as a request.** That blinds the nights that have to, one or two. The first one
  that can tell again says which requests were in no audit.
- **It asks once more what you have looked at,** when the next night still has those requests, and for `--accept` it has no
  memory: give it each night, or close the update with `uchron seen`.
- **It asks no agent.**

## How it finds what it began with

1. All updates go into one twin. When no answer changes, that is all.
2. If some do, the first request that was answered otherwise is taken away from another twin's history. When everything else
   then is as it is with the update, all of it followed from that one.
3. If not, and there are several updates, they are halved until it is known which one it is. The others are not blamed for it,
   and go in with the command at the end, once they were rehearsed together without it. It gives up after some two dozen
   rehearsals and names those it did not look at. Files that `uchron updates` did not fetch belong together when they have the
   same version.
4. Of a single one, the first of what is left is taken away as well, up to three.

There is no new judge in this. Every step is a rehearsal of [`uchron patch`](judging.md), and `uchron report --run N` shows
each.

**What a mere restart does is not the update's doing.** Services have to start again for an update to work, and then a page
may say "open since 14:02" or have forgotten something. So a third twin, from the start with `--restart` and elsewhere as soon
as something changed, gets no update and only has its services started
again, with its clock held at the same moment as that of the updated one. What changes there as well is not held against the
update.

**An update does nothing until what runs the old code is started again.** Until then the new files lie on the disk, and the
machine answers as if nothing had been done. We tried: 65 updates went into an Ubuntu without a word of complaint, and
nginx, PHP and cron went on running the old ones. An audit that does not look would say that all is well. So [the
script](../crates/uchron/src/uchron-update.sh) that puts them in reads from `/proc` who still runs a file that is not there
any more. Where systemd runs the services it starts them again. Elsewhere `--restart` is the command for it. If something
still runs the old code then, there is no verdict. A few are let be, for they are only gone when the machine itself starts
again: a first process that serves nobody or is called `init`, the bus that services meet on, and whoever is logged in. They are named right
below the verdict. In a machine made from an image the application may be the first process itself. Then only another
machine runs the new code, and there is no verdict. The same script puts them in for good, so `--swap` is held to that too.

**Whoever wants something else of the gate goes first.** At three in the morning somebody finds out about a break-in and types
`uchron undo`: the audit breaks off at once, says that it gave way, and its twins are cleared away.

## Which updates are missing

```console
$ uchron updates shop --into folder/
```

This is the first step of an audit, and a command of its own. It is for Ubuntu and Debian.

- **The machine is asked nothing.** Twins are, by their own `apt`, and they have no way out. So this computer fetches the
  signed lists, from the addresses that the machine uses, and carries them in.
- **Where updates come from is read in the first point that is still there**, and whose signature is believed. Whoever broke
  in since could have written an archive of their own there, and its packages would go into a past that they had not
  touched. When the newest point tells something else, nothing is taken from either, and the report says what changed. Who
  had the machine before the first point is believed. The report names the archives. An honest change counts as well: a
  key added to `trusted.gpg.d` for some other archive, or a second architecture. Then the audit ends with exit code 1 until
  the last point from before the change is gone, which takes two weeks, and never happens to a point that you took by hand.
  Until then give a folder of your own with `--updates`.
- **The twin's `apt` checks the signatures** with the machine's own keys. Every file is held against its list. We changed one
  letter in each, on the way: nothing of it was taken.
- **"Nothing is missing" is never said by mistake.** A list that cannot be fetched or believed, or that is older than two
  weeks, ends it with exit code 1. What somebody holds back on the machine, or what comes from an archive that wants a
  password, is named with the reason. Archives that carry no security updates of the system, such as PHP's or nginx's own,
  are not looked into: they are counted below the verdict, and the exit code stays 0. A machine that somebody took over whole
  may also lie about what it lacks.
- **An address is still the machine's word.** This computer looks the name up once, refuses its own loopback address and its
  neighbours by link, such as the address where a cloud hands out keys, goes to just that address, and follows nobody
  elsewhere. But a server in your own network, or this computer by its address there, it would ask for a file called
  `InRelease`. Where that is too much, or where a proxy does the asking, give a folder of your own with `--updates`.
- **One address is not the machine's:** Canonical's list of its security notices, for the numbers in the report. It is fetched
  whole, so nobody learns which of them you lack. Without it the numbers are missing and nothing else.

What your server lacks tells how to get into it. So only you can read the folder. Keep it to yourself.

## What it does not tell

- **Whether somebody broke in.** It names the request that would have been answered otherwise. That may be a thief's, or that
  of the only one who uses this page. Uchron cannot tell them apart, and a person can.
- **What shows in no answer.** Somebody who only read what they should not have, and got it in a page that looks the same
  with the update, is not found. A request that never got an answer is listed, also one that the replay had to go without,
  for a hole that brings a server down looks like that.
- **Anything about a program that reads its own source only when it starts**, such as a service in Python, and still runs the
  old one: no file of it is missing. Name it in `--restart`. The same goes for a first process that only listens on a Unix
  socket for datagrams.
- **More than the time allows.** A rehearsal that has not caught up after 15 minutes ends. At the pace of our rounds, 49 to
  171 requests a second, that is 44,000 to 154,000 requests: worked out, not tried. It starts a day back, or from `--from`.
  An audit takes several rehearsals, and more of them when answers change, for it looks for the update that did it. Three
  updates of which two changed answers took eight, and 87 to 214 seconds for a history of 351 to 741 requests.

The idea is not ours. [Retroactive Auditing](https://apsys11.ucsd.edu/papers/apsys11-wang.pdf) (2011) and
[Poirot](https://pdos.csail.mit.edu/papers/poirot%3Aosdi12.pdf) (2012) ran old requests with a patch and without it to find
past intrusions, for programs they had made ready for it. Here it is the whole server, as it is, and the patch can then go
into that past.
