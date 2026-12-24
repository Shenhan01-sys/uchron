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
$ uchron point shop                         # now and then: a point to patch from later
$ uchron patch shop --from pnt_… --with fixed.deb -- 'dpkg -i fixed.deb'          # a rehearsal, with a report
$ uchron patch shop --from pnt_… --with fixed.deb --swap -- 'dpkg -i fixed.deb'   # and the real thing
$ uchron undo shop                          # or uchron keep shop, to make it final
```

This is the report on the nginx update that Ubuntu published, and pulled back the same day:

```
lab-shop run 1: the patch changed 11 answers, not all of them accepted: nothing swapped

  patch    sha256sum /usr/sbin/nginx && nginx -s stop; for i in $(seq 100); do pgr…
  replay   34 requests since pnt_d278455b611bf78fe72e, in 14 s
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
- a gate that is stopped and started again, before a patch and after it;
- a web server that goes away for a while, and a gate that is killed in the middle of its work.

The [x86-64 workflow](.github/workflows/x86-64.yml) does all of that from nothing on clean servers.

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
