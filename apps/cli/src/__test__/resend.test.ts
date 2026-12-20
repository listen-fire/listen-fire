// `@lf/resend` under listen-fire, as the handbook writes it: connected with the
// Resend webhook's `whsec_` secret, a credential holding the API key (here
// pointed at the fake Resend in packages/fake-channels), and a listen per key
// on the connection's `Emails` (`inbox-[e:Emails WHERE e.Key == "deals"]->`).
// Each message is seeded at the fake, then its notification is posted to the
// module's door signed as Svix signs it; the module fetches the message from
// the fake and it fires the listens whose key its address carries (the empty
// key for the box itself): none, and a line saying so, when no listen names it.
// A notification signed with another secret, stamped too long ago, or posted
// to a connection with no secret runs nothing, and an event that is not mail
// arriving is acknowledged and runs nothing.

import assert from 'node:assert/strict';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, before, test } from 'node:test';

import { lf } from './example';
import { fakeChannels, type Fake } from './gmail_fixture';
import { lf as lfAsked, ok } from './interactive';
import { svixSignature } from '../../../../modules/resend/svix';

// A workspace-built listen-fire finds its bundled modules beside its own
// (canonical) path; a worktree's listen-fire may be the main checkout's.
const REPO = resolve(__dirname, '../../../..');
process.env.LF_MODULES_DIR ??= join(REPO, 'modules');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');

/** The secret Resend signs the webhook with, as its dashboard shows it. */
const SECRET = `whsec_${Buffer.from('resend-webhook-secret').toString('base64')}`;

const INTAKE = [
  'inbox = connect `@lf/resend` using mail',
  '',
  'function deal(m: <inbox-[:Emails]->>) { return "deal: ${m.Subject}" }',
  'function intro(m: <inbox-[:Emails]->>) { return "intro: ${m.Subject}" }',
  'function boxed(m: <inbox-[:Emails]->>) { return "box: ${m.Subject}" }',
  '',
  'listen as "Deal intake" to inbox-[e:Emails WHERE e.Key == "deals"]-> fire deal',
  'listen as "Q3 deal intake" to inbox-[e:Emails WHERE e.Key == "deals_q3"]-> fire deal',
  'listen as "Intro intake" to inbox-[e:Emails WHERE e.Key IN ["intros", "customer-support"]]-> fire intro',
  'listen as "Box intake" to inbox-[e:Emails WHERE e.Key == ""]-> fire boxed',
  '',
].join('\n');

let fake: Fake;
before(async () => {
  fake = await fakeChannels();
});
after(async () => {
  await fake.stop();
});

/** What a message says besides where it goes. */
interface Said {
  from: string;
  subject: string;
  text: string;
  /** The forwarding mailbox's header, as Resend hands the message's headers back. */
  through?: string;
}

const HELLO: Said = { from: 'Ada <ada@example.com>', subject: 'Hello', text: 'Hi' };

let seeded = 0;

/** A message Resend received for `recipient`, held at the fake: its id. */
async function received(recipient: string, said: Said = HELLO): Promise<string> {
  seeded += 1;
  const id = `em_${seeded}`;
  const answer = await fetch(`${fake.url}/resend/_seed/received`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ id, from: said.from, to: [recipient], subject: said.subject, text: said.text, message_id: `<m-${id}@example.com>`, ...(said.through !== undefined ? { headers: { 'X-Forwarded-For': said.through } } : {}) }),
  });
  assert.equal(answer.status, 200, await answer.text());
  return id;
}

/** A notification posted to the door, signed as Svix signs it (with `secret`, stamped `at` seconds). */
function notify(dir: string, body: string, signing: { secret?: string; at?: number } = {}): ReturnType<typeof lf> {
  const id = `msg_${Math.random().toString(36).slice(2)}`;
  const timestamp = String(signing.at ?? Math.floor(Date.now() / 1000));
  const signature = svixSignature({ secret: signing.secret ?? SECRET, id, timestamp, body });
  const file = join(dir, 'notification.json');
  writeFileSync(file, body);
  return lf(dir, 'run', '--webhook', 'resend', '--body', file, '--header', 'content-type:application/json', '--header', `svix-id:${id}`, '--header', `svix-timestamp:${timestamp}`, '--header', `svix-signature:v1,${signature}`);
}

const arrived = (emailId: string) => JSON.stringify({ type: 'email.received', created_at: new Date().toISOString(), data: { email_id: emailId } });

/** One message to `recipient`: held at the fake, then notified. */
async function sentTo(dir: string, recipient: string, said: Said = HELLO): Promise<ReturnType<typeof lf>> {
  return notify(dir, arrived(await received(recipient, said)));
}

async function intake(listens = INTAKE, secret: string | null = SECRET): Promise<string> {
  const dir = mkdtempSync(join(tmpdir(), 'lf-resend-'));
  assert.equal(lf(dir, 'init', dir).code, 0);
  // A person is asked for the secret when none is given, then for each of the module's optional settings (two: the
  // delivery's age limit is the second).
  const connected = await ok(lfAsked(dir, ['connect', '@lf/resend', ...(secret !== null ? ['--webhook-secret', secret] : [])], { answers: secret !== null ? ['', ''] : ['', '', ''] }));
  assert.match(connected, /connected resend/);
  // Asked as a person answers: the API key, then where Resend's API is.
  const added = await ok(lfAsked(dir, ['credential', 'add', '--module', 'resend', 'mail'], { answers: ['re_test_key', `${fake.url}/resend`] }));
  assert.match(added, /added mail/);
  writeFileSync(join(dir, 'movements/intake.mvt'), listens);
  return dir;
}

test('mail is routed by the Emails key the listen names, the box itself by the empty key; a key no plus-suffix carries is refused', async () => {
  const dir = await intake();
  const check = lf(dir, 'check');
  assert.equal(check.code, 0, check.out);

  const deals = await sentTo(dir, 'inbox+deals@acme.test');
  assert.equal(deals.code, 0, deals.out);
  assert.match(deals.out, /returned "deal: Hello"/);
  assert.doesNotMatch(deals.out, /intro:/);
  // The key is the plus-suffix in any case; IN takes either of its keys.
  assert.match((await sentTo(dir, 'Inbox <inbox+INTROS@acme.test>')).out, /returned "intro: Hello"/);
  assert.match((await sentTo(dir, 'inbox+customer-support@acme.test')).out, /returned "intro: Hello"/);
  // A key holds what a plus-suffix can, and mail to the box itself has the empty key.
  assert.match((await sentTo(dir, 'inbox+Deals_Q3@acme.test')).out, /returned "deal: Hello"/);
  const boxed = await sentTo(dir, 'inbox@acme.test');
  assert.match(boxed.out, /returned "box: Hello"/);
  assert.doesNotMatch(boxed.out, /deal:|intro:/);
  // A key no listen names runs nothing, and says so with its key.
  const stray = await sentTo(dir, 'inbox+hiring@acme.test');
  assert.equal(stray.code, 0, stray.out);
  assert.doesNotMatch(stray.out, /completed|returned/);
  assert.match(stray.out, /resend: the arrival \S+ on Emails \(its Key is "hiring"\) matches the WHERE of no listen on it: it runs nothing/);

  // The same notification posted again runs nothing more.
  const id = await received('inbox+deals@acme.test');
  assert.match(notify(dir, arrived(id)).out, /returned "deal: Hello"/);
  const again = notify(dir, arrived(id));
  assert.doesNotMatch(again.out, /returned "deal: Hello"/);

  // A key is lowercase, as the module carries it: it refuses one it could never route.
  writeFileSync(join(dir, 'movements/intake.mvt'), INTAKE.replace('e.Key == "deals"', 'e.Key == "Deals Desk"'));
  const refused = lf(dir, 'check');
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /MOV_OWNED_VALUE_INVALID .*"Deals Desk" is not an InboxKey: it does not match/);
  // A listen with no key would hear every team's mail.
  writeFileSync(join(dir, 'movements/intake.mvt'), INTAKE.replace('-[e:Emails WHERE e.Key == "deals"]->', '-[:Emails]->'));
  const unbounded = lf(dir, 'check');
  assert.equal(unbounded.code, 1, unbounded.out);
  assert.match(unbounded.out, /MOV_UNBOUNDED_EDGE/);
});

test("a message's fields reach the run as Resend's API holds them: who sent it, and which inboxes forwarded it", async () => {
  const listens = [
    'inbox = connect `@lf/resend` using mail',
    '',
    'function seen(m: <inbox-[:Emails]->>) { return { through: m.`Forwarded Through`, sender: m.`From`, body: m.Body } }',
    '',
    'listen to inbox-[e:Emails WHERE e.Key == "deals" AND Text.includes(e.Subject, "Series A")]-> fire seen',
    '',
  ].join('\n');
  const dir = await intake(listens);
  const check = lf(dir, 'check');
  assert.equal(check.code, 0, check.out);

  const returned = (out: string): unknown => {
    const runId = /run ([0-9a-f-]{36})/.exec(out)?.[1];
    assert.ok(runId, out);
    const shown = lf(dir, 'runs', 'show', runId, '--json');
    return (JSON.parse(shown.out) as { run: { returned: { value: unknown } } }).run.returned.value;
  };
  const pitch: Said = { from: 'Rita <rita@acme.test>', subject: 'Series A for Acme', text: 'The term sheet is attached.', through: 'Dealflow@Portfolio.example' };
  const fired = await sentTo(dir, 'inbox+deals@acme.test', pitch);
  assert.equal(fired.code, 0, fired.out);
  assert.deepEqual(returned(fired.out), { through: ['dealflow@portfolio.example'], sender: 'Rita <rita@acme.test>', body: 'The term sheet is attached.' });

  const lunch = await sentTo(dir, 'inbox+deals@acme.test', { ...pitch, subject: 'Lunch?' });
  assert.equal(lunch.code, 0, lunch.out);
  assert.doesNotMatch(lunch.out, /returned/);
  assert.match(lunch.out, /matches the WHERE of no listen on it: it runs nothing/);
});

test('a notification signed with another secret, stamped too long ago, or at a connection with no secret runs nothing; an event that is not mail arriving runs nothing', async () => {
  const dir = await intake();
  const id = await received('inbox+deals@acme.test');

  const tampered = notify(dir, arrived(id), { secret: `whsec_${Buffer.from('not-the-secret').toString('base64')}` });
  assert.doesNotMatch(tampered.out, /returned/);
  assert.match(tampered.out, /Webhook refused by its module for subscription resend\n.*signature did not verify for external "resend"/);
  const stale = notify(dir, arrived(id), { at: Math.floor(Date.now() / 1000) - 600 });
  assert.doesNotMatch(stale.out, /returned/);
  assert.match(stale.out, /signature did not verify for external "resend"/);
  const other = notify(dir, JSON.stringify({ type: 'email.delivered', data: { email_id: id } }));
  assert.equal(other.code, 0, other.out);
  assert.doesNotMatch(other.out, /returned|completed/);

  // The message itself was never lost: signed as Resend signs it, it runs.
  assert.match(notify(dir, arrived(id)).out, /returned "deal: Hello"/);

  const unsecured = await intake(INTAKE, null);
  const refused = notify(unsecured, arrived(await received('inbox+deals@acme.test')));
  assert.doesNotMatch(refused.out, /returned/);
  // `listen-fire run` says the module refused; which status (401 here, 406 for
  // a bad signature) is pinned by the module's own tests.
  assert.match(refused.out, /Webhook refused by its module for subscription resend/);
});

test('a secret that decodes to no bytes is no secret: a notification signed with the empty key runs nothing', async () => {
  const dir = await intake(INTAKE, 'whsec_');
  const refused = notify(dir, arrived(await received('inbox+deals@acme.test')), { secret: 'whsec_' });
  assert.doesNotMatch(refused.out, /returned/);
  assert.match(refused.out, /Webhook refused by its module for subscription resend/);
});
