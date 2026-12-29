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
While it works nothing can be swapped, whoever asks. Only an undo does not wait: the agent's work is broken off for it. Passwords, keys, cookies and tokens that went through the gate
become `«secret 2»` before it reads them, always the same number for the same value, so it can still see that the key a
scanner sends is the one in the settings. (They are learned from the newest 50,000 requests; older ones are known only by
how they look. The reports on the disk are for you, and in them stands what a patch printed as it was.) What strangers wrote is marked as theirs, line by
line: an intruder can leave orders for an agent in a page's title, or a report that looks like one of uchron's, and our lab's
intruder does the first. In the end there is a file, everything the agent was told and
said, and the command by which a person puts the patch in.

## One that you do not trust

```console
$ uchron mend shop --from 'last tuesday' --attack 58 --agent-image docker.io/library/python:3.12-slim \
    --agent-with agent.py --agent 'python3 agent.py' --model-at https://api.example/v1/messages \
    --model small-1 --model-key-file key
```

With `--agent-image` the agent does not run beside uchron but in a machine of its own, made of that image, with the files you
give along. **That machine has no network device.** There is no address it could send anything to, and no rule that somebody
could get around. It is root in there and may do what it likes. What it says goes through the one line that uchron holds
into every machine, and when the work is over the machine is gone.

It has to ask its model, though, and the model is elsewhere. So a small program beside it listens at `127.0.0.1:8080`, which
it finds in `$UCHRON_MODEL` and `$ANTHROPIC_BASE_URL`, and carries what it hears through that line. Out here uchron reads it
as a request and passes on one kind only: a question to the one model you named. Everything else is refused, and the refusal kept:

- another path or another host; a redirect is told and not followed;
- tools that the provider runs itself, such as a search on the web, for those go out from there to wherever they are told;
- pictures and documents by their address, for the same reason;
- any field that uchron does not know;
- more questions than `--asks`, and longer answers than `--answer-tokens`.

Which model is asked you say with `--model`, whatever the agent names. Mind what you name: some models search the web for every
question, and a program on your own computer, such as Ollama, may have some of its models run elsewhere.

The agent can take that small program over and say on the line whatever it likes. Uchron keeps nothing for longer than it takes to
answer, and one that floods the line ends the work by that. A question may have 8 MiB. One with more than 50,000 parts is refused,
for a few bytes of each become a hundred times as many in memory, and of a text with more in it that looks like secrets than can
be hidden the model is told only that it was left out. They are read one after the other, on a thread that serves no visitor.
Of one job at most 1 GiB of questions and answers is kept, and then nothing more is asked.

Before the agent hears anything, uchron goes through the last 50,000 requests and remembers every password, key, cookie and
token in them. The first 200,000 are told as numbers, the same one for the same value. Of up to 14 million more only the words
are remembered, and are left out without a number. Such a word is hidden where it stands by itself, between blanks, quotes, brackets
or one of `, ; : = < > & |`, and not inside a path or a longer word, as in `/reset/WORD`, `session_WORD` or `WORD@host`; and words
shorter than four letters are not hidden, so `ab:cd:ef:12` stays as it is. If more than that went through your gate, and somebody may send them for no other reason, the agent is
told nothing at all, and `mend` or the agent's part of an audit ends with an error that says so.

The key is read from your file for each question and put in out here. The agent never has it, a key of its own is thrown away,
and if the server shows the key in an answer, it is blotted out.

That program is `uchron-room`, and it has to lie in the same folder as `uchron`. It runs on the agent's image, so build it for
musl, which needs nothing of an image:
`cargo build --release -p uchron-room --target x86_64-unknown-linux-musl`.

**What we have tried in there, and what not.** Nearly all of our rounds have scripts for agents, honest ones and others, and a
server of the lab that plays the model. One real model was in there, a small one with open weights (Qwen3.5-9B), in five
rounds. Asked twice for a patch it wrote none that passed. Asked three times what it thought of a request that had broken in,
it said once that this was an intruder, and twice that it could not tell. An agent of one of the big providers that works
with tools was never in such a room: the six runs of `claude -p` above were all beside uchron.

**What this does not stop.** Whoever runs that model reads what the agent reads: pages, and the files of the copy. Passwords
that came through the gate are taken out of all that is said in a question. What only makes a question one stays as it is: its
settings, the names of tools and calls, signatures of the model, and pictures. An honest agent has nothing of yours to put
there. One that means harm can write a password backwards anyway, and gets it past all of this. Only a model that runs on
your own computers keeps your data with you. And a patch can hold a door that nobody has knocked at yet. No answer that anybody got so
far is changed by that, so it passes the exam. In our lab it did, as it had to. That is why `mend` never puts a patch in:
it prints it whole, says when there are signs in it that nobody can see, and leaves it to you.

## Somebody else's, for hire

```console
$ uchron hire shop --agent-image registry.example/auditor@sha256:… --agent auditor --until 2027-01-31 \
    --model-at https://api.example/v1/messages --model small-1 --model-key-file key --asks 200
$ uchron audit shop --hired
$ uchron hired shop
$ uchron dismiss shop
```

An agent audits your server only when you hired it. `hire` writes that down in the folder of that gate, and the gate reads it
each time before it starts anything:

- **which one:** the image by its fingerprint, for behind a mere name there may be something else tomorrow, and the same for each file;
- **until when**, by the clock of the gate's computer;
- **how much:** `--asks` counts for all of that time, and each question is written down before it goes out. Times
  `--answer-tokens`, that is the most it can have the model write for you. What it asks is paid for as well, and one question
  may have 8 MiB;
- **who reads your data:** the host of the model, which `hired` shows in capitals.

It ends when the time is over, when you say `dismiss`, and for that job when anybody asks for an undo. In our lab the agent's
machine was gone 0.2 to 1.4 seconds after the first two, and an undo began within 0.6. Hiring another one ends it, too. What
it had found until then stays.

Everything it was told, said and asked its model is kept in the folder of that job, and a line in `hired-book` holds the
paper and a SHA-256 of each file, chained to the line before it. `uchron hired shop --check` reads all of it again and finds a
letter that was changed since. That does not stop somebody who may write in that folder from writing the whole book anew. So it
shows the last sum: keep that elsewhere, and `--known SUM` tells whether it still stands in there.

Uchron takes no money and knows no market of agents. Whom you pay and how is between you and them. Only do not let them run
the model as well, if it is not meant that they read everything.
