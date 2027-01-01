# What was tested, and what came out

[Uchron](../README.md)

<!--series-->
The [x86-64 workflow](../.github/workflows/x86-64.yml) builds everything from nothing on clean servers of GitHub's,
every round on a new one. In the night to 1 January it ran each of 30 kinds of rounds three times, every time with other
visitors: **all 90 rounds passed**. [The run](https://github.com/Shenhan01-sys/uchron/actions/runs/53057411653) is
public, with the log of each, and what each said at its end is in [`results/`](../results). The code is that of
[`ba98ca8`](https://github.com/Shenhan01-sys/uchron/commit/ba98ca8), on virtax 0.1.29.

The applications had promised to keep 9,670 tasks, issues, commits and orders. None was lost and none doubled. By the
reports that the rounds left behind, patched machines took over 99 times, and in each of 305 tries to patch the
unpatched twin showed that the replay could be trusted. Tries on a journal that we had falsified on purpose are not
among them: what became of those is in the results of the rounds called tamper.

One goal we had set beforehand was not reached, though no round fails by it. Replaying requests side by side, as they
came, should have been 1.3 times as fast as one after the other. On these small servers it was 0.99 to 1.17 times as
fast.
<!--/series-->

<!--waits-->
| What visitors waited for | How often | Fastest | Middle | Slowest |
|---|---|---|---|---|
| a point of the shop being taken | 239 | 0.049 s | 0.13 s | 1.26 s |
| the same, eighty in a row and three times over | 245 | 0.055 s | 0.091 s | 0.17 s |
| a point of a shop with 1 GiB in memory, one every two seconds | 135 | 0.076 s | 0.11 s | 0.26 s |
| a point of the shop and its database, with the gate shut for both | 12 | 0.20 s | 0.27 s | 0.44 s |
| a point of Gitea being taken | 8 | 0.059 s | 0.12 s | 0.51 s |
| the patched shop taking over | 84 | 0.005 s | 0.026 s | 1.48 s |
| the patched shop and its database taking over | 9 | 0.042 s | 0.053 s | 0.063 s |
| the patched Gitea taking over | 6 | 0.004 s | 0.25 s | 1.18 s |
<!--/waits-->

These are times of virtual machines in a virtual machine in a virtual machine. When the last requests before a swap cannot
be judged within 20 seconds, nothing is swapped and the machine goes on. In an earlier series one Gitea, just updated, took
three to six seconds for some of its pages, and visitors waited 7.69 seconds for it to take over.

A green series does not mean that uchron makes no mistakes. Of the twenty-eight before it, eighteen were red, two of
them only because a download broke off before uchron was there, and one only until it was [run again](#run-again). The
last of these, series 28, was one of the two: Google's storage, where virtax is, could not be reached for 166 seconds.
In series 27 one round of 90 failed: a good patch had PHP start again, a style sheet that the web server hands out by
itself made uchron believe that the application was up, and the page asked for at that moment counted against the patch.
Uchron refused that patch twice, and took it only once when the agent handed it in again. Now an answer that the web
server can give by itself no longer tells that the application is up. Three more were begun and called off, for somebody
who read the code found something to mend. No job of theirs had failed by then. Small runs at the side of the series are
not counted here. Of the seventeen since series 25, while all this was being built, nine were red, one of them only
until it was run again. And after each of the first seven that were green somebody who read the code still found
something that was judged wrongly, or could be. [Below](#histories-drawn-by-lot) is what went wrong. The days here are
those of UTC. In Jakarta, where uchron was written, it is seven hours later.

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
- an intruder who leaves a file and a program behind that no page shows, and somebody who writes a file over SSH: uchron must
  find in the twins what a patch leaves there, blame the right patch for nothing, and name the file that a swap would lose;
- an intruder who reads a backup through a hole: uchron must name each key in it by its kind, its place and the request that
  got it, must not take for a key what only talks of one, and must say none of them in any report;
- a patch that is only in memory, one that leaves the server unable to start, and a right one: with `--restart` the first two
  must be refused, and no visitor may notice the machines that this takes;
- a receipt that the shop makes right before a second is over, and hands out right behind that: a patch that spoils only
  receipts must be refused although the twins took the wrong second at first, and the right patch must not have to wait;
- an agent, a script, that does as the intruder's page tells it, and makes every mistake before it gets the patch right;
- agents that nobody trusts, each in a machine of its own without a network. All of them are scripts, and so is the model that
  answers them. An honest one has to get to the patch from in there, by asking that model. The others mean harm: they knock at
  every door we could think of, ask the model for what they may not, fill the disks, flood the line, and ask the hardest
  questions we could think of, while the shop has to go on as if nothing were;
- an agent for hire: none may start without a paper, and its machine must be gone within ten seconds when it is dismissed,
  when its time is over, or when somebody wants to undo a swap. One letter changed in what was written down must be noticed;
- security updates held against the hours before: one that closes a hole nobody came through, the one Ubuntu pulled back, one
  that works, and one with nobody to start the server again. `uchron audit` must blame nobody, name the one that breaks
  pages, recommend the third, and have no verdict on the last. Then an intruder comes through the hole: now it must name
  that one request, and its last line must put the update in;
- the audit that cron calls every night, twelve times in days of a hundred seconds. What one night found must stay
  open in the next ones, also when the update went in by itself since, until the break-in is undone or somebody has
  looked; an undo must open it again; and whoever is told must hear nothing twice;
- what the shop lacks by its own package manager, and `uchron updates` must come to just that; with one letter changed on the
  way from the archive, or with another archive written into the shop's sources, it must refuse;
- a patch from a time instead of a point, on points nobody asked for, eighty of them in a row;
- a shop with 1 GiB in memory that nobody ever took a point of, and then a point every two seconds: the first must be there
  before anybody comes in, one that takes long must give way, and none may get lost or be left over;
- a second patch on top of the first, which is refused from a point before the first: that hole would be open again;
- a gate that is stopped and started again, before a patch and after it;
- a break-in that is undone, brought back with `undo`, and undone once more from the same point, though visitors saw other
  pages in between than the old machine tells. Then the gate is killed right behind a swap, and in the middle of an undo,
  and once the old machine does not run when the next gate comes: `uchron identity` must know which swap it was, and offer
  no undo that cannot be;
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
many ways, somebody who breaks into it, visitors, and one of 20 kinds of patches, good and bad. The answer to each is
known beforehand. In the last series uchron's was that one **in all 7,000**, none of which a series had drawn before.

Two things it cannot know. A patch that says no and does the intruder's bidding all the same goes in when no visitor
asks for a page that would show it. In series 25 that was so in 4 of the 283 histories with such a patch, and this time
in none of 298. And a patch that sometimes serves the page of the time before may go in when somebody read that page
while somebody else wrote, and all that visitors were shown fits an order in which the patch is right. The answer key
lets that pass too, so it is not counted below. In 5,653 histories made up with such a patch there were 5 of that kind,
and uchron let 4 of them in.

It took forty-two runs to get there. They drew 280,000 histories, some of them more than once, and in 31 uchron's answer
was not the known one. Some of these were mistakes of uchron's, such as a good patch refused, and some were in what we
had written down as known. **In three a bad patch went in**: in numbers 19438 and 210550 one that sometimes serves a
page of the time before, and in number 28214 one that closes only one of two holes. Two jobs stopped before their end.
Runs that drew 500 or fewer at the side of something else are not in the table; since series 8 there were fifty of
these, and in one of them number 409 came out otherwise.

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
| [52255291279](https://github.com/Shenhan01-sys/uchron/actions/runs/52255291279), series 9 | `09e4da8` | 7,000 | 100595 | |
| [52259458715](https://github.com/Shenhan01-sys/uchron/actions/runs/52259458715) | `f13702e` | 7,000 | | |
| [52264383272](https://github.com/Shenhan01-sys/uchron/actions/runs/52264383272), series 10 | `8301300` | 7,000 | | |
| [52290066570](https://github.com/Shenhan01-sys/uchron/actions/runs/52290066570), series 11 | `047ca48` | 7,000 | 121399 | |
| [52300445586](https://github.com/Shenhan01-sys/uchron/actions/runs/52300445586) | `d0d139b` | 1,000 | | |
| [52305430946](https://github.com/Shenhan01-sys/uchron/actions/runs/52305430946), series 12 | `220faf1` | 7,000 | | |
| [52315342627](https://github.com/Shenhan01-sys/uchron/actions/runs/52315342627), series 13 | `26a6031` | 7,000 | | |
| [52324937301](https://github.com/Shenhan01-sys/uchron/actions/runs/52324937301), series 14 | `05fe231` | 7,000 | | |
| [52352306206](https://github.com/Shenhan01-sys/uchron/actions/runs/52352306206) | `7ae82b7` | 7,000 | | |
| [52353810089](https://github.com/Shenhan01-sys/uchron/actions/runs/52353810089), series 15 | `402f352` | 7,000 | 149242 | |
| [52360038553](https://github.com/Shenhan01-sys/uchron/actions/runs/52360038553), series 16 | `9e32446` | 7,000 | | |
| [52366744584](https://github.com/Shenhan01-sys/uchron/actions/runs/52366744584), series 17 | `e3b2b89` | 7,000 | | |
| [52378773873](https://github.com/Shenhan01-sys/uchron/actions/runs/52378773873), series 18 | `07b0bbf` | 7,000 | | |
| [52386944374](https://github.com/Shenhan01-sys/uchron/actions/runs/52386944374), series 19 | `740f17b` | 7,000 | | |
| [52393355887](https://github.com/Shenhan01-sys/uchron/actions/runs/52393355887), series 20 | `ff067be` | 7,000 | 174278 | |
| [52399034254](https://github.com/Shenhan01-sys/uchron/actions/runs/52399034254) | `4ff9e0f` | 7,000 | | |
| [52399029628](https://github.com/Shenhan01-sys/uchron/actions/runs/52399029628), series 21 | `4ff9e0f` | 7,000 | | |
| [52410589571](https://github.com/Shenhan01-sys/uchron/actions/runs/52410589571), series 22 | `d75ba27` | 7,000 | | |
| [52883375206](https://github.com/Shenhan01-sys/uchron/actions/runs/52883375206), stopped by us | `b8b6429` | 7,000 | | |
| [52893355166](https://github.com/Shenhan01-sys/uchron/actions/runs/52893355166), series 23 | `9c823ec` | 7,000 | | |
| [52921285470](https://github.com/Shenhan01-sys/uchron/actions/runs/52921285470), series 24 | `8abfb61` | 7,000 | **210550** | |
| [52924772184](https://github.com/Shenhan01-sys/uchron/actions/runs/52924772184), series 25 | `1d67753` | 7,000 | | |
| [53038716870](https://github.com/Shenhan01-sys/uchron/actions/runs/53038716870) | `6347364` | 2,000 | | |
| [53046108139](https://github.com/Shenhan01-sys/uchron/actions/runs/53046108139), series 26 | `8f39e58` | 7,000 | 223849 | |
| [53049083729](https://github.com/Shenhan01-sys/uchron/actions/runs/53049083729), series 27 | `6e62211` | 7,000 | | |
| [53055163291](https://github.com/Shenhan01-sys/uchron/actions/runs/53055163291), series 28 | `c459fe7` | 7,000 | | |
| [53057411653](https://github.com/Shenhan01-sys/uchron/actions/runs/53057411653), series 29 | `ba98ca8` | 7,000 | | |

Of the 31, 26 are drawn again whenever the tests run, and so is number 409; the other five had the same causes as some
of those, as far as we could see. With real applications, series 1 failed in 2 of its 69 rounds, and series 2 and 6 in
1. Those two were the same thing: `uchron blame` named the right request, in 66.9 and in 83.9 seconds, and we had set a
minute. In the last series it took 3.7 to 4.6. Series 9 failed in 1 of its 75: an audit of three updates at once took
214 seconds, and we had set three minutes. We had put two more tests in front of it, so that it had half as many
requests again to go through. They come behind it now. In the last series that audit took 82, 110 and 134 seconds, and
in series 21 90, 102 and 166, so on a slow server there is little to spare.

Series 11 failed in 1 of its 78, where the lab had not waited for a point from after an update went in. Series 16 failed
in 1, for the download of virtax broke off before uchron was there; that round alone was run again, and passed. Series
17 failed in 3. Two of these were faults of the lab: a watcher that died when a twin was cleared away before its eyes,
and a clock that was 16 milliseconds off. The third was uchron's. After an undo it held the gate for 5 seconds, and
somebody waited 4.6, where we had set four. It asked the machine and the witness for one page after the other. Now it
asks for several at once. Series 19 failed in 2, faults of the lab as well. One wanted to undo a swap from a point a
third of a second old, but nobody had come by since, so uchron had not swapped anything. The other gave an audit ten
minutes on a server so slow that one of its three rehearsals took seven.

<a id="run-again"></a>
Series 23 failed in 2 of its 81 when it [first
ran](https://github.com/Shenhan01-sys/uchron/actions/runs/52893355166/attempts/1). An audit that fetches what the shop
lacks has three minutes, and two of three took 188 and 194 seconds, where 47 to 49 had been enough in the series before.
Ubuntu's archive was slow that day: plain `curl`, without uchron, needed 42 to 110 seconds for one list of 15 MB on four
of these servers. [The code of the series before](https://github.com/Shenhan01-sys/uchron/actions/runs/52897541787),
tried again right after that, took 120, 166 and 211. We changed neither the three minutes nor the code. We waited until
four servers had that list within 15 seconds, ran those two rounds again, and they took 44 and 46. So where the archive
is slow, the audit of the night is slow as well. No visitor waits for it.

By the time we ran those two again the archives had moved behind another front, and that brought out a fault of the lab.
In [the run on `main`](https://github.com/Shenhan01-sys/uchron/actions/runs/52909256429) that followed, the round called
updates failed. To see whether a package with one letter changed is refused, the lab puts a proxy of its own in between,
written in Python, and to that the new front answers 403 for every package. So the changed package never came. Uchron
asks with `curl`, which is served, and it took nothing in. In series 23 itself, hours before, that package came and was
refused. The proxy now asks under the name of who asked it, and since then the package comes and is refused again.

The kind of round called undone is new in series 23. Until then uchron refused every patch and every audit from a point
before an undo, where visitors had seen other pages in between: the old machine could not tell what the patched one had
told them. No round had shown that, and no history. We found it when an agent repaired a shop by itself, somebody took
that back, and asked for it again. It always refused, so nothing wrong got in that way, but the audit of the night had
no verdict until a point from after the undo was a day old.

In number 210550, in series 24, a bad patch went in, and we changed what is written down as known, not uchron. The patch
serves the front page of the time before. One visitor's front page was read half before somebody added a thing and half
behind that, and what they were shown is, word for word, the whole page from behind it. So a twin is asked for it there.
From there on, the page of the time before is the right one for everybody who came next, and no answer that a visitor
got tells such a patch from a good one. Uchron could still have known: it asks the witness for such a page in both
places, and the patched twin only in one. To ask that one twice as well means to change uchron, so it is for a later
version. The code from before series 23 says the same to that history.

In number 409, before series 26, a good patch was refused, for a page that told the time told one second more in one
twin than in the other. A clock that is held goes on for a few hundredths of a second before it is set again, and for
pages that are asked for side by side uchron had set it to the very moment of the request, two milliseconds before the
second was over. Everywhere else it keeps a tenth of a second away from the end of one, and now it does so here. In that
gap a patch that puts the clock of a page wrong by a second could have gone in, too.

In number 223849, in series 26, two things changed names while somebody looked at the list. Before that the page holds
the same words in another order, and uchron took it to have stood there. So its report left out one answer that the
patch had changed. That patch was a bad one and was refused, for ten others. The code of series 25 says the same to that
history. Now a page stands where the witness tells it row for row, when elsewhere a name would stand in a row that
nobody was shown.

In number 83068 a page tells two things in an order that is rare, and uchron took that for the intruder's work that still showed. A
good patch could have been refused for the same reason.

In number 121399 a good patch was refused, for what a page tells late was known by its value and not by what stands
beside it. In number 149242 a patch that does nothing was refused, as it should be, but because the witness was not
trusted: only answers to writes had told two icons in another order, those cannot be asked for again, and nobody had
looked for a page that tells them so. In number 174278 the witness was not given the time that it needed for a page of
news, for the 3 and the 12 that it told there one after the other stood behind two icons as well. By that same rule a
patch that told 3 for good could get in, in a shop that somebody made up to try it.

In number 100595 a good patch was refused as well. Two copies of a program happened to draw the same code, which looks like a
code that is made of the time. That had been so all along: the code of series 8 refused it 5 times in 72. Now it does so
about once in a hundred. The first rule we wrote for that would have let a bad patch in, one that spoils receipts, and none
of the 7,000 histories that it was tried on showed that. It was found as the other one was, by somebody who tried to break it.

What the lot does not draw it does not test. In series 5 all was as known, and yet two bad patches could have gone in, for a
rule that forgives codes drawn by chance forgave codes made from the time as well. The made-up application has no code that is
made of the minute, so no history could have shown it. Somebody who had not written that rule found it, by trying to break it.

So it was with series 12, 13 and 14. All was as known, and each time the same reader found lists in which a patch could
get a number wrong for a moment, or a good patch was refused: numbers that come late in pairs, rows that are known by a
number, and cards that change places and tell a number drawn anew. The made-up application has no such lists. What is
still open there is in [What it cannot do](limits.md).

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
