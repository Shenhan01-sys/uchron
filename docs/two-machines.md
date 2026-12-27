# A database in another machine

[Uchron](../README.md)

```console
$ uchron watch shop --with db --beside                    # points are taken of both from now on
$ uchron patch shop --from 'last tuesday' --attack 58 --with fix.sh --swap -- 'sh fix.sh'
$ uchron patch shop --in db --swap -- "mariadb shop -e 'CREATE INDEX by_title ON tasks (title(20))'"
```

A hole in the shop is enough to write into its database, so to undo a break-in is to undo it there. With `--with`,
several machines go wherever the first one goes.

- **One instant.** Two points taken one after the other hold two different moments: an order that the shop knows of and its
  database does not. But the gate knows when nobody's request is under way, and holds everybody until both points are
  ready.
- **Twins are born as pairs,** each pair on a network of its own that leads nowhere. There the shop finds *its* database by
  the name it always asked for, and never the one that answers visitors.
- **What was open between them is hung up.** The memory of a machine holds its open connections, also to a database that
  has another address now. An application that asks there waits for minutes, and a worker that only listens waits for ever.
  So the clock helper gives each twin the old addresses itself, on its loopback device, where nobody knows of these
  connections, and then sends each of them a word that makes no sense. The kernel asks back what was meant, is told that
  there is no such connection, and the application hears at once that it has to connect anew.
- **No twin gets an address that its own memory knows as another machine's.** Virtax gives a new machine the first address
  that is free, and after `uchron keep` the old machines' addresses are.
- **Both clocks are held at the same time,** and both machines are swapped and undone together. Visitors only ever reach the
  shop, so nobody meets a new shop with an old database. A gate that starts again without the same `--with` says so and
  stops, for alone it would find none of its points of use.

The shop must find its database by a name that virtax's network knows, not by its address. A job that writes to both on its
own schedule can fall between the two points. And where another application uses the same database, it goes on writing to
the old one after a swap: take it along as well, or leave the two apart.
