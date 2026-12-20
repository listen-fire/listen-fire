// `@lf/affinity` run as the WebAssembly component it ships (modules/affinity,
// dist/affinity.wasm; build it before the tests). The fake Affinity (modules/affinity/__test__/real_engine), serving a Master
// Deals List and a Portfolio list (and, asked, an opportunity list, Deals), as
// a child process on a free port; a project connecting to it; and a delivery
// signed as Affinity signs it.

import './no_module_process';
import { spawn, type ChildProcess } from 'node:child_process';
import { createHmac } from 'node:crypto';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { RELEASE } from './release';

const AFFINITY = join(resolve(__dirname, '../../../..'), 'modules/affinity');

/** What one `POST /entity-files` carried (the fake reads the form as bytes). */
export interface FakeUpload {
  organization_id?: string;
  person_id?: string;
  filename: string;
  contentType: string;
  partBytes: number;
  partText: string;
  /** The form's `Content-Length` header, and the bytes the fake counted. */
  declaredLength: number | null;
  bodyBytes: number;
}

export interface Fake {
  url: string;
  requests(): string[];
  uploads(): FakeUpload[];
  stop(): Promise<void>;
}

export interface FakeAffinityOptions {
  twinPersons?: boolean;
  opportunityList?: boolean;
  founderEmails?: string[];
  /** Further workspace records, after the seeded deal. */
  organisations?: Array<{ name: string; domain?: string }>;
  people?: Array<{ first: string; last: string; email?: string }>;
  /** A person location field, `Based in`. */
  personLocation?: boolean;
  /** The company fields Stage, Headcount and Founded, and a value a company holds on one. */
  valueFields?: boolean;
  heldValues?: Array<{ organisation: string; fieldId: number; value: unknown }>;
}

export async function fakeAffinity(dir: string, options: FakeAffinityOptions = {}): Promise<Fake> {
  const plan = join(dir, 'plan.json');
  const log = join(dir, 'requests.log');
  writeFileSync(
    plan,
    JSON.stringify({
      owners: ['daria@project-a.vc'],
      portfolio: true,
      ...options,
      deals: [
        {
          name: 'Veltha',
          host: 'veltha.example',
          founders: [{ first: 'Ada', last: 'Veltha', linkedin: 'https://www.linkedin.com/in/ada-veltha' }],
          seed: 'synced',
          portfolio: { dealCreated: '2026-05-01T00:00:00.000Z', ownership: '12%' },
        },
      ],
    }),
  );
  writeFileSync(log, '');
  const child: ChildProcess = spawn(process.execPath, ['--require', require.resolve('tsx/cjs'), join(AFFINITY, '__test__/real_engine/fake_affinity_server.ts'), plan, log], {
    cwd: AFFINITY,
    env: { ...process.env, PORT: '0' },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const exited = new Promise<void>((done) => child.once('exit', () => done()));
  const port = await new Promise<string>((found, failed) => {
    createInterface({ input: child.stdout! }).on('line', (line) => {
      const listening = /listening on (\d+)/.exec(line)?.[1];
      if (listening !== undefined) found(listening);
    });
    void exited.then(() => failed(new Error('the fake Affinity exited before listening')));
  });
  return {
    url: `http://127.0.0.1:${port}`,
    requests: () => readFileSync(log, 'utf8').split('\n').filter((l) => l !== ''),
    uploads: () => (existsSync(`${log}.uploads`) ? readFileSync(`${log}.uploads`, 'utf8').split('\n').filter((l) => l !== '').map((l) => JSON.parse(l) as FakeUpload) : []),
    stop: async () => (child.kill('SIGTERM'), exited),
  };
}

export const AFFINITY_SIGNING_KEY = 'affinity-signing-key';

/** A project with one movement file connecting to the fake as `Affinity`. */
export function affinityProject(fake: Fake, movement: string, lfYaml = ''): string {
  const dir = mkdtempSync(join(tmpdir(), 'lf-affinity-'));
  writeFileSync(join(dir, 'lf.yaml'), `engine: ${RELEASE}\nmovements: movements\nexternals: externals\n${lfYaml}`);
  mkdirSync(join(dir, 'externals/affinity'), { recursive: true });
  writeFileSync(join(dir, 'externals/affinity/lf-external.yaml'), `name: affinity\ncomponent: "@lf/affinity"\n`);
  mkdirSync(join(dir, '.lf'));
  writeFileSync(join(dir, '.lf/secrets.yaml'), `Affinity:\n  module: affinity\n  credential: affinity\n  apiKey: test-key\n  baseUrl: ${fake.url}\n  webhook_secret: ${AFFINITY_SIGNING_KEY}\n`);
  chmodSync(join(dir, '.lf/secrets.yaml'), 0o600);
  mkdirSync(join(dir, 'movements'));
  writeFileSync(join(dir, 'movements/deal_date.mvt'), movement);
  return dir;
}

/** One Affinity delivery, signed with the account's key as Affinity signs it. */
export async function deliverAffinity(url: string, type: string, body: Record<string, unknown>): Promise<{ status: number; text: string }> {
  const raw = JSON.stringify({ type, body, sent_at: Math.floor(Date.now() / 1000) });
  const answer = await fetch(url, {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'x-affinity-webhook-signature': createHmac('sha256', AFFINITY_SIGNING_KEY).update(raw).digest('hex') },
    body: raw,
  });
  return { status: answer.status, text: await answer.text() };
}
