---
"@listen-fire/gmail": minor
---

A walk of `Messages` reads Gmail a page at a time, and when it stops at the module's ceiling of 100 messages with more in the mailbox, it says so. The run fails with `MOVENG_WALK_CUT` unless the program's `LIMIT` was reached. Before, the walk ended at 100 with no word. The `Messages` edge declares its ceiling, so `listen-fire check` warns a walk with no `LIMIT` (`MOV_WALK_CEILING`).

Two optional settings, given at connect (`--setting`): `search_ceiling`, the most messages one walk reads (a whole number from 1 to 500, default 100), and `search_pages`, the most pages of Gmail's list one walk may read (a whole number of at least 1, default 20). A value that cannot be read fails the call, naming the setting and the value; it is not replaced by the default.

### Breaking

- A walk of `Messages` over a mailbox of more than 100 messages with no `LIMIT`, or a `LIMIT` it did not reach, now fails. Add a `LIMIT`, narrow the `WHERE`, or raise `search_ceiling`.
- A walk asks for the labels of the mailbox once per Gmail page it reads, where it asked once per walk.
