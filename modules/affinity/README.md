# @lf/affinity

Affinity as a module: companies, people, opportunities, lists and their entries, notes, files, reminders, interactions and
the changes Affinity announces by webhook.

## What it reads and writes

- **Reads:** companies, people, opportunities, the lists and each list's entries, notes, files, reminders, interactions,
  relationship strengths, and a record's custom field values.
- **Writes:** companies, people, notes, files, list entries, and custom field values. A custom field that points at
  people or companies is write only: a program sets or links it, and `listen-fire check` refuses a program that reads one.
- **Listens:** a record's changes arrive on its `Changes` edge.

## Connect

```
listen-fire connect @lf/affinity
```

The credential `affinity` holds `apiKey`, an optional `baseUrl` and an optional `webhookSignatureKey` (the key Affinity
signs its deliveries with). With no `baseUrl`, every request starts with `https://api.affinity.co`; with one, every request
starts with that address, and the API key is sent to it. `baseUrl` is for the dev loop's fake Affinity. The package names
the host `api.affinity.co` in `lf.reaches`.

Four settings, each any whole number of at least 1. Give one at connect:
`listen-fire connect @lf/affinity --setting interaction_windows=10`.

| Setting | Default | What it sets |
| --- | --- | --- |
| `judge_candidates` | 10 | How many near records a `unique by (FUZZY …)` write sends to the judge. |
| `search_records` | 5000 | How many records one search for an existing record reads before the write refuses. |
| `interaction_windows` | 5 | How many windows of 364 days a read of a record's `Interactions` goes back. |
| `interaction_pages` | 20 | How many pages one request for interactions follows (Affinity's `next_page_token`); a read past it fails, naming the setting. |
| `schema_cache_seconds` | 300 | How long, in seconds, the workspace's fields, lists and key owner answer a call before they are read again (1 to 86400). A field added in Affinity shows up within this time. |
| `refused_key_seconds` | 10 | How long, in seconds, Affinity's refusal of an API key answers the calls that follow it, so they are not each sent again (0 to 3600). |
| `held_shapes` | 256 | How many credentials' workspace shapes one process holds (1 to 10000). Past it the oldest is dropped and read again. |
| `page_size` | 500 | How many records one request of a search or a list asks for (1 to 500). |

Affinity takes at most a year of interactions in one request, so a read of `Interactions` asks for one window of 364 days
at a time, four requests (meeting, call, chat, email) each, back from now. It reads all `interaction_windows` windows,
even past a year with none. If the oldest of them still holds an interaction, older ones may exist, and the read fails,
naming the setting. A record with interactions in its fifth year back fails until you raise it.

A read costs 20 requests at the default, four for each window, and one more for each extra page Affinity splits a window
into, up to `interaction_pages`.

A refused API key (Affinity answers 401) is remembered for 10 seconds for that key and address: the next calls in
those 10 seconds fail at once with `Affinity refused the API key: reconnect the @lf/affinity credential.` and send no request.
Connecting again with the same key waits out those 10 seconds.

## A first program

```
crm = connect `@lf/affinity` using my_affinity
write crm-[:Organization]-> { Name: "Acme", Domain: "acme.com" }
```

The write finds the company by its domain and creates it only when Affinity holds none.

## Finding a company or a person

A write finds the record it changes with Affinity's own rules, in order, and the first that finds one decides.

- **A company** is found by a domain it holds (compared without scheme, `www.`, trailing slash or case, and through its
  parent domain: `app.acme.com` finds the company holding `acme.com`), then by its exact name in your workspace, case,
  outer spaces and doubled spaces ignored. A company of that name that holds other domains and not the written one is
  another company: `{ Name: "Apollo", Domain: "apollo.com" }` does not find the `Apollo` that holds `apollo.io`. With
  `FUZZY Name` that company goes to the judge with the near names; without it the write creates a new company. A
  company with no domain, or a write with no domain, finds by name as before. If more companies than `judge_candidates`
  carry that exact name with other domains, the write fails and says so, and the judge is not asked: put the Domain in
  `unique by` so the domain decides, or raise `judge_candidates`.
- **A person** is found by an email they hold, primary or not, then by their exact first name and last name, each compared
  on its own, case counted, outer spaces and doubled spaces ignored. A first name alone finds a person with no last name.
- **A company only on Affinity's global list** is found by its domain and never by its name alone.
- **Your own record** is preferred over one only on the global list, then a person who holds the email as their primary
  email over one who holds it as another email. If more than one record is still left, the write is refused, and the text
  names up to five of them.
- **A rule that finds nothing** creates a new record, unless the write says `unique by (FUZZY Name)`: then up to
  `judge_candidates` near records go to the judge, which picks one or none.

A write that finds an existing company or person does not rename it, and fills a company's domain only when it holds
none. Two runs that write the same record at the same moment can both create it, unless the write names `unique by`.

The handbook section of this module has the examples.

### How far a search reads

A search reads every record Affinity holds for the name, domain or email, 500 at a time, and only a record that fits the
rules above counts: `ge.com` finds the company holding `ge.com` among the many whose domain contains it. A
search that has read `search_records` records (5000) with more to come refuses the write by name, and nothing is written:
name a narrower `unique by`, the domain or the email, or raise the setting.

One search is at most 10 requests at the default (5000 records, 500 a request). A write searches by domain or email,
then by name, and with `FUZZY` for near names, so finding one company or person takes at most 30 requests. A write that
finds nothing and creates searches by domain or email and by name once more, so it takes at most 50 requests (40 without
`FUZZY`). A field that names a person or a company by name searches for it too, at most 10 more.
`search_records=1000` lowers these to 2, 10 (8 without `FUZZY`) and 2.

### What the judge is sent

For each near company: `Name`, `Domain`, `Domains` and `Global`. For each near person: `First name`, `Last name`,
`Full name`, `Email` and `Emails`. The judge is also sent the record the write carries.

## Values a field cannot take

A value a field cannot take fails the write by name before anything is written: an option a ranked dropdown does not have,
text that is not a number or a date, a list's field written on the company rather than its entry on that list. An option
added in Affinity since the module last read the field list is found. A field written as `null` or `""` is cleared. A note with empty
`Content`, and a write along `Files` with no `File`, fail and write nothing.

## A write that fails part way

A write is several requests: the record, its fields, its links. If one fails after an earlier one was done, the write fails
as one that may have been applied, and the text lists what Affinity had done, by record id, so you can check those records
before running it again. A failure before anything was sent is one that was not applied.

## Files

The module is built as a WebAssembly component and declares `files`. A write along `Files` sends a file to Affinity as one
multipart part that states its length, read from listen-fire's store as a stream, again for each attempt.

- **A file with no length** is refused before anything is sent. A file a program made from a web address has no length:
  pass a file that came from a module or was stored.
- **Text composed in the program** is sent as its UTF-8 bytes.
- **Served as a Node process** the module moves no file bytes: a write that needs them fails by name.

## Known gaps

- An update that the rules land on sends no new name, and sends a domain only when the company holds none.
- A custom field that points at people or companies cannot be read.

`pnpm build:component` makes `dist/affinity.wasm`. `listen-fire modules test .`, run in this folder, runs the programs in
`kit-writes/` against a fake Affinity.
