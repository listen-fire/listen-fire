---
"@listen-fire/telegram": minor
---

`listen-fire check` now refuses a Telegram write that the module would have refused only when it ran. A new message written to the connection's `Messages` must name its `Chat Id`, and a reply written to a message's `Replies` must not. The module still refuses both at run time, for a host that does not check.

A reply is now its own record type, `Reply`, written along `Replies` from a message or from another reply. It has the fields `Text` and `Reply Markup` to write, and a `Chat Id` and `Message Id` to read, and it has no writable `Chat Id`. What a program reads is unchanged: a listen on `Messages` delivers a `Message` with the same fields, and a walk reads nothing along `Replies`.

### Breaking

- A program that writes to `-[:Messages]->` with no `Chat Id` passed `listen-fire check` before and now fails it with `MOV_WRITE_MISSING_REQUIRED_FIELD`. It also failed when it ran.
- A program that writes a reply with a `Chat Id` passed `check` before and now fails it. It also failed when it ran.
- A handle returned by a reply write is a `Reply`, where it was a `Message`. A function whose parameter is typed `<bot-[:Messages]->>` no longer takes it. Type the parameter as `<m-[:Replies]->>`, where `m` is the message the reply was written to.
