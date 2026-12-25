# Uchron

**Patch today, effective before the break-in.**

Uchron puts a gate in front of a [virtax](https://virtax.dev) machine and writes every request into a journal. When a
patch comes out, one command:

1. gives birth to two twins of the machine from a point in its past, on a network they cannot leave;
2. patches one of them;
3. replays every request since that point into both, with their clocks held at the moment each request came in;
4. compares their answers with what the machine answered then;
5. swaps the patched twin in, if the unpatched one answered exactly as the machine did and nothing changed that you do
   not expect. `uchron undo` swaps back, with everything written since.

The unpatched twin is the witness. If it does not answer exactly as the machine did, the replay cannot be trusted, and
uchron refuses to swap whatever the patched twin says.

```console
$ uchron watch shop --listen 0.0.0.0:80     # the gate: every request goes through it, into the journal
$ uchron patch shop --from 'last tuesday' --with fixed.deb -- 'dpkg -i fixed.deb'          # a rehearsal, with a report
$ uchron patch shop --from 'last tuesday' --with fixed.deb --swap -- 'dpkg -i fixed.deb'   # and the real thing
$ uchron undo shop                          # or uchron keep shop, to make it final
```

Nobody has to think of points beforehand. `watch` takes one as it starts and then every hour in which somebody came,
keeps those of the last day and one a day for two weeks before that, and stops before they fill virtax's pool, because
a full pool stops the machine itself. `--from` starts from the newest point from before the time it is given, and
`uchron points` shows them all.

This is the report on the nginx update that Ubuntu published, and pulled back the same day:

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
out: whoever broke into it may still be there.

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
- **Test what nobody asked for.** Only the requests in the journal are replayed.
- **Speak anything but HTTP/1.1 without TLS.** Put it behind whatever ends TLS today.

The journal holds passwords and customers' data. Only its owner may read it, and nothing shortens it yet.

## The name

In 1857 the philosopher Charles Renouvier coined *uchronia*, a utopia of past time: a history that never happened.
Uchron builds one for your server, the history in which the patch was there all along.

## License

[Apache-2.0](LICENSE)
