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
// - `send`: after `waitMs`, POSTs `bytes` bytes to `url`, whole with its length declared (`mode`
//   `declared`, the default) or as a stream of `chunk` bytes with no length declared (`streamed`);
//   `get` instead GETs it; `times` sends it that many times, stopping at the first failure; `file` is
//   read first. `names` writes the header `lf-call` on each request: `self` is the id this call was
//   lent in its envelope, anything else is written as it is. `contentLength` writes that
//   `content-length` on a streamed request; `contentLengths` writes each of them as a further `content-length`;
//   `namesTwice` writes a second `lf-call`; `transferEncoding` writes that header. `holdMs` waits after the sending, before answering.
//   Answers `ok:status <code>` or `err:<the failure>`, joined by `|`;
//   `bg-send` starts the same sending without waiting for it, and answers `started` after `holdMs`
//   (50 by default); `bg-result` answers what it got;
// - `late-send`: answers `started` at once, and `url` is fetched `lateMs` later, by work left running;
//   `late-result` answers what it got;
// - `echo`: answers at once, touching nothing.

import { log } from 'lf:module/host@0.1.0';
import { put, read } from 'lf:module/call-files@0.1.0';
import { send as sendRequest } from 'wasi:http/client@0.3.0';
import { Fields, Request } from 'wasi:http/types@0.3.0';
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
  url?: string;
  mode?: 'declared' | 'streamed' | 'get';
  waitMs?: number;
  lateMs?: number;
  times?: number;
  names?: string;
  contentLength?: string;
  contentLengths?: string[];
  transferEncoding?: string;
  namesTwice?: string;
  holdMs?: number;
  lfHost?: { call?: string };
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

// The component's own `fetch` sends a whole body with its length declared; a body with no length
// declared is built from the request interface itself.
async function streamed(url: string, bytes: number, chunk: number, fields: [string, string][]): Promise<string> {
  const wit = Reflect.get(globalThis, 'wit');
  const parts = /^(https?):\/\/([^/?#]+)([^#]*)/i.exec(url);
  if (parts === null) throw new Error(`not a URL: ${url}`);
  const { readable, writable } = wit.Stream(wit.Stream.U8);
  void (async () => {
    try {
      for (let at = 0; at < bytes; at += chunk) await writable.writeAll(new Uint8Array(Math.min(chunk, bytes - at)));
    } catch {
      // The host ended the request; `send` reports it.
    } finally {
      writable.drop();
    }
  })();
  const trailers = wit.Future.from({ tag: 'ok' }, wit.Future.RESULT_OPTION_OTHER_ERROR_CODE);
  const [request, transmitted] = Request.new(Fields.fromList(fields.map(([name, value]) => [name, new TextEncoder().encode(value)] as [string, Uint8Array])), readable, trailers.readable, undefined);
  transmitted.drop();
  request.setMethod({ tag: 'post' });
  request.setScheme({ tag: parts[1].toLowerCase() === 'https' ? 'HTTPS' : 'HTTP' });
  request.setAuthority(parts[2]);
  request.setPathWithQuery(parts[3] === '' ? '/' : parts[3]);
  try {
    const response = await sendRequest(request);
    return `status ${response.getStatusCode()}`;
  } catch (error) {
    throw new Error(error instanceof Error ? error.message : JSON.stringify(error));
  }
}

async function sending(asked: Asked): Promise<string> {
  if (asked.waitMs !== undefined) await sleep(asked.waitMs);
  const url = asked.url ?? '';
  const bytes = asked.bytes ?? 0;
  const naming: Record<string, string> = {};
  if (asked.names !== undefined) naming['lf-call'] = asked.names === 'self' ? (asked.lfHost?.call ?? '') : asked.names;
  const fields = Object.entries(naming);
  if (asked.namesTwice !== undefined) fields.push(['lf-call', asked.namesTwice]);
  if (asked.contentLength !== undefined) fields.push(['content-length', asked.contentLength]);
  for (const length of asked.contentLengths ?? []) fields.push(['content-length', length]);
  if (asked.transferEncoding !== undefined) fields.push(['transfer-encoding', asked.transferEncoding]);
  const answers: string[] = [];
  for (let i = 0; i < (asked.times ?? 1); i++) {
    const answer = await attempt(async () => {
      if (asked.mode === 'streamed') return streamed(url, bytes, asked.chunk ?? 1000, fields);
      const response = await fetch(url, asked.mode === 'get' ? { headers: naming } : { method: 'POST', headers: naming, body: new Uint8Array(bytes) });
      return `status ${response.status}`;
    });
    answers.push(answer);
    if (answer.startsWith('err:')) break;
  }
  if (asked.holdMs !== undefined) await sleep(asked.holdMs);
  return answers.join('|');
}

let late = 'nothing yet';
let background = 'nothing yet';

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
      case 'send':
        if (asked.file !== undefined) await reading(cx, asked.file);
        return sending(asked);
      case 'late-send':
        void sleep(asked.lateMs ?? 100).then(async () => {
          late = await sending({ op: 'send', url: asked.url, mode: 'get' });
        });
        return 'started';
      case 'bg-send':
        void sending({ ...asked, holdMs: undefined }).then((answer) => {
          background = answer;
        });
        await sleep(asked.holdMs ?? 50);
        return 'started';
      case 'bg-result':
        return background;
      case 'late-result':
        return late;
      case 'echo':
        return 'echo';
      default:
        return `unknown op ${asked.op}`;
    }
  },
};
