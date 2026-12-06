// The hello fixture in Node. jco turns the component into JavaScript in
// memory; its WASI 0.3 imports come from preview3-shim and those of the
// QuickJS runtime inside it (WASI 0.2) from preview2-shim. Outbound HTTP
// passes an allowed-hosts check first. Runs with plain `node --test` on a Node
// whose WebAssembly has JSPI unflagged (24.20 and later).
//
//   node --test crates/module-component/tests/fixture/hello/

import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import http from 'node:http';
import { createRequire } from 'node:module';
import { before, test } from 'node:test';
import { pathToFileURL } from 'node:url';

import { buildHello } from './build.mjs';

const fromKit = createRequire(new URL('../../../../../packages/module-kit/package.json', import.meta.url));
const load = (specifier) => import(pathToFileURL(fromKit.resolve(specifier)).href);

const [{ transpileBytes }, cli, clocks, filesystem, io, random, clocks3, http3] = await Promise.all([
  load('@bytecodealliance/jco-transpile'),
  load('@bytecodealliance/preview2-shim/cli'),
  load('@bytecodealliance/preview2-shim/clocks'),
  load('@bytecodealliance/preview2-shim/filesystem'),
  load('@bytecodealliance/preview2-shim/io'),
  load('@bytecodealliance/preview2-shim/random'),
  load('@bytecodealliance/preview3-shim/clocks'),
  load('@bytecodealliance/preview3-shim/http'),
]);

/**
 * The host a request's authority sends to, parsed as preview3-shim parses it
 * (it sends to `${scheme}://${authority}${path}`), so user info cannot pose as
 * the host; undefined when it does not parse.
 */
function hostOf(authority) {
  try {
    return new URL(`http://${authority}`).hostname;
  } catch {
    return undefined;
  }
}

/**
 * preview3-shim's `wasi:http/client`, refusing every host but `reaches` as
 * `HTTP-request-denied`, WASI's refusal by policy, which the module's `fetch`
 * marks so `retryingFetch` does not retry it.
 */
function reachingOnly(reaches) {
  return {
    send(request) {
      const host = hostOf(request.getAuthority() ?? '');
      if (host === undefined || !reaches.includes(host)) return Promise.reject(new http3.HttpError('HTTP-request-denied'));
      return http3.client.send(request);
    },
  };
}

function importsFor({ reaches, logs }) {
  const refuseExit = () => {
    throw new Error('the module tried to exit the process');
  };
  return {
    'lf:module/host': { log: (level, message) => logs.push({ level, message }), baseUrlOverride: () => undefined },
    'wasi:cli/environment': { getEnvironment: () => [], getArguments: () => [], initialCwd: () => undefined },
    'wasi:cli/exit': { exit: refuseExit, exitWithCode: refuseExit },
    'wasi:cli/stdin': cli.stdin,
    'wasi:cli/stdout': cli.stdout,
    'wasi:cli/stderr': cli.stderr,
    'wasi:cli/terminal-input': cli.terminalInput,
    'wasi:cli/terminal-output': cli.terminalOutput,
    'wasi:cli/terminal-stdin': cli.terminalStdin,
    'wasi:cli/terminal-stdout': cli.terminalStdout,
    'wasi:cli/terminal-stderr': cli.terminalStderr,
    // jco keys an interface by name without its version, so the 0.2 and 0.3
    // monotonic clocks arrive as one object: 0.2's `subscribe-duration`
    // beside 0.3's `wait-for`.
    'wasi:clocks/monotonic-clock': { ...clocks.monotonicClock, ...clocks3.monotonicClock },
    'wasi:clocks/wall-clock': clocks.wallClock,
    'wasi:filesystem/preopens': { getDirectories: () => [] },
    'wasi:filesystem/types': filesystem.types,
    'wasi:http/client': reachingOnly(reaches),
    'wasi:http/types': http3.types,
    'wasi:io/error': io.error,
    'wasi:io/poll': io.poll,
    'wasi:io/streams': io.streams,
    'wasi:random/insecure-seed': random.insecureSeed,
  };
}

/** Transpiles the component in memory; `instantiate` gives a fresh instance. */
async function loadComponent(bytes) {
  const { files, imports } = await transpileBytes(bytes, {
    name: 'hello',
    instantiation: 'async',
    asyncMode: 'jspi',
    emitTypescriptDeclarations: false,
  });
  const code = Buffer.from(files['hello.js']).toString('base64');
  const { instantiate } = await import(`data:text/javascript;base64,${code}`);
  const cores = new Map();
  const getCoreModule = (name) => {
    if (!cores.has(name)) cores.set(name, WebAssembly.compile(files[name]));
    return cores.get(name);
  };
  return {
    imports,
    async instantiate(options) {
      const provided = importsFor(options);
      const missing = imports.filter((name) => !(name in provided));
      assert.deepEqual(missing, [], 'imports the test provides nothing for');
      const instance = await instantiate(getCoreModule, provided);
      return instance.adapter;
    },
  };
}

/** A server answering each request `answer(request, body)`, once `together` requests are in. */
async function serve(answer, together) {
  const waiting = [];
  let requests = 0;
  const server = http.createServer((request, response) => {
    requests++;
    const chunks = [];
    request.on('data', (chunk) => chunks.push(chunk));
    request.on('end', () => {
      waiting.push(() => response.end(answer(request, Buffer.concat(chunks).toString('utf8'))));
      if (waiting.length >= together) waiting.splice(0).forEach((send) => send());
    });
  });
  await new Promise((listening) => server.listen(0, '127.0.0.1', listening));
  return {
    url: `http://127.0.0.1:${server.address().port}/hello`,
    port: server.address().port,
    requests: () => requests,
    close: () => {
      server.closeAllConnections();
      server.close();
    },
  };
}

let component;
before(async () => {
  component = await loadComponent(await readFile(await buildHello()));
});

test('hello fetches through the host', async (t) => {
  const server = await serve(() => 'hi', 1);
  t.after(server.close);
  const logs = [];
  const adapter = await component.instantiate({ reaches: ['127.0.0.1'], logs });
  assert.equal(await adapter.handle('tenant-a', JSON.stringify({ url: server.url })), 'hi');
  assert.equal(logs.length, 1);
  assert.match(logs[0].message, /tenant-a/);
});

test('hello posts a body through the host', async (t) => {
  const server = await serve((request, body) => `${request.method} ${request.headers['content-type']} ${body} ✓`, 1);
  t.after(server.close);
  const adapter = await component.instantiate({ reaches: ['127.0.0.1'], logs: [] });
  const body = JSON.stringify({ name: 'Zoë 🌍' });
  assert.equal(await adapter.handle('tenant-a', JSON.stringify({ url: server.url, body })), `POST application/json ${body} ✓`);
});

test('hello is refused an unlisted host, once, even through retryingFetch', async (t) => {
  const server = await serve(() => 'hi', 1);
  t.after(server.close);
  const adapter = await component.instantiate({ reaches: ['api.airtable.com'], logs: [] });
  const answer = JSON.parse(await adapter.handle('tenant-a', JSON.stringify({ url: server.url, retrying: true })));
  assert.match(answer.error, /may not reach 127\.0\.0\.1/);
  assert.equal(answer.code, 'LF_POLICY_REFUSAL');
  assert.equal(answer.attempts, 1);
  assert.equal(server.requests(), 0);
});

test('user info does not pass for an allowed host', async (t) => {
  const server = await serve(() => 'hi', 1);
  t.after(server.close);
  const adapter = await component.instantiate({ reaches: ['api.airtable.com'], logs: [] });
  const url = `http://api.airtable.com:1@127.0.0.1:${server.port}/hello`;
  const answer = JSON.parse(await adapter.handle('tenant-a', JSON.stringify({ url })));
  assert.match(answer.error, /may not reach 127\.0\.0\.1/);
  assert.equal(answer.code, 'LF_POLICY_REFUSAL');
  assert.equal(server.requests(), 0);
});

test('one instance takes two calls at once', async (t) => {
  const server = await serve(() => 'hi', 2);
  t.after(server.close);
  const adapter = await component.instantiate({ reaches: ['127.0.0.1'], logs: [] });
  const envelope = JSON.stringify({ url: server.url });
  // The server answers neither until both are in: calls that cannot overlap time out.
  const answers = await Promise.race([
    Promise.all([adapter.handle('tenant-a', envelope), adapter.handle('tenant-b', envelope)]),
    new Promise((_, late) => setTimeout(() => late(new Error('the second call never started while the first waited')), 20_000).unref()),
  ]);
  assert.deepEqual(answers, ['hi', 'hi']);
});

test('timings', { skip: !process.env.LF_COMPONENT_TIMINGS }, async (t) => {
  const server = await serve(() => 'hi', 1);
  t.after(server.close);
  const bytes = await readFile(await buildHello());
  let started = performance.now();
  const fresh = await loadComponent(bytes);
  const transpiled = performance.now() - started;
  started = performance.now();
  const adapter = await fresh.instantiate({ reaches: ['127.0.0.1'], logs: [] });
  const instantiated = performance.now() - started;
  started = performance.now();
  await adapter.handle('t', JSON.stringify({ echo: 'x' }));
  const first = performance.now() - started;
  started = performance.now();
  for (let call = 0; call < 200; call++) await adapter.handle('t', JSON.stringify({ echo: 'x' }));
  const echo = (performance.now() - started) / 200;
  started = performance.now();
  for (let call = 0; call < 20; call++) await adapter.handle('t', JSON.stringify({ url: server.url }));
  const fetched = (performance.now() - started) / 20;
  started = performance.now();
  await fresh.instantiate({ reaches: ['127.0.0.1'], logs: [] });
  const another = performance.now() - started;
  t.diagnostic(
    `size ${bytes.length} bytes; transpile ${transpiled.toFixed(1)} ms; first instantiate (compiles) ${instantiated.toFixed(1)} ms; ` +
      `another instantiate ${another.toFixed(1)} ms; first call ${first.toFixed(2)} ms; echo call ${echo.toFixed(3)} ms; ` +
      `fetch + 50 ms wait call ${fetched.toFixed(1)} ms`,
  );
});
