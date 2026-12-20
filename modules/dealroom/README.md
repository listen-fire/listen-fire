# @lf/dealroom

Dealroom as a module: look up companies, investors, people and funding rounds, walk from one to what it is connected to, and run a program when Dealroom records a new funding round. It is read only.

## Install and connect

```
listen-fire add @lf/dealroom
listen-fire connect @lf/dealroom
listen-fire credential add --module dealroom my_dealroom
```

The credential asks for:

- `apiKey`: your Dealroom API key.
- `baseUrl` (optional): the address of the Dealroom API. Empty means `https://api.dealroom.co/api/v1`.

The module reaches `api.dealroom.co`. It has no other settings. How often a listen looks for new rounds is `pollEvery` in `lf.yaml`, ten minutes by default.

## What a program can read

The connection has four collections: `Companies`, `Investors`, `People` and `Funding Rounds`. From a company a program walks to its `Funding Rounds`, `Investors`, `Team` and `Similar Companies`. An investor walks to `Investments`, `Funding Rounds`, `Co-Investors`, `Funds` and `Team`. A person walks to `Companies`.

```
dealroom = connect `@lf/dealroom` using my_dealroom

company = first(dealroom-[c:Companies WHERE c.Website == "acme.com"]->)
rounds = Text.join(company-[r:`Funding Rounds` ORDER BY r.Date DESC]->.Round, ", ")
```

- Find one company by `Website`, the domain on its own. `Name ==` is an exact name search.
- Dealroom applies part of a `WHERE` itself and listen-fire applies the rest to what comes back. The result is the same either way, and only the amount fetched changes.
- Give every `first`, `Text.join`, `List.last` or `LIMIT` over a walk an explicit `ORDER BY`, since Dealroom returns a walk in no set order.
- A walk that reads more than 10,000 results stops with an error instead of a short answer. Narrow it with a `WHERE` Dealroom applies.
- A round's `Date` is its year and month, so every round in a month reads as the first of it.

## Listening

```
listen to dealroom-[r:`Funding Rounds` WHERE r.Round IN ["SERIES A"] AND List.includes(r.`Company Locations`, "Germany")]-> fire triage
```

- A listen on `Funding Rounds` fires once for each round Dealroom recorded since the last look.
- The first look sets the mark and delivers nothing, so going live does not replay old rounds. Walk `Funding Rounds` for history.
- `Round`, `Company Industries` and `Company Locations` narrow delivery at Dealroom. Any other field narrows it after the round arrives.
- A round corrected after it was recorded does not fire again. Companies, investors and people do not fire.

## Settings

Set them when connecting the module, one `--setting <name>=<value>` each. A value that is not a whole number in its range fails the call by the setting's name; it is not replaced by the default.

| setting | default | what it bounds |
|---|---|---|
| `poll_pages` | 20 | the most pages of 100 funding rounds one poll reads (1 to 100); the rest is read on the next poll |
| `retry_budget_seconds` | 90 | the most seconds all the waiting on one request may add up to (1 to 900); a longer wait fails the call naming this setting |
| `rate_limit_wait_seconds` | 1 | the seconds a request waits after a rate limit that names no `Retry-After` (1 to 300) |
| `request_interval_ms` | 250 | the milliseconds kept between two requests of one key (0 to 60000) |

## Limits

- The module paces its requests to four a second for each key (`request_interval_ms`), under the five Dealroom allows.
- A request that fails with a server error, a lost connection or a rate limit is tried up to four times. After a rate limit it waits what Dealroom's `Retry-After` states, at least one second. A call fails at once when its waits would pass 90 seconds in all (`retry_budget_seconds`).
- Dealroom answers 503 when a key has spent its allowance. That is not tried again, and the error says so.

## Licence

Apache License 2.0 (the `license` field of `package.json`).
