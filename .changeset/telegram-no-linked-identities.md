---
"@listen-fire/telegram": minor
---

Breaking, released with listen-fire 0.18: the module no longer has linked identities. The `Linked User` type, the `Linked Users` collection, a message's `Sender` edge and its `Sender Email` field are removed, and so is writing a message to a Linked User. A program that names one fails `listen-fire check` with the ordinary error for an unknown name.

A direct message is written to the connection's `Messages` edge and names its chat: `write tg-[:Messages]-> { `Chat Id`: "42", Text: "…" }`. A reply takes its chat from the message and refuses a `Chat Id`. A message keeps `Sender Id`, `Sender Username` and `Sender First Name`. The module no longer reads the host's `ctx.identities`.

Why: the feature needed a table that links a Telegram id to an email, and only the hosted platform runs the handshake that fills it. A host that has such a table can offer it in a module of its own.
