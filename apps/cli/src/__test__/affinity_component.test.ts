// `@lf/affinity` run as the WebAssembly component it ships (modules/affinity,
// dist/affinity.wasm, built before the tests, never by them), through the
// built listen-fire, against the fake Affinity: a read, the host rule of a
// domain (the public suffix list is in the component), a file sent as one
// multipart part with its length declared. A file with no length is proved in
// the module's own tests: no program makes one without a second module. A
// request to a host outside `lf.reaches` is not driven here: the host lends a
// credential's `baseUrl` as the module's own origin, so Affinity sends nowhere else.

import './no_module_process';
import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { affinityProject, fakeAffinity } from './affinity_fixture';
import { lf } from './example';

const WASM_PATH = resolve(__dirname, '../../../../modules/affinity/dist/affinity.wasm');

const movement = (body: string) => `import { affinity } from adapters
import { Affinity } from credentials

crm = connect affinity using Affinity

function \`Deal Date\` (run: <manual-[:Invocations]->>) {
${body}
}
listen to manual-[:Invocations]-> fire \`Deal Date\`
`;

const fakeDir = () => mkdtempSync(join(tmpdir(), 'lf-affinity-fake-'));
const posts = (requests: string[], path: string) => requests.filter((r) => r.startsWith(`POST ${path}`)).length;

test('the project runs Affinity as its component', () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/affinity build:component`);
});

test('a read of organizations answers the workspace\'s one company', async () => {
  const fake = await fakeAffinity(fakeDir());
  try {
    const dir = affinityProject(fake, movement('  return count(crm-[:Organization]->)'));
    assert.match(readFileSync(join(dir, 'externals/affinity/lf-external.yaml'), 'utf8'), /^component: "@lf\/affinity"$/m);
    const ran = lf(dir, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    assert.match(ran.out, /returned 1\b/);
  } finally {
    await fake.stop();
  }
});

test('a domain on x.github.io does not find the company that holds y.github.io', async () => {
  const fake = await fakeAffinity(fakeDir(), { organisations: [{ name: 'Y Pages', domain: 'y.github.io' }] });
  try {
    const dir = affinityProject(fake, movement('  write crm-[:Organization]-> { Name: "X Pages", Domain: "https://x.github.io" }'));
    const ran = lf(dir, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    assert.match(ran.out, /create affinity Organization/);
    assert.equal(posts(fake.requests(), '/organizations'), 1, fake.requests().join('\n'));
  } finally {
    await fake.stop();
  }
});

test('a file is sent as one POST /entity-files whose part is as long as the file', async () => {
  const fake = await fakeAffinity(fakeDir());
  try {
    const text = 'Quarterly notes, with a dash – and é.\n';
    const dir = affinityProject(fake, movement(`  company = match crm-[:Organization]-> { unique by (Domain), Domain: "veltha.example" }
  if (company == null) { fail("no company") }
  write company-[:Files]-> { File: File.from("${text.replace(/\n/g, '\\n')}", "text") }`));
    const ran = lf(dir, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    assert.equal(posts(fake.requests(), '/entity-files'), 1, fake.requests().join('\n'));
    const [upload] = fake.uploads();
    assert.equal(upload.organization_id, '5003');
    assert.equal(upload.partBytes, Buffer.byteLength(text));
    assert.equal(upload.partText, text);
    assert.equal(upload.declaredLength, upload.bodyBytes);
  } finally {
    await fake.stop();
  }
});

test('check refuses a read of a custom reference field, and a write of one lands', async () => {
  const fake = await fakeAffinity(fakeDir());
  try {
    const read = affinityProject(
      fake,
      movement(`  company = match crm-[:Organization]-> { unique by (Domain), Domain: "veltha.example" }
  if (company == null) { fail("no company") }
  return count(company-[:Founders]->)`),
    );
    const checked = lf(read, 'check');
    assert.notEqual(checked.code, 0, checked.out);
    assert.match(checked.out, /MOV_WRITE_ONLY_EDGE/);
    assert.match(checked.out, /write-only/);

    const write = affinityProject(
      fake,
      movement(`  company = match crm-[:Organization]-> { unique by (Domain), Domain: "veltha.example" }
  if (company == null) { fail("no company") }
  write company-[:Founders]-> { \`First name\`: "Grace", \`Last name\`: "Hopper" }`),
    );
    const written = lf(write, 'check');
    assert.equal(written.code, 0, written.out);
    const ran = lf(write, 'run', 'Deal Date');
    assert.equal(ran.code, 0, ran.out);
    assert.equal(posts(fake.requests(), '/persons'), 1, fake.requests().join('\n'));
    assert.ok(fake.requests().some((r) => r.startsWith('POST /field-values')), fake.requests().join('\n'));
  } finally {
    await fake.stop();
  }
});
