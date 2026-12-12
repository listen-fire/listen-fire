// `@lf/pdf` run as the WebAssembly component it ships (modules/pdf,
// dist/pdf.wasm), through the built listen-fire: `pdf.render` called by a
// program, each answer read back with `listen-fire runs show` and the stored
// file read from the project. The same programs run against the module served
// as a Node process must store the same bytes.

import './no_module_process';
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf } from './interactive';
import { ok } from './step_helpers';
import { renderPlainTextPdf } from '../../../../modules/pdf/plain_text_pdf';

const PDF = resolve(__dirname, '../../../../modules/pdf');
const WASM_PATH = join(PDF, 'dist/pdf.wasm');
const SERVE_MODULE = resolve(__dirname, '../../node_modules/.bin/serve-module');

const work = mkdtempSync(join(tmpdir(), 'lf-pdf-component-'));
after(() => rmSync(work, { recursive: true, force: true }));

/** About a megabyte of PDF: a call's whole answer is one string, so size is worth one run in the test. */
const LONG = Array.from({ length: 12_000 }, (_, i) => `line ${i}: the quick brown fox jumps over the lazy dog, café`).join('\\n');

const PROGRAMS: Record<string, { text: string; source: string }> = {
  plain: { text: 'Quarterly update\ncafé (draft)', source: 'pdf.render("Quarterly update\\ncafé (draft)")' },
  options: { text: 'Letter page', source: 'pdf.render("Letter page", { pageSize: "letter", margin: 30, name: "Q3 report" })' },
  unicode: { text: 'Vireo 東京', source: 'pdf.render("Vireo 東京")' },
  long: { text: LONG.replaceAll('\\n', '\n'), source: `pdf.render("${LONG}")` },
  bad: { text: '', source: 'pdf.render("x", { margin: 5000 })' },
};

function programText(name: string, source: string): string {
  return `import { \`@lf/pdf\` as pdf } from plugins

function ${name}(run: <manual-[:Invocations]->>) {
  return ${source}
}

listen to manual-[:Invocations]-> fire ${name}
`;
}

interface Shown {
  run?: {
    status?: string;
    error?: unknown;
    returned?: { value?: { name?: string; contentType?: string; size?: number; source?: { handle?: string } } };
    trace?: Array<{ kind?: string; plugin?: string; code?: string; message?: string }>;
  };
}

async function shown(dir: string, movement: string): Promise<{ record: Shown; out: string }> {
  const runs = await ok('runs', lf(dir, ['runs']));
  const id = runs.trim().split('\n').find((line) => line.includes(`${movement}:${movement}`))?.split(' ')[0];
  assert.ok(id !== undefined, `no run of ${movement}:\n${runs}`);
  const out = await ok('runs show', lf(dir, ['runs', 'show', id, '--json']));
  return { record: JSON.parse(out) as Shown, out };
}

/** The bytes the run stored for the file it returned. */
function stored(dir: string, record: Shown): Buffer {
  const handle = record.run?.returned?.value?.source?.handle ?? '';
  assert.match(handle, /^lf-files:/, JSON.stringify(record.run?.returned));
  return readFileSync(join(dir, '.lf/files', handle.slice('lf-files:'.length)));
}

async function project(name: string, served: boolean): Promise<string> {
  await ok('init', lf(work, ['init', name]));
  const dir = join(work, name);
  if (served) {
    mkdirSync(join(dir, 'externals/pdf'), { recursive: true });
    writeFileSync(join(dir, 'externals/pdf/lf-external.yaml'), `name: pdf\nkind: plugin\nmodule: ${JSON.stringify(PDF)}\n`);
  } else {
    await ok('connect', lf(dir, ['connect', '@lf/pdf', '--yes']));
    assert.match(readFileSync(join(dir, 'externals/pdf/lf-external.yaml'), 'utf8'), /^component: "@lf\/pdf"$/m, 'connect installs pdf as its component');
  }
  for (const [movement, { source }] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${movement}.mvt`), programText(movement, source));
  assert.match(await ok('check', lf(dir, ['check'], { env: served ? { LF_SERVE_MODULE: SERVE_MODULE } : {} })), /0 error\(s\)/);
  return dir;
}

test('@lf/pdf as its WebAssembly component: pdf.render answers a real PDF, warns, refuses, and stores the bytes the served module does', { timeout: 5 * 60_000 }, async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/pdf build:component`);
  const component = await project('component', false);
  const servedEnv = { LF_SERVE_MODULE: SERVE_MODULE };
  const served = await project('served', true);

  const answers: Record<string, Buffer> = {};
  for (const name of ['plain', 'options', 'unicode', 'long']) {
    await ok(`run ${name}`, lf(component, ['run', name]));
    const { record, out } = await shown(component, name);
    assert.equal(record.run?.status, 'completed', out);
    const file = record.run?.returned?.value;
    assert.equal(file?.contentType, 'application/pdf', out);
    assert.deepEqual(record.run?.trace?.filter((e) => e.kind === 'plugin').map((e) => e.plugin), ['@lf/pdf/render'], out);
    const bytes = stored(component, record);
    const raw = bytes.toString('latin1');
    assert.equal(file?.size, bytes.length, out);
    assert.ok(raw.startsWith('%PDF-1.4\n'), 'starts as a PDF');
    assert.ok(raw.endsWith('%%EOF\n'), 'ends as a PDF');
    // The module's own writer, run here in Node, for the same text and layout.
    const layout = name === 'options' ? { pageSize: 'letter' as const, margin: 30 } : undefined;
    const expected = Buffer.from(renderPlainTextPdf(PROGRAMS[name]?.text ?? '', layout).bytes);
    assert.ok(bytes.equals(expected), `${name}: the component's bytes differ from the module's writer run in Node`);
    answers[name] = bytes;
  }

  // What the text said, and the options it was given.
  const plain = answers.plain?.toString('latin1') ?? '';
  assert.ok(plain.includes('(Quarterly update) Tj'));
  assert.ok(plain.includes('(caf\\351 \\(draft\\)) Tj'));
  assert.ok(plain.includes('/MediaBox [0 0 595.28 841.89]'));
  assert.ok(answers.options?.toString('latin1').includes('/MediaBox [0 0 612.00 792.00]'));
  assert.equal((await shown(component, 'options')).record.run?.returned?.value?.name, 'Q3 report.pdf');
  assert.equal((await shown(component, 'plain')).record.run?.trace?.some((e) => e.kind === 'warning'), false);
  assert.ok((answers.long?.length ?? 0) > 700_000, `the long text is a large file: ${answers.long?.length} bytes`);

  // A character the writer cannot draw: printed as "?", and the run warned, naming the module.
  assert.ok(answers.unicode?.toString('latin1').includes('(Vireo ??) Tj'));
  const warning = (await shown(component, 'unicode')).record.run?.trace?.find((e) => e.kind === 'warning');
  assert.equal(warning?.code, 'MOVENG_PLUGIN_WARNING');
  assert.match(String(warning?.message), /@lf\/pdf.*東 京.*Unicode PDF module/s);

  // A setting only the module can refuse (the checker accepts any whole number) fails the run, with the module's own words.
  const refused = lf(component, ['run', 'bad']);
  assert.equal((await refused.done).code, 1);
  const bad = await shown(component, 'bad');
  assert.equal(bad.record.run?.status, 'failed', bad.out);
  assert.match(JSON.stringify(bad.record.run?.error), /margin is a whole number of points from 0 to/, bad.out);

  // The same programs, the module served as a Node process: the same stored bytes.
  for (const name of ['plain', 'options', 'unicode', 'long']) {
    await ok(`run ${name} served`, lf(served, ['run', name], { env: servedEnv }));
    const { record } = await shown(served, name);
    assert.equal(record.run?.status, 'completed');
    assert.ok(stored(served, record).equals(answers[name] ?? Buffer.alloc(0)), `${name}: served as a process, the bytes differ`);
  }
});
