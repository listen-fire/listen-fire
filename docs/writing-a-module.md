# Writing a module

You write programs with listen-fire, and a system you use has no module yet: say, the weather service your team checks each morning. You can write the module yourself, in TypeScript. This page writes one for a made up weather service. You build it, test it, publish it, and then run a program that reads through it.

## The files

This module is a folder with three files, [`test-modules/weather`](../test-modules/weather).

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
  },
  "dependencies": {
    "@listen-fire/engine-contracts": "^0.16.5",
    "@listen-fire/module-kit": "^0.15.0"
  },
  "devDependencies": {
    "componentize-qjs": "^0.6.1",
    "esbuild": "^0.27.4"
  }
}
```

- `lf.name` is the name a program connects the module by. Name it under your own scope: names under `@lf/` are kept for the modules listen-fire publishes.
- `lf.component` is the file you build.
- `lf.reaches` lists the hosts the module may send requests to. listen-fire refuses any other.
- `lf.kit` tells the test how to start your fake, and what to type when it asks for the token.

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

- `listEntryPoints` says where a program can start reading: `weather-[:Cities]->`.
- `describe` gives each kind of record its fields. A city has a name and a temperature.
- `getRelated` fetches the cities, every page of them, with the token the person added.
- `retryingFetch` sends a request again when the service asks the module to slow down or fails for a moment.
- `CredentialRefusedError` tells listen-fire the service refused the token.
- `baseUrlOverride` is the address someone gave with `--base-url`. The test uses it to send the module to your fake.
- `adapterType` must match the module's name. Use the last part of the name: `@acme/weather` is `weather`.
- `credentials` lists what a person types when they add a credential for the module.

`fake.mjs` is the fake: a small server on your machine that answers as the weather service does. It holds three cities and answers two a page, so the test sees the module read a second page. When it is ready, it prints its address:

```js
server.listen(0, '127.0.0.1', () => console.log(`listening http://127.0.0.1:${server.address().port}/v1`));
```

[`fake.mjs`](../test-modules/weather/fake.mjs) has the rest.

## Build it

Install the dependencies, then build the module in its folder:

```
$ npx lf-build-component
dist/weather.wasm: <size> bytes
```

`lf-build-component` comes with the module kit. It makes the WebAssembly file that listen-fire runs inside itself.

## Test it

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

The test starts your fake and runs the built file against it. Then it breaks the fake's answers one way at a time: it slows them, fails them, loses them, and refuses the token. Your module passes when it waits when asked to, tries again after a failure, and gives up with an error when it must. When something fails, the report says what.

A module that writes records also gives the test a short program for each kind of record it makes. [The adapter protocol](contracts/adapter-protocol.md#testing-a-module-listen-fire-modules-test) says how, and what else you can declare in `lf.kit`.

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

Then put a token that can write to the registry in `LF_REGISTRY_TOKEN_GHCR_IO`, and publish:

```
$ listen-fire modules publish ./weather --to ghcr.io/acme/weather
…
published @acme/weather 0.1.0 to ghcr.io/acme/weather
checksum sha256:<checksum>
next: listen-fire add ghcr.io/acme/weather@0.1.0
```

To publish a change, raise `version` in `package.json` first.

## Use it

In a project, add the module:

```
$ listen-fire add ghcr.io/acme/weather@0.1
@acme/weather 0.1.0, from ghcr.io/acme/weather
It runs inside listen-fire as a WebAssembly module.
It may send requests to: api.weather.example
It may also send requests to any address you give it when you connect it.
Add it? [y/N]: y
added @acme/weather 0.1.0 in lf-modules/@acme/weather (lf.lock pins it)
next: listen-fire connect @acme/weather
```

Connect it and add a credential. Here `--base-url` points the module at your fake, started with `node fake.mjs`. `credential add` asks for the token: give the fake's, `test-token`.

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

[The adapter protocol](contracts/adapter-protocol.md) has everything else a module can do, such as writing records and listening for changes. [The module lock contract](contracts/module-lock.md) has what publish writes to the registry.
