// Telegram with listen-fire, end to end: a listen on the bot's `Messages`
// narrowed to one chat by the message's own `Chat Id`, a message delivered
// through the door the bot's webhook points at, and `listen-fire upgrade`
// rewriting a 0.12 `listen to tg {}`. Telegram cannot list chats, so the
// chat is a field of the message, not a hop before it.

import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { until } from './attio_fixture';
import { lf, served } from './example';
import { lf as interactive, ok } from './interactive';

const SECRET = 'tok';

const HEARD = `import { telegram } from adapters
import { tg } from credentials

bot = connect telegram using tg

function heard(m: <bot-[:Messages]->>) {
  return "\${m.Text} from \${m.\`Sender First Name\`} in chat \${m.\`Chat Id\`}"
}

listen to bot-[m:Messages WHERE m.\`Chat Id\` == "42"]-> fire heard
`;

/** A project with the Telegram module connected as a person connects it: the
 *  bot's token entered, the webhook's secret token the one Telegram echoes. */
async function telegramProject(movement: string, baseUrl = ''): Promise<string> {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-telegram-')), 'tg-project');
  assert.equal(lf(join(dir, '..'), 'init', 'tg-project').code, 0);
  await ok(interactive(dir, ['connect', '@lf/telegram', '--yes', '--webhook-secret', SECRET], { answers: [] }));
  await ok(interactive(dir, ['credential', 'add', '--module', 'telegram', 'tg', '--credential', 'telegram'], { answers: ['123:BOT', baseUrl] }));
  // The door finds the install by the secret the credential holds.
  const secrets = join(dir, '.lf/secrets.yaml');
  writeFileSync(secrets, readFileSync(secrets, 'utf8').replace(/^tg:\n/m, `tg:\n  webhook_secret: ${SECRET}\n`));
  writeFileSync(join(dir, 'movements/heard.mvt'), movement);
  return dir;
}

const update = (id: number, chat: number, text: string, message = id) => ({
  update_id: id,
  message: { message_id: message, date: 1_760_000_000 + id, chat: { id: chat, type: 'private' }, from: { id: chat, is_bot: false, first_name: chat === 42 ? 'Ada' : 'Bob' }, text },
});

async function deliver(url: string, body: unknown, token = SECRET): Promise<{ status: number; text: string }> {
  const answer = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json', 'x-telegram-bot-api-secret-token': token }, body: JSON.stringify(body) });
  return { status: answer.status, text: await answer.text() };
}

test('a listen on Messages narrowed by Chat Id runs on that chat\'s messages once, and on no other chat\'s', async () => {
  const dir = await telegramProject(HEARD);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  // Telegram has no `Chat` to hop through, and a field the message lacks is refused where it is written.
  writeFileSync(join(dir, 'movements/heard.mvt'), HEARD.replace('m.`Chat Id`', 'm.Chat'));
  const refused = lf(dir, 'check');
  assert.notEqual(refused.code, 0, refused.out);
  assert.match(refused.out, /MOV_UNKNOWN_PROPERTY .*no field 'Chat'/);
  writeFileSync(join(dir, 'movements/heard.mvt'), HEARD);

  const serving = await served(dir);
  try {
    const url = (await serving.waitFor(/^telegram tg: /)).replace(/^telegram tg: /, '');
    const runs = () => serving.lines.filter((l) => /^run \S+ heard:heard completed$/.test(l)).length;

    const first = await deliver(url, update(1, 42, 'hello'));
    assert.equal(first.status, 202, first.text);
    await until(() => runs() === 1, serving.lines);

    // Telegram resends an update it saw no 2xx for: the same message is the same arrival.
    const again = await deliver(url, update(1, 42, 'hello'));
    assert.ok(again.status < 300, again.text);
    // Another chat's message with the same id is another message, in a chat the listen does not take.
    const other = await deliver(url, update(2, 43, 'psst', 1));
    assert.equal(other.status, 202, other.text);
    // Telegram numbers a message within its chat: this is the chat's second, not a repeat.
    const second = await deliver(url, update(3, 42, 'again', 2));
    assert.equal(second.status, 202, second.text);
    // An update that carries no message, and one the bot's secret does not sign, run nothing.
    await deliver(url, { update_id: 4, edited_message: { message_id: 1, chat: { id: 42 }, text: 'edit' } });
    assert.equal((await deliver(url, update(5, 42, 'forged'), 'nope')).status, 401);

    await until(() => runs() === 2, serving.lines);
    await new Promise((done) => setTimeout(done, 500));
    assert.equal(runs(), 2, serving.lines.join('\n'));
  } finally {
    await serving.stop();
  }
  const listed = JSON.parse(lf(dir, 'runs', '--json').out) as { runs: Array<{ runId: string }> };
  const returned = listed.runs.map((r) => lf(dir, 'runs', 'show', r.runId, '--json').out);
  assert.ok(returned.some((out) => out.includes('hello from Ada in chat 42')), returned.join('\n'));
  assert.ok(returned.some((out) => out.includes('again from Ada in chat 42')), returned.join('\n'));
  assert.ok(!returned.some((out) => out.includes('psst')), returned.join('\n'));
});

test('upgrade rewrites a 0.12 listen to tg {} onto Messages and retypes its parameter, and the result checks clean', async () => {
  const old = `import { telegram } from adapters
import { tg } from credentials

bot = connect telegram using tg

function heard(m: <bot-[:Message]->>) {
  return m.Text
}

listen to bot {} fire heard
`;
  const dir = await telegramProject(old);
  const lfYaml = join(dir, 'lf.yaml');
  writeFileSync(lfYaml, readFileSync(lfYaml, 'utf8').replace(/^engine: .*$/m, 'engine: 0.12.13'));
  const upgraded = lf(dir, 'upgrade');
  assert.equal(upgraded.code, 0, upgraded.out);
  assert.equal(
    readFileSync(join(dir, 'movements/heard.mvt'), 'utf8'),
    old.replace('<bot-[:Message]->>', '<bot-[:Messages]->>').replace('listen to bot {} fire heard', 'listen to bot-[:Messages]-> fire heard'),
  );
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.doesNotMatch(checked.out, /MOV_LISTEN_SETTINGS_RETIRED/);
});

test('a program that names the removed Linked User is refused as an unknown name, and the same send written to a chat id checks clean', async () => {
  const toPerson = `import { telegram } from adapters
import { tg } from credentials

bot = connect telegram using tg

function nightly() {
  person = only(bot-[u:\`Linked Users\` WHERE u.Email == "ops@example.com"]->)
  write person-[:Messages]-> { Text: "The nightly run finished clean." }
}
`;
  const dir = await telegramProject(toPerson);
  const refused = lf(dir, 'check');
  assert.notEqual(refused.code, 0, refused.out);
  assert.match(refused.out, /Linked Users/);
  assert.doesNotMatch(refused.out, /retired|removed|0\.18/i);

  const bySender = toPerson.replace(/function nightly[\s\S]*$/, 'function nightly(m: <bot-[:Messages]->>) {\n  return m.`Sender Email`\n}\n');
  writeFileSync(join(dir, 'movements/heard.mvt'), bySender);
  const noClaim = lf(dir, 'check');
  assert.notEqual(noClaim.code, 0, noClaim.out);
  assert.match(noClaim.out, /Sender Email/);

  const toChat = toPerson.replace(/function nightly[\s\S]*$/, 'function nightly() {\n  write bot-[:Messages]-> { `Chat Id`: "42", Text: "The nightly run finished clean." }\n}\n');
  writeFileSync(join(dir, 'movements/heard.mvt'), toChat);
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
});

test('a listen answers a message with a direct message to another chat id, and with a reply, and Telegram is sent both', async () => {
  // A stand-in for the Bot API: every sendMessage body it is sent, answered as Telegram answers.
  const sent: Array<{ path: string; body: Record<string, unknown> }> = [];
  const bot = createServer((req, res) => {
    let raw = '';
    req.on('data', (chunk) => (raw += chunk));
    req.on('end', () => {
      sent.push({ path: req.url ?? '', body: JSON.parse(raw) });
      res.setHeader('content-type', 'application/json');
      res.end(JSON.stringify({ ok: true, result: { message_id: 900 + sent.length } }));
    });
  });
  await new Promise<void>((done) => bot.listen(0, '127.0.0.1', done));
  const program = `import { telegram } from adapters
import { tg } from credentials

bot = connect telegram using tg

function relay(m: <bot-[:Messages]->>) {
  write bot-[:Messages]-> { \`Chat Id\`: "99", Text: "Ada says: \${m.Text}" }
  write m-[:Replies]-> { Text: "Passed on." }
}

listen to bot-[m:Messages WHERE m.\`Chat Id\` == "42"]-> fire relay
`;
  const dir = await telegramProject(program, `http://127.0.0.1:${(bot.address() as AddressInfo).port}`);
  try {
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 0, checked.out);
    const serving = await served(dir);
    try {
      const url = (await serving.waitFor(/^telegram tg: /)).replace(/^telegram tg: /, '');
      assert.equal((await deliver(url, update(1, 42, 'hello'))).status, 202);
      await until(() => sent.length === 2, serving.lines);
    } finally {
      await serving.stop();
    }
  } finally {
    bot.close();
  }
  assert.deepEqual(
    sent.map((s) => s.path.replace(/^\/bot[^/]+/, '/bot')).sort(),
    ['/bot/sendMessage', '/bot/sendMessage'],
  );
  const bodies = sent.map((s) => s.body);
  assert.ok(bodies.some((b) => b.chat_id === '99' && b.text === 'Ada says: hello' && !('reply_to_message_id' in b)), JSON.stringify(bodies));
  assert.ok(bodies.some((b) => b.chat_id === '42' && b.text === 'Passed on.' && b.reply_to_message_id === 1), JSON.stringify(bodies));
});

test('check refuses a new message that names no Chat Id and a reply that names one, and accepts both right forms', async () => {
  const program = (write: string) => `import { telegram } from adapters
import { tg } from credentials

bot = connect telegram using tg

function send(m: <bot-[:Messages]->>) {
  ${write}
}

listen to bot-[m:Messages]-> fire send
`;
  const dir = await telegramProject(program('write bot-[:Messages]-> { `Chat Id`: "42", Text: "hello" }'));
  const right = lf(dir, 'check');
  assert.equal(right.code, 0, right.out);
  writeFileSync(join(dir, 'movements/heard.mvt'), program('write m-[:Replies]-> { Text: "hello" }'));
  const reply = lf(dir, 'check');
  assert.equal(reply.code, 0, reply.out);

  writeFileSync(join(dir, 'movements/heard.mvt'), program('write bot-[:Messages]-> { Text: "hello" }'));
  const noChat = lf(dir, 'check');
  assert.notEqual(noChat.code, 0, noChat.out);
  assert.match(noChat.out, /MOV_WRITE_MISSING_REQUIRED_FIELD Message requires a field this write never sets: 'Chat Id'/);

  writeFileSync(join(dir, 'movements/heard.mvt'), program('write m-[:Replies]-> { `Chat Id`: "42", Text: "hello" }'));
  const named = lf(dir, 'check');
  assert.notEqual(named.code, 0, named.out);
  assert.match(named.out, /error MOV_WRITE_UNKNOWN_FIELD Reply has no field 'Chat Id'/);
});
