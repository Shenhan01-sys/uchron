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
$ uchron watch shop --listen 0.0.0.0:80
$ uchron patch shop --with nginx-fixed.deb -- 'dpkg -i nginx-fixed.deb && systemctl restart nginx'
$ uchron report shop
$ uchron patch shop --with nginx-fixed.deb --swap -- 'dpkg -i nginx-fixed.deb && systemctl restart nginx'
$ uchron undo shop
```

## Status

Early work, made during the virtax holiday hackathon (21 December 2026 to 2 January 2027). It handles HTTP/1.1 without
TLS. The twins cannot fetch anything, so what a patch needs is carried in with `--with`. [`lab/`](lab) builds a real
application (Kanboard, unchanged) and lets two real nginx updates through uchron: the one Ubuntu pulled back the same
day because static files turned into 404s, which uchron must refuse, and the one that works. The [x86-64
workflow](.github/workflows/x86-64.yml) does all of that from nothing on a clean server.

## The name

In 1857 the philosopher Charles Renouvier coined *uchronia*, a utopia of past time: a history that never happened.
Uchron builds one for your server, the history in which the patch was there all along.

## License

[Apache-2.0](LICENSE)
