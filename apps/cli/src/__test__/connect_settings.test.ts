// `listen-fire connect` asks about what a module has no default for, and about nothing else: a setting the
// module declares optional is left at its default, given with `--setting` at connect time or changed
// afterwards by connecting again with the same flag, without typing a key or a secret again. The real binary,
// the modules this repository bundles, fakes on loopback.

import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';
import { parse } from 'yaml';

import { lf as lfSync, project, served } from './example';
import { lf, ok } from './interactive';
import { geminiOcrModule, withRoleModules, type RoleModuleProject } from './role_module';
import { HEADER, deliver, eventCallback, seedSlack, slackWorld } from './slack_world';

const REPO = resolve(__dirname, '../../../..');
process.env.LF_MODULES_DIR ??= join(REPO, 'modules');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');

function freshProject(): string {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-connect-settings-')), 'project');
  assert.equal(lfSync(join(dir, '..'), 'init', 'project').code, 0);
  return dir;
}

function secrets(dir: string): Record<string, Record<string, unknown>> {
  const file = join(dir, '.lf/secrets.yaml');
  if (!existsSync(file)) return {};
  const parsed: unknown = parse(readFileSync(file, 'utf8')) ?? {};
  assert.ok(typeof parsed === 'object' && parsed !== null);
  return parsed as Record<string, Record<string, unknown>>;
}

const AT_DEFAULT = /^resend: \d+ settings? (?:is|are) at the default \(not asked about\); listen-fire modules show resend lists them; to change one: listen-fire connect resend --yes --setting <name>=<value> \(--setting <name>= puts it back to the default\)$/m;

test('connect asks nothing about the settings that have a default, with no flag and no answer', async () => {
  const dir = freshProject();
  // `answers: []` ends the input, so a question asked here fails by its name instead of waiting.
  const out = await ok(lf(dir, ['connect', '@lf/resend', '--webhook-secret', 'whsec_c2VjcmV0'], { answers: [] }));
  assert.match(out, /^connected resend: its install is "resend"/m);
  assert.doesNotMatch(out, /\(setting "/, 'no setting was asked about');
  assert.match(out, AT_DEFAULT);
  const kept = secrets(dir).resend ?? {};
  assert.equal(kept.webhook_secret, 'whsec_c2VjcmV0');
  assert.deepEqual(Object.keys(kept).sort(), ['module', 'webhook_secret'], 'an unanswered setting is not set, so the module\'s own default applies, whatever it is in a later release');
});

test('--setting at connect gives one, and the line after counts only the ones left', async () => {
  const dir = freshProject();
  const out = await ok(lf(dir, ['connect', '@lf/resend', '--webhook-secret', 'whsec_c2VjcmV0', '--setting', 'max_attachments_per_email=100'], { answers: [] }));
  assert.equal(secrets(dir).resend?.max_attachments_per_email, '100');
  assert.doesNotMatch(out, /\(setting "/);
  assert.match(out, AT_DEFAULT);
});

test('a setting without a default is still asked, and a refusal names the flag that answers it', async () => {
  const dir = freshProject();
  const ended = await lf(dir, ['connect', '@lf/gmail'], { answers: [] }).done;
  assert.equal(ended.code, 1, ended.out);
  assert.match(ended.out, /the input ended before "your app's client id" was answered; pass --client-id/);
});

// ── changing one afterwards ─────────────────────────────────────────────────────────────────────────

const LOOKUPS = `${HEADER}
function heard(m: <chat-[:Message]->>) {
  return "heard \${m.Message}"
}

listen to chat-[ch:Channels WHERE ch.Name IN ["deals"]]->-[:Messages]-> fire heard
`;

/** How long a delivery that needs a channel's name waits while Slack does not answer it: the lookup's time limit. */
async function lookupWait(dir: string): Promise<number> {
  const serving = await served(dir);
  try {
    const started = Date.now();
    const delivered = await deliver(serving, eventCallback({ type: 'message', channel: 'C0DEALS', user: 'U001', text: 'Acme', ts: (Date.now() / 1000).toFixed(6) }), 'application/json');
    assert.ok(delivered.status >= 200 && delivered.status < 300, delivered.body);
    return Date.now() - started;
  } finally {
    await serving.stop();
  }
}

test('a setting is changed after connecting by connecting again with --setting: no secret typed again, the next run uses it, and = puts it back', async () => {
  const world = await slackWorld(LOOKUPS);
  try {
    await seedSlack(world.channels, [{ entity_type: 'channel', id: 'C0DEALS', data: { id: 'C0DEALS', name: 'deals', is_private: false, is_member: true } }]);
    await fetch(`${world.channels.url}/slack/control/stall`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ methods: ['conversations.info'] }) });
    const signing = secrets(world.dir).slack?.webhook_secret;
    assert.equal(typeof signing, 'string');

    assert.ok((await lookupWait(world.dir)) >= 1800, 'left at its default, a lookup waits the 2 seconds the module chose');

    // The input is ended and `--yes` is given: nothing is typed, and the stored secret is the one the connection keeps.
    const changed = await ok(lf(world.dir, ['connect', '@lf/slack', '--yes', '--setting', 'lookup_timeout_ms=300'], { answers: [] }));
    assert.match(changed, /^connected slack:/m);
    assert.equal(secrets(world.dir).slack?.lookup_timeout_ms, '300');
    assert.equal(secrets(world.dir).slack?.webhook_secret, signing, 'the webhook secret was not asked for again or changed');
    assert.ok(secrets(world.dir).team_slack !== undefined, 'the user credential was not touched');
    const took = await lookupWait(world.dir);
    assert.ok(took >= 250 && took < 1500, `the next run waited ${took} ms: it used the changed setting`);

    // Putting it back is the same flag with nothing after the equals sign.
    const back = await ok(lf(world.dir, ['connect', '@lf/slack', '--yes', '--setting', 'lookup_timeout_ms='], { answers: [] }));
    assert.match(back, /^connected slack:/m);
    assert.ok(!('lookup_timeout_ms' in (secrets(world.dir).slack ?? {})), `the setting is not set again: ${JSON.stringify(secrets(world.dir).slack)}`);
    assert.equal(secrets(world.dir).slack?.webhook_secret, signing);
    assert.ok((await lookupWait(world.dir)) >= 1800, 'back at its default');
  } finally {
    await world.close();
  }
});

test('connecting again with an unknown setting name refuses it by name and changes nothing', async () => {
  const dir = freshProject();
  await ok(lf(dir, ['connect', '@lf/slack', '--yes', '--webhook-secret', 'whsec_mine', '--setting', 'lookup_timeout_ms=300'], { answers: [] }));
  const before = readFileSync(join(dir, '.lf/secrets.yaml'), 'utf8');
  const refused = await lf(dir, ['connect', '@lf/slack', '--yes', '--setting', 'lookup_timeout=100'], { answers: [] }).done;
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /--setting lookup_timeout: slack has no such setting \(it has: [^)]*lookup_timeout_ms/);
  assert.equal(readFileSync(join(dir, '.lf/secrets.yaml'), 'utf8'), before);
});

// ── a module that fills a role ──────────────────────────────────────────────────────────────────────

const opened: RoleModuleProject[] = [];
after(async () => {
  await Promise.all(opened.map((o) => o.close()));
});

async function geminiProject(): Promise<RoleModuleProject> {
  const made = await withRoleModules(project(), [geminiOcrModule({ baseUrl: 'http://127.0.0.1:9' })]);
  opened.push(made);
  return made;
}

test('a role module is not asked about its settings with a default either; one is changed afterwards, refused when invalid, and put back by =', async () => {
  const at = await geminiProject();
  const entry = () => Object.values(secrets(at.dir)).find((e) => e.api_key !== undefined) ?? {};
  const key = entry().api_key;
  assert.equal(typeof key, 'string');

  // Without --yes and with the input ended: every question is by name, and none is asked.
  const asked = await lf(at.dir, ['connect', 'ocr=@lf/gemini', '--setting', `api_key=${String(key)}`], { answers: [], env: at.env }).done;
  assert.equal(asked.code, 0, asked.out);
  assert.doesNotMatch(asked.out, /\(setting "/);
  assert.match(asked.out, /^ocr=@lf\/gemini: \d+ settings? (?:is|are) at the default \(not asked about\)/m);
  assert.equal(entry().base_url_override, 'http://127.0.0.1:9', 'a connect that does not give it keeps what the entry holds');

  const changed = await at.run('connect', 'ocr=@lf/gemini', '--yes', '--setting', 'max_output_tokens=2000');
  assert.equal(changed.code, 0, changed.out);
  assert.equal(entry().max_output_tokens, '2000');
  assert.equal(entry().api_key, key, 'the key was not typed again');

  const before = readFileSync(join(at.dir, '.lf/secrets.yaml'), 'utf8');
  const invalid = await at.run('connect', 'ocr=@lf/gemini', '--yes', '--setting', 'max_output_tokens=many');
  assert.equal(invalid.code, 1, invalid.out);
  assert.match(invalid.out, /the max_output_tokens setting is "many", which is not a positive whole number/);
  const unknown = await at.run('connect', 'ocr=@lf/gemini', '--yes', '--setting', 'max_output_token=5');
  assert.equal(unknown.code, 1, unknown.out);
  assert.match(unknown.out, /--setting max_output_token: ocr=@lf\/gemini has no such setting/);
  assert.equal(readFileSync(join(at.dir, '.lf/secrets.yaml'), 'utf8'), before, 'neither refusal changed anything');

  const back = await at.run('connect', 'ocr=@lf/gemini', '--yes', '--setting', 'max_output_tokens=');
  assert.equal(back.code, 0, back.out);
  assert.ok(!('max_output_tokens' in entry()), JSON.stringify(entry()));
  assert.equal(entry().api_key, key);
});
