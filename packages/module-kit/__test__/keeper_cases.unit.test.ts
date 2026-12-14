// The cases in fixtures/keeper/cases.json, run against the kit keeper through
// the Node loader. The same file is run through the Rust host by
// crates/module-component/tests/keeper_cases.rs: a case one host passes and
// the other fails is a defect in a host, not in the case.

import { execFile } from 'node:child_process';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { promisify } from 'node:util';

import { PROTOCOL_VERSION } from 'engine-contracts';
import { z } from 'zod';

import { loadComponent } from '../component_host';
import type { ModuleLog } from '../define';
import { moduleContext, noCredential, refusingFiles, refusingKv } from '../in_process';
import { limitedModuleState, memoryModuleState } from '../module_state';
import { refusing } from '../state_lending';
import type { Lending } from '../state_lending';

jest.setTimeout(180_000);

const TENANT = 't';
const MODULE = '@lf/keeper';
const REPO = path.resolve(__dirname, '../../..');

const Lent = z.union([z.literal('readWrite'), z.literal('read'), z.object({ refused: z.string() })]);
// Strict: a misspelled field would be read as absent and the check it names skipped.
const Expect = z.strictObject({ texts: z.array(z.string()).optional(), error: z.string().optional(), timedOut: z.literal(true).optional(), log: z.string().optional(), afterMs: z.number().optional() });
const Step = z.strictObject({ method: z.string(), params: z.unknown(), lent: Lent, stateId: z.string(), expect: Expect });
const Case = z.strictObject({ name: z.string(), deadlineMs: z.number().optional(), steps: z.array(Step) });
const cases = z.array(Case).parse(JSON.parse(readFileSync(path.join(__dirname, 'fixtures/keeper/cases.json'), 'utf8')));

const quiet = () => undefined;
const ctx = moduleContext({
  tenant: TENANT,
  credential: noCredential('no credential here'),
  log: { debug: quiet, info: quiet, warn: quiet, error: quiet },
  files: refusingFiles('no files here'),
  kv: refusingKv('no kv here'),
  validateResults: true,
});

function keptLog(): ModuleLog & { lines: string[] } {
  const lines: string[] = [];
  const keep = (message: string) => void lines.push(message);
  return { lines, debug: keep, info: keep, warn: keep, error: keep };
}

let keeperWasm: string;

beforeAll(async () => {
  const { stdout } = await promisify(execFile)(process.execPath, [path.join(REPO, 'packages/module-kit/__test__/fixtures/keeper/build.mjs')]);
  keeperWasm = stdout.trim();
});

const Answer = z.object({
  ok: z.boolean(),
  result: z.unknown().optional(),
  error: z.object({ message: z.string() }).optional(),
});

const Notes = z.array(z.object({ position: z.object({ identity: z.object({ data: z.object({ text: z.string() }).optional() }) }) }));

describe.each(cases)('$name', (kase) => {
  it('answers in Node as the file says', async () => {
    const log = keptLog();
    const component = await loadComponent(keeperWasm, { declared: { package: MODULE, capabilities: ['state'] }, log, ...(kase.deadlineMs !== undefined ? { callDeadlineMs: kase.deadlineMs } : {}) });
    const store = limitedModuleState(memoryModuleState());
    for (const step of kase.steps) {
      const at = { tenant: TENANT, stateId: step.stateId, module: MODULE };
      const lending: Lending =
        step.lent === 'readWrite'
          ? { state: { kind: 'readWrite', place: { store, at } }, run: undefined }
          : step.lent === 'read'
            ? { state: { kind: 'read', place: { store, at }, writesRefused: `module state is read only in a "${step.method}" call` }, run: undefined }
            : refusing(step.lent.refused);
      const envelope = { protocolVersion: PROTOCOL_VERSION, method: step.method, cacheScopeId: 'c', params: step.params };
      const asked = component.call(ctx, { envelope, method: step.method, lending });
      if (step.expect.timedOut === true) {
        await expect(asked).rejects.toThrow(`module "keeper" did not answer "${step.method}" within`);
      } else {
        const answer = Answer.parse(JSON.parse(await asked));
        if (step.expect.error !== undefined) {
          expect(answer.error?.message).toBe(step.expect.error);
        } else {
          expect(answer).toMatchObject({ ok: true });
        }
        if (step.expect.texts !== undefined) expect(Notes.parse(answer.result).map((note) => note.position.identity.data?.text)).toEqual(step.expect.texts);
      }
      if (step.expect.afterMs !== undefined) await new Promise((done) => setTimeout(done, step.expect.afterMs));
      if (step.expect.log !== undefined) expect(log.lines).toContain(step.expect.log);
    }
  });
});

describe('a case with a field the runner does not know', () => {
  const step = { method: 'getRelated', params: {}, lent: 'readWrite', stateId: 's1', expect: {} };

  it('is an error, in the case, in a step and in its expect', () => {
    expect(Case.safeParse({ name: 'n', steps: [step] }).success).toBe(true);
    expect(Case.safeParse({ name: 'n', deadlineMS: 1, steps: [] }).success).toBe(false);
    expect(Case.safeParse({ name: 'n', steps: [{ ...step, stateid: 's1' }] }).success).toBe(false);
    expect(Case.safeParse({ name: 'n', steps: [{ ...step, expect: { text: ['a'] } }] }).success).toBe(false);
  });
});
