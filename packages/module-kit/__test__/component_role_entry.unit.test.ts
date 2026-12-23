// A role component's entry (`componentRole`) learns each call from the call's own envelope, as an
// adapter's entry does: the host part names the call and its base URL, and the answer is handed a
// `fetch` that names the call on every request. One entry serves overlapping calls, so nothing of
// a call may be kept outside it.

import { PROTOCOL_VERSION } from 'engine-contracts';
import type { WireSlotManifestShape } from 'engine-contracts/slots';

import { CALL_HEADER, HOST_PART } from '../component/call';
import { componentRole } from '../component/role_entry';

const manifest: WireSlotManifestShape = { protocolVersion: 2, name: 'overlap', kind: 'core', slot: 'models', methods: ['models.call'] };

interface Sent {
  url: string;
  call: string | null;
}

function recordingFetch(sent: Sent[]): typeof fetch {
  return async (input, init) => {
    sent.push({ url: String(input), call: new Headers(init?.headers).get(CALL_HEADER) });
    return new Response('{}');
  };
}

function envelope(part?: { call: string; baseUrlOverride?: string }): string {
  return JSON.stringify({ protocolVersion: PROTOCOL_VERSION, method: 'models.call', params: {}, settings: {}, ...(part !== undefined ? { [HOST_PART]: part } : {}) });
}

test('two overlapping calls on one entry each send their requests as their own call, also after the first has waited', async () => {
  const sent: Sent[] = [];
  let release!: () => void;
  const gate = new Promise<void>((done) => (release = done));
  const role = componentRole({
    manifest,
    fetch: recordingFetch(sent),
    answer: async (_method, _params, _settings, ctx) => {
      const base = ctx.config.baseUrlOverride ?? 'https://vendor.example';
      await ctx.fetch(`${base}/before`);
      if (base.includes('first')) await gate;
      await ctx.fetch(`${base}/after`);
      return {};
    },
  });
  const first = role.handle(envelope({ call: 'call-1', baseUrlOverride: 'http://first.test' }));
  // The second starts and ends while the first waits.
  await role.handle(envelope({ call: 'call-2', baseUrlOverride: 'http://second.test' }));
  release();
  await first;
  expect(sent).toEqual([
    { url: 'http://first.test/before', call: 'call-1' },
    { url: 'http://second.test/before', call: 'call-2' },
    { url: 'http://second.test/after', call: 'call-2' },
    { url: 'http://first.test/after', call: 'call-1' },
  ]);
});

test('a call whose envelope carries no host part is lent no base URL, and its requests name no call', async () => {
  const sent: Sent[] = [];
  const seen: Array<string | undefined> = [];
  const role = componentRole({
    manifest,
    fetch: recordingFetch(sent),
    answer: async (_method, _params, _settings, ctx) => {
      seen.push(ctx.config.baseUrlOverride);
      await ctx.fetch('https://vendor.example/x');
      return {};
    },
  });
  expect(JSON.parse(await role.handle(envelope()))).toEqual({ ok: true, result: {} });
  expect(seen).toEqual([undefined]);
  expect(sent).toEqual([{ url: 'https://vendor.example/x', call: null }]);
});

test('the host part is taken out before the answer sees the envelope, and a request that names its own call header is renamed', async () => {
  const sent: Sent[] = [];
  const role = componentRole({
    manifest,
    fetch: recordingFetch(sent),
    answer: async (_method, params, settings, ctx) => {
      await ctx.fetch('https://vendor.example/x', { headers: { [CALL_HEADER]: 'forged' } });
      return { params, settings };
    },
  });
  expect(JSON.parse(await role.handle(envelope({ call: 'call-3' })))).toEqual({ ok: true, result: { params: {}, settings: {} } });
  expect(sent).toEqual([{ url: 'https://vendor.example/x', call: 'call-3' }]);
});
