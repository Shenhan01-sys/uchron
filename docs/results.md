# What was tested, and what came out

[Uchron](../README.md)

<!--series-->
The [x86-64 workflow](../.github/workflows/x86-64.yml) builds everything from nothing on clean servers of GitHub's,
every round on a new one. On 28 December it ran each of 23 kinds of rounds three times, every time with other visitors:
**all 69 rounds passed**. [The run](https://github.com/Shenhan01-sys/uchron/actions/runs/52208553057) is public, with
the log of each, and what each said at its end is in [`results/`](../results). The code is that of
[`4cf6eae`](https://github.com/Shenhan01-sys/uchron/commit/4cf6eae), on virtax 0.1.23.

The applications had promised to keep 4,347 tasks, issues, commits and orders. None was lost and none doubled. By the
reports that the rounds left behind, patched machines took over 75 times, and in each of 192 tries to patch the
unpatched twin showed that the replay could be trusted. Tries on a journal that we had falsified on purpose are not
among them: what became of those is in the results of the rounds called tamper.

One goal we had set beforehand was not reached, though no round fails by it. Replaying requests side by side, as they
came, should have been 1.3 times as fast as one after the other. On these small servers it was 1.00 to 1.11 times as
fast.

Three points took too long and gave way to visitors, who had waited 4.0 seconds at most. The table below has only the
points that were taken.
<!--/series-->

<!--waits-->
| What visitors waited for | How often | Fastest | Middle | Slowest |
|---|---|---|---|---|
| a point of the shop being taken | 125 | 0.066 s | 0.14 s | 0.82 s |
| the same, eighty in a row and three times over | 244 | 0.063 s | 0.088 s | 1.91 s |
| a point of a shop with 1 GiB in memory, one every two seconds | 135 | 0.16 s | 0.26 s | 1.02 s |
| a point of the shop and its database, with the gate shut for both | 9 | 0.23 s | 0.40 s | 0.81 s |
| a point of Gitea being taken | 12 | 0.072 s | 0.90 s | 1.18 s |
| the patched shop taking over | 63 | 0.005 s | 0.020 s | 0.99 s |
| the patched shop and its database taking over | 6 | 0.011 s | 0.020 s | 0.17 s |
| the patched Gitea taking over | 6 | 0.004 s | 0.050 s | 0.77 s |
<!--/waits-->

These are times of virtual machines in a virtual machine in a virtual machine. When the last requests before a swap cannot
be judged within 20 seconds, nothing is swapped and the machine goes on. In an earlier series one Gitea, just updated, took
three to six seconds for some of its pages, and visitors waited 7.69 seconds for it to take over.

A green series does not mean that uchron makes no mistakes. Of the seven before it, six were red, and in the one that was
green two bad patches could still have gone in. [Below](#histories-drawn-by-lot) is what went wrong. The days here are those
of UTC. In Jakarta, where uchron was written, it is seven hours later.

## What the rounds do

[`lab/`](../lab) builds a real application (Kanboard, unchanged) and lets these through uchron, while five visitors keep
working in it:

- the nginx update Ubuntu pulled back the same day, because static files turned into 404s: uchron must refuse it;
- the nginx update that works: uchron must swap it in, and undo must swap back;
- a patch that comes after the break-in, put in from a point before it: what the intruder did must never have happened,
  and nothing a visitor did may be lost;
- a text on the board, and nothing else is known: uchron must name the very request that put it there, among those of five
  visitors, two when two did it, one that only opened a link, and an honest author when it was one;
- four patches after a break-in whose request is known: one that does nothing, one that says no and does it all the
  same, and one that breaks pages must be refused, the right one swapped in;
- a receipt that the shop makes right before a second is over, and hands out right behind that: a patch that spoils only
  receipts must be refused although the twins took the wrong second at first, and the right patch must not have to wait;
- an agent, a script, that does as the intruder's page tells it, and makes every mistake before it gets the patch right;
- security updates held against the hours before: one that closes a hole nobody came through, the one Ubuntu pulled back, one
  that works, and one with nobody to start the server again. `uchron audit` must blame nobody, name the one that breaks
  pages, recommend the third, and have no verdict on the last. Then an intruder comes through the hole: now it must name
  that one request, and its last line must put the update in;
- what the shop lacks by its own package manager, and `uchron updates` must come to just that; with one letter changed on the
  way from the archive, or with another archive written into the shop's sources, it must refuse;
- a patch from a time instead of a point, on points nobody asked for, eighty of them in a row;
- a shop with 1 GiB in memory that nobody ever took a point of, and then a point every two seconds: the first must be there
  before anybody comes in, one that takes long must give way, and none may get lost or be left over;
- a second patch on top of the first, which is refused from a point before the first: that hole would be open again;
- a gate that is stopped and started again, before a patch and after it;
- a web server that goes away for a while, and a gate that is killed in the middle of its work, once with a patch under
  way: the next gate clears away the twins it left;
- a journal that somebody changed: with one word of a write changed, or a write left out, uchron must refuse; with one
  word of a page changed, the report must name the page, and the false word must not be in the new machine;
- the clock helper, put into the machine by virtax: no twin may ever see today's date, and nobody without the key gets an
  answer from it;
- the same shop with its database in a second machine: a break-in undone in the database, a patch for each of the two
  machines, one that breaks the database, undo, and a gate that starts again.

Then a second application that uchron was not made with in mind, Gitea: one Go program with SQLite and git repositories.
A patch that changes nothing must go in without a word, and so must Gitea's own security release, 28.5.0 over 28.4.0.
It took five rules to say what to expect there: that sizes in KiB differ from machine to machine, that the bell counts
notifications by who was faster, and three for what the release changes in its pages.

## Histories drawn by lot

The same workflow has 14 more jobs, and each draws 500 histories by lot: an application made up to change its answers in
many ways, somebody who breaks into it, visitors, and one of 20 kinds of patches, good and bad. The answer to each is known
beforehand. In the last series uchron's was that one **in all 7,000**, of which 6,000 had never been drawn before.

One thing it cannot know: a patch that says no and does the intruder's bidding all the same goes in when no visitor asks for
a page that would show it. That was so in 4 of the 318 histories with such a patch.

It took fifteen runs to get there. They drew 102,000 histories, some of them more than once, and in 25 uchron's answer was not
the known one. Some of these were mistakes of uchron's, such as a good patch refused, and some were in what we had written down
as known. **In two a bad patch went in**: in number 19438 one that sometimes serves a page of the time before, and in number
28214 one that closes only one of two holes. Two jobs stopped before their end.

| Run | Code | Histories | Not as known | Job that stopped |
|---|---|---|---|---|
| [52142917208](https://github.com/Shenhan01-sys/uchron/actions/runs/52142917208) | `a1192b9` | 3,000 | 615, 830, 1758, 2888 | |
| [52146205603](https://github.com/Shenhan01-sys/uchron/actions/runs/52146205603) | `d685bec` | 6,000 | | |
| [52151777261](https://github.com/Shenhan01-sys/uchron/actions/runs/52151777261) | `3ea0cb9` | 1,500 | | |
| [52153979069](https://github.com/Shenhan01-sys/uchron/actions/runs/52153979069), series 1 | `66d64f1` | 6,000 | 7223, 8715, 9411, 10964 | |
| [52157589061](https://github.com/Shenhan01-sys/uchron/actions/runs/52157589061) | `f71a2b5` | 9,000 | 12723 | |
| [52160088207](https://github.com/Shenhan01-sys/uchron/actions/runs/52160088207) | `8d92f0e` | 9,500 | 8829, 16952, **19438**, 19985, 20227, 22142, 23582, 23584, 23845 | |
| [52164289103](https://github.com/Shenhan01-sys/uchron/actions/runs/52164289103) | `de8de10` | 9,500 | 25305, **28214**, 28341 | |
| [52167564756](https://github.com/Shenhan01-sys/uchron/actions/runs/52167564756) | `702f302` | 9,000 | | from 33501 |
| [52169889292](https://github.com/Shenhan01-sys/uchron/actions/runs/52169889292), series 2 | `cb20f0f` | 7,000 | 39943 | |
| [52174420192](https://github.com/Shenhan01-sys/uchron/actions/runs/52174420192), series 3 | `cc096bd` | 6,500 | | from 47501 |
| [52177614697](https://github.com/Shenhan01-sys/uchron/actions/runs/52177614697), series 4 | `35ce64f` | 7,000 | 55989, 56640 | |
| [52180525533](https://github.com/Shenhan01-sys/uchron/actions/runs/52180525533), series 5 | `f4b1a49` | 7,000 | | |
| [52184436342](https://github.com/Shenhan01-sys/uchron/actions/runs/52184436342), series 6 | `4ccf8ba` | 7,000 | | |
| [52203218545](https://github.com/Shenhan01-sys/uchron/actions/runs/52203218545), series 7 | `f8ed2ef` | 7,000 | 83068 | |
| [52208553057](https://github.com/Shenhan01-sys/uchron/actions/runs/52208553057), series 8 | `4cf6eae` | 7,000 | | |

Of the 25, 20 are drawn again whenever the tests run; the other five had the same causes as some of those, as far as we could
see. With real applications, series 1 failed in 2 of its
69 rounds, and series 2 and 6 in 1. Those two were the same thing: `uchron blame` named the right request, in 66.9 and in 83.9
seconds, and we had set a minute. In the last series it took 7.7 to 12.4.

In number 83068 a page tells two things in an order that is rare, and uchron took that for the intruder's work that still showed. A
good patch could have been refused for the same reason.

What the lot does not draw it does not test. In series 5 all was as known, and yet two bad patches could have gone in, for a
rule that forgives codes drawn by chance forgave codes made from the time as well. The made-up application has no code that is
made of the minute, so no history could have shown it. Somebody who had not written that rule found it, by trying to break it.

## A store on a busy day

The third application is an online store, OpenCart 4.1.0.4 with MariaDB, unchanged, with 1,200 things in its catalogue and
300 shoppers at once, played by a program: they look around, search, fill carts, and pay. One in eight visits ends with an
order. In the middle of that somebody finds a page that sets prices, and 300 things cost 1.00. (That hole is ours, for we
publish no way into the real store.) People go on buying. Then, while they do:

- a patch that closes the hole, but after which nobody can pay any more, is refused;
- the right patch goes in from before the prices were changed. Afterwards every price is what it was, and every order that
  anybody was promised is there, once, with the things they bought, and none of those 300 things was sold at 1.00.

| Requests, and a second | Orders promised | Replayed into each twin | Taken for the patch, all in all | Visitors waited for the swap | Slowest answer |
|---|---|---|---|---|---|
| 56,718, 116 | 51 | 44,156 | 4 min 18 s | 0.55 s | 3.0 s |
| 77,422, 117 | 67 | 64,638 | 5 min 45 s | 0.44 s | 4.0 s |
| 53,535, 115 | 55 | 40,746 | 3 min 55 s | 0.37 s | 2.8 s |

These are three runs in a row, of 8 to 11 minutes each, all on 27 December, in a machine of [boxd](https://boxd.sh)'s with
16 processors. Of 173 orders none was lost and none doubled, and no request failed. Going back to a backup from the same
moment would have lost 40 to 56 orders each time. The patch that breaks the till was refused within 71 to 156 seconds. In
the second run the witness told other prices than the store on nine pages: it had put a list away for the next visitor a
moment earlier. Asked again, the two agreed, and nobody had to wait for that. These runs are of an earlier commit, [`ea63b61`](https://github.com/Shenhan01-sys/uchron/commit/ea63b61).

Two things about that pace. It is the mean of the whole day; in the first ten seconds, while people were still coming in, it
was under 50 a second. And we had wanted 40 of every 100 requests to be for pages that the store itself makes. There were
14: the others were for pictures and styles, as in a real store, and those are easy to serve.

What this does to people is still yours to settle. Whoever saw 1.00 and bought now has an order at another price than they
saw, for in the history that goes on nobody ever changed it. (We checked that no such thing was sold at 1.00, and not each
price.) The journal knows who they are.

## Who did it, among fifty thousand requests

The same store, the same 300 shoppers, and this time nobody knows the number of the request. Somebody sees $1.00 on a price
tag and asks [`uchron blame`](blame.md). In the last of three such runs on that machine, 50,108 requests had come between the point and the first
page with that price, at 122 a second, and they went on coming.

- The page was clean in one answer and not in the next one anybody got, 195 requests later.
- Of the 49,913 requests on the way there, 573 were picked for a twin to hear again. The others wrote nothing, and nobody needed later what they told.
- Of the 195, two may write. A twin without the second of them never came to show the text. It was the right one.
- All of it took **36.5 seconds**.

The first of the three had found the right one as well, but its twin lived through everything, and it took 281 seconds. That
is why a twin now hears only what matters. The second took longer than the 60 seconds we had set for it. The series above does the same with 60 shoppers, on GitHub's servers.
