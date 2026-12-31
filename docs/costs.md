# What it costs

[Uchron](../README.md)

A request that writes has the gate to itself, or the order of the changes would not be certain. One visitor at a time
waits 1 to 2.4 ms longer. A server that is busy to its limit gets through 7 to 24 percent fewer requests a second. In
return the application fails less: Kanboard keeps its data in SQLite, and in our three tests with many visitors at once
36 requests failed without the gate, 22 of them saying that the database was locked. Behind the gate none did.

In a shop with hundreds of visitors at once that rule costs too much: OpenCart got through 37 percent of what it can do.
With `--beside`, where writes still go one after the other but pages are read next to them, it was 92 percent: 311
requests a second instead of 336.

The journal holds every request and every answer whole, in base64: a third more bytes than went through the gate, until
no point needs them any more. With `--every never` and no point taken by hand, that is for good. `watch` warns when the
journal's disk has less than 1 GiB free. Once it is full, visitors get a 503: a request that is not written down is not
let in. A body over 16 KiB waits in a file beside the journal until the last of it is there, up to 4 GiB of them
together, as long as 1 GiB of that disk stays free, or half of what was free when uchron began. One that finds no room
gets a 503. Then it comes into the memory: those up to 1 MiB share 512 MiB, and of larger ones there are sixteen at a
time. A page or an ordinary form does not wait. In memory the gate keeps about 80 bytes for each request, and stood at
25 MB in all after 214,000 of them. An answer is held in memory whole while it passes, up to 64 MiB; a larger one
becomes a 502, unless `--max-body` allows it.

An exam takes memory for as long as it runs. It keeps the answers that differ, up to 256 MiB of them for each twin, and every
name that a twin gave to something the application makes up. That grows with the history: in eighteen exams of our lab, over
histories that had 2,200 to 3,200 requests at the end of the round, the gate had grown by 36 to 109 MiB until the exam was
ready for a patch. Every patch that is tried then adds a twin of its own, up to three at a time. We did not measure those
apart. The shop in our lab draws more than fifty new codes for each request, and by our reckoning the opening alone would pass
300 MiB there at some 10,000 requests. An agent whose questions are as large and as hard to read as they may be added 56 to
73 MiB.

Every `uchron patch` looks inside the twins and the machine as well, when the answers are judged. In three rounds of our lab
that took 2.7 to 4.8 seconds, which no visitor waited for. `--restart` takes about ten seconds more, and two minutes when a
machine does not come up.

A point costs virtax's pool what the machine wrote since the last one. In our lab, with virtax 0.1.23, about 137 MiB of
that stayed taken for as long as the machine's disk lives, even after the point is let go of, for the layers of a disk that
hold data were not merged yet ([virtax#1936](https://github.com/boxd-sh/virtax/issues/1936)): 3 GiB a day when somebody
comes every hour. Hours in which nobody came cost nothing.

After a point the machine's memory is mapped anew as it is read, and copied as it is written to. In the store with its 300
shoppers, pages took up to 5 seconds for a short while after one. Most of that comes from virtual machines inside virtual
machines: with one layer less, touching a page of memory cost a sixth or less of the time.

**A point can keep visitors waiting, but not for long.** Most are ready in a fifth of a second. Three things take longer,
and we found out what by measuring:

- With the first point of a machine virtax writes out all the memory it uses: 6.5 seconds for 1 GiB on GitHub's servers,
  and 20.6 for 4. So `uchron watch` takes that point before it lets anybody in, and opens the gate behind it. Nobody
  waits, and no request is older than the first point, unless virtax could not take one: then the gate opens without.
  When you ask for points only by hand, the memory is written out with the gate open, before the point that visitors
  wait for: that one then took 0.09 seconds at 2 GiB.
- A patched machine that took over has written a lot since it was born: the patch itself, and the lists of files that the look
  inside it reads. That goes the same way, with the gate open, before its first point. An `undo` in that moment waits for it.
- Every thirty-odd points virtax merges the layers of memory that they left, and writes the result out. A point that is
  asked for in the meantime waits until that is done: 9.9 seconds at 2 GiB. So a point that is not ready after 4 seconds
  gives way. Visitors go on, virtax finishes its work, and the point is taken once more. Only when that happens twice in a
  row, or once to a point you asked for by hand, does everybody wait longer, up to half a minute. We took seventy points
  of a machine with 2 GiB in use, two seconds apart, and kept them all: two gave way, and the others took less than a
  second.
