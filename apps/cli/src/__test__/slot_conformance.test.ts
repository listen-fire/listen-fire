// Every core slot over the one transport (adapter protocol 2's HTTP, on a
// Unix socket): listen-fire's built-in modules served as modules (`listen-fire --contract-
// <slot>`) are held to the slot conformance cases (movement-engine
// `public/module-wire`) — the cases every slot module answers alike (its
// manifest, the envelope's refusals) and the models, judge and files slots'
// own; the secrets slot's default module is held to the envelope here and to its own
// cases in secrets_slot_contract (the movements slot's folder module likewise, in movements_slot_contract). The store and limiter are held to their families' contract
// cases over the same wire in run_host_contract and limiter_contract. The browser slot, which listen-fire builds none of, is held to
// its contract through the wire client, against the scripted page served as a
// browser module.

import assert from 'node:assert/strict';
import { after, test } from 'node:test';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { FILES_METHODS, JUDGE_METHODS, MODELS_METHODS, MOVEMENTS_METHODS, OCR_METHODS, SECRETS_METHODS, StoredFile } from 'engine-contracts/slots';
import {
  SlotClient,
  browserSlotAnswer,
  commonSlotCases,
  filesSlotCases,
  judgeSlotCases,
  modelsSlotCases,
  ocrSlotCases,
  remoteBrowserSlot,
  serveSlot,
  startModule,
  type SlotConformanceCase,
} from 'movement-engine/public/module-wire';
import { browserContractCases, type ContractSite } from 'movement-engine/services/browser/contract';
import { fakeBrowser, type FakeSite } from 'movement-engine/services/browser/fake_browser';
import { fakeGemini, fakeOpenAi } from '../../../../modules/models/__test__/fake_vendors';
import { fakeGeminiApi, replyOf } from '../../../../role-modules/ocr-gemini/__test__/fake_gemini_api';
import { lfBinary } from './lf_bin';
import { RELEASE } from './release';
import { fakeS3 } from './fake_s3';
import { filesS3Module, geminiOcrModule, roleModuleProject, type RoleModuleProject } from './role_module';

/** A Messages API that streams one text answer to every request, spending
 *  50 output tokens or the request's `max_tokens`, whichever is fewer. */
async function fakeAnthropic(): Promise<{ url: string; server: Server }> {
  const text = '{"greeting":"hello"}';
  const events = (outputTokens: number): Array<[string, unknown]> => [
    ['message_start', { type: 'message_start', message: { id: 'm', type: 'message', role: 'assistant', model: 'fake', content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 10, output_tokens: 0 } } }],
    ['content_block_start', { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } }],
    ['content_block_delta', { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text } }],
    ['content_block_stop', { type: 'content_block_stop', index: 0 }],
    ['message_delta', { type: 'message_delta', delta: { stop_reason: 'end_turn', stop_sequence: null }, usage: { output_tokens: outputTokens } }],
    ['message_stop', { type: 'message_stop' }],
  ];
  const server = createServer((request, response) => {
    const chunks: Buffer[] = [];
    request.on('data', (chunk: Buffer) => chunks.push(chunk));
    request.on('end', () => {
      const ceiling: unknown = Reflect.get(Object(JSON.parse(Buffer.concat(chunks).toString('utf8'))), 'max_tokens');
      response.writeHead(200, { 'content-type': 'text/event-stream' });
      response.end(events(Math.min(50, typeof ceiling === 'number' ? ceiling : 50)).map(([name, data]) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`).join(''));
    });
  });
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  return { url: `http://127.0.0.1:${(server.address() as AddressInfo).port}`, server };
}

function emptyProject(): string {
  const dir = mkdtempSync(join(tmpdir(), 'lf-slot-secrets-'));
  writeFileSync(join(dir, 'lf.yaml'), `engine: ${RELEASE}\n`);
  return dir;
}

const builtIns: Array<{ slot: Parameters<typeof commonSlotCases>[0]; args: () => string[]; methods: readonly string[]; cases: SlotConformanceCase[] }> = [
  { slot: 'judge', args: () => ['--contract-judge'], methods: JUDGE_METHODS, cases: judgeSlotCases },
  { slot: 'files', args: () => ['--contract-files'], methods: FILES_METHODS, cases: filesSlotCases },
  { slot: 'store', args: () => ['--contract-store', join(mkdtempSync(join(tmpdir(), 'lf-slot-')), 'state.db')], methods: ['store.open', 'runs.start', 'work.claimDue'], cases: [] },
  { slot: 'limiter', args: () => ['--contract-limiter'], methods: ['limiter.acquire'], cases: [] },
  // The default module, over a project with nothing in it; the slot's own cases are secrets_slot_contract's.
  { slot: 'secrets', args: () => ['--contract-secrets-slot', '--dir', emptyProject()], methods: SECRETS_METHODS, cases: [] },
  // The folder module, likewise; its cases are movements_slot_contract's.
  { slot: 'movements', args: () => ['--contract-movements-slot', '--dir', emptyProject()], methods: MOVEMENTS_METHODS, cases: [] },
];

for (const builtIn of builtIns) {
  for (const conformance of [...commonSlotCases(builtIn.slot, builtIn.methods), ...builtIn.cases]) {
    test(`listen-fire's built-in ${builtIn.slot} module: ${conformance.name}`, async () => {
      const module = await startModule(lfBinary(), builtIn.args());
      try {
        await conformance.run(new SlotClient(module.address, {}));
      } finally {
        await module.close();
      }
    });
  }
}

// Each installed models module, reached as a run reaches it (`listen-fire --contract-models-slot`):
// added from a fake registry with its package's `lf` as its manifest, connected with a key that is
// not real and an operator's base URL pointing at a fake of its vendor on loopback. One project and
// one fake per module, shared by its cases.
const installedModels = [
  { folder: 'models-anthropic', vendor: async () => { const made = await fakeAnthropic(); return { url: made.url, close: async () => void made.server.close() }; } },
  { folder: 'models-openai', vendor: fakeOpenAi },
  { folder: 'models-gemini', vendor: fakeGemini },
];
const installedOpened: Array<{ close(): Promise<void> }> = [];
after(async () => {
  await Promise.all(installedOpened.map((o) => o.close()));
});

async function installedModelsProject(folder: string, vendor: () => Promise<{ url: string; close(): Promise<void> }>): Promise<RoleModuleProject> {
  const at = join(resolve(__dirname, '../../../..'), 'role-modules', folder);
  const declared = JSON.parse(readFileSync(join(at, 'package.json'), 'utf8')).lf as { name: string; role: string; component: string; reaches: string[] };
  const fake = await vendor();
  installedOpened.push(fake);
  const manifest = { name: declared.name, protocol: 2, protocolMinor: 0, runs: 'component', reaches: declared.reaches, role: declared.role, capabilities: [] };
  const made = await roleModuleProject({ wasm: join(at, declared.component), written: `${declared.role}=${declared.name}`, manifest, settings: { api_key: 'test-key-not-real', base_url_override: fake.url }, listed: declared.reaches });
  installedOpened.push(made);
  return made;
}

for (const { folder, vendor } of installedModels) {
  let project: Promise<RoleModuleProject> | undefined;
  for (const conformance of [...commonSlotCases('models', MODELS_METHODS), ...modelsSlotCases]) {
    test(`the installed models module in role-modules/${folder}, over --contract-models-slot: ${conformance.name}`, async () => {
      project ??= installedModelsProject(folder, vendor);
      const at = await project;
      const cacheBefore = process.env.LF_CACHE_DIR;
      process.env.LF_CACHE_DIR = at.env.LF_CACHE_DIR;
      const module = await startModule(lfBinary(), ['--contract-models-slot', '--dir', at.dir]);
      try {
        await conformance.run(new SlotClient(module.address, {}));
      } finally {
        await module.close();
        if (cacheBefore === undefined) delete process.env.LF_CACHE_DIR;
        else process.env.LF_CACHE_DIR = cacheBefore;
      }
    });
  }
}

// The installed ocr module of the kit's fixtures (role-echoes, `node build.mjs ocr-reading`), reached as
// a run reaches it (`listen-fire --contract-ocr-slot`): it reads each file as the cases ask, with no
// fake behind it, so the cases hold listen-fire's side of the wire, its cost rule included.
{
  let project: Promise<RoleModuleProject> | undefined;
  const reading = async (): Promise<RoleModuleProject> => {
    const wasm = join(resolve(__dirname, '../../../..'), 'packages/module-kit/__test__/fixtures/role-echoes/ocr-reading.wasm');
    const manifest = { name: '@acme/reading', protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], role: 'ocr', capabilities: [] };
    const made = await roleModuleProject({ wasm, written: 'ocr=@acme/reading', manifest, settings: {} });
    installedOpened.push(made);
    return made;
  };
  for (const conformance of [...commonSlotCases('ocr', OCR_METHODS), ...ocrSlotCases]) {
    test(`the installed ocr module of the kit's fixtures, over --contract-ocr-slot: ${conformance.name}`, async () => {
      project ??= reading();
      const at = await project;
      const cacheBefore = process.env.LF_CACHE_DIR;
      process.env.LF_CACHE_DIR = at.env.LF_CACHE_DIR;
      const module = await startModule(lfBinary(), ['--contract-ocr-slot', '--dir', at.dir]);
      try {
        await conformance.run(new SlotClient(module.address, {}));
      } finally {
        await module.close();
        if (cacheBefore === undefined) delete process.env.LF_CACHE_DIR;
        else process.env.LF_CACHE_DIR = cacheBefore;
      }
    });
  }
}

// The installed files module of the kit's fixtures (role-echoes, `node build.mjs files-keeping`), behind the
// host's file store (`listen-fire --contract-files-slot`): it keeps files in its memory under the keys the
// store builds, so the cases hold the store's checks and its handles to the meaning they hold any files module to.
{
  let project: Promise<RoleModuleProject> | undefined;
  const keeping = async (): Promise<RoleModuleProject> => {
    const wasm = join(resolve(__dirname, '../../../..'), 'packages/module-kit/__test__/fixtures/role-echoes/files-keeping.wasm');
    const manifest = { name: '@acme/keeping', protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], role: 'files', capabilities: [] };
    const made = await roleModuleProject({ wasm, written: 'files=@acme/keeping', manifest, settings: {} });
    installedOpened.push(made);
    return made;
  };
  for (const conformance of [...commonSlotCases('files', FILES_METHODS), ...filesSlotCases]) {
    test(`the installed files module of the kit's fixtures, over --contract-files-slot: ${conformance.name}`, async () => {
      project ??= keeping();
      const at = await project;
      const cacheBefore = process.env.LF_CACHE_DIR;
      process.env.LF_CACHE_DIR = at.env.LF_CACHE_DIR;
      const module = await startModule(lfBinary(), ['--contract-files-slot', '--dir', at.dir]);
      try {
        await conformance.run(new SlotClient(module.address, {}));
      } finally {
        await module.close();
        if (cacheBefore === undefined) delete process.env.LF_CACHE_DIR;
        else process.env.LF_CACHE_DIR = cacheBefore;
      }
    });
  }

  // The fixture answers `may_have_stored` for a file of this name. The put is refused, and the instance is not
  // ended: a file stored before it still opens from the fixture's memory, which a fresh instance would not hold.
  test("the installed files module of the kit's fixtures, over --contract-files-slot: a put answered may_have_stored is refused and the instance goes on", async () => {
    project ??= keeping();
    const at = await project;
    const cacheBefore = process.env.LF_CACHE_DIR;
    process.env.LF_CACHE_DIR = at.env.LF_CACHE_DIR;
    const module = await startModule(lfBinary(), ['--contract-files-slot', '--dir', at.dir]);
    try {
      const client = new SlotClient(module.address, {});
      const bytes = Buffer.from('kept').toString('base64');
      const before = StoredFile.parse(await client.call('files.put', { tenant: 'local', name: 'before.txt', contentType: 'text/plain', bytes }));
      await assert.rejects(client.call('files.put', { tenant: 'local', name: 'may-have-stored.txt', contentType: 'text/plain', bytes }));
      assert.deepEqual(await client.call('files.open', { objectUri: before.source.objectUri }), { bytes });
    } finally {
      await module.close();
      if (cacheBefore === undefined) delete process.env.LF_CACHE_DIR;
      else process.env.LF_CACHE_DIR = cacheBefore;
    }
  });
}

// The installed files module in role-modules/files-s3, reached the same way, behind a fake S3 on loopback that
// checks every signature: the cases hold the module's puts, reads and refusals as the host's store shows them.
{
  let project: Promise<RoleModuleProject> | undefined;
  const s3 = async (): Promise<RoleModuleProject> => {
    const fake = await fakeS3();
    installedOpened.push(fake);
    const made = await roleModuleProject(filesS3Module({ baseUrl: fake.url }));
    installedOpened.push(made);
    return made;
  };
  for (const conformance of [...commonSlotCases('files', FILES_METHODS), ...filesSlotCases]) {
    test(`the installed files module in role-modules/files-s3, over --contract-files-slot: ${conformance.name}`, async () => {
      project ??= s3();
      const at = await project;
      const cacheBefore = process.env.LF_CACHE_DIR;
      process.env.LF_CACHE_DIR = at.env.LF_CACHE_DIR;
      const module = await startModule(lfBinary(), ['--contract-files-slot', '--dir', at.dir]);
      try {
        await conformance.run(new SlotClient(module.address, {}));
      } finally {
        await module.close();
        if (cacheBefore === undefined) delete process.env.LF_CACHE_DIR;
        else process.env.LF_CACHE_DIR = cacheBefore;
      }
    });
  }
}

// The installed ocr module in role-modules/ocr-gemini, reached the same way, behind a fake Gemini API
// on loopback: the cases hold the module's reads and refusals as the host sees them over the wire.
{
  let project: Promise<RoleModuleProject> | undefined;
  const gemini = async (): Promise<RoleModuleProject> => {
    const fake = await fakeGeminiApi([replyOf({ text: 'ACME ROBOTICS' })]);
    installedOpened.push(fake);
    const made = await roleModuleProject(geminiOcrModule({ baseUrl: fake.url }));
    installedOpened.push(made);
    return made;
  };
  for (const conformance of [...commonSlotCases('ocr', OCR_METHODS), ...ocrSlotCases]) {
    test(`the installed ocr module in role-modules/ocr-gemini, over --contract-ocr-slot: ${conformance.name}`, async () => {
      project ??= gemini();
      const at = await project;
      const cacheBefore = process.env.LF_CACHE_DIR;
      process.env.LF_CACHE_DIR = at.env.LF_CACHE_DIR;
      const module = await startModule(lfBinary(), ['--contract-ocr-slot', '--dir', at.dir]);
      try {
        await conformance.run(new SlotClient(module.address, {}));
      } finally {
        await module.close();
        if (cacheBefore === undefined) delete process.env.LF_CACHE_DIR;
        else process.env.LF_CACHE_DIR = cacheBefore;
      }
    });
  }
}

const SITE: ContractSite = { url: 'https://contract.test/page', title: 'Browser contract', heading: 'Hello' };
const site: FakeSite = {
  open(url) {
    if (url !== SITE.url) throw new Error(`fake site: nothing at ${url}`);
    return { title: () => SITE.title, query: (selector) => (selector === 'h1' ? [{ text: SITE.heading }] : []) };
  },
};

for (const contractCase of browserContractCases) {
  test(`a browser module over the wire: ${contractCase.name}`, async () => {
    const served: Array<{ close(): Promise<void> }> = [];
    try {
      await contractCase.run((limits) => {
        // The slot's limits are the browser module's; the client learns its sessions' deadline from it.
        const answer = browserSlotAnswer(fakeBrowser(site, limits).slot, { sessionMs: limits.sessionMs });
        const ready = serveSlot({ manifest: { protocolVersion: 2, name: 'fake-browser', kind: 'core', slot: 'browser', methods: ['browser.open', 'browser.page', 'browser.close'] }, answer, token: 'browser-token' });
        let slot: ReturnType<typeof remoteBrowserSlot> | undefined;
        return {
          module: 'fake-browser',
          withPage: async (fn, options) => {
            if (slot === undefined) {
              const module = await ready;
              served.push(module);
              slot = remoteBrowserSlot(module.address, 'fake-browser');
            }
            return slot.withPage(fn, options);
          },
        };
      }, SITE);
    } finally {
      await Promise.all(served.map((module) => module.close()));
    }
  });
}
