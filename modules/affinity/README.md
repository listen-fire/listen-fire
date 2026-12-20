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
starts with that address. The package names the host `api.affinity.co` in `lf.reaches`.

One setting, `judge_candidates`, is how many near records a `unique by (FUZZY …)` write sends to the judge. It is 10 unless
you set it: `listen-fire connect @lf/affinity --setting judge_candidates=25`. Any whole number of at least 1 is taken, with no
upper limit.

A refused API key (Affinity answers 401) is remembered for 10 seconds for that key and address: the next calls in
those 10 seconds fail at once with `Affinity refused the API key: reconnect the @lf/affinity credential.` and send no request.
Connecting again with the same key waits out those 10 seconds.

## Finding a company or a person

A write finds the record it changes with Affinity's own rules, in order, and the first that finds one decides.

- **A company** is found by a domain it holds (compared without scheme, `www.`, trailing slash or case, and through its
  parent domain: `app.acme.com` finds the company holding `acme.com`), then by its exact name in your workspace, case ignored.
- **A person** is found by an email they hold, primary or not, then by their exact first and last name.
- **A company only on Affinity's global list** is found by its domain and never by its name alone.
- **Your own record** is preferred over one only on the global list, then a person who holds the email as their primary
  email over one who holds it as another email. If more than one record is still left, the write is refused, and the text
  names up to five of them.
- **A rule that finds nothing** creates a new record, unless the write says `unique by (FUZZY Name)`: then up to
  `judge_candidates` near records go to the judge, which picks one or none.

The handbook section of this module has the examples.

### How far a search reads

A search reads 50 records, and when Affinity has more, the first 500. A search by domain or email that cannot read every
record Affinity holds for it refuses the write by name. A search by name stops at the first 500 and does not refuse.

### What the judge is sent

For each near company: `Name`, `Domain`, `Domains` and `Global`. For each near person: `First name`, `Last name`,
`Full name`, `Email` and `Emails`. The judge is also sent the record the write carries.

## Files

The module is built as a WebAssembly component and declares `files`. A write along `Files` sends a file to Affinity as one
multipart part that states its length, read from listen-fire's store as a stream, again for each attempt.

- **A file with no length** is refused before anything is sent. A file a program made from a web address has no length:
  pass a file that came from a module or was stored.
- **Text composed in the program** is sent as its UTF-8 bytes.
- **Served as a Node process** the module moves no file bytes: a write that needs them fails by name.

## Known gaps

- An update that the rules land on sends no new name, and sends a domain only when the company holds none.
- A person stored with no last name is found by email only.
- A custom field that points at people or companies cannot be read.

`pnpm build:component` makes `dist/affinity.wasm`. `listen-fire modules test .`, run in this folder, runs the programs in
`kit-writes/` against a fake Affinity.
