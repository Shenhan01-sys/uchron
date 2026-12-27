# What was tested, and what came out

[Uchron](../README.md)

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
- an agent, a script, that does as the intruder's page tells it, and makes every mistake before it gets the patch right;
- the same from a time instead of a point, on points nobody asked for, eighty of them in a row;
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

The [x86-64 workflow](../.github/workflows/x86-64.yml) does all of that from nothing on clean servers, every round on a new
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
