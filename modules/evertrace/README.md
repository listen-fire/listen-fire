# @lf/evertrace

Evertrace as a module: read the signals Evertrace raises about founders, run a program when a new signal or a new list entry appears, and keep saved searches and lists.

## Install and connect

```
listen-fire add @lf/evertrace
listen-fire connect @lf/evertrace
listen-fire credential add --module evertrace my_evertrace
```

The credential asks for:

- `apiKey`: your Evertrace API key.
- `baseUrl` (optional): the address of the Evertrace API. Empty means `https://api.evertrace.ai`.

The module reaches `api.evertrace.ai`. How often a listen looks for new items is `pollEvery` in `lf.yaml`, five minutes by default.

## What a program can read and write

The connection has `Signals`, `Searches` and `Lists`. A signal has `Experiences` and `Educations`, each leading on to the `Company` or `School` Evertrace matched. A list has `Entries`, and a signal has the same memberships as `List Entries`.

```
ev = connect `@lf/evertrace` using my_evertrace

function screen_signal(run: <manual-[:Invocations]->>) {
  signal = only(ev-[s:Signals WHERE s.Name == "Marcus Webb"]->)
  if (signal == null) { fail("no signal Marcus Webb") }
  write signal { Screened: true }
}

listen to manual-[:Invocations]-> fire screen_signal
```

- Walking `Signals` has no default time window. Give the `WHERE` a `Discovered At` lower bound and a `Score` floor.
- `Name`, `Score`, `Country`, `City`, `Region`, `Gender`, `Age`, `Tags` and `Source` reach Evertrace. Other tests are applied to what comes back.
- A signal's `Screened` and `Viewed` are fields on the signal. `Viewed: false` is refused, since Evertrace has no way to un-view.
- `Lists` and `Searches` can be created, renamed and deleted. Writing a search's `Filters` replaces the whole set.
- A list entry needs both ends, so it is written along both edges at once: `write (list-[:Entries]->, signal-[:`List Entries`]->) { }`. Adding the same pair twice does not add a second entry. `delete` removes an entry.
- A program cannot create a signal. Evertrace finds them itself.

## Listening

```
listen to evertrace-[s:Signals WHERE s.`Saved Search` == "Stealth in Europe" AND s.Score >= 8]-> fire triage
listen to evertrace-[e:`List Entries` WHERE e.`List Name` == "Pipeline"]-> fire file_it
```

- A listen on `Signals` fires once for each signal Evertrace created since the last look. `Saved Search` names a saved search by title or id.
- A listen on `List Entries` fires once for each signal added to a list. `Signal`, `List` and `Added At` say what was added, where and when. Leave out `List Name` to hear every list.
- The first look sets the mark and delivers nothing, so going live does not replay old items.
- A change to an existing signal does not fire.

## Limits

| Setting | Default | What it sets |
|---|---|---|
| `list_pages` | 20 | The most pages of one list's entries one poll delivers from, 100 entries or fewer each. A list with more new entries than that is read over several polls, oldest first, each poll carrying on where the last one stopped. |
| `retry_budget_seconds` | 60 | The most seconds all the waiting on one request may add up to (1 to 900). A longer wait that Evertrace asks for fails the call, naming this setting. |
| `rate_limit_wait_seconds` | 2 | The seconds a request waits after a rate limit that names no wait (1 to 300). |

A listen on `List Entries` reads each list's newest page at every poll, and that page usually holds everything new. A list with more new entries is read oldest first, in pages of 100. Each page after the first is checked by asking again for the page before it, so 10,000 new entries take about 200 requests over five polls at the default. Finding where a list stopped costs up to 40 more pages in a poll. The bound is per list: one poll costs at most 1 + 2 × (`list_pages` + 40) requests for each list it reads.

- Each entry arrives once, except in these cases, where it arrives a second time: on the first poll after upgrading from an earlier version, an entry made in the same millisecond as the last one delivered; when Evertrace answers that a list is not found and the list later comes back, every entry added to it since the listen went live; when more than 1,000 entries were added in one millisecond and its id was dropped from the checkpoint; and after going back to an earlier version, every entry since the listen went live.
- The poll loses no entry provided Evertrace returns entries that share a timestamp in the same order on every request. This has not been tried against Evertrace.
- When Evertrace refuses one list (a 403 after access to it was removed), the poll still answers: the other lists are read and delivered, the refused list keeps its place in the checkpoint, and the module's log gets an error line naming the list at every poll while the refusal lasts. The poll as a whole fails only for a bad key, a rate limit, a server error or a lost connection.
- A poll that cannot deliver any of a list's waiting entries fails and names the list. Nothing is skipped, and the next poll tries again. Raise `list_pages` if it repeats.
- When more than 1,000 entries are added to one list in the same millisecond, the checkpoint keeps the newest 1,000 of their ids, the poll goes on, and the module's log gets a line naming the list and the time.
- A read that fails with a server error, a lost connection or a rate limit is tried up to four times. A write is tried again only after a rate limit or when the connection was never made. Any other failure of a write says it may have been applied.
- After a rate limit the module waits the seconds Evertrace states in `Retry-After`, or 2 seconds when it states none. All the waiting on one request adds up to at most 60 seconds, and a longer wait fails the call at once.

## Licence

Apache License 2.0 (the `license` field of `package.json`).
