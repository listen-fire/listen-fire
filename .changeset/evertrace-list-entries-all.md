---
"@listen-fire/evertrace": patch
---

A listen on `List Entries` no longer loses entries when a list gets more than 2,000 new ones between two looks, when entries are removed from a list while it waits to be read, or when a list is missing from one answer of Evertrace's list of lists. Before, it read the 2,000 newest, moved its mark past them, and the older new entries never arrived. Now each list keeps its own place. A list with more new entries than one look reads is read oldest first, as far as the new setting `list_pages` allows (20 pages of 100 entries by default), and the next look carries on from that place. A look that fails part way keeps every place where it was.

A look that cannot deliver any of a list's waiting entries now fails and names the list and `list_pages`. More than 1,000 entries added to one list in the same millisecond do not stop the look: the place keeps the newest 1,000 of their ids and the module's log gets a line naming the list and the time.

When Evertrace refuses one list (a 403 after access was removed), the look still delivers the other lists, the refused list keeps its place, and the module's log gets an error line naming the list at every look while the refusal lasts.

The look loses no entry provided Evertrace returns entries that share a timestamp in the same order on every request. This has not been tried against Evertrace. It asks for pages of 100 entries only.

An entry arrives once, except in these cases, where it arrives a second time: when more than 1,000 entries were added in one millisecond and its id was dropped from the place; on the first look after this upgrade, an entry made in the same millisecond as the last one delivered before it; when Evertrace answers that a list is not found and the list later comes back, every entry added to it since the listen went live; and after going back to an earlier version, every entry since the listen went live.
