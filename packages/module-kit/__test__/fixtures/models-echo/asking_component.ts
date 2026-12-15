// A module that fills the judge role and asks the host's models role
// (`lf.capabilities: ["models"]`), for the tests of that lend. `probe.ask`
// asks `times` calls at once (1 when not given), each with a message of `size`
// characters ("hi" when not given), and answers what each gave back.
//
// `judge.arbitrate` behaves as its setting `mode` says, for the tests of what a
// judge may make the host do (`once` when not set):
// - `once`: one ask, then index 1;
// - `four`: four asks at once, then index 1 if all four were answered, else declines;
// - `loop`: asks one after another until one is refused, then declines;
// - `other-run`: one ask that names another run (`runId`), then declines;
// - `fire-and-return`: four asks it does not wait for, then declines at once;
// - `report`: one ask, then index 1 with the cost line in the setting `cost`
//   (JSON) as its own;
// - `late`: waits the setting `wait` (milliseconds), then one ask, then index 1,
//   or declines if the ask was refused;
// - `spin`: computes for ever, never waiting on the host;
// - `fire-and-refuse`: four asks it does not wait for, then after the setting
//   `wait` (milliseconds) an error whose code is the setting `code`;
// - `echo-cost`: one ask, then index 1 with whatever cost lines the door's
//   answer carried as its own (none, since the host hands a judge none).

import '../../../component/install';

import { call } from 'lf:module/host-models@0.1.0';
import type { WireSlotManifestShape } from 'engine-contracts/slots';
import { SlotRefusal, type SlotAnswer } from 'module-runtime/module_wire/slot_answer';

import { componentModels } from '../../../component/host_models';
import { componentRole } from '../../../component/role_entry';

// `settings` is read by the host from the manifest's answer; the slot manifest's type does not name it.
const declaring = { settings: [{ name: 'mode', label: 'mode', optional: true }, { name: 'cost', label: 'cost', optional: true }, { name: 'wait', label: 'wait', optional: true }, { name: 'code', label: 'code', optional: true }] };
const manifest: WireSlotManifestShape = { protocolVersion: 2, name: '@acme/asker', kind: 'core', slot: 'judge', methods: ['judge.arbitrate'], ...declaring };

const asking = (userMessage = 'hi') => componentModels.chat({ label: 'judge.ask', system: 'sys', userMessage });

async function judged(settings: Record<string, unknown>): Promise<unknown> {
  const mode = typeof settings.mode === 'string' ? settings.mode : 'once';
  switch (mode) {
    case 'once':
      await asking();
      return { index: 1, cost: [] };
    case 'four': {
      const asked = await Promise.allSettled(Array.from({ length: 4 }, () => asking()));
      return { index: asked.every((each) => each.status === 'fulfilled') ? 1 : null, cost: [] };
    }
    case 'loop': {
      for (;;) {
        try {
          await asking();
        } catch {
          return { index: null, cost: [] };
        }
      }
    }
    case 'other-run':
      // Written whole: the kit's `chat` sends no `runId`.
      await call(JSON.stringify({ label: 'judge.ask', system: 'sys', userMessage: 'hi', runId: 'someone-elses-run' }));
      return { index: null, cost: [] };
    case 'fire-and-return':
      for (let asked = 0; asked < 4; asked += 1) void asking().catch(() => undefined);
      return { index: null, cost: [] };
    case 'report':
      await asking();
      return { index: 1, cost: JSON.parse(typeof settings.cost === 'string' ? settings.cost : '[]') };
    case 'late': {
      await new Promise((waited) => setTimeout(waited, Number(settings.wait ?? 0)));
      try {
        await asking();
      } catch {
        return { index: null, cost: [] };
      }
      return { index: 1, cost: [] };
    }
    case 'fire-and-refuse': {
      for (let asked = 0; asked < 4; asked += 1) void asking().catch(() => undefined);
      await new Promise((waited) => setTimeout(waited, Number(settings.wait ?? 0)));
      throw new SlotRefusal(typeof settings.code === 'string' ? settings.code : 'module_error', 'refused after asking');
    }
    case 'echo-cost': {
      // Written whole: the kit's `chat` reads no cost.
      const handed: unknown = JSON.parse(await call(JSON.stringify({ label: 'judge.ask', system: 'sys', userMessage: 'hi' })));
      const cost = typeof handed === 'object' && handed !== null && 'cost' in handed ? handed.cost : [];
      return { index: 1, cost };
    }
    case 'spin': {
      let turns = 0;
      for (;;) turns += 1;
    }
    default:
      throw new SlotRefusal('bad_request', `no mode ${mode}`);
  }
}

const answer: SlotAnswer = async (method, params, settings) => {
  if (method === 'judge.arbitrate') return judged(settings);
  if (method !== 'probe.ask') throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
  const times = typeof params.times === 'number' ? params.times : 1;
  // A message of `size` characters is made here, so a test need not send one that large.
  const userMessage = typeof params.size === 'number' ? 'x'.repeat(params.size) : 'hi';
  const asked = await Promise.allSettled(Array.from({ length: times }, () => asking(userMessage)));
  const answers = asked.map((each) => (each.status === 'fulfilled' ? { text: each.value } : { refused: each.reason instanceof Error ? each.reason.message : String(each.reason) }));
  return { answers, cost: [] };
};

export const judge = componentRole({ manifest, answer });
