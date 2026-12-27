# What would have been otherwise

[Uchron](../README.md)

Most break-ins are never seen by anybody. What everybody does see is that a security update is waiting. `uchron audit` asks it
about the past: had it been in since yesterday, which answers would have been otherwise?

```console
$ uchron audit shop --updates folder/ --restart shop-restart
```

The folder holds the `.deb` files. They are put into a twin, every request since the point is sent again, and in the end
there is one of these:

| It says | When | Exit code |
|---|---|---|
| **put them in** | no answer in the journal would have been otherwise | 0 |
| **look first** | some would, and all of it follows from one request, or from two or three | 3 |
| **they break something**, or **pages change** | what changed does not come down to so few | 3 |
| **not known**, and why | the replay cannot be trusted, or the old code still runs, or nobody came | 1 |

It never swaps. The first two end with the command that puts the updates in, and the second one puts them in from before that
request. So it can run every night, and a job that only passes on what does not exit with 0 is quiet until there is something
to read.

## How it finds what it began with

1. All updates go into one twin. When no answer changes, that is all, and it is what happens most nights.
2. If some do, the first request that was answered otherwise is taken away from another twin's history. When everything else
   then is as it is with the update, all of it followed from that one.
3. If not, the first of what is left is taken away as well, up to three.

There is no new judge in this. Every step is a rehearsal of [`uchron patch`](judging.md), and `uchron report --run N` shows
each.

**What a mere restart does is not the update's doing.** Services have to start again for an update to work, and then a page
may say "open since 14:02" or have forgotten something. So a third twin gets no update and only has its services started
again. What changes there as well is not held against the update.

**An update does nothing until what runs the old code is started again.** Until then the new files lie on the disk, and the
machine answers as if nothing had been done. We tried: 65 updates went into an Ubuntu without a word of complaint, and nginx,
PHP and cron went on running the old ones. An audit that does not look would say that all is well. So
[the script](../crates/uchron/src/uchron-update.sh) that puts them in reads from `/proc` who still runs a file that is not
there any more. Where systemd runs the services it starts them again. Elsewhere `--restart` is the command for it. If somebody
still runs the old code then, there is no verdict. The same script puts them in for good, so `--swap` is held to that too.

**Whoever wants something else of the gate goes first.** At three in the morning somebody finds out about a break-in and types
`uchron undo`: the audit is over within a few seconds, with its twins, and says that it gave way.

## What it does not tell

- **Whether somebody broke in.** It names the request that would have been answered otherwise. That may be a thief's, or that
  of the only one who uses this page. Uchron cannot tell them apart, and a person can.
- **What shows in no answer.** Somebody who only read what they should not have, and got it in a page that looks the same
  with the update, is not found. A request that never got an answer is listed, for a hole that brings a server down looks
  like that.
- **Anything about a program that reads its own source only when it starts**, such as a service in Python, and still runs the
  old one: no file of it is missing. Name it in `--restart`.
- **More than the time allows.** A rehearsal that has not caught up after 15 minutes ends. In our lab that was enough for
  44,000 to 154,000 requests. It starts a day back, or from `--from`.

The idea is not ours. [Retroactive Auditing](https://apsys11.ucsd.edu/papers/apsys11-wang.pdf) (2011) and
[Poirot](https://pdos.csail.mit.edu/papers/poirot%3Aosdi12.pdf) (2012) ran old requests with a patch and without it to find
past intrusions, for programs they had made ready for it. Here it is the whole server, as it is, and the patch can then go
into that past.
