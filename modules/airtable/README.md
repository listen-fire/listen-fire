# @lf/airtable

Airtable as a module: read bases, tables and rows, create, update and delete rows, and run a program when a row in a table is created, updated or deleted.

## Install and connect

```
listen-fire add @lf/airtable
listen-fire connect @lf/airtable
listen-fire credential add --module airtable my_airtable --credential airtable
```

Airtable signs in with OAuth 2, so `connect` asks for your Airtable OAuth app's client id and secret, and `credential add` opens the sign in. It asks for these scopes: `data.records:read`, `data.records:write`, `schema.bases:read`, `user.email:read` and `webhook:manage`.

The credential has one optional field, `baseUrl`, the address of the Airtable API. Empty means `https://api.airtable.com`.

The module reaches `api.airtable.com`. The module has no other settings.

## What a program can read and write

A connection reaches every base the signed in account can see through `Bases`. Naming a base on the connection (`{ base: "Pipeline Tracker" }`) starts it at that base, and the base's tables become types you name directly, such as `Companies`.

```
crm = connect `@lf/airtable` using my_airtable { base: "Pipeline Tracker" }

function create_company(run: <manual-[:Invocations]->>) {
  write crm-[:Companies]-> { Name: "Acme", Stage: "Open" }
}

listen to manual-[:Invocations]-> fire create_company
```

- Rows can be created, updated and deleted. Fields Airtable computes (formula, lookup, rollup, autonumber, count, created and modified times, and the like) are read only.
- A select value that the field does not offer is refused as `UnknownOption`, with its `Field` and `Option`, so a program can handle it with `else (why) { … }`.
- Airtable leaves an empty cell out of a row. A field that can be empty may be absent, so test it or give it a fallback (`coalesce(r.Owner, "Unassigned")`).

## Listening

A listen walks from a base to a table and ends on the table's `Changes`.

```
listen to at-[b:Bases WHERE b.Name == "Finance"]->-[t:Tables WHERE t.Name == "Expenses"]->-[c:Changes WHERE c.Kind == "created"]-> fire review
```

- A change is one per row an edit touched. `Kind` is `created`, `updated` or `deleted`.
- `Current` is the row after the edit and `Previous` the row before. A created row has no `Previous`, and a deleted row has no `Current`.
- `Changed Fields` names the fields the edit touched. `Base Id`, `Table Id` and `Record Id` are Airtable's ids.
- `c-[:Record]->` is the row as it is now, read from Airtable.
- The module registers two Airtable webhooks on each base a listen reaches, one for rows and one for table names. Airtable allows two per connected app, so a second connection to the same base is refused by Airtable.
- Airtable tells listen-fire that something changed and listen-fire pulls the changes, usually within seconds. Rapid edits can arrive as one batch.
- A table renamed into a listen's `WHERE` is heard from then on. Changes it had before are not replayed.

## Limits

- A request that fails with a rate limit (429), a server error or a lost connection is tried up to five times, waiting at most 45 seconds in all. A rate limit waits 30 seconds, as Airtable states.
- A write is not sent again after a server error or a lost connection. The run says the write may have been applied, and `listen-fire runs rerun` refuses it unless you add `--force`.
- A write Airtable turns down (a 422, for example) says it was not applied.
- At most four requests are in flight at once for one connection.

## Licence

Apache License 2.0 (the `license` field of `package.json`).
