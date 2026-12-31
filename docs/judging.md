# How the answers are judged

[Uchron](../README.md)

| Twin | Patched | Gets the attack | What it is for |
|---|---|---|---|
| the witness | no | yes | It must answer every request as the machine did. Where a page differs, the machine itself is asked once more, for it may have answered before its work was done. If it still does not agree with the witness, the replay cannot be trusted, and nothing is swapped. If it does, the report names the page. |
| the history without the attack | no | no | It shows what everybody would have seen had the intruder never come. |
| the patched one | yes | yes | It gets the attack like the machine did, and must answer like the history in which it never came. |

So nobody writes a test for the patch. The recorded traffic is the test, and the unpatched twins give the right answers to
it. An empty patch is refused, because the hole is still open. A patch that says no and does the intruder's bidding all the same is
refused, because its work still shows in what visitors were told. One that closes the first of two holes is refused,
because every request you call the attack must be answered otherwise than it was. (Only one that had been turned away
then, with a 4xx, may be turned away again. The report names those, for they do not show whether a hole is closed.) Many an
application tells the same thing now in one order and then in another, or names the server that made the page. So another
answer is not enough: when an attack gets the same status and at least half of the words it got then, the patch is refused
until somebody has looked and says with `--accept` and its number that this is a no. The report shows what
it was told then and would be told now, and that of an audit ends with the line to go on with, when that was rehearsed. A patch that breaks a page is refused,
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
- Two pages are held against each other word by word, for as long as the pages need and not as the server has time. So
  the same two pages always differ in the same places, on a busy server as on an idle one.
- When the server died in the middle of a write, nobody knows whether it was done. The witness is replayed with it and
  without it, and whichever fits is right.

- A code may be made of the second in which something was written, as a commit's hash is. The twins' clocks are held in
  that second. When a second turned while the machine was at a write, nobody saw on which side it did its work. If both
  unpatched twins then make the same code, and it is not the machine's, they took the wrong side. Where the patched one
  makes a third, the patch does not go in. When nothing else speaks against it, everything is replayed once more on the
  other side, and that decides. A code that stays the same in whichever second each of the writes was done that it may be
  made of was made of none: two copies of a running program draw alike from what both have in memory. So was one that
  both unpatched twins told alike in one replay and each its own in another, when the writes were tried in all the
  seconds they may have been done in and none gave the machine's code. Another code with its label on this kind of page is
  taken for drawn as well, but only when every second was tried for that one, too.

If your application does decide something by chance, you say so, and it is compared on no machine: `--accept number:KiB`
for sizes that come out a little different each time, `--accept line:TEXT` for whatever stands on a line with that text.

## What no answer shows

An intruder may leave something that no page ever tells of: a file in a hidden folder, a program that waits. A patch that
only says no lets them leave it again, and every answer is as it should be. So once the answers are judged, the same
questions are asked inside of all twins: which files changed since the point, and what they are now, which programs run, and
which ports are open. The rule is the one from above. What is in the attacked twin and in the patched one, and not in
the one that the attack never reached, is the intruder's, and still there:

```
  inside   what the attack left is still in the patched twin, though no answer needs to show it: file
           /var/tmp/.updater (new), program /var/tmp/.updater (runs). Look at it before you trust this patch
```

The machine that answers visitors is asked as well. A file that it has and the witness has not was written by nobody who
came through the gate: a cron job, or somebody over SSH. A swap leaves that behind on the old machine, and the report names it: rehearse
first, and you know before.

This only warns, and no patch is refused for it. The gate stays open meanwhile, and in the machine that answers the
questions are asked with the lowest priority. They read its disk all the same: on a small server, right after such a look,
a point took up to 1.6 seconds in one round of our lab. An audit, which rehearses many times over, does not look.

## Which keys to change

Data that was stolen does not come back, but a key can be changed. With `--attack`, uchron reads in the journal what those
requests were answered, and lists the keys in it: those that other visitors were seen to use, such as a password or a
session, and what looks like one by its name or its form. Each is told by its kind, the name it stood behind and the
request that got it, and never by its value. The value is taken out of the rest of the report as well, for reports are
passed on. An empty list is no proof that nothing was stolen.

## Is it still there after a restart?

A patch may close the hole and be in memory only: a file in `/tmp` or `/run`, a setting given to a running server. It
answers every request as it should, and after the next restart the hole is open again and nobody notices. Uchron tries
that when you ask for it, before a swap or in a rehearsal:

```console
$ uchron patch shop --from 'last tuesday' --attack 58 --restart --swap -- sh fix.sh
```

When nothing speaks against the patch so far, the disks of the patched twin and of the witness are copied, and two
machines start from nothing on the copies, with the same command, environment and size, each shut in on a network of
its own. Before the copy each twin writes out what it still holds for its disk, as a server does that is started
again. Both machines are asked for a few pages that people opened, and for the attack.

| The one from the witness | The one from the patched twin | The report says |
|---|---|---|
| comes up | comes up, and answers the attack as its twin did | the patch survives |
| comes up | comes up, and answers the attack as the machine did then | the patch is gone, and it is refused |
| comes up | does not, or fails a page that the other one gives as ever | the server does not come up with this patch, and it is refused |
| does not | whatever it does | nobody can tell, and nothing is refused for it |

That both of them answer the attack alike is not enough to refuse a patch. Many an application forgets with a restart
who was logged in, and then both send everybody to the login. So a patch is only called gone when the attack is
answered once more as it was when it worked. Where no answer says one or the other, the report says that it could not
tell. Without `--attack` it goes by the pages that the patch changed, as you expect, and where there are none, nobody
can tell either.

The shop in our lab takes two seconds for it. Where one of them does not come up, it takes two minutes. Visitors do not
wait for it. Both machines, their disks and their networks are gone when it is over. It does not go with machines that
are watched together.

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
out: whoever broke into it may still be there. When virtax does not take that order, uchron gives it again, about every
ten seconds while it is at nothing else, until it does. The swap stands all the same, and the report begins with it:
shut that machine in by hand, or let go of it with `uchron keep`. `undo` passes on to it every request since the swap,
once each, and stops with everything as it was when it does not take a write. When it does not even say whether it took
one, somebody has to look, for it is never given the same write twice. What it answers otherwise than visitors were told
since the swap goes into the journal, and from then on a replay is held against that: it is what this machine did. What
visitors saw stays there as well, and `blame` and `requests` go by that. So the same patch can go in once more from the
same point. Did somebody try the hole again meanwhile, that worked on the old machine after all, and the patch from
before is refused until `--attack` names those requests as well. Where an undo had to be asked twice, what the first one
learned is not written down, and such a patch may be refused.
