import { callWaitingFires } from '../loader';

describe('the waiting fires wrapper', () => {
  it('answers a request with no waiting runs in the shape the engine entry documents', () => {
    const answer = callWaitingFires(JSON.stringify({ catalog: { adapters: {}, credentials: {}, plugins: {} }, runs: [] }));
    expect(answer.ok).toBe(true);
    expect(answer.json).toEqual({ findings: [], compared: 0, unjudged: 0, skipped: 0 });
  });

  it('answers an error, and does not throw, for a request that does not read', () => {
    const answer = callWaitingFires('{"runs": 3}');
    expect(answer.json).toEqual({ error: { message: expect.any(String) } });
  });
});
