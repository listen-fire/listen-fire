// Attio declares two credentials, an OAuth sign-in (`attio`) and a static
// access token (`attio_token`): a connection uses one. `listen-fire credential add`
// does not pick for the person, and the token goes into the secrets file with
// the module and credential it belongs to.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { parse } from 'yaml';
import { lf as lfSync } from './example';
import { lf, ok } from './interactive';

test('listen-fire credential add for Attio names both credentials, and attio_token prompts its fields and writes the entry', async () => {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-attio-token-')), 'attio-token');
  assert.equal(lfSync(join(dir, '..'), 'init', 'attio-token').code, 0);

  // Two declarations, so no sign-in offer follows: the next step is named.
  const connected = await ok(lf(dir, ['connect', '@lf/attio', '--yes']));
  assert.match(connected, /next, a user credential: listen-fire credential add --module attio <name>/);
  assert.doesNotMatch(connected, /Sign in now\?/);

  const refused = await lf(dir, ['credential', 'add', '--module', '@lf/attio', 'henry_attio']).done;
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /module "attio" declares several credentials \(attio, attio_token\); name one with --credential/);

  const adding = lf(dir, ['credential', 'add', '--module', '@lf/attio', 'henry_attio', '--credential', 'attio_token']);
  await adding.line(/Access token/i);
  adding.answer('attio-secret-token');
  await adding.line(/Base URL/i);
  adding.answer('');
  assert.match(await ok(adding), /added henry_attio \(attio, credential attio_token\)/);

  const secrets: unknown = parse(readFileSync(join(dir, '.lf/secrets.yaml'), 'utf8'));
  assert.ok(secrets !== null && typeof secrets === 'object');
  const entry = (secrets as Record<string, Record<string, unknown>>).henry_attio;
  const { lf_state_id: stateId, ...rest } = entry;
  assert.match(String(stateId), /^[0-9a-f-]{36}$/);
  assert.deepEqual(rest, { module: 'attio', credential: 'attio_token', accessToken: 'attio-secret-token' });
});

test('listen-fire connect @lf/attio for tokens asks for no OAuth app; the OAuth credential is then refused naming the remedy', async () => {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-attio-token-only-')), 'attio-token-only');
  assert.equal(lfSync(join(dir, '..'), 'init', 'attio-token-only').code, 0);
  const connected = await ok(lf(dir, ['connect', '@lf/attio', '--yes']));
  assert.doesNotMatch(connected, /client id/);
  assert.match(connected, /attio: no OAuth app, so its OAuth sign-in \(attio\) is off/);

  const refused = await lf(dir, ['credential', 'add', '--module', '@lf/attio', 'henry_attio', '--credential', 'attio'], { answers: [] }).done;
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /module "attio" has no OAuth app set up, so its "attio" credential cannot sign in: listen-fire connect attio and answer yes to the OAuth app/);

  const adding = lf(dir, ['credential', 'add', '--module', '@lf/attio', 'henry_attio', '--credential', 'attio_token'], { answers: ['attio-secret-token', ''] });
  assert.match(await ok(adding), /added henry_attio \(attio, credential attio_token\)/);
});
