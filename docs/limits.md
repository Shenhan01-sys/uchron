# What it cannot do

[Uchron](../README.md)

- **Bring back what was stolen.** Uchron repairs the server. Data that left it is gone. A key can be changed, though, so
  after a patch with `--attack` the report lists the passwords, keys, tokens and sessions that stood in the answers to
  those requests: the kind, the name each stood behind, and the request, never the value. It knows what others sent
  through the gate, and what keys usually look like. A key that has neither a telling name nor a known shape is not
  found, nor is one that left another way than in an answer, or that the intruder put into another writing first. An
  answer that was not kept whole, is larger than 8 MiB, or is packed in a way uchron does not read is named as such, and the report shows nothing of it. So
  an empty list is no proof, and customers' names and addresses are not in it. Of an answer with a key in it the report
  no longer shows what the attack was told then; what `--attack` does not name is shown as ever. Uchron changes no key:
  it does not know where else it is used. `uchron mend` tells the agent nothing of the list, and an audit has none; the
  report of a patch that an agent wrote has it, by `uchron report`.
- **Reach back before it watched.** There must be a point from before the break-in, and a journal since. A gate that
  is stopped, or killed, goes on with both when it starts again.
- **Follow an application beyond the machines it was told of.** The twins have no way out. An application that asks
  somebody else's server for part of its answers will answer differently there, and where a visitor asked for such a page
  since the point, uchron refuses to swap.
- **Patch an `efi` machine.** Nothing of virtax's runs in one, so no command can be run in its twins: neither a patch nor
  the clock helper gets in. It takes an `oci` machine, which is one made from an image.
- **Take back work the application puts off.** Mail that could not leave a twin during the replay may leave the patched
  machine once it has taken over, a second time.
- **Refuse what no answer shows.** It judges by what visitors were told, and `blame` finds only what somebody was shown. A
  page nobody asked for since, broken by the patch or by the intruder, is not noticed. So read a patch before you put it
  in, an agent's above all. A patch that says no and does the intruder's bidding all the same goes in when no answer shows
  that. But `patch` looks inside the twins as well, and the report warns of files, programs and open ports that the attack
  left and the patched twin still has.
- **See everything inside.** That look compares files that changed since the point, by their hash up to 8 MiB and by their
  size above. A file whose content differs in every twin, as a database's and a log's does, tells nothing, and what was
  written into one is not noticed. The twins are asked with their own programs: an intruder who was root before the point,
  and changed those, can lie. A program that is another file in every twin is not told by its name, nor is one that was
  there anyway, such as a shell, and is told something else each time. A log that is first written when an attack is turned away counts as something that the attack left. A
  machine without `find`, `stat`, `readlink` and `sha256sum` cannot be looked into, and where `find` does not know when a
  file's node changed it goes by a time that `touch` can set. The report says so in both cases.
- **Check every code that is made of the time.** A second may turn while the machine writes one, and the twins may take
  the wrong one. Two unpatched twins find that out together. Without `--attack` there is only one, and a code that is
  made of the attacker's too, as a commit on top of theirs is, comes out otherwise in the twin that was spared the attack.
  Uchron then takes such a code, and those made of it later, for drawn ones. It does not notice a patch that spoils
  nothing else. The same goes for a receipt that is made of a second and stands behind the same label as a drawn code, on
  the same kind of page: when every page of a shop calls either of them `code`, one that was seen to be drawn stands for
  both, and a patch that spoils only such a receipt may go in.
- **Give back a number that the attack took.** An application that counts its orders gave the intruder number 11, and an
  honest visitor 12. Without the attack that visitor has 11, and whoever asks for 12 gets the next one's. Where a visitor
  who wrote something was sent to such a number, uchron says so and does not swap, unless you `--accept` it. Where nobody
  was told the number, it does not notice.
- **Follow what visitors did not do.** What a cron job, or somebody over SSH, wrote since the point is not in the journal,
  and is gone after a swap. The report names such files before you swap, but not what they wrote into a file that visitors
  write as well, a database above all. The old machine still has it until `uchron keep`.
- **Tell a hole from an answer.** A request of the attack counts as fended off when it is answered otherwise. When it still
  gets the same status and at least half of what it got then, uchron refuses the patch until you have looked and `--accept`
  that request by its number. Three things pass for a no though the hole may be open: a page that tells mostly something
  else every time it is asked, a patch that puts what was stolen into a new layout, and an error of the server, a 503 now
  and then. The report shows what became of each, and points at those that still got a 200. If your application
  answers an attack alike whether it works or not, name that request in `--accept` as well, and uchron goes by what the
  attack left behind.
- **Tell what every restart would do.** `--restart` starts a copy of the disk with the machine's own command, once.
  Where something else starts the application, an operator by hand or a program outside, nothing comes up, and the
  report says that it could not tell. It says so as well when an attack is answered alike whether it works or not, and
  when a restart ends the login that the attack needs, or the attack was answered with a mere redirect. Then the patch
  is not refused, so read that line before you swap. The two machines are asked for ten requests of the attack and five
  pages at most: another page that only fails after a restart is not noticed. Of those five the report names the ones
  that ask who is there with a 401 or a 403, but not one that sends everybody to the login. They start with the
  environment that the machine had at the point, and one that somebody changed since is not tried. Machines that are
  watched together are not started again at all.
- **See two values trade places on a page that is never in one order.** When an application tells the same things now in
  one order and then in another, uchron counts whether every word is still there, and not which stands beside which. If
  an intruder gives the tea the price of the rum and the rum that of the tea, and the list is in another order each
  time, a patch that says no and does it all the same goes in. In a list that keeps its order it does not. There is one
  gap: a page that somebody opened in the very moment in which two names were swapped, on a list that puts the name in a
  tag of its own. Uchron may take that page to have stood before the swap, and then says nothing of it. In the answer to
  a write, which cannot be asked for again, it is enough that other pages, whatever they are about, are known to tell
  those words in both orders. When only the patched twin tells another order there, and no page was seen to do so, a
  good patch may be refused.
- **Keep secrets from an agent that wants them.** What looks like a secret is hidden from what the agent is told. The
  reports on the disk are for you, and keep what a patch printed as it was. An agent that means harm is root on a copy
  of the machine and can have anything printed in disguise. The pages it is shown may hold customers' names, too. Give
  `mend` a model of your own when they must not leave the house, and an agent that has a shell a user of its own: the
  journal is a file that only its owner may read.
- **Learn from people who only send.** What an application tells anew every time, such as how long it took, uchron finds out
  by asking for a page a few times. An answer to something that was sent cannot be asked for again. Where nobody ever opened
  a page and more than 20 answers tell such a thing, the replay cannot be trusted. Before it gives up it asks for pages
  that somebody opened later. When opening one of them changes something, the replay cannot be trusted either.
- **Trust every replay after a page came late.** While visitors wait, uchron never asks for two pages of one visitor at
  once, whom it knows by a cookie or credentials that stay the same. Where an application knows them by something else
  and shows what they looked at last, the replay may not be trusted. Then nothing is swapped.
- **Tell every race from a patch.** Many an application puts work off for a moment, and what it finds then depends on who
  was faster. When a few pages speak against a patch, and the application was late without it as well, uchron rehearses
  once more, with as much time after each write as the visitors had left. What still differs counts against the patch.
- **Tell every number apart where rows change places.** What an application tells late, or other every time, is known by
  what stands beside it in its row: words, numbers such as `#1042`, and what its tags hold, such as a picture. Five things
  can still hide a number that a patch gets wrong, for a moment or for good. Numbers in a row with neither a word nor a
  sign, `2 5 0`, are only known by their order. Where many rows give their number one name, as in `ana seen 7 times` or `7
  visits by ana`, and one of them is drawn anew each time, all of them may be taken for such. A name that comes more than
  one box behind its number, as in a card with many lines, is not looked for so far away. Where rows come and go, one may
  stand just where another stood, above all when they are known by a short number, `#12`, or by nothing that stands right
  beside. And where rows change places on a page that also shows a small number drawn anew each time, a wrong number may be
  just the one that the other had, so that the page has the same words as before. It errs the other way as well: where a
  list is in another order every time, and a number in it or right below it is told before its name, `7 online`, a good
  patch may be refused, and somebody has to read it. So may one of an application with a sentence drawn by lot on its page,
  such as a tip of the day: words are not numbers, and nothing tells that the next one belongs there.
- **Rehearse without room.** All machines of a cluster write into one pool. When that is full, the writes of every machine
  wait, the one with your visitors too. So nothing is started without room, and a rehearsal, an audit, a patch or an agent
  whose twins are about to fill the pool is ended, and they are cleared away. It goes by how fast the pool fills, so with little
  room left it may end one that would have come through, and whoever wrote may have been somebody else. Nobody watches while the
  first twins are born and in the last moment of a swap. `uchron blame` is only kept from starting. What others write into the
  pool uchron cannot stop.
- **Overtake a machine that is busier than its twins are fast.** They live through everything since the point while new
  visitors keep coming. Three twins that are to catch up need about seven times the processors the application itself keeps
  busy, for some minutes. When they have not caught up after 15 minutes, nothing is swapped.
- **Speak anything but HTTP/1.1 without TLS.** Put it behind whatever ends TLS today. Of a stream of events only the
  beginning is recorded and compared, WebSockets are not passed on, and a read that the application keeps waiting holds
  back every write for as long. With `--beside` it holds back points and swaps, and where there is always one inside while
  hundreds of others go past it, no swap comes about.
- **Tell a page of the web server from one of the application.** A patch may have the application start again. Until it is
  seen to answer, a 502 is asked again, for a minute in all. That a web server hands out pictures and style sheets, says
  that a page has moved, or that there is none, does not count as an answer. A page that it has as a file does. Where one is
  asked for just then, the 502 that comes after it is held against the patch, and a good one may be refused. Try it again. And
  where visitors since the point were told nothing but such things and files, the first 502 is not in the report, however
  late it comes.
- **Keep a crowd away.** What a visitor announces takes nothing from the others: a long body waits on the journal's disk
  until the last of it is there, and whoever says nothing for 75 seconds is let go. But 4,096 connections at once, or
  fewer where uchron may open fewer files, keep out everybody, however little comes on them. And of bodies that are not
  there yet the disk holds 4 GiB in all, and fewer when it has less than 1 GiB free besides. Whoever has sent that much,
  and goes on with a letter now and then, has everybody else's body over 16 KiB refused with a 503, for up to 15
  minutes. Limit connections and slow uploads per visitor in what stands in front of uchron.

The journal holds passwords and customers' data. Only its owner may read it. It lets go of what no point needs any more as
soon as that is 64 MiB. So with the usual points a busy server's goes back two weeks and a little. On a quiet one, or behind
a point that you took by hand, or while a swap can still be undone, older requests stay. It is no substitute for a date by
which such data has to be gone.
