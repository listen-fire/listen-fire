---
"@listen-fire/gmail": minor
---

A listen on `Messages` could lose a message in four ways. Each is fixed, within the limit its item states:

- A poll that took 100 messages and left the rest moved its "last looked" time on. If Gmail then dropped its change marker, the search from that time never asked for the messages left behind. The time now moves only when a poll took everything.
- After Gmail dropped its change marker, a message that arrived just before and was not yet in Gmail's search was missed for good. The search now starts 15 minutes before the last look, and for 15 minutes after, each poll searches the half hour around that moment again. The new setting `resync_overlap_seconds` (default 900, from 300 to 86,400) sets both. A message Gmail's search takes longer than `resync_overlap_seconds` to show, arriving just before Gmail drops the marker, can still be missed.
- A message removed while that search paged could make another fall between two pages. A search longer than one page is now read again until one reading holds every message of the one before. A message removed and put back between two readings can still let another fall between pages.
- When two messages share a Message-ID, the one the listen asked about could be dropped after 15 minutes. Every message with that Message-ID is now read.

A message can now reach a poll twice. It starts one run: the listen drops a repeat by the message's id.

A message with no Message-ID no longer fails every poll; it is asked about by the second Gmail received it. At the end of `pending_grace_seconds`, a message the listen's query has not shown is decided once and the host's log says what was decided. One Gmail's search still does not show at all is delivered, with a warning naming it.

### Breaking

- A message Gmail's search still does not show at the end of `pending_grace_seconds` is now delivered, where it was dropped. A run can start for a message the listen's query would have excluded; the host's log names it.
- `pending_grace_seconds` under 300 or over 86,400 is now refused, naming the setting.
- After Gmail drops its change marker, a poll reads a search longer than one page at least twice, and `resync_pages` counts every page read. Its default is now 100.
- A message Gmail answers "not found" for when a poll fetches it is asked for again by later polls until `pending_grace_seconds` has passed, then it is not delivered and the host's log names it. It used to fail every poll.
