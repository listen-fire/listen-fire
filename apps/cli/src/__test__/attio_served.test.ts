// `@lf/attio` built as a WebAssembly component, through the built listen-fire, against the shared fake Attio
// (packages/fake-channels). A 5 MiB file on one company is copied to another (downloaded through Attio's redirect to a
// signed link, stored by the host, then uploaded as a multipart part), and copied onto its own company, where Attio
// refuses the name and the whole file is sent again under the next name. The fake keeps what it is sent, and each copy
// is compared by SHA-256. A second program reads a small file's text. The fake's signed link refuses a request that
// carries Authorization, so a download that sent the token to the link would fail.

import './no_module_process';

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { attioProject, createRecord, fakeChannels, records, valueOf } from './attio_fixture';
import { lf } from './interactive';
import { within } from './step_helpers';

const SIZE = 5 * 1024 * 1024;

/** Byte i of the file: a pattern no shorter or reordered copy matches. */
const BYTES = Buffer.from(Uint8Array.from({ length: SIZE }, (_, i) => (i * 7 + Math.floor(i / 251)) % 256));
const EXPECTED = createHash('sha256').update(BYTES).digest('hex');

const copy = (movement: string, target: string) => `crm = connect \`@lf/attio\` using henry_attio

function ${movement}(run: <manual-[:Invocations]->>) {
  source = only(crm-[c:Companies WHERE c.Name == "Source Co"]->-[f:Files]->)
  if (source == null) { fail("no file on Source Co") }
  target = only(crm-[c:Companies WHERE c.Name == "${target}"]->)
  if (target == null) { fail("no company ${target}") }
  write target-[:Files]-> { File: source.File }
}

listen to manual-[:Invocations]-> fire ${movement}
`;

/** A file put on a record in the fake as a person uploads it in Attio. */
async function attach(fakeUrl: string, file: { recordId: string; name: string; bytes: Buffer; contentType?: string }): Promise<void> {
  const form = new FormData();
  form.append('file', new Blob([file.bytes], { type: file.contentType ?? 'application/octet-stream' }), file.name);
  form.append('object', 'companies');
  form.append('record_id', file.recordId);
  const sent = await fetch(`${fakeUrl}/attio/v2/files/upload`, { method: 'POST', body: form });
  assert.equal(sent.status, 200, await sent.clone().text());
}

const READ = `crm = connect \`@lf/attio\` using henry_attio

function read_file(run: <manual-[:Invocations]->>) {
  source = only(crm-[c:Companies WHERE c.Name == "Text Co"]->-[f:Files]->)
  if (source == null) { fail("no file on Text Co") }
  write crm-[:Companies]-> { Name: "Read \${File.read(source.File)}" }
}

listen to manual-[:Invocations]-> fire read_file
`;

interface StoredFile {
  name: string;
  object: string;
  record_id: string;
  body_base64?: string;
}

async function storedFiles(fakeUrl: string): Promise<StoredFile[]> {
  const rows: unknown = await (await fetch(`${fakeUrl}/admin/attio/file/state`)).json();
  assert.ok(Array.isArray(rows));
  return rows.map((row: unknown) => {
    const data: unknown = typeof row === 'object' && row !== null ? Reflect.get(row, 'data') ?? row : undefined;
    assert.ok(typeof data === 'object' && data !== null, `a file row: ${JSON.stringify(row)}`);
    return {
      name: String(Reflect.get(data, 'name')),
      object: String(Reflect.get(data, 'object')),
      record_id: String(Reflect.get(data, 'record_id')),
      ...(typeof Reflect.get(data, 'body_base64') === 'string' ? { body_base64: String(Reflect.get(data, 'body_base64')) } : {}),
    };
  });
}

const shaOf = (file: StoredFile | undefined): string | undefined => (file?.body_base64 === undefined ? undefined : createHash('sha256').update(Buffer.from(file.body_base64, 'base64')).digest('hex'));

test('Attio as a component: a 5 MiB file is copied to another record, and onto its own record under the next name, with the same bytes', { timeout: 10 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    // The component is built from the module's sources, as `pnpm build:component` does.
    execFileSync(process.execPath, [join(__dirname, '../../../../packages/module-kit/component/build.mjs')], { cwd: join(__dirname, '../../../../modules/attio'), stdio: 'inherit' });
    const { dir } = await attioProject(fake, 'attio-served');
    assert.match(readFileSync(join(dir, 'externals/attio/lf-external.yaml'), 'utf8'), /^component:/m, 'Attio is installed as a component');

    const source = await createRecord(fake, 'companies', { name: 'Source Co' });
    await createRecord(fake, 'companies', { name: 'Target Co' });
    await attach(fake.url, { recordId: source.id.record_id, name: 'big.bin', bytes: BYTES });

    writeFileSync(join(dir, 'movements', 'copy_over.mvt'), copy('copy_over', 'Target Co'));
    writeFileSync(join(dir, 'movements', 'copy_onto_itself.mvt'), copy('copy_onto_itself', 'Source Co'));
    const checked = await within('check', lf(dir, ['check']).done);
    assert.equal(checked.code, 0, checked.out);

    const over = await within('run copy_over', lf(dir, ['run', 'copy_over']).done, 5 * 60_000);
    assert.equal(over.code, 0, over.out);
    const target = (await records(fake, 'companies')).find((record) => valueOf(record, 'name') === 'Target Co');
    assert.ok(target !== undefined);
    const onTarget = (await storedFiles(fake.url)).filter((file) => file.record_id === target.id.record_id && file.name === 'big.bin');
    assert.equal(onTarget.length, 1, 'the file is on the other company');
    assert.equal(shaOf(onTarget[0]), EXPECTED, 'the other company holds the same bytes');

    const onto = await within('run copy_onto_itself', lf(dir, ['run', 'copy_onto_itself']).done, 5 * 60_000);
    assert.equal(onto.code, 0, onto.out);
    const onSource = (await storedFiles(fake.url)).filter((file) => file.record_id === source.id.record_id);
    assert.deepEqual(onSource.map((file) => file.name).sort(), ['big (1).bin', 'big.bin'], 'the taken name was refused and the file sent again under the next');
    assert.deepEqual(onSource.map(shaOf), [EXPECTED, EXPECTED], 'both hold the same bytes');
  } finally {
    await fake.stop();
  }
});

test('Attio as a component: a file read back is the text Attio holds', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    execFileSync(process.execPath, [join(__dirname, '../../../../packages/module-kit/component/build.mjs')], { cwd: join(__dirname, '../../../../modules/attio'), stdio: 'inherit' });
    const { dir } = await attioProject(fake, 'attio-served-read');
    const text = await createRecord(fake, 'companies', { name: 'Text Co' });
    await attach(fake.url, { recordId: text.id.record_id, name: 'hello.txt', bytes: Buffer.from('Hello Attio'), contentType: 'text/plain' });
    writeFileSync(join(dir, 'movements', 'read_file.mvt'), READ);
    const checked = await within('check', lf(dir, ['check']).done);
    assert.equal(checked.code, 0, checked.out);

    const read = await within('run read_file', lf(dir, ['run', 'read_file']).done, 5 * 60_000);
    assert.equal(read.code, 0, read.out);
    const names = (await records(fake, 'companies')).map((record) => valueOf(record, 'name'));
    assert.ok(names.includes('Read Hello Attio'), `the company named from the file's text: ${JSON.stringify(names)}`);
  } finally {
    await fake.stop();
  }
});

test('the module under test is built as a component that declares files', () => {
  const manifest: unknown = JSON.parse(readFileSync(join(__dirname, '../../../../modules/attio/package.json'), 'utf8'));
  const lfBlock = typeof manifest === 'object' && manifest !== null ? Reflect.get(manifest, 'lf') : undefined;
  assert.equal(typeof lfBlock === 'object' && lfBlock !== null ? Reflect.get(lfBlock, 'component') : undefined, 'dist/attio.wasm');
  assert.deepEqual(typeof lfBlock === 'object' && lfBlock !== null ? Reflect.get(lfBlock, 'capabilities') : undefined, ['files']);
});
