// The fake Attio for the module test kit (`lf.kit.fake`): the shared fake
// services (@listen-fire/fake-channels), Attio's routes under /attio and the
// OAuth provider under /oauth. Prints `listening <url>` once it answers.
//
// It runs in this process, not as a child: the kit stops a fake by killing it,
// and a child would outlive that. Its data lives in a folder of its own, so
// each start is a fresh account; a folder left by a killed fake is removed by
// the next start.

const { mkdirSync, readdirSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');

const parent = join(tmpdir(), 'lf-attio-kit-fake');
mkdirSync(parent, { recursive: true });
for (const name of readdirSync(parent)) {
  const pid = Number(name);
  let alive = false;
  try {
    process.kill(pid, 0);
    alive = true;
  } catch {
    // No such process: its fake is gone.
  }
  if (!alive) rmSync(join(parent, name), { recursive: true, force: true });
}
const own = join(parent, String(process.pid));
mkdirSync(own, { recursive: true });
process.chdir(own);

// The workspace the kit reads, at fixed ids and times: the shared fake already
// holds the objects, their attributes, two lists, the people Ada and Bo, the
// fund Alpha and the company Northwind. This adds companies that carry a team,
// a deal, list entries, a task and a comment, and 51 notes on Northwind, one
// more than the 50 Attio's notes are read by the page, so the notes need a
// second page. Nothing here is random and no time is read from the clock.
const AT = '2026-01-01T00:00:00.000Z';
const NOTES = 51;
const member = { type: 'workspace-member', id: '1' };

const recordId = (object, id) => ({ workspace_id: 'test', object_id: object, record_id: id });
const company = (id, name, domain, team) => ({
  entity_type: 'record:companies',
  id,
  data: {
    id: recordId('companies', id),
    created_at: AT,
    values: {
      name: [{ value: name, active_from: AT }],
      domains: [{ domain, active_from: AT }],
      team: team.map((person) => ({ target_object: 'people', target_record_id: person, active_from: AT })),
    },
  },
});
const list = (id, name, parentObject) => ({
  entity_type: 'list',
  id,
  data: { id: { workspace_id: 'test', list_id: id }, api_slug: id, name, parent_object: [parentObject] },
});
const note = (id, object, record, title) => ({
  entity_type: 'note',
  id,
  data: {
    id: { workspace_id: 'test', note_id: id },
    parent_object: object,
    parent_record_id: record,
    title,
    content: `Seeded ${title}`,
    format: 'plaintext',
    created_at: AT,
  },
});
const entry = (list, id, parentObject, parentRecord, stage) => ({
  entity_type: `entry:${list}`,
  id,
  data: {
    id: { workspace_id: 'test', list_id: list, entry_id: id },
    parent_record_id: parentRecord,
    parent_object: parentObject,
    created_at: AT,
    entry_values: stage === undefined ? {} : { stage: [{ status: { title: stage }, active_from: AT }] },
  },
});

const ada = {
  entity_type: 'record:people',
  id: 'person-ada',
  data: {
    id: recordId('people', 'person-ada'),
    created_at: AT,
    values: {
      name: [{ full_name: 'Ada Lovelace', first_name: 'Ada', last_name: 'Lovelace', active_from: AT }],
      email_addresses: [{ email_address: 'ada@example.test', active_from: AT }],
      job_title: [{ value: 'General Partner', active_from: AT }],
      parent_object: [{ target_object: 'companies', target_record_id: 'company-acme', active_from: AT }],
    },
  },
};

const entities = [
  ada,
  company('company-acme', 'Acme Robotics', 'acme.test', ['person-ada']),
  company('company-bluebird', 'Bluebird Labs', 'bluebird.test', ['person-bo']),
  {
    entity_type: 'record:deals',
    id: 'deal-seed',
    data: {
      id: recordId('deals', 'deal-seed'),
      created_at: AT,
      values: {
        name: [{ value: 'Seed round', active_from: AT }],
        value: [{ value: 500000, active_from: AT }],
        associated_company: [{ target_object: 'companies', target_record_id: 'company-acme', active_from: AT }],
      },
    },
  },
  entry('vc_deal_flow', 'entry-northwind', 'companies', 'company-northwind', 'Sourced'),
  entry('vc_deal_flow', 'entry-acme', 'companies', 'company-acme', 'Diligence'),
  entry('vc_deal_flow', 'entry-bluebird', 'companies', 'company-bluebird', 'Term Sheet'),
  entry('pipeline', 'entry-deal-seed', 'deals', 'deal-seed'),
  list('shortlist', 'Shortlist', 'people'),
  list('fund_watch', 'Fund Watch', 'funds'),
  entry('shortlist', 'entry-ada', 'people', 'person-ada'),
  entry('fund_watch', 'entry-alpha', 'funds', 'fund-alpha'),
];
for (let n = 1; n <= NOTES; n++) {
  const id = `note-${String(n).padStart(3, '0')}`;
  entities.push(note(id, 'companies', 'company-northwind', `Note ${n}`));
}

// Each record a program follows from carries every kind of thing that hangs
// off a record, so every link lands within the first three records of its list.
const parents = [
  ['companies', 'company-northwind'],
  ['companies', 'company-acme'],
  ['companies', 'company-bluebird'],
  ['people', 'person-ada'],
  ['people', 'person-bo'],
  ['deals', 'deal-seed'],
  ['funds', 'fund-alpha'],
];
for (const [object, id] of parents) {
  if (object !== 'companies' || id !== 'company-northwind') entities.push(note(`note-of-${id}`, object, id, `About ${id}`));
  entities.push({
    entity_type: 'task',
    id: `task-of-${id}`,
    data: {
      id: { workspace_id: 'test', task_id: `task-of-${id}` },
      content_plaintext: `Follow up ${id}`,
      deadline_at: '2026-02-01T00:00:00.000Z',
      is_completed: false,
      completed_at: null,
      created_at: AT,
      linked_records: [{ target_object_id: object, target_record_id: id }],
    },
  });
  entities.push({
    entity_type: 'comment',
    id: `comment-of-${id}`,
    data: {
      id: { workspace_id: 'test', comment_id: `comment-of-${id}` },
      thread_id: `thread-of-${id}`,
      content_plaintext: `Seeded comment on ${id}`,
      resolved_at: null,
      created_at: AT,
      author: member,
      record: { object, record_id: id },
    },
  });
  entities.push({
    entity_type: 'file',
    id: `file-of-${id}`,
    data: {
      id: { workspace_id: 'test', file_id: `file-of-${id}` },
      file_type: 'file',
      name: `${id}.txt`,
      content_type: 'text/plain',
      content_size: 12,
      // `Seeded file` and a line break: 12 bytes, as content_size says.
      body_base64: Buffer.from('Seeded file\n').toString('base64'),
      object,
      record_id: id,
      created_at: AT,
    },
  });
}
for (const [list, id] of [
  ['vc_deal_flow', 'entry-northwind'],
  ['vc_deal_flow', 'entry-acme'],
  ['vc_deal_flow', 'entry-bluebird'],
  ['pipeline', 'entry-deal-seed'],
  ['shortlist', 'entry-ada'],
  ['fund_watch', 'entry-alpha'],
]) {
  entities.push({
    entity_type: 'comment',
    id: `comment-on-${id}`,
    data: {
      id: { workspace_id: 'test', comment_id: `comment-on-${id}` },
      thread_id: `thread-on-${id}`,
      content_plaintext: `Seeded comment on ${id}`,
      resolved_at: null,
      created_at: AT,
      author: member,
      entry: { list, entry_id: id },
    },
  });
}

async function seed(upstream) {
  const response = await fetch(`${upstream}/admin/attio/seed`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ entities }),
  });
  if (!response.ok) throw new Error(`seeding answered HTTP ${response.status}: ${await response.text()}`);
}

// The kit shows what a fake prints; the seeding of every other fake service is left out. Errors still show.
const log = console.log;
console.log = (...args) => {
  const port = /running on http:\/\/127\.0\.0\.1:(\d+)/.exec(String(args[0]))?.[1];
  if (port === undefined) return;
  const upstream = `http://127.0.0.1:${port}`;
  seed(upstream).then(
    () => log(`listening ${upstream}/attio`),
    (error) => {
      console.error(error);
      process.exit(1);
    },
  );
};
process.env.FAKE_CHANNELS_PORT = '0';
require('@listen-fire/fake-channels/bin/fake-channels.cjs');
