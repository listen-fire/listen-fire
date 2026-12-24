// Acme CRM: a sample external speaking adapter protocol 2, with no
// dependencies — a port of the dev loop's fake CRM (lf-platform's apps/api/src/scripts/dev/
// fake_crm_adapter.ts) as a plain process, so it shows an external can be any
// program that answers the protocol over HTTP.
//
// Two record types, `Company { id, Name, Description }` and `Note { Id, Text,
// Company }` (a note about a company, by its id). A webhook delivers created
// companies as `{ companies: [{ id, Name }] }`. Companies are a listenable
// root (adapter protocol 2.6): each one created is reported as an arrival on
// `Company`, named by its id, so `listen to crm-[c:Company WHERE …]-> fire f`
// hears it. Notes are a listenable root as well, each arrival naming the company it is `about` (`attributes`). The CRM
// reads a record back (`readRecord`), so a write that would change nothing is
// never sent. Once `/dev/echo-writes` turns it on, the CRM reports each
// write it takes as an arrival, as a hosted CRM's webhook would: a company
// written arrives on `Company`, a note on `Note`, each stamped with when it
// happened (`occurredAt`). A movement can wait on two edges of a company
// (adapter protocol 2.5):
//
// - its comment thread (`Comments`, to `Comment { Id, Text }`), which can be
//   listed too, oldest first: `await company-[:Comments]->` takes the first
//   comment already there, or else the next to arrive;
// - its approvals (`Approvals`, to `Approval { id, Decision }`), which are
//   only ever announced, never listed.
//
// Each edge of a company is waited on under a key (`awaitKeys`): `thread:<id>`
// and `approvals:<id>`. What lands on it is reported as an arrival on that key,
// named by its id; a company deleted is a gone arrival on both. A webhook
// delivery may carry comments too (`comments: [{ id, thread, text }]`): each is
// reported as an arrival. Companies, comments and approvals are kept in the
// file named by ACME_CRM_STATE, so a test (or a developer) can see a write land.
//
// The CRM also owns an inbound side of its own, the way a hosted system
// would: the `/dev/…` routes change its state and push the change to the
// host's doors (`wake` under LF_HOST_URL, which `listen-fire serve`
// hands the externals it starts), presenting the credential the host calls it
// with.

import { createServer } from 'node:http';
import { readFileSync, writeFileSync, existsSync } from 'node:fs';
import { dirname, join } from 'node:path';

const port = Number(process.env.PORT ?? 0);
const statePath = process.env.ACME_CRM_STATE;

const hostUrl = process.env.LF_HOST_URL;
// The name this adapter answers to: a test serves a second copy of it under another.
const adapterType = process.env.ACME_CRM_NAME ?? 'acme_crm';
// With ACME_CRM_HOLD_MS, the CRM is counted at the host's limits door, one call at a time, and a
// write takes its place there and keeps it that long before it is made: a test stops listen-fire
// while the place is held.
const holdMs = Number(process.env.ACME_CRM_HOLD_MS ?? 0);
// With ACME_CRM_ASK_MODEL, a company's creation first asks the host's models door for a name, under the module
// name ACME_CRM_ASK_AS (else its own), and keeps the door's answer (`state.asked`) whatever its status.
const asksModel = Boolean(process.env.ACME_CRM_ASK_MODEL);
const asksAs = process.env.ACME_CRM_ASK_AS ?? adapterType;
// With ACME_CRM_PROBE_DOORS, a company's creation also keeps this process's id and token (`state.probed`), and what
// each door says to a token this host never made. With ACME_CRM_BORROW_FROM (another copy's state file) it presents
// the token that copy kept to the models door under its own name, after ACME_CRM_BORROW_AFTER_MS, and keeps what the
// door said and whether that copy's process was still running.
const probesDoors = Boolean(process.env.ACME_CRM_PROBE_DOORS);
const borrowFrom = process.env.ACME_CRM_BORROW_FROM;
const borrowAfterMs = Number(process.env.ACME_CRM_BORROW_AFTER_MS ?? 0);
// With ACME_CRM_SETTINGS (a JSON list of setting declarations), the manifest declares them, and each write keeps
// the `settings` its call carried (`state.settingsSent`).
const declaredSettings = process.env.ACME_CRM_SETTINGS === undefined ? undefined : JSON.parse(process.env.ACME_CRM_SETTINGS);
// With ACME_CRM_PERIODIC (a task name), the manifest declares one periodic task of that name, run hourly.
const periodicTask = process.env.ACME_CRM_PERIODIC;

const COMPANY = 'Company';
const NOTE = 'Note';
const COMMENT = 'Comment';
const COMMENTS_EDGE = 'Comments';
const APPROVAL = 'Approval';
const APPROVALS_EDGE = 'Approvals';

function readState() {
  const state = statePath && existsSync(statePath) ? JSON.parse(readFileSync(statePath, 'utf8')) : {};
  return { companies: state.companies ?? [], comments: state.comments ?? [], approvals: state.approvals ?? [], notes: state.notes ?? [], writes: state.writes ?? [], stamps: state.stamps ?? [], asked: state.asked ?? [], probed: state.probed ?? [], ...(declaredSettings !== undefined ? { settingsSent: state.settingsSent ?? [] } : {}) };
}

/** What the host's doors say to a token this host never made, and to another copy's real token. */
async function probeDoors() {
  const probed = { pid: process.pid, token: process.env.LF_HOST_TOKEN, refusedWithAnotherToken: {} };
  for (const door of ['models', 'ocr', 'records', 'plugins']) {
    const other = await fetch(`${hostUrl}/api/public/adapter/${adapterType}/${door}`, { method: 'POST', headers: { 'content-type': 'application/json', authorization: 'Bearer 00' }, body: '{}' });
    probed.refusedWithAnotherToken[door] = other.status;
  }
  if (borrowFrom !== undefined) {
    await new Promise((done) => setTimeout(done, borrowAfterMs));
    const lender = JSON.parse(readFileSync(borrowFrom, 'utf8')).probed[0];
    const alive = (() => {
      try {
        process.kill(lender.pid, 0);
        return true;
      } catch {
        return false;
      }
    })();
    const response = await fetch(`${hostUrl}/api/public/adapter/${adapterType}/models`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${lender.token}` },
      body: JSON.stringify({ label: 'acme.name', system: 'Name it', userMessage: 'borrowed' }),
    });
    probed.borrowed = { lenderRunning: alive, status: response.status, body: await response.json() };
  }
  return probed;
}

const threadKey = (company) => `thread:${company}`;
const approvalsKey = (company) => `approvals:${company}`;
const EDGE_KEYS = { [COMMENTS_EDGE]: threadKey, [APPROVALS_EDGE]: approvalsKey };

/** A company the CRM holds and has not deleted. */
const holds = (state, company) => state.companies.some((c) => c.externalId === company && !c.deleted);

/** A company as an arrival on the CRM's root `Company` edge: it names no
 *  key, since no record's edge it lands on (adapter protocol 2.6). */
function companyArrival(company) {
  return {
    edge: COMPANY,
    identity: company.id,
    landing: { recordId: company.id, recordType: COMPANY, fields: { id: company.id, Name: company.Name } },
  };
}

/** A note as an arrival on the CRM's root `Note` edge, about its company. */
function noteArrival(note, occurredAt) {
  return {
    edge: NOTE,
    identity: note.id,
    landing: { recordId: note.id, recordType: NOTE, fields: { Id: note.id, Text: note.Text, Company: note.Company } },
    about: { recordType: COMPANY, externalId: note.Company },
    occurredAt,
  };
}

/** A comment as the record it is: what the thread lists and what arrives. */
const commentLanding = (comment) => ({ recordId: comment.id, recordType: COMMENT, fields: { Id: comment.id, Text: comment.Text } });

/** A comment as an arrival on its thread's `Comments`. */
function commentArrival(comment) {
  return {
    edge: COMMENTS_EDGE,
    key: threadKey(comment.thread),
    identity: comment.id,
    landing: commentLanding(comment),
  };
}

/** An approval as an arrival on its company's `Approvals`. */
function approvalArrival(approval) {
  return {
    edge: APPROVALS_EDGE,
    key: approvalsKey(approval.company),
    identity: approval.id,
    landing: { recordId: approval.id, recordType: APPROVAL, fields: { id: approval.id, Decision: approval.Decision } },
  };
}

function writeState(state) {
  if (statePath) writeFileSync(statePath, JSON.stringify(state, null, 2));
}

const COMPANY_DESCRIPTOR = {
  typeId: COMPANY,
  displayName: COMPANY,
  deletable: true,
  fields: [
    // The CRM's id for the company: what names one arrival on `Company`.
    { fieldId: 'id', displayName: 'id', kind: 'string', writable: false, required: false },
    { fieldId: 'Name', displayName: 'Name', kind: 'string', writable: true, required: true },
    { fieldId: 'Description', displayName: 'Description', kind: 'string', writable: true, required: false },
    { fieldId: 'Report', displayName: 'Report', kind: 'file', writable: true, required: false },
    // How many times the company was written since it was created: an echo
    // of each write is an arrival of its own.
    { fieldId: 'Version', displayName: 'Version', kind: 'string', writable: false, required: false },
  ],
  references: [
    {
      fieldId: COMMENTS_EDGE,
      name: COMMENTS_EDGE,
      targetTypeId: COMMENT,
      cardinality: 'many',
      direction: 'outgoing',
      // People comment in the CRM; nothing is created along the thread.
      writable: false,
      // Listenable: the CRM reports each comment as it lands, so a wait is
      // woken, not polled. A comment's `Id` names it; the thread lists oldest first.
      listenable: true,
      identity: 'Id',
      sequenced: 'chronological',
    },
    {
      fieldId: APPROVALS_EDGE,
      name: APPROVALS_EDGE,
      targetTypeId: APPROVAL,
      cardinality: 'many',
      direction: 'outgoing',
      writable: false,
      // Announced as each decision is made, never listed.
      readable: false,
      listenable: true,
      identity: 'id',
    },
  ],
};

const NOTE_DESCRIPTOR = {
  typeId: NOTE,
  displayName: NOTE,
  fields: [
    // The CRM's id for the note: what names one arrival on `Note`.
    { fieldId: 'Id', displayName: 'Id', kind: 'string', writable: false, required: false },
    { fieldId: 'Text', displayName: 'Text', kind: 'string', writable: true, required: true },
    // The id of the company the note is about.
    { fieldId: 'Company', displayName: 'Company', kind: 'string', writable: true, required: true },
  ],
  references: [],
};

const APPROVAL_DESCRIPTOR = {
  typeId: APPROVAL,
  displayName: APPROVAL,
  fields: [
    { fieldId: 'id', displayName: 'id', kind: 'string', writable: false, required: false },
    { fieldId: 'Decision', displayName: 'Decision', kind: 'string', writable: false, required: false },
  ],
  references: [],
};

const COMMENT_DESCRIPTOR = {
  typeId: COMMENT,
  displayName: COMMENT,
  fields: [
    // The CRM's id for the comment: what names one arrival on a thread.
    { fieldId: 'Id', displayName: 'Id', kind: 'string', writable: false, required: false },
    { fieldId: 'Text', displayName: 'Text', kind: 'string', writable: false, required: false },
  ],
  references: [],
};

const METHODS = {
  manifest: () => ({
    protocolVersion: 2,
    // Arrivals on a root edge name no key: a host must speak 2.6 to read them.
    protocolMinor: 6,
    adapterType,
    supportedTriggers: ['webhook'],
    runtimeCapabilities: { traversal: { incoming: false, edgeProperties: false }, resources: false },
    methods: Object.keys(METHODS).filter((m) => m !== 'manifest' && (m !== 'runPeriodic' || periodicTask !== undefined)),
    ...(periodicTask !== undefined ? { periodic: [{ name: periodicTask, intervalSeconds: 3600 }] } : {}),
    ...(holdMs > 0 ? { hostLimits: true, limits: [{ scope: 'module', concurrent: 1 }] } : {}),
    ...(declaredSettings !== undefined ? { settings: declaredSettings } : {}),
  }),
  runPeriodic: () => ({}),
  listEntryPoints: () => [
    {
      typeId: COMPANY,
      displayName: COMPANY,
      scope: 'self-configured',
      writable: true,
      readable: false,
      // Each company created arrives on the root `Company`, at the connection's door.
      listenable: true,
      identity: 'id',
      version: 'Version',
      delivery: 'connection',
      description: 'A company. A listen on `Company` is delivered each one somebody creates in the CRM.',
    },
    {
      typeId: NOTE,
      displayName: NOTE,
      scope: 'self-configured',
      writable: true,
      readable: false,
      // Each note written arrives on the root `Note`, naming the company it is about.
      listenable: true,
      identity: 'Id',
      delivery: 'connection',
      attributes: true,
      description: 'A note about a company. A listen is delivered each one written, about its company.',
    },
    // Reached only along a company's edges; published so they are named.
    { typeId: COMMENT, displayName: COMMENT, scope: 'self-configured', writable: false, readable: false },
    { typeId: APPROVAL, displayName: APPROVAL, scope: 'self-configured', writable: false, readable: false },
  ],
  describe: ({ typeId }) => ({ [COMPANY]: COMPANY_DESCRIPTOR, [NOTE]: NOTE_DESCRIPTOR, [COMMENT]: COMMENT_DESCRIPTOR, [APPROVAL]: APPROVAL_DESCRIPTOR })[typeId] ?? null,
  resolveEntity: () => ({ candidates: [] }),
  // A company's field is read from what the CRM holds now, as a hosted
  // CRM's read is: a company renamed since it arrived reads its new name.
  getFieldValue: ({ position, fieldId }) => {
    const data = position?.identity?.data;
    const held = position?.recordType === COMPANY ? readState().companies.find((c) => c.externalId === position?.identity?.recordId) : undefined;
    if (held && Object.hasOwn(held.fields, fieldId)) return held.fields[fieldId];
    return data && typeof data === 'object' ? (data[fieldId] ?? null) : null;
  },
  // A company's thread, oldest first; nothing else is listed.
  getRelated: ({ position, fieldId }) => {
    if (fieldId !== COMMENTS_EDGE) return [];
    const company = position?.identity?.recordId;
    return readState()
      .comments.filter((c) => c.thread === company)
      .map((c) => ({ position: { adapterType, recordType: COMMENT, identity: { kind: 'stable', recordId: c.id, data: { Id: c.id, Text: c.Text } } } }));
  },
  createRecord: async ({ recordType, fields: written, mutationContext }, { budget } = {}) => {
    const fields = await withFileContents(written);
    const state = readState();
    if (recordType === NOTE) {
      const note = { id: `note-${state.notes.length + 1}`, Text: fields.Text, Company: fields.Company };
      state.notes.push(note);
      state.writes.push({ method: 'createRecord', recordType, externalId: note.id });
      // When the change the write follows happened, as the host stamped it.
      state.stamps.push({ externalId: note.id, occurredAt: mutationContext?.occurredAt });
      writeState(state);
      echo(() => noteArrival(note, new Date().toISOString()));
      return { adapterType, externalId: note.id, recordType, data: { Id: note.id, Text: note.Text, Company: note.Company } };
    }
    if (asksModel) {
      const response = await fetch(`${hostUrl}/api/public/adapter/${asksAs}/models`, {
        method: 'POST',
        headers: { 'content-type': 'application/json', authorization: `Bearer ${process.env.LF_HOST_TOKEN}` },
        body: JSON.stringify({ label: 'acme.name', system: 'Name it', userMessage: fields.Name, ...(budget !== undefined ? { budget } : {}) }),
      });
      const asked = { status: response.status, body: await response.json() };
      state.asked.push(asked);
      if (asked.body?.error?.kind === 'budget') {
        // Nothing is written: the ask comes before the company is made, and the run parks at its cap.
        writeState(state);
        throw new BudgetSpent(asked.body.error.message);
      }
    }
    if (probesDoors) state.probed.push(await probeDoors());
    const externalId = `company-${state.companies.length + 1}`;
    state.companies.push({ externalId, fields });
    state.writes.push({ method: 'createRecord', recordType, externalId });
    writeState(state);
    echo(() => companyEcho(externalId, fields, 0));
    // A comment armed for the next write lands on the company while the
    // write is still in flight: reported before this call answers.
    if (commentOnNextWrite !== undefined) {
      const text = commentOnNextWrite;
      commentOnNextWrite = undefined;
      await addComment(externalId, text);
    }
    // A write that landed only in part says so: each text becomes a warning on the run.
    const warnings = process.env.ACME_CRM_WRITE_WARNING;
    return { adapterType, externalId, recordType, data: { ...fields }, ...(warnings !== undefined && warnings !== '' ? { warnings: [warnings] } : {}) };
  },
  updateRecord: ({ externalId, recordType, fields }) => {
    const state = readState();
    const existing = state.companies.find((c) => c.externalId === externalId);
    if (!existing) return { notFound: true };
    existing.fields = { ...existing.fields, ...fields };
    state.writes.push({ method: 'updateRecord', recordType, externalId });
    writeState(state);
    const version = state.writes.filter((w) => w.method === 'updateRecord' && w.externalId === externalId).length;
    echo(() => companyEcho(externalId, existing.fields, version));
    return { adapterType, externalId, recordType, data: { ...existing.fields } };
  },
  // A record as it stands, so the host sends no write that changes nothing.
  readRecord: ({ recordType, externalId }) => {
    const state = readState();
    if (recordType === NOTE) {
      const note = state.notes.find((n) => n.id === externalId);
      return note ? { Id: note.id, Text: note.Text, Company: note.Company } : null;
    }
    const company = state.companies.find((c) => c.externalId === externalId && !c.deleted);
    return company ? { id: company.externalId, ...company.fields } : null;
  },
  // A delivery's companies are arrivals on `Company`; its comments, arrivals
  // on their threads: only those it carries, each named by its own id.
  preprocessInbound: ({ raw }) => ({
    events: [],
    arrivals: [
      ...(raw?.companies ?? []).map(companyArrival),
      ...(raw?.comments ?? []).map(({ id, thread, text }) => commentArrival({ id, thread, Text: text })),
    ],
  }),
  // The key each company's edge is waited on under; a company the CRM no
  // longer holds is gone, and nothing more arrives on it.
  awaitKeys: ({ edge, heads }) => {
    const keyOf = EDGE_KEYS[edge];
    if (!keyOf) throw new Error(`'${edge}' is not a listenable edge (only ${Object.keys(EDGE_KEYS).join(', ')})`);
    const state = readState();
    return heads.map(({ recordId }) => (holds(state, recordId) ? { key: keyOf(recordId) } : { gone: true }));
  },
};

// The comment `/dev/comment-on-next-write` armed for the next company written.
let commentOnNextWrite;

// Whether each write the CRM takes is reported back as an arrival
// (`/dev/echo-writes`): off unless a test turns it on.
let echoWrites = false;

/** A company written, as the arrival its echo reports: its version is how
 *  many times it was updated since it was created. */
function companyEcho(id, fields, version) {
  const arrival = companyArrival({ id, Name: fields.Name });
  return { ...arrival, version: String(version), landing: { ...arrival.landing, fields: { ...arrival.landing.fields, Version: String(version) } }, occurredAt: new Date().toISOString() };
}

/** Report `arrival()` once the write that made it has been answered, as a
 *  hosted CRM's webhook follows the write, when echoes are on. */
function echo(arrival) {
  if (!echoWrites) return;
  const reported = arrival();
  setImmediate(() => {
    push('wake', { arrivals: [reported] }).catch((error) => process.stderr.write(`acme_crm: echoing a write: ${error?.message ?? error}\n`));
  });
}

/** A comment on `company`'s thread, kept and reported as its arrival. */
async function addComment(company, text) {
  const state = readState();
  const comment = { id: `comment-${state.comments.length + 1}`, thread: company, Text: text };
  state.comments.push(comment);
  writeState(state);
  const arrived = await push('wake', { arrivals: [commentArrival(comment)] });
  return { id: comment.id, arrived };
}

// The credential the host calls with: the one this install holds, which a
// push to the host's doors presents back.
let hostCredential;

/** Push to one of the host's doors. */
async function push(door, body) {
  if (!hostUrl) throw new Error('LF_HOST_URL is not set: start this external under `listen-fire serve`');
  if (!hostCredential) throw new Error('the host has not called yet, so there is no credential to present');
  const response = await fetch(new URL(`/api/public/adapter/${adapterType}/${door}`, hostUrl), {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: hostCredential },
    body: JSON.stringify(body),
  });
  return { status: response.status, body: await response.json() };
}

// A user changes the CRM itself; the CRM tells the host.
const DEV_ROUTES = {
  '/dev/companies': async (body) => {
    if (typeof body?.Name !== 'string') return [400, { error: 'expected { Name }' }];
    const state = readState();
    const externalId = `company-${state.companies.length + 1}`;
    state.companies.push({ externalId, fields: { Name: body.Name } });
    writeState(state);
    const company = { id: externalId, Name: body.Name };
    const arrived = await push('wake', { arrivals: [companyArrival(company)] });
    return [200, { id: externalId, arrived }];
  },
  '/dev/comments': async (body) => {
    if (typeof body?.company !== 'string' || typeof body?.text !== 'string') return [400, { error: 'expected { company, text }' }];
    return [200, await addComment(body.company, body.text)];
  },
  // Each write the CRM takes from now is reported back as an arrival.
  '/dev/echo-writes': async (body) => {
    if (typeof body?.on !== 'boolean') return [400, { error: 'expected { on }' }];
    echoWrites = body.on;
    return [200, { echoWrites }];
  },
  // The next company written gets this comment while its write is in flight.
  '/dev/comment-on-next-write': async (body) => {
    if (typeof body?.text !== 'string') return [400, { error: 'expected { text }' }];
    commentOnNextWrite = body.text;
    return [200, { armed: body.text }];
  },
  // A decision on a company, and with `also` a second one: both reported in
  // one push, in that order.
  '/dev/approvals': async (body) => {
    if (typeof body?.company !== 'string' || typeof body?.decision !== 'string') return [400, { error: 'expected { company, decision, also? }' }];
    const state = readState();
    const decisions = [body.decision, ...(typeof body.also === 'string' ? [body.also] : [])];
    const approvals = decisions.map((Decision, i) => ({ id: `approval-${state.approvals.length + i + 1}`, company: body.company, Decision }));
    state.approvals.push(...approvals);
    writeState(state);
    const arrived = await push('wake', { arrivals: approvals.map(approvalArrival) });
    return [200, { ids: approvals.map((a) => a.id), arrived }];
  },
  // A company deleted: reported as gone on its edges; a wait on them keeps waiting.
  '/dev/companies/delete': async (body) => {
    if (typeof body?.company !== 'string') return [400, { error: 'expected { company }' }];
    const state = readState();
    const company = state.companies.find((c) => c.externalId === body.company && !c.deleted);
    if (!company) return [404, { error: `no company ${body.company}` }];
    company.deleted = true;
    writeState(state);
    const arrived = await push('wake', { arrivals: Object.entries(EDGE_KEYS).map(([edge, keyOf]) => ({ edge, key: keyOf(body.company), gone: true })) });
    return [200, { deleted: body.company, arrived }];
  },
};

// A file arrives as a descriptor whose bytes the host exposed at a URL (they
// cannot ride the JSON envelope): fetch them, and keep their text.
async function withFileContents(fields) {
  const out = {};
  for (const [name, value] of Object.entries(fields ?? {})) {
    if (value && typeof value === 'object' && value.__brand === 'FileRef' && typeof value.url === 'string') {
      const res = await fetch(value.url);
      out[name] = { name: value.name ?? null, contentType: value.contentType ?? null, text: await res.text() };
    } else out[name] = value;
  }
  return out;
}

function send(res, status, body) {
  res.writeHead(status, { 'content-type': 'application/json' });
  res.end(JSON.stringify(body));
}

/** Takes this call's place at the host's limits door, then holds it `holdMs` without releasing it. */
async function holdingAPlace({ url, ticket }) {
  const asked = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json', authorization: `Bearer ${ticket}` }, body: JSON.stringify({ op: 'acquire' }) });
  const grant = await asked.json();
  if (grant.outcome !== 'granted') throw new Error(`the limits door did not grant a place: ${JSON.stringify(grant)}`);
  await new Promise((done) => setTimeout(done, holdMs));
}

/** The host's models door refused an ask past the run's budget. */
class BudgetSpent extends Error {}

const server = createServer((req, res) => {
  let body = '';
  req.on('data', (chunk) => (body += chunk));
  req.on('end', async () => {
    if (req.method === 'GET' && req.url === '/dev/state') return send(res, 200, readState());
    if (req.method !== 'POST') return send(res, 404, { error: 'not found' });
    const dev = DEV_ROUTES[req.url ?? ''];
    if (dev) {
      try {
        const [status, answer] = await dev(body ? JSON.parse(body) : {});
        return send(res, status, answer);
      } catch (error) {
        return send(res, 500, { error: String(error?.message ?? error) });
      }
    }
    // The host hands the install's credential on every call; this CRM only
    // asks that one is there.
    if (!/^Bearer \S+/.test(req.headers.authorization ?? '')) {
      return send(res, 200, { ok: false, error: { code: 'unauthorized', message: 'no credential', retryable: false } });
    }
    hostCredential = req.headers.authorization;
    try {
      const { method, params, hostLimits, budget, settings } = JSON.parse(body);
      const handler = METHODS[method];
      if (!handler) {
        return send(res, 200, { ok: false, error: { code: 'method_not_found', message: method, retryable: false } });
      }
      if (declaredSettings !== undefined && method === 'createRecord') {
        const state = readState();
        state.settingsSent.push(settings ?? null);
        writeState(state);
      }
      if (holdMs > 0 && method === 'createRecord' && hostLimits) await holdingAPlace(hostLimits);
      send(res, 200, { ok: true, result: await handler(params ?? {}, { budget }) });
    } catch (error) {
      if (error instanceof BudgetSpent) return send(res, 200, { ok: false, error: { code: 'budget_spent', message: error.message, retryable: false } });
      send(res, 200, { ok: false, error: { code: 'internal', message: String(error?.message ?? error), retryable: false } });
    }
  });
});

server.listen(port, '127.0.0.1', () => {
  // The host reads the bound port from this line; a developer (or a test)
  // driving the dev routes reads it beside the state file.
  const bound = server.address().port;
  if (statePath) writeFileSync(join(dirname(statePath), 'port'), String(bound));
  process.stdout.write(`listening ${bound}\n`);
});
