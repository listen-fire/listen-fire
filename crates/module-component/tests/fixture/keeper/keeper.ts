// The proof of module state in the Rust host: a raw component of the
// `adapter-component-state` world, using the handle its host lends each call.
// Each envelope is `{ op, ... }`:
// - `get` `key`, `set` `key` `value`, `delete` `key`, `cas` `key` `expected` `value`
//   (`expected` left out for a key that must be unset): one method, answered as
//   `ok`, `ok:<value>` (`ok:(unset)` for an unset key; `ok:true` or `ok:false`
//   for `cas`) or `err:<the host's text>`;
// - `set-get` `key` `value` `pauseMs`: sets, waits, reads back;
// - `writes` `n`: sets `w/0`… one after another, answered `wrote <count>` and
//   the first refusal;
// - `reads` `n`: gets `r/0`… one after another, answered `read <count>` and the
//   first refusal;
// - `at-once` `n` `key`: starts `n` gets of `key` together, answered each
//   answer in order, joined by `,`;
// - `late-set` `key` `afterMs` `answerAfterMs`: answers after `answerAfterMs`
//   (at once by default), sets `key` after `afterMs` and logs how that went;
// - `busy` `key` `afterMs`: computes without waiting for `afterMs`, then sets
//   `key`, answered `busy done` and how that set went;
// - `spin` `afterMs`: computes without waiting for `afterMs`, then answers `spun`;
// - `keep`: keeps the handle past its call; `use-kept`: uses the kept handle;
// - `echo`: answers at once, touching nothing;
// - `envelope`: answers the envelope as it was handed over, touching nothing;
// - `trap`: throws out of `handle`, which traps the instance.

import { log } from 'lf:module/host@0.1.0';
import { installComponentGlobals } from '../../../../../packages/module-kit/component/globals';
import type { CallCtx } from '../../../../../packages/module-kit/component/state';

installComponentGlobals();

let kept: CallCtx | undefined;

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));

async function attempt(run: () => Promise<string | void>): Promise<string> {
  try {
    const value = await run();
    return value === undefined ? 'ok' : `ok:${value}`;
  } catch (error) {
    return `err:${error instanceof Error ? error.message : String(error)}`;
  }
}

const read = (cx: CallCtx, key: string) => attempt(async () => (await cx.get(key)) ?? '(unset)');

export const scopedAdapter = {
  async handle(cx: CallCtx, _tenant: string, envelope: string): Promise<string> {
    const asked: { op: string; key?: string; value?: string; expected?: string; n?: number; pauseMs?: number; afterMs?: number; answerAfterMs?: number } = JSON.parse(envelope);
    const key = asked.key ?? '';
    switch (asked.op) {
      case 'echo':
        return 'echo';
      case 'envelope':
        return envelope;
      case 'trap':
        throw new Error('keeper was told to trap');
      case 'get':
        return read(cx, key);
      case 'set':
        return attempt(() => cx.set(key, asked.value ?? 'null'));
      case 'delete':
        return attempt(() => cx.delete(key));
      case 'cas':
        return attempt(async () => String(await cx.compareAndSet(key, asked.expected, asked.value ?? 'null')));
      case 'set-get': {
        const set = await attempt(() => cx.set(key, asked.value ?? 'null'));
        await sleep(asked.pauseMs ?? 0);
        return `${set}|${await read(cx, key)}`;
      }
      case 'writes': {
        const n = asked.n ?? 0;
        for (let i = 0; i < n; i++) {
          const set = await attempt(() => cx.set(`w/${i}`, '1'));
          if (set !== 'ok') return `wrote ${i}|${set}`;
        }
        return `wrote ${n}`;
      }
      case 'reads': {
        const n = asked.n ?? 0;
        for (let i = 0; i < n; i++) {
          const got = await read(cx, `r/${i}`);
          if (!got.startsWith('ok')) return `read ${i}|${got}`;
        }
        return `read ${n}`;
      }
      case 'at-once':
        return (await Promise.all(Array.from({ length: asked.n ?? 0 }, () => read(cx, key)))).join(',');
      case 'late-set': {
        setTimeout(async () => log('info', `late-set ${key}: ${await attempt(() => cx.set(key, '"late"'))}`), asked.afterMs ?? 0);
        await sleep(asked.answerAfterMs ?? 0);
        return 'answered';
      }
      case 'busy': {
        const until = Date.now() + (asked.afterMs ?? 0);
        while (Date.now() < until);
        return `busy done|${await attempt(() => cx.set(key, '"landed"'))}`;
      }
      case 'spin': {
        const until = Date.now() + (asked.afterMs ?? 0);
        while (Date.now() < until);
        return 'spun';
      }
      case 'keep':
        kept = cx;
        return 'kept';
      case 'use-kept': {
        const handle = kept;
        if (handle === undefined) return 'nothing kept';
        return `${await read(handle, 'k')}|${await attempt(() => handle.set('k', '"from a kept handle"'))}`;
      }
      default:
        return `unknown op ${asked.op}`;
    }
  },
};
