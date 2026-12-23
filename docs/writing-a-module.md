# Writing a module

You write programs with listen-fire, and a system you use has no module yet: say, the weather service your team checks each morning. You can write the module yourself, in TypeScript. Here you write one for a made up weather service, then build it, test it, publish it, run a program that reads through it, and get it listed so that others can add it by name.

## The files

You write three files in a folder named `weather`: `package.json`, `component.ts` (the module's code) and `fake.mjs` (a fake weather service to test it against). [`test-modules/weather`](../test-modules/weather) has them.

`package.json` names the module and says how to test it:

```json
{
  "name": "@acme/weather",
  "version": "0.1.0",
  "lf": {
    "name": "@acme/weather",
    "component": "dist/weather.wasm",
    "reaches": ["api.weather.example"],
    "kit": {
      "fake": ["node", "fake.mjs"],
      "credential": { "answers": ["test-token"] }
    }
  }
}
```

- `lf.name` is the name a program connects the module by. Name it under your own scope. It is the plain name, `@scope/name`, and `lf.role` is where a module says which role it fills. `listen-fire modules publish` refuses a name that holds `=` (`MODULE_NAME_INVALID`), and a name under `@builtin/`, which is kept for the parts built into listen-fire.
- `lf.component` is the file you build.
- `lf.reaches` lists the hosts the module may send requests to. listen-fire refuses any other.
- `lf.reachesAnyHost` is optional. Use it only when the vendor does not document a host your module must reach, such as the signed download link a vendor answers with. Keep every host you can name in `lf.reaches`, and say why in one sentence of 1 to 300 characters, because it is what a person reads at `add`, in `lf.lock` and in `listen-fire modules`, and at `update` when it changed. `update` refuses a version that moves from named hosts to any host (`UPDATE_NEW_HOSTS`); the person runs `add` for it. With it, listen-fire lets the module's requests go to any host over https on port 443. Plain http, other ports and redirects stay as they are for any module.
- `lf.addressField` is optional. Name the credential field that holds your server's address with `lf.addressField`. listen-fire then lets your module reach that address. listen-fire's command line tool shows it to the person who types it, and an embedding program can show it from `module.addressField`. It lends the address's scheme, host and port to the calls made with that credential. A host that embeds listen-fire in Node lends it over https on port 443 unless the embedding program sets `lendAnyAddress`.
- `lf.kit` says how to start the fake weather service when you test the module, and the token to use with it.

`component.ts` is the module:

```ts
// First, so that the module kit's code finds the globals it needs as it loads.
import '@listen-fire/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { META_RECORD_TYPE, makeStablePosition, type GetRelatedInput, type SchemaTypeDescriptor } from '@listen-fire/engine-contracts';
import { CredentialRefusedError } from '@listen-fire/module-kit/adapter_protocol';
import { BaseAdapter } from '@listen-fire/module-kit/adapter/base';
import { componentAdapter } from '@listen-fire/module-kit/component_entry';
import { defineModule, type ModuleContext } from '@listen-fire/module-kit/define';
import { retryingFetch } from '@listen-fire/module-kit/retry_fetch';

class Weather extends BaseAdapter {
  readonly adapterType = 'weather';
  readonly supportedTriggers = [];

  constructor(private readonly ctx: ModuleContext) {
    super();
  }

  async listEntryPoints() {
    return [{ typeId: 'City', displayName: 'City', collectionName: 'Cities', readable: true, writable: false }];
  }

  async describe(typeId: string): Promise<SchemaTypeDescriptor | null> {
    if (typeId === META_RECORD_TYPE) {
      return { typeId, displayName: 'Weather', fields: [], references: [{ fieldId: 'Cities', name: 'Cities', targetTypeId: 'City', cardinality: 'many', direction: 'outgoing' }] };
    }
    if (typeId !== 'City') return null;
    return {
      typeId,
      displayName: 'City',
      references: [],
      fields: [
        { fieldId: 'name', displayName: 'Name', kind: 'string', required: true, writable: false },
        { fieldId: 'temperature', displayName: 'Temperature', kind: 'number', required: true, writable: false },
      ],
    };
  }

  async getRelated(input: GetRelatedInput) {
    if (input.position.recordType !== META_RECORD_TYPE || input.fieldId !== 'Cities') return [];
    const { token } = await this.ctx.credential.fields();
    const send = retryingFetch(this.ctx.fetch);
    const base = this.ctx.config.baseUrlOverride ?? 'https://api.weather.example/v1';
    const cities = [];
    let next = '';
    do {
      const answer = await send(`${base}/cities?page=${next}`, { headers: { Authorization: `Bearer ${token}` } });
      if (answer.status === 401) throw new CredentialRefusedError('The weather service refused the token.');
      if (!answer.ok) throw new Error(`The weather service answered ${answer.status}.`);
      const body = await answer.json();
      cities.push(...body.cities);
      next = body.next;
    } while (next);
    return cities.map((city) => ({ position: makeStablePosition({ adapterType: 'weather', recordType: 'City', recordId: city.name, data: city }) }));
  }
}

const weather = defineModule({
  kind: 'adapter',
  name: '@acme/weather',
  manifest: { adapterType: 'weather', displayName: 'Weather', supportedTriggers: [], methods: ['listEntryPoints', 'describe', 'getFieldValue', 'getRelated'] },
  credentials: [{ name: 'weather', kind: 'static', fields: [{ name: 'token' }] }],
  create: (ctx) => new Weather(ctx),
});

export const adapter = componentAdapter(weather, { log, baseUrlOverride });
```

A program that connects this module as `weather` reads its cities with `weather-[:Cities]->`. That read starts at the module's top record, `META_RECORD_TYPE` in the code, and follows `Cities` from there. The module sends each city back as its type, its id and its data: that is the call to `makeStablePosition`. [The adapter protocol](contracts/adapter-protocol.md#methods) says what each method takes and returns.

- `listEntryPoints` lists the collections a program can start from: here, `Cities`.
- `describe` gives each kind of record its fields and links: the top record links to the cities, and a city has a name and a temperature.
- `getRelated` fetches the cities, every page of them, with the token from the credential the program connects with.
- A service that holds thousands of records is better read a page at a time: add `iterateRelatedPage`, and declare the order its pages come in on the edge (`naturalOrder`, on a field that is a number and that every record has). Then a program that asks for the first five by that order, or for the first five with no order, makes one call, not every page. That holds when the `LIMIT` is a number and the edge declares no count (`holds`). A walk with no `ORDER BY` stops early whatever the natural order is. A walk with an `ORDER BY` stops early only on a plain field of the records, the edge's natural order, on a number: ordered by a date it is read to the end, as dates are sorted as text, and so is a walk over an edge that is not described or leads to more than one type. The module must return its pages in the declared order, and must take a `limit` only when it applied every test of the program's `WHERE` exactly.
- A module that stops a walk at a ceiling of its own should say so. Declare the edge's `ceiling`, the most records one walk answers, and answer the last page of `iterateRelatedPage` with `more: true` when the system held records you did not send because your ceiling, not the walk's `limit`, ended the list. Without `more`, a walk that was cut ends short and nobody is told. With it, `listen-fire` fails a walk whose `LIMIT` was not reached (`MOVENG_WALK_CUT`), and `listen-fire check` warns a hop with no `LIMIT` within the ceiling, or with an `ORDER BY` the module does not apply (`MOV_WALK_CEILING`). Only `iterateRelatedPage` can say `more`; a module that offers only `getRelated` cannot say it cut. Make the ceiling a setting when an operator may want to raise it. Gmail's `Messages` edge does this: its ceiling is 100 messages, `search_ceiling` raises it, and `search_pages` bounds the pages of Gmail's list one walk reads. The setting names are lower case with underscores.
- Say how many web requests a call sent. The kit counts the requests that go through `ctx.fetch` and puts `requests` on every answer, so there is nothing to write; a module that sends requests some other way states the count itself in its answer. A run is held to `maxRunRequests` of them ([run limits](contracts/run-limits.md#requests-to-outside-systems)), and the host takes the number you state on your word. An answer above 16 MiB is refused (`ModuleAnswerTooLarge`): page a large list rather than answering it whole.
- `expectedRecords`, on an entry point, says about how many records the collection holds in a typical connected account. A rough order of magnitude is enough: 1,000 for a workspace's channels, 100,000 for a CRM's companies. A walk whose `WHERE` the module does not apply reads the whole collection on every run. The checker says nothing of such a walk below 10,000 records. It warns from 10,000, and where the entry point states no size.
- `retryingFetch` sends a request again when the service asks the module to slow down or fails for a moment. It waits as long as the service's `Retry-After` header says. If the service states the wait somewhere else, such as a field in the answer's body, give `askedWaitSeconds` a function that reads it from the answer and returns the seconds.
- `CredentialRefusedError` tells listen-fire the service refused the token.
- `baseUrlOverride` is the address given with `--base-url`, in place of the service's own. When you test the module, it is the fake's address.
- `adapterType` must match the module's name. Use the last part of the name: `@acme/weather` is `weather`.
- `credentials` lists what `listen-fire credential add` asks for: here, a token.
- `replaces`, on the manifest, lists the adapter names of modules yours takes the place of: a program that still imports or connects one of them fails `listen-fire check` with `MOV_ADAPTER_RETIRED`, which names your module and the `listen-fire credential add --module` command to run.

A link says how many records it holds with `cardinality`: `'many'` for any number, `'one'` for at most one, and `'one'` with `neverEmpty: true` for exactly one. Programs are checked by it, and the run fails when your module answers otherwise, two records for a `'one'` link or none for a `neverEmpty` one. Declare `'one'` only where the service never answers two, and `neverEmpty` only where it never answers none. A writable field that offers functions as its value lists them in `functions` ([the protocol](contracts/adapter-protocol.md)).

`fake.mjs` is the fake weather service: a small server on your machine that answers as the weather service does. It holds three cities and answers two a page, so the module has to read a second page. When it is ready, it prints `listening` and its address, which is how `listen-fire modules test` finds it.

```js
import { createServer } from 'node:http';

const cities = [
  { name: 'Lisbon', temperature: 19 },
  { name: 'Oslo', temperature: 4 },
  { name: 'Lagos', temperature: 31 },
];

const server = createServer((request, response) => {
  const url = new URL(request.url, 'http://localhost');
  response.setHeader('Content-Type', 'application/json');
  if (request.headers.authorization !== 'Bearer test-token') {
    response.writeHead(401).end('{}');
  } else if (url.pathname === '/v1/cities') {
    const start = Number(url.searchParams.get('page') || 0);
    const next = start + 2 < cities.length ? String(start + 2) : '';
    response.end(JSON.stringify({ cities: cities.slice(start, start + 2), next }));
  } else {
    response.writeHead(404).end('{}');
  }
});

server.listen(0, '127.0.0.1', () => console.log(`listening http://127.0.0.1:${server.address().port}/v1`));
```

## Build it

In the `weather` folder, install the two packages the code imports: the module kit and the engine contracts. The module kit brings the build command, `lf-build-component`, and needs Node 24.20 or later. The first build says which two build tools to add:

```
$ npm install @listen-fire/module-kit @listen-fire/engine-contracts
…
$ npx lf-build-component
lf-build-component needs esbuild and componentize-qjs, which this package does not have. The module kit uses them only to build a module. Add them to the module's development dependencies: "esbuild@^0.27.4" and "componentize-qjs@^0.6.1". With npm: npm install --save-dev "esbuild@^0.27.4" "componentize-qjs@^0.6.1"
```

Run the command in that message, then build again. If you type-check your module, add `typescript` and `@types/node` to its development dependencies too. The build turns `component.ts` into `dist/weather.wasm`, the file you test and publish:

```
$ npm install --save-dev "esbuild@^0.27.4" "componentize-qjs@^0.6.1"
…
$ npx lf-build-component
dist/weather.wasm: <size> bytes
```

## Test it

From the folder above `weather`:

```
$ listen-fire modules test ./weather
@acme/weather tested by listen-fire <version>

the fake rests on           documentation only: nothing a program can check, so the review must check each field against the vendor's pages
covered                     1 of 1 collections, 0 of 0 links, 0 of 0 creates
messages                    not checked: there is no description of the vendor to check them against
clean run                   pass
slow down                   pass (waited 1.0 s, as asked)
server error on reads       pass
server error on writes      not run: it has no program to run
lost answer on reads        pass
lost answer on writes       not run: it has no program to run
fails every time on reads   pass (gave up after 4 tries, <seconds> s)
fails every time on writes  not run: it has no program to run
not signed in               pass (1 try, error names the connection kit_test)

no failures. Report written to /home/you/weather/kit-report.json
```

`modules test` starts the fake weather service and runs the built file against it. Then it breaks the fake's answers one way at a time: it slows them, fails them, loses them, and refuses the token. Your module passes when it waits when asked to, tries again after a failure, and gives up with an error when it must. When something fails, the report says what.

[The adapter protocol](contracts/adapter-protocol.md#testing-a-module-listen-fire-modules-test) has what else you can put in `lf.kit`, such as programs to test a module that writes records.

## Refuse a write

A service sometimes refuses a write for a reason a program could act on. Say a records service puts a record under legal hold, and answers a change to it with "held for case C-7". If your module only throws, the run fails with that sentence. If your module names the reason, a program that expects it can handle it.

Name each reason on the record type, in its `describe` answer, as a kind with the facts it carries:

```ts
refusals: [{ kind: 'LegalHold', description: 'The record is under legal hold', fields: { caseId: { kind: 'string' } } }],
```

A field's `kind` is `string`, `number`, `boolean`, `date` or `datetime`, and `cardinality: 'many'` makes it a list. Then throw `WriteRefusedError` from `createRecord` or `updateRecord` when the service refuses:

```ts
import { WriteRefusedError } from '@listen-fire/module-kit';

throw new WriteRefusedError({ kind: 'LegalHold', message: 'Held for case C-7', fields: { caseId: 'C-7' } });
```

The `message` is the sentence a person reads. In Rust, declare the kind on the type and refuse with it:

```rust
use module_kit::{Js, ModuleError, Obj, Refusal, RefusalFieldKind};

// in the type's descriptor
let descriptor = descriptor.refuses(Refusal::new("LegalHold", "The record is under legal hold").field("caseId", RefusalFieldKind::String));

// in create_record or update_record
let mut fields = Obj::new();
fields.insert("caseId".into(), Js::str("C-7"));
return Err(ModuleError::write_refused("LegalHold", "Held for case C-7", fields));
```

Use `list_field` for a list.

- Refuse only when nothing changed in the service. A refusal answers `write_not_applied`, so a program that sends the write again must not apply it twice. When the write may have gone through, throw `WriteMayHaveAppliedError` instead.
- Declare the kind on the record type first. A program can handle only the kinds the type lists.

`modules test` holds your module to what it declares: a write it refuses with a kind the record type does not declare fails the test, as "`@lf/weather` refused a write of `Forecast` as `Frozen`, which it never declares".

## Offer functions instead of records

A module can give programs functions to call instead of records to read. [`test-modules/dictionary`](../test-modules/dictionary) has one: `define` looks a word up in a made up dictionary service, and `count` counts the words in a text without calling anything.

In `dictionary.ts`, the module is `kind: 'plugin'`. It declares each function, with what it takes and what it answers, and `invokePlugin` answers each call by its name with `{ data: { value } }`. `component.ts` builds it as it builds any module:

```ts
// First, so that the module kit's code finds the globals it needs as it loads.
import '@listen-fire/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentAdapter } from '@listen-fire/module-kit/component_entry';

import dictionary from './dictionary';

export const adapter = componentAdapter(dictionary, { log, baseUrlOverride });
```

A program calls a module's function as it calls a function of its own: the inputs the function requires by position, then an optional record of the other inputs, written in place or held in a name. `listen-fire check` holds each argument to the type the function declares for it, and refuses an argument of another type as it refuses one for a function of the program, with the same message. A function that takes several named inputs can take them as one input by position whose type is a record with typed members, such as `{ amount: number, base: text }`: a member of the wrong type, a missing member and a member the record does not have are each refused by name. An input the function does not require is a member of that record, which may be left out, as `context?: text` is in a function's record parameter: a call may leave it out or hand it a value that may be absent. The same check holds wherever the call is written, a listen's filter and a wait's WHERE included, and a list whose members may be absent is refused for an input that declares a list whose members never are, as it is for a function's parameter.

A function that takes several named values declares them as one input whose type is a record. List the members in `fields`, and name the ones a call may leave out in `optional`:

```ts
params: [
  {
    name: 'input',
    required: true,
    type: {
      kind: 'record',
      fields: { amount: { kind: 'number' }, base: { kind: 'string' }, target: { kind: 'string' }, note: { kind: 'string' } },
      optional: ['note'],
    },
  },
],
```

A program calls it with one record, `convert({ amount: 100, base: "PLN", target: "USD" })`, as it would call a function of its own that takes `input: <{ amount: number, base: text, target: text, note?: text }>`. `listen-fire check` refuses each of these by name:

- a member of another type: `'convert' expects { amount: number, … } for 'input' (argument 1), and its key 'amount' takes number, but the value given for it is text`
- a member left out that `optional` does not name: `… is missing the key 'target'`
- a key the record does not have: `… for 'input' (argument 1), which has no key 'notes' — did you mean 'note'?`

A key the record does not have is refused only where the record is written in the call, at any depth: inside a member record, or inside a list written there. A record bound to a name first is taken with extra keys, wherever it sits, as TypeScript takes it, but it must still hold every member its type requires.

A member may itself be a record, a list, a list of records, or one of several types (`{ kind: 'union', of: [{ kind: 'string' }, { kind: 'number' }] }`), and each is held to its type. A list of records may be written inside the call, `convert({ lines: [{ sku: "a", qty: 1 }] })`, and a wrong member inside it is refused, as for a function that takes one.

The declaration and the handler name the input; the call is by position. The handler of the example above receives `config` equal to `{ input: { amount: 100, base: "PLN", target: "USD" } }`. A member the call left out is not in that record: its key is absent. A call may also write `note: null` for an optional member, which the check accepts, and the handler then receives the key holding `null`. A member `optional` does not name is refused for `null`. The kit cannot declare a member that must be given but may be `null`.

A program imports the module and calls its functions. `modules test` runs the programs in the module's `kit-calls` folder and fails when a function is called by none of them. This one is `kit-calls/define_ember.mvt`:

```
import { `@acme/dictionary` as dictionary } from plugins

function define_ember(run: <manual-[:Invocations]->>) {
  meaning = dictionary.define("ember")
  if (meaning != "A small piece of burning wood or coal.") { fail("define answered ${meaning}") }
}

listen to manual-[:Invocations]-> fire define_ember
```

A module that calls no service needs no fake and no credential: leave `fake` and `credential` out of `lf.kit`. `modules test` then runs its programs once, and says "not applicable" for each pass that breaks a service's answers.

## Check a signature and hash

A WebAssembly module has no `crypto.subtle` and no Node `crypto`, so a signature on an inbound request is checked with the module kit's own functions. They take and answer bytes (`Uint8Array`) and are imported from `@listen-fire/module-kit/hashing`. The kit's tests run them inside a built WebAssembly module and compare the answers with Node's `crypto` for SHA-256, HMAC SHA-256 (a key and a message that are not ASCII, and 1 MB of data) and a Stripe signature (accepted, one byte off, stale, a missing header, an empty body):

```ts
import { fromHex, hmacSha256, sameBytes, utf8 } from '@listen-fire/module-kit/hashing';

// The request's bytes, as they arrived, against the hex signature the sender put in a header.
const expected = hmacSha256(utf8(secret), bytes);
const presented = fromHex(header);
const matches = presented !== undefined && sameBytes(expected, presented);
```

- `sha256(bytes)` and `hmacSha256(key, bytes)` answer 32 bytes. They are the functions of [@noble/hashes](https://github.com/paulmillr/noble-hashes), which the kit bundles.
- `sameBytes(a, b)` answers whether two byte arrays are equal. It reads every byte before it answers when the lengths are equal, and answers `false` for different lengths. JavaScript promises nothing about how long an operation takes, so it is a comparison written not to stop at the first difference, and no more.
- `utf8(text)`, `toHex`, `fromHex`, `toBase64` and `fromBase64` turn text into bytes and back. `fromHex` and `fromBase64` answer `undefined` for text that is not valid, and they are stricter than Node's `Buffer.from(text, 'hex')` and `Buffer.from(text, 'base64')`: `fromHex` refuses an odd length, `fromBase64` refuses missing padding, the URL safe characters `-` and `_`, and whitespace, where Node reads something from each of those. Check the text first if you are replacing a `Buffer.from` call.
- `verifyStripeSignature` checks Stripe's header, and `hmacSha256Hex` with `sameText` covers a signature sent as hex text. `sameText` compares exactly: `A` and `a` are different, so lower case the sender's text first if the sender may send either case. Both are in `@listen-fire/module-kit`.
- `inboundRequest(input)` reads the request your `checkInbound` is handed with no Node type: `bytes` is a `Uint8Array`, and `text()`, `json()` and `form()` read it. A module that checks its own inbound requests runs as a WebAssembly module, and the kit's tests run one that verifies a Stripe signature there.

## Random bytes and ids

Use the web standard's calls, as you would in Node, to make a token or an id:

```ts
const token = crypto.getRandomValues(new Uint8Array(32));
const id = crypto.randomUUID();
```

- The bytes come from the host that runs the module, through WASI's standard random interface (`wasi:random/random`). listen-fire answers from a generator that wasmtime seeds from the operating system. When the module kit loads the module in Node, Node's `crypto` answers.
- `crypto.getRandomValues` fills an integer typed array in place and returns it. It refuses a `Float32Array`, a `DataView` or anything that is not a typed array, a view on a resizable `ArrayBuffer` or on shared memory, and more than 65,536 bytes in one call, as Node does.
- `crypto.randomUUID` answers a version 4 id.
- `Math.random` draws from the same bytes, so each run gets different numbers. It is not for tokens or keys: use `crypto.getRandomValues`.
- `crypto` has nothing else. `crypto.subtle` does not exist; hash with the kit's functions above.
- Draw inside a call, never as the module loads. A module's top level runs once, when its WebAssembly file is built, so a value drawn there would be the same in every run. A draw in the top level itself is refused with an error that says so: the build stops unless your code catches that error, and a module that catches it builds with that draw refused. A draw inside a promise callback you start as the module loads does not stop the build: it runs when the first call starts, so each run draws its own value. A `setTimeout` you set as the module loads stops the build too, because a timer needs a call to run in.

## Keep state

A module that reads a feed from where it stopped last time, or numbers what it sends, keeps a few values between calls. `ctx.kv` is that place. `listen-fire` keeps it for you, one state for each credential, and the module never opens a database.

Declare it in `package.json`, so the kit builds the module for it:

```json
{ "name": "@acme/feed", "lf": { "component": "dist/feed.wasm", "capabilities": ["state"] } }
```

Export `scopedAdapter` from `component.ts`, where a module that keeps no state exports `adapter`:

```ts
import { log } from 'lf:module/host@0.1.0';
import { componentScopedAdapter } from '@listen-fire/module-kit/component_entry';

import feed from './feed';

export const scopedAdapter = componentScopedAdapter(feed, { log });
```

Then use `ctx.kv` in your functions:

```ts
const after = await ctx.kv.get('cursor');            // undefined when the key is unset
await ctx.kv.set('cursor', { page: 3 });             // any JSON value (undefined is stored as null)
await ctx.kv.delete('old');
const seen = await ctx.kv.list('seen:');             // [{ key, value }], in the order the keys were first written
const won = await ctx.kv.compareAndSet('lock', undefined, 'mine'); // writes only when 'lock' is still unset, and says whether it did
```

- `"state"` is the one name the kit builds. Another name, a repeated name, or more than one name stops the build with a message that says which.
- `compareAndSet(key, expected, value)` writes only when the key holds `expected` (`undefined` means unset), compared as JSON values. Of two calls that read the same value, one wins.
- A key is 1 to 512 bytes. A value is at most 256 KiB of JSON, nested at most 128 levels. One credential's state for your module holds 10,000 keys and 16 MiB. One call makes at most 1,000 writes and 10,000 reads. [module-state.md](contracts/module-state.md#limits) has every limit, and the refusal text each one gives.
- A call gets state while it reads or writes records in a run. A call that checks an inbound request, a replayed delivery, a subscription or a poll has none, and neither has a function a listen's filter calls while it judges what arrived. When a delivery makes a listen list its records again, the calls of that listing have none either. `listen-fire check` gives reading only.
- Values are stored as you give them, not encrypted, and anyone who can read the project's database or run `listen-fire modules state list <credential>` can read them. Keep tokens in the credential, never in state.
- A plugin module that declares `"state"` is lent state as an adapter module is, by the credential it is called with. `createEmbeddedHost` refuses a plugin module that declares a credential, so in that host a plugin has no kept state.
- `listen-fire` and a Node program that embeds listen-fire both run a module that keeps state. Test it with `listen-fire modules test`. `serve-module` keeps a served module's `ctx.kv` in files, apart from this state.
- Updating a module leaves its state where it is, so a new version reads what the old one wrote. `listen-fire remove` deletes the module's state, for every credential, before it removes the module, so a module added again starts empty. `listen-fire modules state delete <id>` removes one state, and so does deleting the credential. For a credential that signs in with OAuth, signing in again with `listen-fire credential update <name>` deletes its state too, unless you add `--no-reauthorize`.
- To start a test with state already in place, give `lf.kit` a `state` object: `"lf": { "kit": { "state": { "cursor": { "page": 3 } } } }`. `modules test` writes the keys, in sorted order, before the programs run.

## Move files

A module that downloads a vendor's PDF and stores it, or reads a file a program hands it and uploads it to a vendor, moves the file's bytes through listen-fire as a stream. The module never holds the whole file. It declares `"files"`, the same way a module that keeps state declares `"state"`:

```json
{ "name": "@acme/vault", "lf": { "component": "dist/vault.wasm", "capabilities": ["files"] } }
```

Write the module with `defineFilesModule` where you wrote `defineModule`, and export `scopedAdapter` from `component.ts` with the files import:

```ts
import * as files from 'lf:module/call-files@0.1.0';
import { log } from 'lf:module/host@0.1.0';
import { componentScopedAdapter } from '@listen-fire/module-kit/component_entry';

export const scopedAdapter = componentScopedAdapter(filesKeeperModule, { log, files });
```

Inside `create`, the module wraps `retryingFetch(ctx.fetch)` once and sends every request through the wrapper:

```ts
const retrying = retryingFetch(ctx.fetch);
const send: typeof retrying = async (input, init) => {
  const answer = await retrying(input, init);
  if (op === 'push' || answer.ok) return answer;
  if (answer.status === 401) throw new CredentialRefusedError('Files keeper refused the token (401): check the credential.');
  throw new Error(`the vendor answered ${answer.status}`);
};
```

(From `apps/cli/src/__test__/files_keeper_module/module.ts`, where `op` is the operation a write names.)

A module defined with `defineModule` keeps the standard `fetch`. A module defined with `defineFilesModule` has a `ctx.fetch` that also takes a stream or a function as a body, and a `ctx.files`.

### Store a file as it downloads

In these samples `send` is the wrapper above.

`ctx.files.put` takes the response body and the file's name, type and length, and answers the file value listen-fire made for it. A body is passed on in pieces of at most 65,536 bytes, so a 3 MB file is never in memory whole. Return the value in a record's field, or hand it to `ctx.files.read`.

```ts
const down = await send(`${base}/big`);
const length = Number(down.headers.get('content-length'));
if (down.body === null) throw new Error('the answer has no body');
const stored = await ctx.files.put(down.body, { name: 'big.bin', contentType: 'application/octet-stream', size: length });
```

### Read a file and upload it

`ctx.files.read(file)` gives a file's bytes in chunks. Pass it to `ctx.fetch` inside a function:

```ts
const plain = await send(`${base}/up`, {
  method: 'POST',
  headers: { 'content-type': 'application/octet-stream', 'content-length': String(length) },
  body: () => ctx.files.read(stored),
});
```

The body is a function because a vendor may answer 429 and ask for the whole file again. listen-fire opens the function again for each send, so the retry reads the file from its start. A stream read once cannot be sent again: at the first answer that needs a retry, `retryingFetch` fails the request with `HTTP 429 (the request body can be read only once, so it could not be sent again)`, using the status the vendor answered. A write's failure also ends `; the write was not applied` or `; the write may have been applied`.

A vendor that wants a form takes `multipartForm`. Each part names its exact length and gives a function that opens its bytes:

```ts
const form = multipartForm({
  fields: { title: 'big "file"' },
  files: [{ name: 'file', filename: 'big "one".bin', contentType: 'application/octet-stream', length, source: () => ctx.files.read(stored) }],
});
const formed = await send(`${base}/form`, { method: 'POST', headers: form.headers, body: form.body });
```

A part whose bytes end at another count than its `length` fails the send with `MultipartLengthError`.

A module that needs a file's bytes whole, to parse a short JSON file for instance, gathers them with `collect`, and names the most it will take. There is no default:

```ts
import { collect, FileTooLargeError } from '@listen-fire/module-kit/component/files';

const whole = await collect(source, { limit: 100 });
```

(From `packages/module-kit/__test__/component_files.unit.test.ts`.) Past the limit `collect` throws `FileTooLargeError` and stops reading `source`.

### Answer `resolveFileRef` with a stream

When a program needs the bytes of a file your module owns, such as an attachment, listen-fire asks `resolveFileRef`. Answer with the bytes you have. The kit stores them through `ctx.files.put` and answers listen-fire that the copy is stored, so you write nothing more:

```ts
async resolveFileRef({ ref }) {
  const asked = String(ref.source !== undefined && 'handle' in ref.source ? ref.source.handle : '');
  return { source: letters(VENDOR_BYTES, 70_000), contentType: 'text/plain', size: VENDOR_BYTES };
},
```

(From `apps/cli/src/__test__/kit_files_module/module.ts`, which also logs and refuses by `asked`.) `source` is a stream, a `Uint8Array` or an async iterable. listen-fire keeps the copy for the rest of the run, so the module is asked once a run. [The contract](contracts/module-files.md#a-module-answers-resolvefileref-with-a-stored-copy) says when listen-fire accepts the answer.

### What a module sees fail

- **A limit.** A refusal by listen-fire reaches the module as a `FilesRefusedError` carrying listen-fire's own text, for example `the file "big.bin" is over the limit of 104857600 bytes`. [The contract](contracts/module-files.md#the-limits) lists each limit.
- **A read that ends early.** When the file value carries a `size` and the stream ends at another count, the iterator throws `FileCutShortError`. A file value with no `size` is not checked.
- **A read or an upload listen-fire cut.** The module's stream ends, and the call then fails whatever the module answers. A write fails as one that may have been applied.
- **A request that outlives its call.** When a call returns, listen-fire ends each request that call started, and the body stops. A request sent while the module loads, before any call, is refused: `a request to <host> was made by work that belongs to no call of "<module>"`. `retryingFetch` does not send either again.
- **Too many open.** A call may hold 8 files open at once, reads and puts together; the ninth is refused at once. Stopping a `read` early (a `break`, a thrown error) gives its place back, so stop a read you no longer need.

A module served as a Node process gets the standard `fetch` and no file streams in this release: the first use of `ctx.files` fails with `files are served to a module built as a component in this release`, and a streamed body fails by name before anything is sent.

### Prove it

`listen-fire modules test` runs a module's programs through a real `listen-fire run`. A module that declares `"files"` can read and store files there as in any run. Each program starts from a copy of the store that holds the state `lf.kit.state` gives, and from an empty files folder, in a folder the command makes and removes. A program never sees a file or a state value an earlier program left.

A proof gets a file from the fake vendor: the fake serves it, the module reads it, and the program hands it on. This program, `apps/cli/src/__test__/files_keeper_module/kit-writes/keep_a_file.mvt`, makes the module download a file, upload it plain and upload it as a form; `fake.cjs` beside it answers the first upload with 429 so the retry is proved too:

```
far = connect `@lf/files-keeper` using kit_test

function keep_a_file(run: <manual-[:Invocations]->>) {
  write far-[:Notes]-> { Text: "roundtrip:" }
}

listen to manual-[:Invocations]-> fire keep_a_file
```

A proof that `fire`s a file shows that listen-fire accepted the `fire` and fetched and stored the file the module gave it, and does not run the fired run. Build the link from the address the module was given, as for every other request of the module. Under `modules test` that address is the proxy that breaks the vendor's answers, so listen-fire's own fetch of the link meets the same trouble and sends it again.

## Publish it

You publish a module to a container registry, such as GitHub's. Check first:

```
$ listen-fire modules publish ./weather --dry-run --to ghcr.io/acme/weather
@acme/weather 0.1.0, to ghcr.io/acme/weather
It runs inside listen-fire as a WebAssembly module. It needs adapter protocol 2.0.
It may send requests to: api.weather.example
Its file is <size> MB, checksum sha256:<first 12 hex characters>.
Nothing was published (--dry-run).
```

Then put a token that can write to the registry in `LF_REGISTRY_TOKEN_GHCR_IO`, and publish. `--to` is the address the module goes to, and publish always needs it:

```
$ listen-fire modules publish ./weather --to ghcr.io/acme/weather
…
published @acme/weather 0.1.0 to ghcr.io/acme/weather
checksum sha256:<checksum of the file>
To list this release, add the next line to "versions" in the module's entry in the modules list. It is the checksum of the release, which covers the module's file and its manifest.
"0.1.0": "sha256:<checksum of the release>"
next: listen-fire add ghcr.io/acme/weather@0.1.0
```

The two checksums differ. The first is the module's file. The second is the registry's whole entry for this version, which holds the file's checksum and the module's manifest. You need the second when you [get the module listed](#get-it-listed). With `--json` it is `digest`.

To publish a change, raise `version` in `package.json` first.

## Use it

Go to one of your projects, or make one with `listen-fire init trip` and go into `trip`. Add the module:

```
$ listen-fire add ghcr.io/acme/weather@0.1
@acme/weather 0.1.0, from ghcr.io/acme/weather
You gave its address, so it is not from the modules list.
It runs inside listen-fire as a WebAssembly module.
It may send requests to: api.weather.example
It may also send requests to an address you give at listen-fire connect --base-url.
Add it? [y/N]: y
added @acme/weather 0.1.0 in lf-modules/@acme/weather (lf.lock pins it)
next: listen-fire connect @acme/weather
```

Connect the module and add a credential. The weather service is made up, so the fake plays it here. Start the fake in a second terminal: `node fake.mjs` in the `weather` folder. Give the address it prints to `--base-url`. A module for a real service needs no `--base-url`. When `credential add` asks for the token, type `test-token`, the one the fake accepts.

```
listen-fire connect @acme/weather --yes --base-url http://127.0.0.1:<port>/v1
listen-fire credential add --module weather my_weather
```

A program reads the cities as it reads any system. Save this as `movements/forecast.mvt`:

```
weather = connect `@acme/weather` using my_weather

listen to manual-[:Invocations]-> fire forecast {
  return weather-[c:Cities WHERE c.Temperature > 15]->.Name
}
```

```
$ listen-fire run forecast
run <id> forecast:forecast completed — 0 write(s), 0 trace entries
  returned ["Lisbon","Lagos"]
```

## Get it listed

Anyone can add your module by its address, as you just did. Few people know an address. To let them type `listen-fire add @acme/weather`, you get the module into the modules list.

The list is a repository, [`listen-fire/modules`](https://github.com/listen-fire/modules). It holds no module. It holds one small file for each: where the module is published, the hosts it may send requests to, and every version you released with its checksum. `add` reads the file for the name you type, fetches the module from the address in it, and takes only a version the file lists, with the checksum the file records. Adding by name means typing `listen-fire add @acme/weather` rather than an address.

You list the module with a pull request that adds one file, `list/@acme/weather.json`:

```json
{
  "name": "@acme/weather",
  "address": "ghcr.io/acme/weather",
  "hosts": [
    "api.weather.example"
  ],
  "source": "https://github.com/acme/weather",
  "versions": {
    "0.1.0": "sha256:<checksum of the release>"
  }
}
```

- `name` is the module's name, and the file's path repeats it.
- `address` is where you published it.
- `hosts` is the same list as `lf.reaches` in your `package.json`, spelled the same way. `add` compares them letter for letter, so `API.weather.example` does not match `api.weather.example`. A module that declares `lf.reachesAnyHost` needs `"reachesAnyHost"` in its entry with the same sentence, letter for letter, or `add` refuses it.
- `source` is a link to your code, for the people who review it.
- `versions` holds the line that `modules publish` printed, one version on each line, the newest first.

Write the file exactly as above: two spaces of indent, and the fields in this order. If a file is laid out differently, the check prints the text it expected.

A check runs on every pull request, in the list's repository. It reads only `list/`, so a pull request that changes any other file fails. A pull request touches at most 10 entries, and an entry is at most 64 KiB.

For each file under `list/` that the pull request touches, the check:

- reads the file on its own: its path, its fields, and how it is written;
- compares it with the file on `main`, and with every earlier copy of it there;
- refuses a removed or changed version, a changed name, a deleted entry, and a version or a module that a maintainer removed earlier;
- refuses an `address` that is not a registry's domain name, such as one on the checking machine or an IP address;
- serves the pull request's list, and for each version you add, runs `listen-fire add @acme/weather@<version> --yes` in a new project. So the refusals a person would see are the ones that fail it: the module reaches a host the file does not list, or the registry's checksum is not the one you wrote.

The check does not fail a changed address, hosts or `source`. It prints each for a reviewer to read, and adds every listed version again from the new address or against the new hosts.

The check's summary starts with one of two sentences. A new module gets `A maintainer reads every line below.`, and a reviewer reads it. A later release that keeps the hosts, the address and the source gets `Only new versions, and listen-fire accepted each one.`

Then reviewers read your source and the file. They look at four things:

- Your source is public, and it is what `source` links to.
- Each host belongs to the system the module is for.
- The name does not pass itself off as someone else's.
- `listen-fire modules test` passes in your source repository.

When the pull request is merged, anyone can add the module by name:

```
$ listen-fire add @acme/weather
@acme/weather 0.1.0, from ghcr.io/acme/weather
@acme/weather is in the modules list, published at ghcr.io/acme/weather.
It runs inside listen-fire as a WebAssembly module.
It may send requests to: api.weather.example
It may also send requests to an address you give at listen-fire connect --base-url.
Add it? [y/N]: y
added @acme/weather 0.1.0 in lf-modules/@acme/weather (lf.lock pins it)
next: listen-fire connect @acme/weather
```

### Releasing a new version

Publish the new version, then open a pull request that adds one line at the top of `versions`, above the version before it: `"0.1.1": "sha256:…"`. Once it is merged, `listen-fire update` takes it in each project that added the module by name and whose version range admits it. Until then those projects do not see it.

If the new version sends requests to a host the file does not list, the pull request must add the host too. Reviewers read that change. Even then `update` refuses the version, as it does for any module, and says to run `listen-fire add @acme/weather@<version>`, which shows the new host and asks.

If you publish a different file under a version that is already listed, `add` and `update` refuse it, because its checksum no longer matches. Publish a new version instead.

### If the list is down

A project that has your module keeps working whatever happens to the list. `install`, `check` and `run` read `lf.lock` and `lf-modules/`, never the list. If the list cannot be reached, or your file is removed, only two things stop: `add` of the name, and `update` of the module. Each says why. Adding by address still works.

## A module that runs on Node

Your module needs a library that only runs on Node, such as a cloud provider's own client with its own way of signing in. It cannot be a WebAssembly component. It can still be listed: the list holds it as an npm package, `listen-fire add` installs it with the person's own npm, and listen-fire starts it as a program of its own. This release lists a Node module that fills a role (`ocr`, `models` or `wake`, for example). The person who adds it is warned that listen-fire does not limit what it does, so write the package so that the warning is true and short.

### What the package holds

Make the package, in this order.

1. **A `package.json` with an `lfNode` block, an `engines.node` range and no `lf` block.** The `lf` block is for a WebAssembly module. `lfNode` says the hosts the module reaches, and holds exactly one of two forms:

   ```json
   {
     "name": "@acme/doc-module",
     "version": "1.0.0",
     "engines": { "node": ">=24.20.0" },
     "repository": "github:acme/doc-module",
     "files": ["dist", "lf-external.yaml", "npm-shrinkwrap.json"],
     "dependencies": { "@google-cloud/documentai": "9.1.0" },
     "lfNode": { "reaches": ["documentai.googleapis.com", "storage.googleapis.com"] }
   }
   ```

   A module that cannot name its hosts writes `"lfNode": { "reachesAnyHost": true }` instead, and says why in the list entry. `add` refuses a package whose `lfNode` differs from the list entry's hosts (`NODE_MODULE_HOSTS_DIFFER`). `engines.node` is read as npm reads it (`>=24.20.0`, `^24.20.0`, `24.x`, `24`, `v24`, `>= 24`). `add` and every start check the person's `node` against the range's lowest version, and an upper limit is not enforced; a range with no lower bound (`<25`, `*`, an empty string) admits every Node.

2. **An install entry,** a file in the package named in the list as `node.start`, such as `lf-external.yaml`. It is the settings file of a module that is started by hand, and names the role it fills:

   ```yaml
   name: doc
   kind: core
   slot: ocr
   command: [node, node_modules/@acme/doc-module/dist/serve.js]
   settings:
     - { name: bucket, label: the Cloud Storage bucket for long files, optional: true }
   ```

   The command is `node` and a file inside the package. The `slot` must be the role the person writes (`ocr=@acme/doc-module`). `env` may set variables, but no name that begins `NODE_`, `LD_`, `DYLD_` or `npm_config_`, and none that listen-fire sets itself. A start refuses the package for any of these ([Starting it](contracts/module-lock.md#starting-it)).

3. **An `npm-shrinkwrap.json` in `files`.** It lists every package the module needs at run time, each with its version and sha512 `integrity`, made from the lock file your tests ran on. Every package comes from the npm registry: none from git, a web address or a folder. It holds no development package. `add` installs exactly this tree, so a person gets the packages you tested, and an advisory in one of them is fixed by a new version of your module. A published version without it is refused (`NODE_MODULE_SHRINKWRAP_MISSING`).

4. **No install script that the module needs.** npm runs with install scripts off, so a package whose script must run to work cannot be listed. The list shows each package in the tree that declares one, and the person is told before they agree.

5. **No `node_modules` folder inside the package.** The shrinkwrap is the list of what is installed.

If the module signs in with a key it holds, such as a service account's private key, take the key as a setting and sign with it in the module. Say so in the entry's `holdsKey` sentence: the warning prints it. listen-fire makes the token itself only for a WebAssembly module ([signing in with a key](contracts/signing-in-with-a-key.md)).

### What the list entry states

The entry is the file `list/ocr=@acme/doc-module.json` in the list, as for any module ([Get it listed](#get-it-listed)). In place of `address` and `versions` it holds a `node` block, and the hosts are the ones in `lfNode`:

```json
{
  "name": "@acme/doc-module",
  "role": "ocr",
  "hosts": ["documentai.googleapis.com", "storage.googleapis.com"],
  "holdsKey": "It takes a Google service account's private key as a setting and signs with it itself.",
  "node": {
    "package": "@acme/doc-module",
    "start": "lf-external.yaml",
    "versions": {
      "1.0.0": {
        "integrity": "sha512-...",
        "engines": ">=24.20.0",
        "packages": 63,
        "installedBytes": 41200000,
        "installScripts": ["protobufjs@7.6.1"],
        "source": "https://github.com/acme/doc-module",
        "revision": "3f2a91c"
      }
    }
  }
}
```

Each fact is what an install of that exact version gives, and `add` compares it with what it finds on the person's machine. Every field is in [the modules list contract](contracts/modules-list.md#an-entry). The person sees these facts, and what the entry's `source` and `revision` say, before they agree to install.

### Publish it

Publish the version from a GitHub Actions workflow with npm's provenance on (`npm_config_provenance: "true"` and `id-token: write`), and put the repository in `repository` in `package.json`. npm then records the repository and the commit the file was built from. Those are the entry's `source` and `revision`. A published version is never replaced: a fix is a new version, and the list takes it as one more line of `node.versions`.

`listen-fire modules test` does not start a Node module in this release. To try one, put its install entry in a project's `externals/<name>/` folder as an operator does by hand and run `listen-fire connect <name>`.

### What a person sees

They run `listen-fire add ocr=@acme/doc-module`. listen-fire prints the warning and asks ([the warning, line by line](contracts/module-lock.md#the-warning)). `listen-fire modules show ocr=@acme/doc-module` prints the same facts first, and `--packages` lists every package in the shrinkwrap.

## A module that fills a role

A module can fill one of the ten roles listen-fire has: `models`, `judge`, `store`, `files`, `limiter`, `browser`, `wake`, `ocr`, `secrets` or `movements`. Say which in `package.json`:

```json
{
  "name": "@acme/pg-limiter",
  "version": "0.1.0",
  "lf": {
    "name": "@acme/pg-limiter",
    "role": "limiter",
    "component": "dist/pg_limiter.wasm"
  }
}
```

The module is then written `limiter=@acme/pg-limiter` wherever a module's name is typed or stored: `listen-fire add limiter=@acme/pg-limiter`, a key in `lf.lock`, a folder under `lf-modules/`. `lf.name` stays `@acme/pg-limiter`: the role is `lf.role`'s, never part of the name. A module with no `lf.role` fills no role, and is written `@acme/weather`.

This release runs and publishes a module that fills the limiter, models, judge, ocr or files role. It can add and store a module that fills any other role, and refuses to run or publish it. The module kit builds a models, judge, ocr or files module from TypeScript. A limiter is written in Rust.

### A models or judge module in TypeScript

A role module is one WebAssembly file that answers the role's requests. listen-fire sends it requests as text, such as `models.call` or `judge.arbitrate`, and it answers with a result or a refusal. It is not an adapter: it has no `ctx`, and it reaches only the hosts its manifest lists. How requests are sent depends on the role:

- A judge is sent one judgment at a time, and a limiter one call at a time.
- A models module is sent calls side by side: calls from runs in flight at once overlap on its one loaded copy.

The models role has [three such modules](contracts/role-modules.md#a-models-module), and the judge role has one. `role-modules/judge-model` is the smallest. This builds a small judge of the same shape, from outside this repository.

**What you need.** The module kit's role support is in this repository's `packages/module-kit`, and a published `@listen-fire/module-kit` before 0.18 does not build a role module. So until 0.18 is published, clone this repository, run `pnpm install` in it, and depend on three of its packages by `file:` path. A `file:` path links the folder as it is, so the checkout's own installed packages are the ones your code loads.

Make a folder for your module next to the clone. Its `package.json` names the three packages, `tsx` to run the test, and, for a reader who type checks, `@types/node`:

```json
{
  "name": "@acme/judge",
  "version": "0.1.0",
  "lf": {
    "name": "@acme/judge",
    "role": "judge",
    "component": "judge.wasm",
    "capabilities": ["models"]
  },
  "dependencies": {
    "@listen-fire/engine-contracts": "file:../listen-fire/packages/engine-contracts",
    "@listen-fire/module-kit": "file:../listen-fire/packages/module-kit",
    "@listen-fire/module-runtime": "file:../listen-fire/packages/module-runtime"
  },
  "devDependencies": {
    "@types/node": "22.20.5",
    "componentize-qjs": "^0.6.1",
    "esbuild": "^0.27.4",
    "tsx": "4.21.0"
  }
}
```

Run `npm install`. Do not write `"type": "module"`: the files below are TypeScript that `tsx` runs as it finds it. `componentize-qjs` and `esbuild` are for the build step at the end.

Everything below imports from the kit's packages, never from a path in this repository:

| You import | From |
|---|---|
| `componentRole`, `componentModels`, the `install` globals | `@listen-fire/module-kit/component/role_entry`, `…/component/host_models`, `…/component/install` |
| `ModuleModels` (the type of the host's models) | `@listen-fire/module-kit/define` |
| `JUDGE_METHODS`, `WireSlotManifestShape` | `@listen-fire/engine-contracts/slots` |
| `SlotRefusal`, `SlotAnswer` | `@listen-fire/module-runtime/module_wire/slot_answer` |
| `serveSlot`, `SlotClient`, `commonSlotCases`, `judgeSlotCases` (the conformance cases) | `@listen-fire/module-runtime/module-wire` |

The `lf` block in that `package.json` names the role, the file the build writes, and what the module is lent. A models module lists the hosts it sends requests to instead, as `"reaches": ["api.example.com"]`. A judge, an adapter or a plugin may declare `models`, which lets it ask the project's models role for a model call ([a judge asks the models role](contracts/role-modules.md#a-judge-asks-the-models-role)); a component that fills any other role may not, and the models door answers nothing to the module that fills the models role.

**The answer function** in `judge_role.ts` takes the method name and its parameters and returns the result. It refuses with a `SlotRefusal` and a code, such as `bad_request`:

```ts
import type { ModuleModels } from '@listen-fire/module-kit/define';
import { JUDGE_METHODS, type WireSlotManifestShape } from '@listen-fire/engine-contracts/slots';
import { SlotRefusal, type SlotAnswer } from '@listen-fire/module-runtime/module_wire/slot_answer';

export const MANIFEST: WireSlotManifestShape = { protocolVersion: 2, name: '@acme/judge', kind: 'core', slot: 'judge', methods: [...JUDGE_METHODS] };

export function judgeAnswer(models: ModuleModels): SlotAnswer {
  return async (method, params) => {
    if (method !== 'judge.arbitrate') throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
    if (!Array.isArray(params.candidates)) throw new SlotRefusal('bad_request', 'candidates: expected a list');
    const reply = await models.chat({
      label: 'acme.judge',
      model: 'claude-sonnet-5',
      system: 'Answer with the number of the candidate that is the same record as the asserted one, counting from 0, or the word none.',
      userMessage: JSON.stringify({ asserted: params.asserted, candidates: params.candidates }),
    });
    const index = Number.parseInt(reply.trim(), 10);
    return { index: Number.isInteger(index) && index < params.candidates.length ? index : null, cost: [] };
  };
}
```

`MANIFEST` carries the module's name, `kind: "core"`, its `slot` and the methods it answers ([the judge slot](contracts/judge-slot.md), [the models slot](contracts/models-slot.md)). The answer's `cost` is empty because listen-fire charges each model call to the run itself. A models module also lists its settings, such as `api_key`, and the limits it wants kept around each call (`role-modules/models-anthropic/models.ts`).

A module that reaches a vendor, such as a models module, takes the answer's fourth argument, `ctx`, as an adapter's handler does. It sends every request through `ctx.fetch`, and sends it to `ctx.config.baseUrlOverride` when the host sets one (a stand in for the vendor). One copy of the module answers many calls at once, and `ctx.fetch` is what names, on each request, the call it belongs to. A Node host refuses a request sent through the global `fetch`, and a read of the base URL by import, and fails the call with `built_against_older_kit` and the words to rebuild the module against this module-kit: a module built with an earlier kit does one of these, so rebuild it (`role-modules/models-anthropic/component.ts`).

**The entry** is a `component.ts` that installs the kit's globals first, then hands the kit your manifest and your answer function. The export is named for the role:

```ts
import '@listen-fire/module-kit/component/install';

import { componentModels } from '@listen-fire/module-kit/component/host_models';
import { componentRole } from '@listen-fire/module-kit/component/role_entry';

import { MANIFEST, judgeAnswer } from './judge_role';

export const judge = componentRole({ manifest: MANIFEST, answer: judgeAnswer(componentModels) });
```

**Test it against the contract cases.** The slot's conformance cases run against your answer function with no WebAssembly in between, and against a fake of the models role. Write `judge.test.ts`, and run it with `node --import tsx --test judge.test.ts`:

```ts
import { it } from 'node:test';
import { JUDGE_METHODS } from '@listen-fire/engine-contracts/slots';
import { SlotClient, commonSlotCases, judgeSlotCases, serveSlot } from '@listen-fire/module-runtime/module-wire';
import { MANIFEST, judgeAnswer } from './judge_role';

const fakeModels = { chat: async () => '1', chatStructured: async () => { throw new Error('this judge asks for text only'); } };

it('answers the judge slot cases', async () => {
  const served = await serveSlot({ manifest: MANIFEST, answer: judgeAnswer(fakeModels) });
  try {
    for (const conformance of [...commonSlotCases('judge', JUDGE_METHODS), ...judgeSlotCases]) {
      await conformance.run(new SlotClient(served.address, {}));
    }
  } finally {
    await served.close();
  }
});
```

For a models module use `modelsSlotCases`, and point the module at a fake vendor on this machine. Then run the built file the way listen-fire runs it: `listen-fire --contract-judge-slot` (or `--contract-models-slot`) over a project that added your module serves it to the same cases.

**Build and add it.** In the module's folder, `npx lf-build-component` writes the file named in `lf.component` (this repository's own role modules declare `"build:component": "lf-build-component"`). The build refuses a role it does not know and a capability the role may not have. Publish it with `listen-fire modules publish`, then a project runs `listen-fire add judge=@acme/yours`, `listen-fire connect judge=@acme/yours` if the module has settings, and `core: { judge: "@acme/yours" }`.

### A limiter in Rust

`role-modules/limiter-postgres` is the example. It is its own Cargo workspace, and its `package.json` carries the `lf` block above, with `"capabilities": ["connect"]` when it opens connections.

1. **Build against the world.** `packages/module-kit/wit/module.wit` has the world `limiter-component`: it imports `host`, `net` and the monotonic clock `wasi:clocks/monotonic-clock@0.3.0` (to bound the time your service takes) and exports `limiter`. With wit-bindgen, `wit_bindgen::generate!({ world: "limiter-component", path: "../../packages/module-kit/wit" })` gives you the trait to implement, whose one function is `handle(envelope: String) -> String`.
2. **Answer the envelope.** Each request is a JSON text with its `method`. Answer `manifest` (its name, `"kind": "core"`, `"slot": "limiter"`, the methods and the settings it declares), `limiter.open`, `limiter.acquire`, `limiter.release` and `limiter.throttle`, as [the limiter slot](contracts/limiter-slot.md) says. A request's `protocolVersion` is the text `"2"`; the manifest's is the number `2`. `module-kit`'s Rust crate has the sizing of a token bucket (`core::bucket_of`), so you size a rate as listen-fire does.
3. **Reach your service through the lent connection.** A module that declares `connect` is given `lf:module/net`: `connect(host, port)` answers a connection you `write` to, `read` from and upgrade with `start-tls`. It reaches only the address a setting you marked with `"address": { "defaultPort": … }` gives. [The lent connection](contracts/lent-connection.md) has every limit and refusal.
4. **Build with a `build.mjs`.** It runs `cargo build --locked --release --target wasm32-wasip2 --manifest-path <your Cargo.toml> --target-dir <a target folder>` and copies the `.wasm` file to the path `lf.component` names, as `role-modules/limiter-postgres/build.mjs` does.
5. **Check it.** `listen-fire --contract-limiter-slot` over a project that added and connected your module runs the contract's cases ([the limiter slot](contracts/limiter-slot.md#the-contract-suite)). A module that is sent a second call while one is in flight can answer it at once with a `module_error` that may be tried again: listen-fire sends one call at a time to a loaded limiter ([A module that fills a role](contracts/role-modules.md#how-it-is-loaded-and-kept)).
6. **Publish it** with `listen-fire modules publish`, which loads the module's manifest and prints what it is and what it may reach. [A module that fills a role](contracts/role-modules.md) lists the three checks that run first. [The module lock contract](contracts/module-lock.md#the-module-manifest) says how it is stored.

### Run the kit on a module that fills a role

A module is listed publicly only when `listen-fire modules test` of its folder ends with `no failures.`, and that holds for a module that fills a role too. For `role-modules/models-anthropic` it is:

```
listen-fire modules test role-modules/models-anthropic
```

No program runs the module. The kit starts your fake vendor, makes a project of its own that connects the module with the settings of `lf.kit`, and calls the role's methods one at a time through the same bridge listen-fire uses for `--contract-models-slot`. It judges each answer, breaks the fake's answers one way at a time, and calls again. [The adapter protocol](contracts/adapter-protocol.md#a-module-that-fills-a-role) lists every case and refusal.

What it judges, by the names its report prints:

| Role | Judgments |
|---|---|
| Every role | `manifest`, `a method it does not have`, `an older protocol`, and `a bad request` (a limiter's bad requests are its own case, `the 35 refused requests`) |
| `models` | `one call, one answer`, `the output ceiling`, `a schema asks for data`, then the passes `slow down`, `server error on reads`, `lost answer on reads`, `fails every time on reads`, `not signed in` |
| `ocr` | `a scanned PDF is read`, `an image is read as one page`, `bytes of a type the module does not read`, then the same passes as `models` |
| `files` | `a round trip of bytes`, `a round trip at the cap`, `a file never stored`, `a delete`, then the passes `lost answer on writes` and `a put that never reaches the store` as well |
| `judge` | `a question is answered`, `it asks through the host`, `the models role fails every time` |
| `limiter` | the 17 cases of the limiter contract, `the 35 refused requests`, `the bucket sizes`, `two callers at once`, `the database goes away`, `the database never answers` |

**The block.** A role module declares what the run needs in `lf.kit`, as an adapter does. Copy the block of the module closest to yours: `role-modules/models-anthropic` for a vendor over HTTP, `role-modules/files-s3` for a file store, `role-modules/judge-model` for a judge, `role-modules/limiter-postgres` for a limiter. A module that fills a role takes no credential, so its key goes in `settings`, as a test value the fake accepts. The kit gives the module `base_url_override` itself; a block that sets it is refused.

**What your fake must do.** It is a small server in your folder that prints `listening <url>` and the same path each time it starts.

- models: answer every request, keep `max_tokens` as the output ceiling, answer a request that names a tool with that tool's input, and report tokens above 0.
- ocr: answer a request to read a file with text, for any file.
- files: keep each object under its path, give it back on a read, and answer a read of an object it does not hold as the vendor does, for example with 404.
- A judge and a limiter have no fake. When a judge asks the models role, the kit answers with the next answer listed in `lf.kit.models`, then the last again. A limiter is given a database by whoever runs the kit.

**How the run ends.** Exit 0 and `no failures.`: it passed. Exit 1: a judgment failed. Exit 2: no verdict, for two reasons. A limiter run without a database ends `the kit's own error, not a verdict on the module: 22 judgments need a database, and none was given`; run it again with `--setting <the setting your manifest marks address>=postgres://user:password@host:port/database?sslmode=disable`, which `kit-report.json` names in `coverage.databaseSetting`. A run with an `LF_ROLE_` variable set in the environment (the file cap, a deadline, a number of calls) stops before judging, since it changes what the bridge does. [What the kit hides](contracts/adapter-protocol.md#testing-a-module-listen-fire-modules-test) from its output before you paste it into a pull request is described there.

[The adapter protocol](contracts/adapter-protocol.md) has everything else a module can do, such as writing records and listening for changes. [The module lock contract](contracts/module-lock.md) has what publish writes to the registry, and [the modules list contract](contracts/modules-list.md) has the file you add to the list.
