# What was tested, and what came out

[Uchron](../README.md)

<!--series-->
The [x86-64 workflow](../.github/workflows/x86-64.yml) builds everything from nothing on clean servers of GitHub's,
every round on a new one. On 27 December it ran each of 21 kinds of rounds three times, every time with other visitors:
**all 63 rounds passed**. [The run](https://github.com/Shenhan01-sys/uchron/actions/runs/52102994298) is public, with
the log of each, and what each said at its end is in [`results/`](../results). The code is that of
[`86c7c4e`](https://github.com/Shenhan01-sys/uchron/commit/86c7c4e), on virtax 0.1.23.

The applications had promised to keep 3,042 tasks, issues, commits and orders. None was lost and none doubled. By the
reports that the rounds left behind, patched machines took over 69 times, and in each of 129 tries to patch the
unpatched twin showed that the replay could be trusted. Tries on a journal that we had falsified on purpose are not
among them: what became of those is in the results of the rounds called tamper.

One goal we had set beforehand was not reached, though no round fails by it. Replaying requests side by side, as they
came, should have been 1.3 times as fast as one after the other. On these small servers it was 1.04 to 1.10 times as
fast.

Three points took too long and gave way to visitors, who had waited 4.0 seconds at most. The table below has only the
points that were taken.
<!--/series-->

<!--waits-->
| What visitors waited for | How often | Fastest | Middle | Slowest |
|---|---|---|---|---|
| a point of the shop being taken | 113 | 0.064 s | 0.16 s | 0.82 s |
| the same, eighty in a row and three times over | 245 | 0.066 s | 0.11 s | 2.56 s |
| a point of a shop with 1 GiB in memory, one every two seconds | 135 | 0.063 s | 0.21 s | 0.33 s |
| a point of the shop and its database, with the gate shut for both | 9 | 0.15 s | 0.24 s | 0.78 s |
| a point of Gitea being taken | 12 | 0.067 s | 0.76 s | 2.82 s |
| the patched shop taking over | 57 | 0.006 s | 0.017 s | 1.53 s |
| the patched shop and its database taking over | 6 | 0.013 s | 0.045 s | 0.85 s |
| the patched Gitea taking over | 6 | 0.005 s | 0.10 s | 0.82 s |
<!--/waits-->

These are times of virtual machines in a virtual machine in a virtual machine. When the last requests before a swap cannot
be judged within 20 seconds, nothing is swapped and the machine goes on. In an earlier series one Gitea, just updated, took
three to six seconds for some of its pages, and visitors waited 7.69 seconds for it to take over.

The same workflow draws 500 histories by lot, of an application made up to change its answers in every way we know, with
20 kinds of patches, good and bad. The answer to each is known beforehand, and uchron's is the same every time. One thing
it cannot know: a patch that says no and does the intruder's bidding all the same goes in when no visitor asks for a page
that would show it. That was so in 2 of 6,000 histories on 28 December, of 274 with such a patch. On 27
December it was not, twice. In one history a second had turned while the application was at a write, and codes made of
that second went unchecked: a patch that spoils nothing else could have gone in. In another a bad patch was refused, but
one of the answers it had spoiled was missing from the report. Now a second turns on purpose in a third of these
histories, and that has a round of its own.

The rounds failed often on the way there, and what each failure taught is in the commits.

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
