# @lf/attio

Attio as a module: records, lists, files and webhooks. A connection uses one of
two credentials, and `listen-fire credential add` asks for the name of the one you want.

## Connect with an access token

The simplest way in, and the one for a service account. Create a token in Attio
(Workspace settings, Developers, Access tokens) with read-write access to records
and webhooks, then:

```
listen-fire connect @lf/attio                       # answers the OAuth app questions; leave them empty if you only use tokens
listen-fire credential add --module attio my_attio --credential attio_token
#   Access token: <the token>      Base URL: <enter, unless you proxy Attio>
```

The credential `attio_token` holds `accessToken` and an optional `baseUrl`. The token
is entered once and never refreshed. The credential `attio` holds an optional `baseUrl` and `apiTokenId`, the id of the
API token Attio assigns to the access token, which the sign in fills in.

## Connect with OAuth

For a user who signs in through Attio's authorize page, with your own OAuth app
(client id and secret, the redirect URI `listen-fire connect` prints):

```
listen-fire connect @lf/attio
listen-fire credential add --module attio my_attio --credential attio
```

Either way the movement says ``connect `@lf/attio` using my_attio``; Attio receives the
same bearer header from both.

## Files

The module is built as a WebAssembly component and declares `files`, so listen-fire lends each call a way to move a
file's bytes as a stream.

- **Read a file.** A record's `Files` hold the files attached to it. A program reads one's text with `File.read(file)`,
  or passes the file to another system. Attio answers the download with a redirect to a link on another host. The module
  asks that link for the file in a second request that does not carry your token, and listen-fire stores the answer as it
  arrives, in pieces. Attio does not document that host, so the package declares `lf.reachesAnyHost` beside `lf.reaches` (which names
  `api.attio.com`): listen-fire lets the module's requests go to any host over https on port 443, and prints the
  module's sentence of why when you add it.
- **Attach a file to a record.** Give a write along `Files` a `File` that holds a file, from Attio or from anywhere
  else, and the module sends it as one multipart part that states its length.

```
write company-[:Files]-> { File: source.File }
```

- **A name that is taken.** Attio keeps one file name per record. When the name is taken the module lists the record's
  files and sends the whole file again under the lowest free `name (1).ext`.
- **A file with no length** is refused before anything is written. A file a program made from a web address has no length, so it cannot be attached: pass a file that came from a module or was stored.
- **A download that is cut short** fails the step, and no file is stored. The text names the file and says how many
  bytes arrived of how many the link declared.
- **A file is at most 50 MB** to attach to a record, which is Attio's limit: a larger file is refused before any request, as not applied. Reading a file is limited only by listen-fire's 100 MiB for one file.
- **Served as a Node process** the module cannot read or create a file from a file argument in this release: the first
  call that needs them fails with `files are served to a module built as a component in this release`.

`pnpm build:component` makes `dist/attio.wasm`. `listen-fire modules test .`, run in this folder, runs the programs in
`kit-writes/` against the fake Attio, among them one that reads a file and one that attaches a file to a record.

## Settings

Give a setting at connect: `listen-fire connect @lf/attio --setting judge_candidates=25`. Each is a whole number of at
least 1 (`judge_candidates` at most 1,000); a value that is not one fails the call naming the setting, and is never
replaced by the default.

| Setting | Default | What it bounds |
| --- | --- | --- |
| `judge_candidates` | 10 | The most records one write's search for a match may find, read in pages of at most 500. More than this and the write fails, naming the setting, and writes nothing: a list cut at the number could hide the record the write should have changed, and the write would make a second one. |
| `attribute_pages` | 20 | The most pages of 500 attributes one object or list is read in (10,000 attributes). A longer one fails the read, naming the object or list, the pages read and the setting. |
| `retry_attempts` | 5 | How many times in all one request is tried after a failure that may pass (1 to 20), waiting 1, 5, 25 and 125 seconds between tries. Past it the failure says the setting. |
| `upload_attempts` | 5 | How many names one uploaded file is tried under when its name on the record is taken (1 to 50). Past it the failure says the setting. |
| `schema_cache_seconds` | 600 | How long, in seconds, the objects, the lists, a list's attributes and an attribute's options read from Attio are kept before they are read again (1 to 86400). |

Reading the attributes of an object of 10,000 takes 21 requests (20 pages and one that shows nothing is left).

A write with a `unique by` searches Attio for a record that already fits before it creates one. When that search fails
(Attio does not answer, refuses the filter, or the object's attributes cannot be read), the write fails and writes
nothing, with `the search for a … record that already fits the written unique by fields …` and what Attio said.

A `unique by` on a list's entry type is not supported yet: the module cannot search a list's entries, so such a write
fails and writes nothing, with `unique by on the list … is not supported yet`.

## Listening

A record's changes arrive on its `Changes`, one record type per object (a deal's
are `DealChange`, a company's `CompanyChange`):

```
listen to crm-[:Deals]->-[c:Changes WHERE c.Field == "Stage"]-> fire `Stage Moved`
```

`Kind` is `created`, `updated` or `deleted`; on an update, `Field` is the title of
the attribute that changed (Attio sends one change per attribute). Each change
carries the record as it is after it, so a WHERE on the record's hop
(`crm-[d:Deals WHERE d.Stage == "Won"]->`) is judged without a read; walk the
change's `Deal` for the deal itself. `listen-fire serve` registers one webhook per
connection, for every object's record events, at the door it prints; Attio
issues its secret. A redelivery of the same change runs nothing.
