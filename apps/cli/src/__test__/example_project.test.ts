// The skeleton's end-to-end proof, through the real binary entry point: the
// example project (examples/lf-acme) checks clean, an event runs and its write
// lands in the sample external, the run parks on `await sleep` and `listen-fire resume
// <run-id>` finishes it, and `listen-fire serve` takes one signed webhook. The
// waits on a company's edges are await_edges.test.ts's.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHmac } from 'node:crypto';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { companies, crmCompanies, externalPort, lf, lfCommand, project, served } from './example';

test('listen-fire check: the example is clean', () => {
  const dir = project();
  const { code, out } = lf(dir, 'check');
  assert.equal(code, 0, out);
  assert.match(out, /1 file\(s\), 0 error\(s\)/);
});

test('listen-fire check: reports what the Rust checker refuses, by file, line and code', () => {
  const dir = project();
  const file = join(dir, 'movements', 'companies.mvt');
  writeFileSync(file, readFileSync(file, 'utf8').replace('Name: "Welcome ${company.Name}"', 'Nme: "Welcome ${nobody}"'));
  const { code, out } = lf(dir, 'check');
  assert.equal(code, 1, out);
  assert.match(out, /companies\.mvt:5:\d+ .*MOV_NAME_UNRESOLVED/);
  assert.match(out, /1 file\(s\), [1-9]\d* error\(s\)/);
});

test('listen-fire run --event writes through the external, parks on sleep, and listen-fire resume finishes it', () => {
  const dir = project();
  const run = lf(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /companies:welcome parked — 1 write\(s\)/);
  assert.deepEqual(companies(dir), ['Welcome Vireo Robotics']);

  // The hour has not come: resume with no run leaves it parked.
  const early = lf(dir, 'resume');
  assert.equal(early.code, 0, early.out);
  assert.match(early.out, /nothing due: 1 parked run/);
  assert.deepEqual(companies(dir), ['Welcome Vireo Robotics']);

  // Named, the run is run out now.
  const runId = /^run (\S+) /m.exec(run.out)?.[1] ?? '';
  const resumed = lf(dir, 'resume', runId);
  assert.equal(resumed.code, 0, resumed.out);
  assert.match(resumed.out, /companies:welcome completed/);
  assert.deepEqual(companies(dir), ['Welcome Vireo Robotics', 'Follow up Vireo Robotics']);
  // The run's history counts and lists the writes of both entries into it.
  const shown = JSON.parse(lf(dir, 'runs', 'show', runId, '--json').out) as { run: { writes: number; writeRecords: Array<{ values: { Name: string } }> } };
  assert.equal(shown.run.writes, 2);
  assert.deepEqual(shown.run.writeRecords.map((w) => w.values.Name), ['Welcome Vireo Robotics', 'Follow up Vireo Robotics']);

  assert.match(lf(dir, 'resume').out, /no parked runs/);
});

test('listen-fire run --event: a write to the event parameter updates the record the event fired on', () => {
  const dir = project();
  mkdirSync(join(dir, '.lf/externals/acme_crm'), { recursive: true });
  writeFileSync(join(dir, '.lf/externals/acme_crm/state.json'), JSON.stringify({ companies: [{ externalId: 'c-1', fields: { Name: 'Vireo Robotics' } }] }));
  writeFileSync(
    join(dir, 'movements/companies.mvt'),
    `import { acme_crm } from adapters
import { acme } from credentials

crm = connect acme_crm using acme

function onboard(company: <crm-[:Company]->>) {
  write company { Name: "Onboarded \${company.Name}" }
}

listen to crm-[:Company]-> fire onboard
`,
  );
  // The shipped arrival names the record it landed on.
  const check = lf(dir, 'check');
  assert.equal(check.code, 0, check.out);
  const run = lf(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /companies:onboard completed — 1 write\(s\)/);
  assert.deepEqual(crmCompanies(dir), [{ externalId: 'c-1', fields: { Name: 'Onboarded Vireo Robotics' } }]);

});

test('listen-fire runs show --json: when the run started and finished, and each write: its target, action and values', () => {
  const dir = project();
  mkdirSync(join(dir, '.lf/externals/acme_crm'), { recursive: true });
  writeFileSync(join(dir, '.lf/externals/acme_crm/state.json'), JSON.stringify({ companies: [{ externalId: 'c-1', fields: { Name: 'Vireo Robotics' } }] }));
  writeFileSync(
    join(dir, 'movements/companies.mvt'),
    `import { acme_crm } from adapters
import { acme } from credentials

crm = connect acme_crm using acme

function onboard(company: <crm-[:Company]->>) {
  write crm-[:Company]-> { Name: "Welcome \${company.Name}" }
  write company { Name: "Onboarded \${company.Name}" }
}

listen to crm-[:Company]-> fire onboard
`,
  );
  const event = { external: 'acme_crm', event: { arrivals: [{ edge: 'Company', identity: 'c-1', landing: { recordId: 'c-1', recordType: 'Company', fields: { id: 'c-1', Name: 'Vireo Robotics', hook_source: 'crm' } } }] } };
  writeFileSync(join(dir, 'events/company_landed.json'), JSON.stringify(event));
  const run = lf(dir, 'run', '--event', 'events/company_landed.json', '--record', 'none');
  assert.equal(run.code, 0, run.out);
  // The run's line stays a count; a line per write follows it, as `runs show` lists them.
  assert.match(run.out, /companies:onboard completed — 2 write\(s\), 0 trace entries\n {2}create acme_crm Company company-2: \{"Name":"Welcome Vireo Robotics"\}\n {2}update acme_crm Company c-1: \{"Name":"Onboarded Vireo Robotics"\}\n/);
  const runId = /^run (\S+) /m.exec(run.out)?.[1] ?? '';
  const shown = JSON.parse(lf(dir, 'runs', 'show', runId, '--json').out) as { run: Record<string, unknown> };
  const { startedAt, finishedAt, writes, writeRecords } = shown.run;
  assert.match(String(startedAt), /^\d{4}-\d\d-\d\dT/);
  assert.match(String(finishedAt), /^\d{4}-\d\d-\d\dT/);
  assert.ok(String(finishedAt) >= String(startedAt), `${startedAt} → ${finishedAt}`);
  assert.equal(writes, 2);
  assert.deepEqual(writeRecords, [
    { adapter: 'acme_crm', recordType: 'Company', recordId: 'company-2', action: 'create', committed: true, values: { Name: 'Welcome Vireo Robotics' } },
    { adapter: 'acme_crm', recordType: 'Company', recordId: 'c-1', action: 'update', committed: true, values: { Name: 'Onboarded Vireo Robotics' } },
  ]);
  const listed = JSON.parse(lf(dir, 'runs', '--json').out) as { runs: Array<Record<string, unknown>> };
  assert.equal(listed.runs[0]?.finishedAt, finishedAt);

  // As text, each fact once: the landing with its record type's first
  // sentence and its typed fields (its raw `hook_source` left out: the
  // module's Company declares no such field), one line per write.
  const text = lf(dir, 'runs', 'show', runId);
  assert.equal(text.code, 0, text.out);
  assert.match(text.out, new RegExp(`^run ${runId}: companies:onboard completed$`, 'm'));
  assert.match(text.out, /^event: an arrival on Company of acme_crm, occurred /m);
  assert.match(text.out, /^ {2}landed Company c-1: A company\n {4}id: "c-1"\n {4}Name: "Vireo Robotics"$/m);
  assert.doesNotMatch(text.out, /hook_source/);
  assert.match(text.out, /^writes \(2\):\n {2}create acme_crm Company company-2: \{"Name":"Welcome Vireo Robotics"\}\n {2}update acme_crm Company c-1: \{"Name":"Onboarded Vireo Robotics"\}$/m);
});

// A test run keeps nothing to show afterwards under --ephemeral, so the run's
// own lines say what it wrote, as `runs show` lists each write, and what it
// returned.
test('listen-fire run --ephemeral lists each write, its target and values, and what the run returned', () => {
  const dir = project();
  writeFileSync(
    join(dir, 'movements/companies.mvt'),
    `import { acme_crm } from adapters
import { acme } from credentials

crm = connect acme_crm using acme

node Seen {
  node names {
    name: <text>
  }
}

function welcome_by_hand(go: <manual-[:Invocations]->>) {
  seen = graph<Seen> {}
  write seen-[:names]-> { name: go.Text }
  write crm-[:Company]-> { Name: "Welcome \${go.Text}" }
  return "welcomed \${go.Text}"
}

listen to manual-[:Invocations]-> fire welcome_by_hand
`,
  );
  const run = lf(dir, 'run', '--ephemeral', 'welcome_by_hand', '--text', 'Vireo Robotics', '--record', 'none');
  assert.equal(run.code, 0, run.out);
  assert.match(
    run.out,
    /companies:welcome_by_hand completed — 2 write\(s\), 0 trace entries\n {2}returned "welcomed Vireo Robotics"\n {2}create names in the run's own graph: \{"name":"Vireo Robotics"\}\n {2}create acme_crm Company company-1: \{"Name":"Welcome Vireo Robotics"\}\n/,
  );

  // A dry run's write is listed once, marked as never reaching the system.
  const dry = lf(dir, 'run', '--ephemeral', 'welcome_by_hand', '--text', 'Kestrel Labs', '--dry-run');
  assert.equal(dry.code, 0, dry.out);
  assert.match(dry.out, /^ {2}create acme_crm Company \S+ \(not committed\): \{"Name":"Welcome Kestrel Labs"\}$/m);
  assert.equal(dry.out.match(/Welcome Kestrel Labs/g)?.length, 1, dry.out);
  assert.deepEqual(companies(dir), ['Welcome Vireo Robotics']);
});

test('listen-fire run --webhook refuses a delivery whose signature does not verify', () => {
  const dir = project();
  const { code, out } = lf(dir, 'run', '--ephemeral', '--webhook', 'acme_crm', '--body', 'events/webhook_body.json', '--header', 'x-listen-fire-signature:00');
  assert.equal(code, 1);
  assert.match(out, /signature did not verify/);
});

test('listen-fire serve takes one signed webhook at /hooks/<external>/<install>', async () => {
  const dir = project();
  const server = spawn(...lfCommand(['serve', '--ephemeral', '--port', '0']), {
    cwd: dir,
    env: { ...process.env, NODE_NO_WARNINGS: '1' },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  try {
    const port = await new Promise<number>((resolvePort, reject) => {
      server.once('exit', (c) => reject(new Error(`listen-fire serve exited ${c}`)));
      createInterface({ input: server.stdout! }).on('line', (line) => {
        const m = /serving on http:\/\/127\.0\.0\.1:(\d+)/.exec(line);
        if (m?.[1] !== undefined) resolvePort(Number(m[1]));
      });
    });
    const body = readFileSync(join(dir, 'events/webhook_body.json'));
    const signature = createHmac('sha256', 'dev-acme-webhook-secret').update(body).digest('hex');
    const response = await fetch(`http://127.0.0.1:${port}/hooks/acme_crm/acme`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'x-listen-fire-signature': signature },
      body,
    });
    assert.equal(response.status, 202);
    const answer = (await response.json()) as { runs: Array<{ status: string; writes: number }> };
    assert.deepEqual(answer.runs.map((r) => [r.status, r.writes]), [['parked', 1]]);
    assert.deepEqual(companies(dir), ['Welcome Kestrel Labs']);
  } finally {
    server.kill('SIGTERM');
  }
});

test('a park inside an `all` arm: each arm resumes in its own process, and the join uses both arms\' answers', async () => {
  const dir = project('join');
  const run = lf(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /join:both parked — 0 write\(s\)/);

  // 90 minutes on: the one-hour arm is due, the two-hour arm is not.
  const serving = await served(dir, [], { LF_CLOCK_AHEAD_MS: String(90 * 60_000) });
  try {
    await serving.waitFor(/resumed .* join:both parked/);
  } finally {
    await serving.stop();
  }
  assert.match(lf(dir, 'runs').out, /join:both parked/);
  assert.deepEqual(companies(dir), []);

  // The other arm, in a fresh process: the first arm's answer comes back from the state.
  const runId = /^run (\S+) /m.exec(run.out)?.[1] ?? '';
  const resumed = lf(dir, 'resume', runId);
  assert.equal(resumed.code, 0, resumed.out);
  assert.match(resumed.out, /join:both completed — 1 write\(s\)/);
  assert.deepEqual(companies(dir), ['early late Vireo Robotics']);
});

test('listen-fire serve: the external emits a company, the run awaits its first comment, and the comment\'s arrival resumes it', async () => {
  const dir = project('await');
  const serving = await served(dir);
  try {
    const crm = `http://127.0.0.1:${externalPort(dir)}`;
    const door = `http://127.0.0.1:${serving.port}/api/public/adapter/acme_crm`;

    // The company's arrival at the wake door fires the listen; the run parks on the await.
    const created = await fetch(`${crm}/dev/companies`, { method: 'POST', body: JSON.stringify({ Name: 'Osprey' }) });
    const company = (await created.json()) as { id: string; arrived: { status: number; body: { accepted: number } } };
    assert.deepEqual(company.arrived, { status: 202, body: { accepted: 1 } });
    await serving.waitFor(/run .* await:discuss parked/);
    const discussion = crmCompanies(dir).find((c) => c.fields.Name === 'Discuss Osprey');
    assert.ok(discussion, JSON.stringify(crmCompanies(dir)));

    // A wake presenting a credential no install holds is refused, and wakes nothing.
    const forged = await fetch(`${door}/wake`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: 'Bearer not-the-token' },
      body: JSON.stringify({ keys: [`thread:${discussion.externalId}`] }),
    });
    assert.equal(forged.status, 401);
    const malformed = await fetch(`${door}/wake`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: 'Bearer dev-acme-token' },
      body: JSON.stringify({ keys: [] }),
    });
    assert.equal(malformed.status, 400);
    assert.match(lf(dir, 'runs').out, /await:discuss parked/);

    // The comment lands; the CRM reports its arrival; the drain resumes the run with the answer.
    const commented = await fetch(`${crm}/dev/comments`, { method: 'POST', body: JSON.stringify({ company: discussion.externalId, text: 'yes please' }) });
    assert.deepEqual(((await commented.json()) as { arrived: unknown }).arrived, { status: 202, body: { accepted: 1 } });
    await serving.waitFor(/resumed .* await:discuss completed/);
    assert.deepEqual(companies(dir), ['Osprey', 'Discuss Osprey', 'Answered yes please']);
  } finally {
    await serving.stop();
  }
});

test('listen-fire serve drains a due timer: the example\'s hour-long sleep, judged two hours on', async () => {
  const dir = project();
  const run = lf(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  const serving = await served(dir, [], { LF_CLOCK_AHEAD_MS: String(2 * 60 * 60_000) });
  try {
    await serving.waitFor(/resumed .* companies:welcome completed/);
  } finally {
    await serving.stop();
  }
  assert.deepEqual(companies(dir), ['Welcome Vireo Robotics', 'Follow up Vireo Robotics']);
});

test('a webhook delivery carrying comments wakes the awaits parked on their threads (arrivals)', async () => {
  const dir = project('await');
  const run = lf(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /await:discuss parked/);
  const discussion = crmCompanies(dir).find((c) => c.fields.Name === 'Discuss Vireo Robotics');
  assert.ok(discussion);

  // The comment is in the CRM; its delivery names the thread and no company.
  const stateFile = join(dir, '.lf/externals/acme_crm/state.json');
  const crm = JSON.parse(readFileSync(stateFile, 'utf8')) as Record<string, unknown>;
  writeFileSync(stateFile, JSON.stringify({ ...crm, comments: [{ id: 'comment-1', thread: discussion.externalId, Text: 'on it' }] }));
  const body = Buffer.from(JSON.stringify({ comments: [{ id: 'comment-1', thread: discussion.externalId, text: 'on it' }] }));

  const serving = await served(dir);
  try {
    const response = await fetch(`http://127.0.0.1:${serving.port}/hooks/acme_crm/acme`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'x-listen-fire-signature': createHmac('sha256', 'dev-acme-webhook-secret').update(body).digest('hex') },
      body,
    });
    assert.equal(response.status, 202);
    await serving.waitFor(/resumed .* await:discuss completed/);
  } finally {
    await serving.stop();
  }
  assert.deepEqual(companies(dir), ['Discuss Vireo Robotics', 'Answered on it']);
});
