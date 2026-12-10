// The queue says what it does through the events EventEmitter gave it, with
// the same arguments, and its listeners come and go as EventEmitter's do.

import { Queue } from '../queue';

const job = (outcome: 'resolve' | 'reject', value: string) => async () => {
  if (outcome === 'reject') throw new Error(value);
  return value;
};

test('a queue emits enqueue, complete, error and empty as it works', async () => {
  const queue = new Queue<string>({ concurrency: 1 });
  const seen: Array<[string, unknown]> = [];
  const good = job('resolve', 'a');
  const bad = job('reject', 'b');
  queue.on('enqueue', (queued) => seen.push(['enqueue', queued]));
  queue.on('complete', (done) => seen.push(['complete', done]));
  queue.on('error', (failure) => seen.push(['error', failure]));
  queue.on('empty', () => seen.push(['empty', undefined]));

  const first = queue.enqueue(good);
  const second = queue.enqueue(bad);
  await expect(first).resolves.toBe('a');
  await expect(second).rejects.toThrow('b');
  await queue.waitUntilEmpty();

  expect(seen.filter(([event]) => event === 'enqueue')).toEqual([
    ['enqueue', good],
    ['enqueue', bad],
  ]);
  expect(seen.filter(([event]) => event === 'complete')).toEqual([
    ['complete', good],
    ['complete', bad],
  ]);
  expect(seen.filter(([event]) => event === 'error')).toEqual([['error', { error: new Error('b'), job: bad }]]);
  expect(seen.at(-1)).toEqual(['empty', undefined]);
  queue.clear();
  expect(seen.at(-1)).toEqual(['empty', undefined]);
});

test('waitUntilEmpty resolves once the last job is done', async () => {
  const queue = new Queue<string>({ concurrency: 2 });
  await queue.waitUntilEmpty();
  const order: string[] = [];
  void queue.enqueue(async () => {
    await new Promise((done) => setTimeout(done, 5));
    order.push('job');
    return 'x';
  });
  await queue.waitUntilEmpty();
  order.push('empty');
  expect(order).toEqual(['job', 'empty']);
});

test('listeners are added, counted, called once and removed as EventEmitter does', () => {
  const queue = new Queue<string>({ concurrency: 1 });
  const calls: string[] = [];
  const each = (label: string) => calls.push(`each ${label}`);
  const onlyOnce = (label: string) => calls.push(`once ${label}`);
  expect(queue.on('tick', each).addListener('tick', each).once('tick', onlyOnce)).toBe(queue);
  expect(queue.listenerCount('tick')).toBe(3);

  expect(queue.emit('tick', 'one')).toBe(true);
  expect(queue.emit('tick', 'two')).toBe(true);
  expect(calls).toEqual(['each one', 'each one', 'once one', 'each two', 'each two']);

  queue.off('tick', each);
  expect(queue.listenerCount('tick')).toBe(1);
  queue.removeListener('tick', each);
  expect(queue.emit('tick', 'three')).toBe(false);
  expect(queue.emit('nobody listens', 'x')).toBe(false);

  queue.on('a', each).on('b', each);
  queue.removeAllListeners('a');
  expect([queue.listenerCount('a'), queue.listenerCount('b')]).toEqual([0, 1]);
  queue.removeAllListeners();
  expect(queue.listenerCount('b')).toBe(0);
});

test('a failing job with no error listener of the caller is reported by the job alone', async () => {
  const queue = new Queue<string>({ concurrency: 1 });
  expect(queue.listenerCount('error')).toBe(1);
  await expect(queue.enqueue(job('reject', 'unheard'))).rejects.toThrow('unheard');
});
