// A process module's request envelope, sent by the real client path (`postRpc`): a step's call carries what the
// run may still spend as `budget` (null: no cap), and a call made outside a step carries none, as listen-fire's
// host sends it (`crates/lf/src/protocol.rs` `request_body`).

import { inStepCall } from 'module-runtime/step_call';

import { postRpc } from '../client';

async function sentBody(around: (post: () => Promise<unknown>) => Promise<unknown>): Promise<Record<string, unknown>> {
  const sent: string[] = [];
  const fetchSpy = jest.spyOn(globalThis, 'fetch').mockImplementation(async (_url, init) => {
    sent.push(String(init?.body));
    return new Response(JSON.stringify({ ok: true, result: {} }), { status: 200 });
  });
  try {
    await around(() => postRpc({ baseUrl: 'https://module.example/rpc', auth: {}, teamId: 'team', method: 'createRecord', cacheScopeId: 'c0ffee', params: {} }));
  } finally {
    fetchSpy.mockRestore();
  }
  const [body, ...more] = sent;
  expect(more).toEqual([]);
  return JSON.parse(body ?? 'null');
}

describe("a process module's envelope and the step's budget", () => {
  it('a capped step carries what the run may still spend', async () => {
    expect((await sentBody((post) => inStepCall({ remainingMicrodollars: 800 }, post))).budget).toEqual({ remainingMicrodollars: 800 });
  });

  it('a step of a run with no cap carries null', async () => {
    expect((await sentBody((post) => inStepCall({ remainingMicrodollars: null }, post))).budget).toEqual({ remainingMicrodollars: null });
  });

  it('a call made outside a step carries no budget', async () => {
    expect(await sentBody((post) => post())).not.toHaveProperty('budget');
  });
});
