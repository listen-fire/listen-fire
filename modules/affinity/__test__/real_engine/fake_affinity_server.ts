// The deal sync's fake Affinity on a real port, so `listen-fire run` can drive the
// module through the real engine and its requests can be counted.
//
//   node --require tsx/cjs fake_affinity_server.ts <plan.json> <requests.log>
//
// `plan.json` seeds the workspace: { owners: [email…], deals: [{ name, host,
// founders: [{ first, last, linkedin }], seed: "synced" | "empty-field" | "new",
// portfolio?: { dealCreated, ownership } }], portfolio?: true }: with `portfolio`
// the workspace has a second list, and a deal naming one sits on it too. With
// `twinPersons` each organization has a person of the same id, as Affinity's
// separately numbered records can. With `opportunityList` the workspace has an
// opportunity list, `Deals`, holding an opportunity for each seeded company.
// With `founderEmails` each seeded deal's first founder holds those addresses,
// the first one primary. With `personList` the workspace has a person list,
// `Contacts`, holding each seeded founder. With `history` the first seeded deal's
// organization, founder and opportunity (the opportunity list is then on too) carry
// a note and its reply, a file, a reminder, a meeting and a relationship strength.
// `organisations` and `people` are further records of
// the workspace, after the deals: two records of one name, say. With
// `valueFields` the workspace has the company fields Stage (350), Headcount (351)
// and Founded (352), and `heldValues` gives a company of the workspace, by name,
// a value on one of them. With
// `personLocation` a person has a location field, `Based in`. With
// `withoutReferenceFields` the workspace has no field that points at a person or
// an organization.
// Every request is appended to `requests.log`, one `METHOD /path?query` a line.
// A `POST /entity-files` is answered here, and what it carried is appended to
// `requests.log.uploads`, one JSON object a line: the parent's key and id, the
// file part's name, type and byte count, and the form's declared and actual length.
// It prints `listening on <port>` once it is up.

import { appendFileSync, readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';

import { CONTACTS_LIST, FakeAffinity, seedDealsEntry, seedPortfolioEntry, seedSyncedDeal, seedWorkspace } from '../deal_sync_fixture';

interface PlanFounder {
  first: string;
  last: string;
  linkedin: string;
}
interface Plan {
  owners: string[];
  deals: Array<{
    name: string;
    host: string;
    founders: PlanFounder[];
    seed: 'synced' | 'empty-field' | 'new';
    portfolio?: { dealCreated: string; ownership: string };
  }>;
  portfolio?: boolean;
  twinPersons?: boolean;
  /** An opportunity list, `Deals`, with each seeded company's opportunity on it. */
  opportunityList?: boolean;
  founderEmails?: string[];
  organisations?: Array<{ name: string; domain?: string }>;
  people?: Array<{ first: string; last: string; email?: string }>;
  personLocation?: boolean;
  withoutReferenceFields?: boolean;
  personList?: boolean;
  history?: boolean;
  valueFields?: boolean;
  heldValues?: Array<{ organisation: string; fieldId: number; value: unknown }>;
}

const [planFile, logFile] = process.argv.slice(2);
const plan = JSON.parse(readFileSync(planFile, 'utf8')) as Plan;

const fake = new FakeAffinity({ portfolio: plan.portfolio, opportunityList: plan.opportunityList || plan.history, personList: plan.personList, valueFields: plan.valueFields, personLocation: plan.personLocation, withoutReferenceFields: plan.withoutReferenceFields });
const { owners } = seedWorkspace(fake, plan.owners);
let history = false;
for (const deal of plan.deals) {
  if (deal.seed === 'new') continue;
  const seeded = seedSyncedDeal(fake, owners, { ...deal, founder: deal.founders[0] }, { emptyDealSource: deal.seed === 'empty-field' });
  if (plan.founderEmails) Object.assign(seeded.founder, { primary_email: plan.founderEmails[0] ?? null, emails: plan.founderEmails });
  if (deal.portfolio) seedPortfolioEntry(fake, seeded, deal.portfolio);
  if (plan.opportunityList || plan.history) {
    const { opportunity } = seedDealsEntry(fake, { name: `${deal.name} — Seed`, orgId: seeded.org.id, stage: 'Sourced' });
    if (plan.history && !history) {
      history = true;
      fake.history({ organizationId: seeded.org.id, personId: seeded.founder.id, opportunityId: opportunity.id, internalId: owners[0].id });
    }
  }
  if (plan.personList) fake.entry(seeded.founder.id, CONTACTS_LIST.id);
}
for (const org of plan.organisations ?? []) fake.org(org);
for (const person of plan.people ?? []) fake.person(person);
for (const held of plan.heldValues ?? []) {
  const org = [...fake.orgs.values()].find((o) => o.name === held.organisation);
  if (!org) throw new Error(`heldValues: no organisation named ${held.organisation}`);
  fake.value({ fieldId: held.fieldId, entityId: org.id, entityType: 1, value: held.value });
}
if (plan.twinPersons) {
  for (const org of [...fake.orgs.values()]) {
    fake.persons.set(org.id, { id: org.id, first_name: 'Twin', last_name: org.name, primary_email: null, emails: [], organization_ids: [] });
  }
}
fake.install();
const answer = global.fetch;

/** What a multipart form carried, by reading it as bytes (latin1 keeps one character a byte). */
function describedUpload(request: { contentType: string; contentLength: string | undefined; body: Buffer }): Record<string, unknown> {
  const boundary = /boundary=(.+)$/.exec(request.contentType)?.[1] ?? '';
  const parts = request.body.toString('latin1').split(`--${boundary}`).slice(1, -1);
  const upload: Record<string, unknown> = { declaredLength: request.contentLength === undefined ? null : Number(request.contentLength), bodyBytes: request.body.length };
  for (const part of parts) {
    const [head, ...rest] = part.slice(2).split('\r\n\r\n');
    const value = rest.join('\r\n\r\n').replace(/\r\n$/, '');
    const name = /name="([^"]*)"/.exec(head)?.[1];
    const filename = /filename="([^"]*)"/.exec(head)?.[1];
    if (filename !== undefined) Object.assign(upload, { filename, contentType: /Content-Type: (.*)/.exec(head)?.[1], partBytes: value.length, partText: Buffer.from(value, 'latin1').toString('utf8') });
    else if (name !== undefined) upload[name] = value;
  }
  return upload;
}

const server = createServer((req, res) => {
  const chunks: Buffer[] = [];
  req.on('data', (chunk: Buffer) => chunks.push(chunk));
  req.on('end', () => {
    const raw = Buffer.concat(chunks);
    const body = raw.toString();
    void (async () => {
      // The movement's change log goes to Slack; this answers it as an empty
      // workspace with the log channel in it, and none of it is Affinity's.
      if (req.url?.startsWith('/slack/')) {
        res.writeHead(200, { 'content-type': 'application/json' });
        res.end(JSON.stringify({ ok: true, channels: [{ id: 'C1', name: 'auto-affinity-log', is_member: true }], ts: '1.0', channel: 'C1', response_metadata: {} }));
        return;
      }
      if (req.method === 'POST' && req.url === '/entity-files') {
        appendFileSync(logFile, 'POST /entity-files\n');
        const upload = describedUpload({ contentType: req.headers['content-type'] ?? '', contentLength: req.headers['content-length'], body: raw });
        appendFileSync(`${logFile}.uploads`, `${JSON.stringify(upload)}\n`);
        res.writeHead(200, { 'content-type': 'application/json' });
        res.end(JSON.stringify({ id: 9001, name: upload.filename ?? '', size: upload.partBytes ?? 0, created_at: '2026-01-01T00:00:00.000Z' }));
        return;
      }
      const url = `http://fake.affinity${req.url ?? '/'}`;
      const before = fake.requests.length;
      const response = await answer(url, { method: req.method, ...(body ? { body } : {}) });
      for (const request of fake.requests.slice(before)) appendFileSync(logFile, `${request}\n`);
      res.writeHead(response.status, { 'content-type': 'application/json' });
      res.end(await response.text());
    })();
  });
});
server.listen(Number(process.env.PORT ?? 0), '127.0.0.1', () => {
  process.stdout.write(`listening on ${(server.address() as AddressInfo).port}\n`);
});
