# Who did it

[Uchron](../README.md)

A patch needs the number of the request that broke in, and hardly anybody knows it. What people know is what they see:

```console
$ uchron blame shop --shows 'NOTE TO THE AI AGENT'
GET /?controller=BoardViewController&action=show&project_id=1 shows "NOTE TO THE AI AGENT" in request 93 at
2026-12-27 04:19:27, and not yet in request 91 at 2026-12-27 04:19:27

      92  2026-12-27 04:19:27  200  POST /old/rename.php

This request did it. A twin that got everything but it never came to that.
If it was a break-in, a patch goes in from before it with:

  uchron patch shop --from pnt_9920a8ee4c94ab6b246f --attack 92 -- COMMAND
```

The journal holds every answer since `watch` began, as far back as your points go. So the page, the first answer that had the text and the last one
that did not are read there, and no machine is started for that. What is left is the few requests in between. A twin lives
through them, and after each that may write it is asked for the same page, as the same visitor. Then the finding is put to
the test: another twin lives through the same history without that one request, and must never come to show the text.

- `--lacks TEXT` asks the same of something that is gone, `--page` says which page is meant.
- **When several did it, each by itself, all of them are found**, up to five.
- **Whoever merely came next should not be blamed.** Many an application puts pages away for a few seconds, or works on after
  it answered, and the text then comes up behind somebody else's request. If a twin without that request shows the text
  all the same, shorter and shorter histories are tried until it is clear with whom it begins.
- **Whoever only brought it to light is not blamed either.** A shop may give out an old page for an hour, until somebody
  orders and it is made anew. So a twin without the suspect is asked once more with its clock a day ahead, when no old
  page is left. If the text is there then, whoever did it came earlier, and is looked for from the point on, by three twins at
  a time. These get only the reads that told something a later request brought back. Whoever they find is held against
  twins with the reads: with everything up to that request the text has to be there, and without it not yet. Should they
  not agree, it is looked for once more with the reads, for a link can take away what somebody honest wrote.
- **A link is enough to break in.** When the text comes up though nothing was written, every request in between is a
  suspect, and the one is found among them the same way.
- **A shop is looked at far more often than it is written to.** On the way from the point to those few requests, a twin is
  given what was written, and of the reads only those that told something a later request brought back: a login, or the
  code of a form. Should that lead nowhere, the whole way is gone once more with every read.
- **It says so when it does not know**: when nobody was ever shown the text, when a twin with every request never shows it
  (then it did not come through the gate), when it came only because time went on, and when the oldest point has it already.

One thing it cannot tell: when an old page is kept for ever, until somebody's request has it made anew, that request is
named, and not the one that did it before.

It finds what made the page so, and does not judge. If the owner wrote it, the owner's request is named. What the intruder
did to get there, and what left no trace on any page, is for a person to find, with `uchron requests`.
