# Changelog

## 0.13.4 - 2026-12-24

- `PROTOCOL_MINOR` is 15. Adapter protocol 2.15: a write's answer may carry `warnings`. A host behaviour, so `PROTOCOL_MINORS` gains no row.

## 0.13.3 - 2026-12-22

- `PROTOCOL_MINOR` is 14. Adapter protocol 2.12 names an answer's `requests`, a page's `more`, an edge's `ceiling` and the host's answer cap; 2.13 lets a `resolveEntity` candidate carry `exact`; 2.14 adds the `jwtBearer` credential declaration. Each is a host behaviour or a manifest declaration, so `PROTOCOL_MINORS` gains no row.
- `REQUESTS_MEMBER` and `answered_requests`: read the `requests` an answer states, a whole number of 0 or more, and nothing else. Additive, within adapter protocol 2.
- The results check takes `more: true` on the last page of a related page, `fields` on a related record, `exact` on a `resolveEntity` candidate (a boolean), and `{ stored }` as a `resolveFileRef` answer. Additive, within adapter protocol 2.

## 0.13.2 - 2026-12-12

- `REFUSAL_MEMBER`: the member of a `write_not_applied` error that names the kind of refusal a program may handle, `refusal: { kind, fields? }` (listen-fire 0.17.1). A host passes it on whole.
- The results check takes `refusals` on a type's descriptor: the kinds of refusal a write of that type may answer, each with its `kind`, an optional `description` and optional `fields`. Additive, within adapter protocol 2.

## 0.13.1 - 2026-12-08

- `WRITE_NOT_APPLIED_CODE` and `WRITE_MAY_HAVE_APPLIED_CODE`: the two error codes of a failed write, one the vendor refused or never received (sending it again is safe), one that may have been applied (sending it again may apply it twice). Both are not retryable; additive, within adapter protocol 2.
- `PROTOCOL_MINOR` is 11: adapter protocol 2.11 records the two kinds of failed write above. A host behaviour, so `PROTOCOL_MINORS` gains no row.

## 0.13.0 - 2026-11-13

- 2.10 also retires who acted as a module answers it: the result shapes of `getActorCandidates` and `extractActor` are gone (no host calls them), and an actor identity reads no `proven`.
- `PROTOCOL_MINOR` is 10: adapter protocol 2.10, a host keeps a pure plugin's answers, and a module says they changed with `plugins.invalidate` at its host's plugins door. `PROTOCOL_MINORS` gains its row, the first that names a method a module calls at its host.

## 0.12.10 - 2026-11-11

- `PROTOCOL_MINOR` is 9: adapter protocol 2.9, an actor identity may carry `proven`. The results check takes it (a boolean). 2.9 is a host behaviour and names no method, so `PROTOCOL_MINORS` gains no row.
- `PROTOCOL_MINOR` is 8: adapter protocol 2.8, every request a runner sends to the slots it fills carries `hostRelease`, its release. 2.8 is a host behaviour and names no method, so `PROTOCOL_MINORS` gains no row.

## 0.12.9 - 2026-11-02

- `PROTOCOL_MINOR` is 7: adapter protocol 2.7, a poll's answer may say when the edge is next worth polling, and an arrival may name who acted. The results check keeps `poll`'s `pollAgainAt` (a non-empty string) and takes an arrival's `actor` (an actor identity). 2.7 is a host behaviour and names no method, so `PROTOCOL_MINORS` gains no row.
- The results check takes an arrival's landing and parents naming `unknown`, the fields the module could not read (adapter protocol 2.6, additive).
- The results check takes `poll`'s 2.6 answer for a listenable edge, `{ arrivals, cursor? }`, beside a listen's `{ events, checkpoint? }`.
- `PROTOCOL_MINOR` is 6: adapter protocol 2.6, arrivals for listens. An arrival in the results check may name no `key` (one on a root edge), and may carry `parents` (landings or `null`), `about` (`{ recordType, externalId }`), `notFor` and `takenApplied`. 2.6 names no method, so `PROTOCOL_MINORS` gains no row.
- `PROTOCOL_MINOR` is 5: adapter protocol 2.5, arrivals. `PROTOCOL_MINORS` gains its row (`awaitKeys`). The results check takes `awaitKeys`' answer (`[{ key }` or `{ gone: true }]`) and the `arrivals` a module reports beside `preprocessInbound`'s events and on `checkInbound`'s `accepted`; an arrival names its identity, a gone one does not.
- `protocol_minor_of` is what a manifest declares (`protocolMinor`), else 0: the methods it lists no longer raise it. `minor_introducing(method)` names the minor that introduced a method, for a host that requires it.
- `PROTOCOL_MINOR` is 4: adapter protocol 2.4, `refreshEventSubscription`. `PROTOCOL_MINORS` gains its row, and the results check takes its answer (`{ expiresAt? }` or `null`) and `ensureEventSubscription`'s `expiresAt`.

## 0.12.7 - 2026-10-26

- `PROTOCOL_MINOR` is 3: adapter protocol 2.3, labelled poll events. It is a rule for sources and a host behaviour, not a feature a module states, so `PROTOCOL_MINORS` gains no row.

## 0.12.6 - 2026-10-25

- The adapter protocol minor: `PROTOCOL_MINOR`, the `PROTOCOL_MINORS` table and `protocol_minor_of`, the minor a manifest states from the features it uses.
- Its own version from here on; it no longer depends on the parser.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
