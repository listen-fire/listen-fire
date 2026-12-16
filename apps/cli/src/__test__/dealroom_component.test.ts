// `@lf/dealroom` run as the WebAssembly component it ships (modules/dealroom,
// dist/dealroom.wasm), through the built listen-fire, against the shared fake
// Dealroom (packages/fake-channels): a walk of every collection, the links off
// a company and an investor, and a poll that brings a funding round, each read
// back with `listen-fire runs show`. Dealroom writes nothing and offers no
// plugin functions, so there is neither to prove.

import './no_module_process';
import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';

import { lf as lfSync } from './example';
import { ok, within } from './step_helpers';
import { lf } from './interactive';

const WASM_PATH = resolve(__dirname, '../../../../modules/dealroom/dist/dealroom.wasm');
const KEY = 'dealroom_component_key';


const PROGRAMS: Record<string, string> = {
  // Each collection read: a company filter Dealroom applies, and the other three whole.
  walk: `deals = connect \`@lf/dealroom\` using my_dealroom

function walk(run: <manual-[:Invocations]->>) {
  return {
    late: deals-[c:Companies WHERE c.\`Growth Stage\` == "late stage"]->.Name,
    investors: deals-[:Investors]->.Name,
    people: deals-[:People]->.Name,
    rounds: deals-[r:\`Funding Rounds\` WHERE r.Round == "series b"]->.Round,
  }
}

listen to manual-[:Invocations]-> fire walk
`,
  // The links off a company and off an investor, each followed.
  company_links: `deals = connect \`@lf/dealroom\` using my_dealroom

function company_links(run: <manual-[:Invocations]->>) {
  company = only(deals-[c:Companies WHERE c.Name == "Nimbusly"]->)
  if (company == null) { fail("no company Nimbusly") }
  return {
    rounds: company-[:\`Funding Rounds\`]->.Round,
    investors: company-[:Investors]->.Name,
    team: company-[:Team]->.Name,
    similar: company-[:\`Similar Companies\`]->.Name,
  }
}

listen to manual-[:Invocations]-> fire company_links
`,
  investor_links: `deals = connect \`@lf/dealroom\` using my_dealroom

function investor_links(run: <manual-[:Invocations]->>) {
  investor = only(deals-[i:Investors WHERE i.Name == "Northbridge Ventures"]->)
  if (investor == null) { fail("no investor") }
  return {
    investments: investor-[:Investments]->.Name,
    rounds: investor-[:\`Funding Rounds\`]->.Round,
    co: investor-[:\`Co-Investors\`]->.Name,
    funds: investor-[:Funds]->.Name,
    team: investor-[:Team]->.Name,
  }
}

listen to manual-[:Invocations]-> fire investor_links
`,
  // A polled round, and the company it is about.
  arrivals: `deals = connect \`@lf/dealroom\` using my_dealroom

function arrivals(r: <deals-[:\`Funding Rounds\`]->>) {
  company = r-[:Company]->
  return "\${r.Round} for \${company?.Name}"
}

listen to deals-[r:\`Funding Rounds\`]-> fire arrivals
`,
};

// Far ahead on purpose: a poll's mark is set at arm time from the clock, and a
// round only arrives if it was created after the mark.
const LATER = '2999-01-01 00:00:00';

function round(id: string, options: { companyId: string; label: string }) {
  return {
    entity_type: 'round',
    id,
    data: {
      id,
      companyId: options.companyId,
      date: '2999-01-01',
      year: 2999,
      month: 1,
      amount: 20,
      amount_source: 20_000_000,
      currency: 'USD',
      round: options.label.toLowerCase(),
      standardised_round_label: options.label,
      valuation: 90,
      is_verified: true,
      is_undisclosed: false,
      news_source: null,
      unknown_investors: [],
      amount_eur_million: 18.4,
      amount_usd_million: 20,
      last_updated: `${LATER.replace(' ', 'T')}+00:00`,
      last_updated_utc: LATER,
      created_utc: LATER,
    },
  };
}

async function fakeChannels(): Promise<{ url: string; seed(...entities: ReturnType<typeof round>[]): Promise<void>; stop(): Promise<void> }> {
  const cwd = mkdtempSync(join(tmpdir(), 'lf-dealroom-component-fake-'));
  const child: ChildProcess = spawn(process.execPath, [require.resolve('@listen-fire/fake-channels/bin/fake-channels.cjs')], {
    cwd,
    env: { ...process.env, FAKE_CHANNELS_PORT: '0' },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const exited = new Promise<void>((done) => child.once('exit', () => done()));
  const url = await new Promise<string>((found, failed) => {
    createInterface({ input: child.stdout! }).on('line', (line) => {
      const port = /running on http:\/\/127\.0\.0\.1:(\d+)/.exec(line)?.[1];
      if (port !== undefined) found(`http://127.0.0.1:${port}`);
    });
    void exited.then(() => failed(new Error('fake-channels exited before listening')));
  });
  return {
    url,
    seed: async (...entities) => {
      const seeded = await fetch(`${url}/admin/dealroom/seed`, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ entities }),
      });
      assert.equal(seeded.status, 200, await seeded.text());
    },
    stop: async () => (child.kill('SIGTERM'), exited),
  };
}

/** listen-fire run without blocking this process, which serves the fake Dealroom: a step that never ends fails by name. */
async function run(dir: string, ...args: string[]): Promise<{ code: number; out: string }> {
  const running = lf(dir, args);
  try {
    return await within(args.join(' '), running.done);
  } catch (e) {
    running.stop();
    throw e;
  }
}

interface Shown {
  run?: { status?: string; returned?: { value?: unknown } };
}

/** The run a movement's latest run is, as `listen-fire runs show --json` gives it. */
async function shown(dir: string, movement: string): Promise<{ record: Shown; out: string }> {
  const runs = await ok('runs', lf(dir, ['runs']));
  const id = runs.trim().split('\n').find((line) => line.includes(`${movement}:${movement}`))?.split(' ')[0];
  assert.ok(id !== undefined, `no run of ${movement}:\n${runs}`);
  const out = await ok('runs show', lf(dir, ['runs', 'show', id, '--json']));
  return { record: JSON.parse(out) as Shown, out };
}

/** A manual movement run once and read back: its value. */
async function returned(dir: string, movement: string): Promise<unknown> {
  const done = await run(dir, 'run', movement);
  assert.equal(done.code, 0, done.out);
  const shownRun = await shown(dir, movement);
  assert.equal(shownRun.record.run?.status, 'completed', shownRun.out);
  return shownRun.record.run?.returned?.value;
}

const sorted = (value: unknown): unknown => (Array.isArray(value) ? [...value].sort() : value);

test('Dealroom as its WebAssembly component: every collection, the links off a company and an investor, and a polled round', { timeout: 8 * 60_000 }, async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/dealroom build:component`);
  const fake = await fakeChannels();
  try {
    const dir = join(mkdtempSync(join(tmpdir(), 'lf-dealroom-component-')), 'dealroom');
    assert.equal(lfSync(join(dir, '..'), 'init', 'dealroom').code, 0);
    await ok('connect', lf(dir, ['connect', '@lf/dealroom', '--yes']));
    assert.match(readFileSync(join(dir, 'externals/dealroom/lf-external.yaml'), 'utf8'), /^component: "@lf\/dealroom"$/m, 'connect installs Dealroom as its component');
    await ok('credential add', lf(dir, ['credential', 'add', '--module', '@lf/dealroom', 'my_dealroom'], { answers: [KEY, `${fake.url}/dealroom`] }));
    for (const [name, text] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), text);
    const checked = await run(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    const walked = await returned(dir, 'walk');
    const companyLinks = await returned(dir, 'company_links');
    const investorLinks = await returned(dir, 'investor_links');
    // Companies are filtered by Dealroom (two are late stage); the rest is read whole, over the fake's pages.
    const value = walked as { late: string[]; investors: string[]; people: string[]; rounds: string[] };
    assert.deepEqual(sorted(value.late), ['Codeforge', 'Vaultwise']);
    assert.equal(value.investors.length, 6);
    assert.equal(value.people.length, 12);
    assert.deepEqual(value.rounds, ['series b', 'series b']);
    assert.deepEqual(
      Object.fromEntries(Object.entries(companyLinks as Record<string, string[]>).map(([key, names]) => [key, sorted(names)])),
      { rounds: ['seed', 'series a'], investors: ['Marcus Boone', 'Northbridge Ventures', 'Solstice Capital'], team: ['Priya Anand', 'Tom Ridley'], similar: ['Ledgerly', 'Vaultwise'] },
    );
    assert.deepEqual(
      Object.fromEntries(Object.entries(investorLinks as Record<string, string[]>).map(([key, names]) => [key, sorted(names)])),
      {
        investments: ['Carewave', 'Codeforge', 'Nimbusly', 'Vaultwise'],
        rounds: ['series a', 'series a', 'series a', 'series b', 'series b'],
        co: ['Atlas Industrial Holdings', 'Ferrovia Partners', 'Marcus Boone', 'Solstice Capital'],
        funds: ['Northbridge Fund II', 'Northbridge Fund III'],
        team: ['Tom Ridley'],
      },
    );

    const armed = await run(dir, 'run', '--poll', 'arrivals');
    assert.equal(armed.code, 0, armed.out);
    assert.match(armed.out, /dealroom: arrivals:arrivals armed; it fires on changes from now/);
    await fake.seed(round('9001', { companyId: '1', label: 'Series B' }));
    const fired = await run(dir, 'run', '--poll', 'arrivals');
    assert.equal(fired.code, 0, fired.out);
    const runs = await ok('runs', lf(dir, ['runs']));
    assert.equal(runs.split('\n').filter((line) => line.includes('arrivals:arrivals')).length, 1, `one arrival, one run:\n${runs}`);
    const arrival = await shown(dir, 'arrivals');
    assert.equal(arrival.record.run?.status, 'completed', arrival.out);
    assert.equal(arrival.record.run?.returned?.value, 'series b for Nimbusly', arrival.out);
  } finally {
    await fake.stop();
  }
});
