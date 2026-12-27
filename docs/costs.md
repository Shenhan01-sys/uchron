# What it costs

[Uchron](../README.md)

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
shoppers, pages took up to 5 seconds for a short while after one. Most of that comes from virtual machines inside virtual
machines: with one layer less, touching a page of memory cost a sixth or less of the time.

**A point can keep visitors waiting.** Most are ready in a quarter of a second. But about every seventh time virtax merges
the layers of memory that the points before it left, and writes out all the memory in use. In one test we took points of
two machines, of 640 MiB and 1 GiB, a few seconds apart. Six of the 43 kept the gate shut for 7 to 36 seconds. With
machines of 384 and 512 MiB it was never more than 3. We do not know yet why it holds up some points and not others. If
your machines are large, let points be taken when few people are there.
