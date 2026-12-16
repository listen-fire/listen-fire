// A raw component of the `adapter-component-files` and `adapter-component-state-files` worlds
// (one source, built twice by build.mjs). Each envelope is `{ op, ... }`; the file and state ops
// answer `ok:<value>` or `err:<the host's text>`:
// - `put`: stores `bytes` bytes (5 by default) as `name`, declaring `size` (`bytes` by default;
//   `"none"` declares none), in chunks of `chunk` bytes. Byte `i` of the file is `i % 251`. It
//   pauses `pauseMs` once `pauseAt` bytes are written, waits for ever at `stallAt`, and computes
//   without ever waiting at `spinAt`. Logs `put <name>: <answer>`;
//   `emptyForever` sends empty chunks for ever instead;
// - `read`: reads the file value `file` (a JSON text), answering its bytes, chunks and largest chunk;
// - `pipe`: reads `file` and stores its stream as `copy.bin`, the bytes passing from host to host;
// - `cross`: stores a file of `bytes` bytes, publishes its value as `me` in a module global, waits
//   for the value published as `other`, then reads its own file and the other's;
// - `many`: stores `count` files of one byte, stopping at the first refusal;
// - `reads-then-put`: reads each file value of `files`, then stores one byte;
// - `keep`: keeps the call's handle in a module global; `use-kept` puts and reads through it;
// - `streams`: opens `count` reads of `file` without taking a byte from any, and answers what each
//   `read` answered, `open` or `err:<the host's text>`;
// - `peek`: reads one chunk of `file` and stops, dropping its stream;
// - `read-then-answer`: reads `file` to its end, then answers the text `answer` as it is;
// - `answer`: answers the text `answer` as it is;
// - `wait`: answers after `ms`;
// - `get` `key`, `set` `key` `value`: the state functions the handle also has;
// - `echo`: answers at once, touching nothing.

import { log } from 'lf:module/host@0.1.0';
import { put, read } from 'lf:module/call-files@0.1.0';
import { installComponentGlobals } from '../../../../../packages/module-kit/component/globals';
import type { CallCtx } from '../../../../../packages/module-kit/component/state';

installComponentGlobals();

type Asked = {
  op: string;
  key?: string;
  value?: string;
  name?: string;
  bytes?: number;
  size?: number | 'none';
  chunk?: number;
  pauseAt?: number;
  pauseMs?: number;
  stallAt?: number;
  spinAt?: number;
  file?: string;
  me?: string;
  other?: string;
  count?: number;
  ms?: number;
  files?: string[];
  emptyForever?: boolean;
  answer?: string;
};

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));
const shared: Record<string, string> = {};
let kept: CallCtx | undefined;

async function attempt(run: () => Promise<unknown>): Promise<string> {
  try {
    return `ok:${await run()}`;
  } catch (error) {
    return `err:${error instanceof Error ? error.message : String(error)}`;
  }
}

// The build tool lowers an async generator to the parameter's own stream type; a stream made with
// `wit.Stream` traps in this position.
async function* pattern(asked: Asked) {
  if (asked.emptyForever) for (;;) yield new Uint8Array(0);
  const total = asked.bytes ?? 5;
  const size = asked.chunk ?? 65536;
  const cycle = new Uint8Array(size + 251);
  for (let i = 0; i < cycle.length; i++) cycle[i] = i % 251;
  let paused = false;
  for (let at = 0; at < total; at += size) {
    if (asked.stallAt !== undefined && at >= asked.stallAt) await new Promise(() => {});
    if (asked.spinAt !== undefined && at >= asked.spinAt) for (;;) {}
    if (asked.pauseAt !== undefined && at >= asked.pauseAt && !paused) {
      paused = true;
      await sleep(asked.pauseMs ?? 0);
    }
    const start = at % 251;
    yield cycle.slice(start, start + Math.min(size, total - at));
  }
}

function declared(asked: Asked): bigint | undefined {
  if (asked.size === 'none') return undefined;
  return BigInt(asked.size ?? asked.bytes ?? 5);
}

async function putting(cx: CallCtx, asked: Asked): Promise<string> {
  const name = asked.name ?? 'hello.txt';
  const answer = await attempt(() => put(cx, name, 'application/octet-stream', declared(asked), pattern(asked)));
  log('info', `put ${name}: ${answer}`);
  return answer;
}

async function reading(cx: CallCtx, file: string): Promise<string> {
  return attempt(async () => {
    const stream = await read(cx, file);
    let bytes = 0;
    let chunks = 0;
    let largest = 0;
    for await (const chunk of stream) {
      bytes += chunk.length;
      chunks++;
      if (chunk.length > largest) largest = chunk.length;
    }
    return JSON.stringify({ bytes, chunks, largest });
  });
}

export const scopedAdapter = {
  async handle(cx: CallCtx, _tenant: string, envelope: string): Promise<string> {
    const asked: Asked = JSON.parse(envelope);
    switch (asked.op) {
      case 'put':
        return putting(cx, asked);
      case 'read':
        return reading(cx, asked.file ?? '{"id":"f-1"}');
      case 'pipe':
        return attempt(async () => put(cx, 'copy.bin', 'application/octet-stream', undefined, await read(cx, asked.file ?? '')));
      case 'cross': {
        const mine = await putting(cx, { op: 'put', name: `${asked.me}.bin`, bytes: asked.bytes });
        if (!mine.startsWith('ok:')) return mine;
        shared[asked.me ?? ''] = mine.slice(3);
        while (shared[asked.other ?? ''] === undefined) await sleep(10);
        const own = await reading(cx, mine.slice(3));
        const others = await reading(cx, shared[asked.other ?? '']);
        return JSON.stringify({ own, others });
      }
      case 'many': {
        for (let i = 0; i < (asked.count ?? 0); i++) {
          const answer = await attempt(() => put(cx, `${i}.bin`, 'application/octet-stream', 1n, pattern({ op: 'put', bytes: 1 })));
          if (!answer.startsWith('ok:')) return `stored ${i}, then ${answer}`;
        }
        return `stored ${asked.count}`;
      }
      case 'reads-then-put': {
        let read = 0;
        for (const file of asked.files ?? []) {
          const answer = await reading(cx, file);
          if (!answer.startsWith('ok:')) return `read ${read}|${answer}`;
          read += JSON.parse(answer.slice(3)).bytes;
        }
        const stored = await attempt(() => put(cx, 'one.bin', 'application/octet-stream', 1n, pattern({ op: 'put', bytes: 1 })));
        return `read ${read}|${stored}`;
      }
      case 'streams': {
        const open: unknown[] = [];
        const answers: string[] = [];
        for (let i = 0; i < (asked.count ?? 0); i++) {
          answers.push(await attempt(async () => (open.push(await read(cx, asked.file ?? '{"id":"f-1"}')), 'open')));
        }
        return answers.join('|');
      }
      case 'peek':
        return attempt(async () => {
          for await (const chunk of await read(cx, asked.file ?? '{"id":"f-1"}')) return chunk.length;
          return 'empty';
        });
      case 'keep':
        kept = cx;
        return 'kept';
      case 'use-kept': {
        if (kept === undefined) return 'nothing kept';
        const stored = await attempt(() => put(kept as CallCtx, 'late.bin', 'application/octet-stream', 1n, pattern({ op: 'put', bytes: 1 })));
        return `${stored}|${await reading(kept, '{"id":"f-1"}')}`;
      }
      case 'read-then-answer':
        await reading(cx, asked.file ?? '{"id":"f-1"}');
        return asked.answer ?? '';
      case 'answer':
        return asked.answer ?? '';
      case 'wait':
        await sleep(asked.ms ?? 0);
        return 'waited';
      case 'get':
        return attempt(async () => (await cx.get(asked.key ?? 'k')) ?? '(unset)');
      case 'set':
        return attempt(() => cx.set(asked.key ?? 'k', asked.value ?? 'null'));
      case 'echo':
        return 'echo';
      default:
        return `unknown op ${asked.op}`;
    }
  },
};
