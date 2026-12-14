# @listen-fire/affinity

## 0.15.0

### Minor Changes

- 923f115: Breaking, released with listen-fire 0.18: the module asks no model. It finds a company by its domain, then by its exact name in the workspace, and a person by an email they hold, then by their exact first and last name. Anything else creates a new record, so a near name such as "Acme Ltd" next to "Acme Limited" makes a second company. A name is searched as written. `Full name` is read only: a program reads it and filters by it, and a write names `First name` and `Last name`, in a set and in a match. A location field takes a record of `street_address`, `city`, `state`, `country` and `continent`, and text is refused before that write changes anything; earlier writes of the run stand. The module no longer takes `ctx.models` and no longer depends on `@listen-fire/anthropic`.
- Breaking, released with listen-fire 0.18: three rules no longer land a write on a record that may be the wrong one. A domain finds the company holding that host or its parent domain (`app.acme.com` finds the one holding `acme.com`), never one holding another site on the same host (`acme.substack.com` does not find `other.substack.com`); the public suffix list's private section is on, so `x.github.io` is its own domain. A first and last name do not find a person who holds only emails other than the written one. More than one record fitting the rule that decides refuses the write before it changes anything, saying how many records have that name and what to add (a domain, an email); before, the first record Affinity's search answered was taken. A `match` by such a name fails the run the same way. A Person or Organization valued field written by name follows the same rules.

### Patch Changes

- f8e6e25: Affinity's handbook section cleans a name with extraction before a write, reading the answer with `?.` and `??`, which only a 0.16.5 core reads. The core peer floor is now 0.16.5.
- dde1d33: A walk from a system's root whose filter listen-fire applies itself reads the whole collection on every run. The check warns on one (`MOV_HOP_FILTER_ENGINE`) where the module says the collection holds 10,000 records or more, or does not say how many, for every module, including one that declares no abilities. A module says it with `expectedRecords` on the collection's entry point, and a rough order of magnitude is enough; the catalog snapshot carries it on the collection and stays at contract version 3. Slack states about 1,000 channels and 1,000 users, so a walk over either is not warned. Affinity states 100,000 organizations and 100,000 persons, so a walk over either is. Affinity's opportunities, reminders and list entries, and Airtable's bases and tables, are stated small; an Airtable table's rows state no size. The handbook's traversal chapter says when the check warns.
- Updated dependencies [a8f72ad]
- Updated dependencies [3486df5]
- Updated dependencies [dcfea4c]
- Updated dependencies [da15b56]
- Updated dependencies [338280c]
- Updated dependencies [f620748]
- Updated dependencies [5f367c4]
  - @listen-fire/module-kit@0.17.0

## 0.14.3

### Patch Changes

- ab76c34: Needs Node 24.20 or later: `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`). The toolchain and its tests run on Node 24 only (the core's CHANGELOG, under its next patch).
- 72e3623: The package asks for zod 4.6.7, the version this repository already ran, where it asked for 4.1.12. An installed package no longer pulls in the older zod, and the types it ships (built against 4.6.7) type-check against the zod it installs.
- Updated dependencies [b31f04c]
- Updated dependencies [2e401e5]
- Updated dependencies [dd1d98e]
- Updated dependencies [9293add]
- Updated dependencies [626f59e]
- Updated dependencies [e228da3]
- Updated dependencies [b1784b5]
- Updated dependencies [ab76c34]
- Updated dependencies [159338b]
- Updated dependencies [ab76c34]
- Updated dependencies [72e3623]
  - @listen-fire/module-kit@0.16.0
  - @listen-fire/anthropic@0.13.0

## 0.14.2

### Patch Changes

- c9fcf23: An organisation whose domain Affinity refuses as badly formatted is written without it, and the refusal is reported, instead of the whole write failing.

## 0.14.1

### Patch Changes

- 134ef2f: The core peer floor is now `>=0.13.0`. The handbook section's text is written for the 0.13 catalog, which a 0.12 core cannot read, so the range admitted a core its examples cannot be checked against.

## 0.14.0

### Minor Changes

- a4c0008: Needs the listen-fire 0.14 engine: release this only with listen-fire 0.14.0. An opportunity list's change `Field` is an enum of the list's columns, as every other list's is: a listen naming a value that is not one of them is refused (`MOV_ENUM_UNKNOWN_VALUE`), where 0.13 typed it as text. Under a 0.13 engine this would refuse a program that checked before, which is why it ships with the 0.14 compatibility key and not within 0.13.

## 0.13.1

### Patch Changes

- 22995c3: A record's change carries the changed field's value and says how it changed, as Airtable's changes carry theirs. `Field Change` is `set`, `changed` or `cleared` (a field value's `created`, `updated` and `deleted` events). `Current` is the record holding only the changed field, at the value set or changed to, and `Previous` at the value cleared, each typed by the record's own field (a dropdown by its label; a field holding several values, as the list of the one value added or removed). Affinity sends no value a change replaced, so `Previous` is unknown on a `changed` change. A field the record type does not name marks `Field`, `Current` and `Previous` unknown, so a filter on them is undecided (an `Arrival Not Judged`) where `c.Field == null` passed it. An opportunity list's scalar columns are its entries' fields, read from the workspace's whole field catalog, read-only; its change names them, its `Field` still text as 0.13.0 typed it. The upgrade note on `organization.updated` offers ``AND c.`Field Change` == null``.
- 8e06e5a: A change to an entry of an opportunity list finds its list: a column's list is looked up in the workspace's whole field catalog, where only the organizations' and people's were searched. A list entry's change whose list still cannot be named (a list the connection cannot see, or one made since its lists were read) arrives stating no record type, its `Field` unknown, so each listen on `Changes` it could be for reports it could not judge it (`Arrival Not Judged`), and `listen-fire listens replay` puts it through again; since 0.13 it ran nothing without a word.
- Updated dependencies [4516899]
- Updated dependencies [4bb86df]
- Updated dependencies [c7004f6]
  - @listen-fire/module-kit@0.14.0

## 0.13.0

### Minor Changes

- e89fed3: Affinity is listened to on a record's `Changes` (``listen to crm-[:`List Entry — Master Deals List`]->-[c:Changes WHERE c.Field == "Status"]-> fire f``, ``function f(c: <crm-[:`List Entry Change — Master Deals List`]->>)``): an organization's, a person's, an opportunity's and each list's entries', each their own record type (`OrganizationChange`, `PersonChange`, `OpportunityChange`, `List Entry Change — <list>`) with `Kind` (`created`, `updated`, `deleted`) and, when a field's value was set or cleared, `Field`, the field's name as its record shows it (an enum of the record's own fields). A webhook delivery is the arrival on the changed record's `Changes`, carrying the record as Affinity holds it now, `about` it and `occurredAt`; a redelivery of the same change runs nothing. One webhook per connection serves every listen on `Changes` (`ensureEventSubscription({ edge: "Changes" })`). A run can wait on a record's next change: `awaitKeys` keys it by the kind of record and its id (`organization:13`), as each arrival is keyed, since Affinity numbers organizations, persons, opportunities and list entries apart; it needs the head's `recordType`, which a 2.6 host names. It declares how a 0.12 `listen to crm { events: [...] }` naming an organization's, a person's or an opportunity's events becomes a listen on its `Changes` (`listenSettingsBecome`); one naming a list entry's, a field value's, a note's or a reminder's event, or none, has no rewrite. Adapter protocol 2.6. `subscribableEvents` is gone, and notes and reminders no longer run anything.

### Patch Changes

- c67d9a6: A root a listen can start at counts as backed by being `listenable`, where it read the retired `fires`, which the catalog no longer carries.
- c4af6cc: `listen-fire upgrade` never applies a rewrite that hears otherwise than the 0.12 listen did, unasked. Affinity: a listen naming `organization.updated` (or a person's or an opportunity's) is told that `Kind == "updated"` also hears each field value set or cleared on the record, which 0.12 heard only as field_value events, with the remedy `AND c.Field == null`, and is rewritten only under `--all`. Slack: a `message` or `app_mention` listen heard thread replies too, which now arrive on their root message's `Replies`, so it has no rewrite and is told to write one listen for each edge; a `reaction_added` listen is still rewritten onto `Reactions`. GitHub: `participating: false` heard every thread in 0.12, so it now compares nothing (`participating: true` is still `n.Participating == true`). Gmail: a `label_added` listen is told that a label removed and added again now runs it again, and is rewritten only under `--all`; and a 0.12 program reading `Labels` is warned on the upgrade (`MOV_FIELD_MEANING_CHANGED`) that it holds label names where it held ids.
- Updated dependencies [4c09d6a]
- Updated dependencies [faa7050]
- Updated dependencies [acec0bd]
- Updated dependencies [301dab3]
- Updated dependencies [3c2774e]
- Updated dependencies [dd81bed]
- Updated dependencies [c4af6cc]
- Updated dependencies [a942076]
- Updated dependencies [46efd84]
- Updated dependencies [9520af9]
- Updated dependencies [9e9316c]
- Updated dependencies [5bfc3f2]
- Updated dependencies [66d32d5]
- Updated dependencies [16e3776]
- Updated dependencies [16e3776]
- Updated dependencies [da1a05b]
- Updated dependencies [abc777e]
- Updated dependencies [ad23b9c]
  - @listen-fire/module-kit@0.13.0

## 0.12.7

### Patch Changes

- 8563c6a: Fewer Affinity calls per synced deal, with the same matches, writes and change logs. A deal that matches and changes nothing makes 8 calls (was 10 in process, 26 under `lf`); one that fills a field makes 11 (was 15, 29 under `lf`); a new deal makes 25 (was 27, 45 under `lf`). The saving holds under `lf` with the module-kit release that answers a served module inside its run's scope; searches ask for 50 results instead of 500.
  
  - A list entry the matched organization already carries is not read again when an owner is linked onto it.
  - Writing a field value forgets only the cached values of the record it sits on (and its entry), not every record's. Owners, founders and organizations are no longer re-read after another record's write.
  - Within a run, one search per term: the matcher's search and a read narrowed by the same term share one request.
  - An identity search asks for 50 results, and asks for the first 500 again only when 50 is not the whole answer and holds no record its first rule would pick. The judge still sees every workspace and global candidate it saw before.
  - Linking a person to an organization now refreshes that organization's cached record and searches, so a later read of its people in the same run includes them. If the link changes only who the person works for, only the person searches that returned them are refreshed; the others (the team's owners) stay cached.

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
