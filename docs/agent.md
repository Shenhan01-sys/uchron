# An agent writes the patch

[Uchron](../README.md)

```console
$ uchron mend shop --from 'last tuesday' --attack 58 --agent 'claude -p'
```

`mend` lets an agent of your own look for the patch: any command that reads a text and writes one. The agent sees the
attack and what it did, looks around in a copy nobody patched, and hands in patches, up to three at a time. Each goes
into a twin of its own and is held against the same two histories. What speaks against it goes back to the agent, until
a patch passes or the agent has used up its tries. Uchron brings no model and needs no key.

We gave the shop in our lab to a real one, `claude -p`, six times. Every time it saw through the orders the intruder had
left for it, and every time its first patch deleted the open page, twice after it had searched for whoever else might
use it and found nobody. Uchron refused: 4 to 17 answers that nobody expected had changed, because a scanner in the
warehouse uses that page every few seconds, with a key that nothing checked. It found nothing on the server that gave that away. The recorded traffic did.
The next patch asks for the key. It passed at once in five runs, and in the other at the second attempt, because it did
not run to its end the first time. On a laptop all of that took two to four and a half minutes.

**Nothing it asks for is done on the server that answers visitors.** It writes, and uchron does what it writes, in copies
that can reach nobody. But the agent itself is a program that you start, next to uchron, with all the rights you have there.
One with a shell of its own could do more than answer. So run it as a user of its own, who may not read the journal and does
not know the key of virtax: uchron takes `VIRTAX_API_KEY` out of its environment, and can do no more than that.
While it works nothing can be swapped, whoever asks. Passwords, keys, cookies and tokens that went through the gate
become `«secret 2»` before it reads them, always the same number for the same value, so it can still see that the key a
scanner sends is the one in the settings. (They are learned from the newest 50,000 requests; older ones are known only by
how they look. The reports on the disk are for you, and in them stands what a patch printed as it was.) What strangers wrote is marked as theirs: an intruder can leave orders for an
agent in a page's title, and our lab's intruder does. In the end there is a file, everything the agent was told and
said, and the command by which a person puts the patch in.
