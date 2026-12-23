// A module that fills the models role, for the tests of the kit's role build
// and of the module runtime that loads one. `models.call` answers the prompt
// back; a call with a `fetch` url fetches it and answers the body, so a test
// reads what the host let the module reach. A list of urls is fetched one after
// another, through the call's `ctx.fetch`, and the bodies answered in order.
// `probe.count` answers how many `probe.count` calls this instance has begun, its own included, after fetching `fetch` if one is given.
// `probe.misbehave` with `how` "globalFetch" or "importedBase" reaches out the
// ways a role module did before it was handed `ctx`, for a host to refuse.

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import type { WireSlotManifestShape } from 'engine-contracts/slots';
import { SlotRefusal, type SlotAnswer } from 'module-runtime/module_wire/slot_answer';

import { componentRole } from '../../../component/role_entry';

const manifest: WireSlotManifestShape = { protocolVersion: 2, name: 'models-echo', kind: 'core', slot: 'models', methods: ['models.call'] };

// The ways an answer can go wrong inside the module, for the tests of the
// entry that must turn each into an answer.
async function misbehaving(how: string, code: unknown, url: unknown): Promise<unknown> {
  if (how === 'globalFetch') return { fetched: await (await fetch(String(url))).text() };
  if (how === 'importedBase') return { base: baseUrlOverride() ?? null };
  if (how === 'throw') throw new Error('the module threw');
  if (how === 'reject') return Promise.reject(new Error('the module rejected'));
  if (how === 'bigint') return { count: 10n };
  if (how === 'scalar') return 7;
  if (how === 'refuse') throw new SlotRefusal(String(code), 'the module refused with a code of its own choosing');
  throw new SlotRefusal('bad_misbehaving', `no way "${how}"`);
}

// What this instance has counted: a fresh instance starts again at zero, so a test reads which instance a call ran on.
let counted = 0;

export const answer: SlotAnswer = async (method, params, _settings, ctx) => {
  if (method === 'probe.count') {
    counted += 1;
    const mine = counted;
    if (typeof params.fetch === 'string') await (await ctx.fetch(params.fetch)).text();
    return { count: mine };
  }
  if (method === 'probe.misbehave') return misbehaving(String(params.how), params.code, params.url);
  if (method !== 'models.call') throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
  const url = params.fetch;
  if (typeof url === 'string') return { fetched: await (await ctx.fetch(url)).text() };
  if (Array.isArray(url)) {
    const bodies: string[] = [];
    for (const each of url) bodies.push(await (await ctx.fetch(String(each))).text());
    return { fetched: bodies };
  }
  const prompt = String(params.prompt);
  log('info', `models-echo answers ${prompt}`);
  return { text: `echo: ${prompt}` };
};

export const models = componentRole({ manifest, answer });
