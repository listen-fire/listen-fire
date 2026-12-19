# @lf/granola

Granola as a module: run a program on each new or changed meeting note, and read past notes. It is read only.

## Install and connect

```
listen-fire add @lf/granola
listen-fire connect @lf/granola
listen-fire credential add --module granola my_granola
```

The credential asks for:

- `apiKey`: your Granola API key.
- `baseUrl` (optional): the address of the Granola API. Empty means `https://public-api.granola.ai`.

The module reaches `public-api.granola.ai`. It has no other settings. How often a listen looks for notes is `pollEvery` in `lf.yaml`, five minutes by default.

## What a program can read

The connection has one collection, `Meetings`, of the notes the connected account can see. A note has `Title`, `Summary`, `Transcript`, `Meeting Start`, `Meeting End`, `Organizer Email`, `Folder Names`, `Folders`, `Note Owner Email` and `Granola Note ID`, and `Attendees` with an `Email` and a `Name` each. `Folders` holds the folder names in lower case.

```
granola = connect `@lf/granola` using my_granola

listen to granola-[n:Meetings WHERE List.includes(n.Folders, "deals")]-> fire file_notes
```

- A listen fires once for each note that is new or has changed since the last look. A note with neither a summary nor a transcript is skipped.
- Walking `Meetings` reads past notes. There is no default lookback, so give the `WHERE` a `Meeting Start` lower bound.
- Granola applies no test of a `WHERE` itself. A walk with a `WHERE` reads every note since its date bound and listen-fire keeps the ones that pass, so a `LIMIT` does not shorten the read.

## Limits

- A request that fails with a server error, a lost connection or a rate limit is tried up to four times. After a rate limit the module waits the seconds Granola states in `Retry-After`. All the waiting on one request adds up to at most 20 seconds, and a longer wait fails the call at once.
- A refused API key fails the run and names the `@lf/granola` credential.

## Licence

Apache License 2.0 (the `license` field of `package.json`).
