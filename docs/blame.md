# Who did it

[Uchron](../README.md)

A patch needs the number of the request that broke in, and hardly anybody knows it. What people know is what they see:

```console
$ uchron blame shop --shows 'NOTE TO THE AI AGENT'
GET /?controller=BoardViewController&action=show&project_id=1 shows "NOTE TO THE AI AGENT" in request 93 at
2026-12-27 04:19:27, and not yet in request 91 at 2026-12-27 04:19:27

      92  2026-12-27 04:19:27  200  POST /old/rename.php

This request did it. A twin without it never came to that.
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
  page is left. If the text is there then, whoever did it came earlier. One twin goes that way again and is asked, right before
  each write and right behind it, what the page will be like a day later, and where there are more than sixty writes the
  next twin is asked about the next sixty. That is only a hint, for such a question can change a machine. So it is held
  against twins that are asked nothing on the way: with every write up to that one the text has to be there, with those
  before it not yet, and with all but that one never. When no hint holds, histories of all lengths are tried, and that
  takes minutes.
- **A link is enough to break in.** When the text comes up though nothing was written, every request in between is a
  suspect, and the one is found among them the same way.
- **A shop is looked at far more often than it is written to.** On the way from the point to those few requests, a twin is
  given what was written, and of the reads only those that told something a later request brought back: a login, or the
  code of a form. Should that lead nowhere, the whole way is gone once more with every read.
- **It says so when it does not know**: when nobody was ever shown the text, when a twin with every request never shows it
  (then it did not come through the gate), when it came only because time went on, and when the oldest point has it already.

What it can still get wrong, or miss:

- When an old page is kept for ever, until somebody's request has it made anew, that request is named, and not the one that
  did it before.
- The reads from before the last clean page are left out when nobody needed later what they told, and the report says how
  many. If one of them was a link that hid something, whoever honestly wrote that can be named, and not who showed it again.
  And if one of them did what a later request did too, only the later one is named.
- The twin that gives the hint is asked each time two hours later than before. If the page is another one at some hours, such
  as a shop that is closed at night, one of the questions can fall into them, and then whoever changed the page next can be
  named.
- When a page was put away and what it told would have ended within a day all the same, such as an offer until tonight,
  nobody can tell the day from the one who ended it before. Then the request that had the page made anew is named, and the
  report says that a twin without it came to the same a day later.
- When something covered the page for a while, such as a shop that was closed, whoever opened it again can be named, and not
  the one who changed what was under it before that.
- When a link works only for somebody who is logged in, the login can be named, and not the link. So look at what they opened
  after that as well.
- When only somebody who logged in sees the page, the login can be what stands between a twin with the text and one without
  any page. Then it says so, and names nobody.

It finds what made the page so, and does not judge. If the owner wrote it, the owner's request is named. What the intruder
did to get there, and what left no trace on any page, is for a person to find, with `uchron requests`.
