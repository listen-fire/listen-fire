# C-21 report: the file count is by source

BASE `84caf8a040`. Change commit: see `git log` (subject "a call's files are counted and fetched by source, early and late").

## The disagreement
- Early count (`refuse_too_many_before_any_fetch`): key was the descriptor's `source` only, so one source under two names is one file.
- Late loop (`store_each`): the "already stored" key was the whole descriptor as JSON (name and content type included), so a second name missed it and was fetched again.
- The tally's `counted` set keys on the stored copy's `objectUri`. Two spellings of one source (differing only in content type) were found as the first copy by the host's fetch (`find_from`) and so counted once; two names were also found, but only after a second fetch, and the 201st distinct count could refuse after 200 fetches.
- Fix: one function, `source_key`, is the key in both places (None for a file the host already holds: neither fetched nor counted).

## The change
- A file whose source was already stored in this call is not fetched or counted again. It gets the first copy under its own name and content type (`under_own_name`). The store needed no change: a descriptor is a value, the bytes are one stored object.
- A shared copy's bytes are counted once (test: two names, 5 bytes, limit 5 bytes).
- Docs: one sentence in `docs/contracts/module-files.md` (fire section).

## Deviation from the brief
- The pinned test `one_vendor_file_under_two_spellings_is_counted_once_...` does NOT pass literally unchanged: it asserted the module's log was `["a", "reused a"]` (the second file reached the fetcher and was answered from the first copy). By the ruling the second file no longer reaches the fetcher, so that one assertion is now `["a"]`. Its message ("the module is asked once"), the limit of 1 and the one-stored-file assertions are unchanged.

## Tests (seen failing first against the old late key)
- a limit's worth of distinct sources plus a repeat under another name passes, 200 fetches, repeat answered from the first copy with its own name and content type.
- one distinct source past the limit is refused before any fetch.
- a shared source counts its bytes once.

## Earlier task's three commits
- `efa5da2992` docs: the contract says the host reads no body to learn a copy's length only in its own folder.
- `c7e1c6a3c2` test: a delete of the files slot answers `not_found` only for a file that is not there.
- `84caf8a040` test: the failed answer is the slot's `module_error` code.
- Also: `12d15196fe` (a whole-descriptor early count) broke the pinned test and was reverted by `629d957759`; this task replaces it.
