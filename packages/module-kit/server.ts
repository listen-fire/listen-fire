// Wire protocol server — the counterpart to `client.ts`. Turns ANY in-process
// `Adapter` into a Node `http` request handler that speaks the remote-adapter
// protocol, so a `RemoteAdapter` (driving it over real HTTP) behaves
// identically to driving the adapter in-process.
//
// What it answers, and how, is `adapter_protocol.ts`'s, re-exported here so
// `module-kit/server` keeps naming all of it.
//
// Dependency-light by design: Node `http` types only, no express.

import type { IncomingHttpHeaders, IncomingMessage, ServerResponse } from 'node:http';
import type { Adapter } from 'module-runtime/adapter';
import type { RpcResponseShape } from 'engine-contracts';

import { adapterManifestResult, adapterProtocolMethods, answerAdapterRequest, checkEnvelope, malformedRequest, type CheckedRequest, type ProtocolAnswer } from './adapter_protocol';
import type { ServedFile } from './served_files';
import { kitCallLabel, underKitCall } from './kit_call';
import { runScopes, type RunScopes } from './run_scopes';

export * from './adapter_protocol';

function readBody(req: IncomingMessage): Promise<string> {
  return new Promise((resolve, reject) => {
    let data = '';
    req.setEncoding('utf8');
    req.on('data', (chunk: string) => {
      data += chunk;
    });
    req.on('end', () => resolve(data));
    req.on('error', reject);
  });
}

function send(res: ServerResponse, status: number, body: RpcResponseShape): void {
  const payload = JSON.stringify(body);
  res.writeHead(status, { 'content-type': 'application/json' });
  res.end(payload);
}

/**
 * Read one request and check it before anything is interpreted: malformed
 * transport answers HTTP 400; a protocol version other than ours, an unknown
 * method or params that do not match the method's schema answer in the
 * envelope (HTTP 200, not retryable).
 */
export async function readProtocolRequest(
  req: IncomingMessage,
): Promise<{ ok: true; request: CheckedRequest } | { ok: false; answer: ProtocolAnswer }> {
  let raw: unknown;
  try {
    raw = JSON.parse(await readBody(req));
  } catch (err) {
    return { ok: false, answer: malformedRequest(err) };
  }
  return checkEnvelope(raw);
}

/** Write one answer. */
export function sendAnswer(res: ServerResponse, answer: ProtocolAnswer): void {
  send(res, answer.status, answer.body);
}

/** The 401 an unauthenticated request gets: outside the envelope, so the
 *  client's transport layer treats it as any other non-2xx (`postRpc`). */
export const UNAUTHORIZED: ProtocolAnswer = {
  status: 401,
  body: { ok: false, error: { code: 'unauthorized', message: 'Authentication failed.', retryable: false } },
};

/**
 * Build the server handler for one adapter instance.
 *
 * `methods` defaults to the methods the adapter actually implements (computed
 * by inspecting which `Adapter` members are functions on the instance). Pass
 * an explicit list to advertise a narrower / different set in the `manifest`
 * response.
 *
 * `authenticate`, when provided, gates every request: returning `false`
 * responds HTTP 401 with a non-retryable `unauthorized` envelope.
 */
export function createAdapterProtocolHandler(opts: {
  adapter: Adapter;
  methods?: readonly string[];
  authenticate?: (headers: IncomingHttpHeaders) => boolean;
  /** Where a served-but-degraded answer is reported (a drained page cut at
   *  `DRAINED_PAGE_LIMIT`). Defaults to `console.warn`, keeping the kit free
   *  of the host's logger. */
  warn?: (message: string) => void;
  /** Hold a resolved file's bytes for one fetch; its URL (see `answerAdapterRequest`). */
  exposeFile?: (file: ServedFile) => string;
  /** Where each call's run scope is kept. Default: this handler's own. */
  runScopes?: RunScopes;
}): (req: IncomingMessage, res: ServerResponse) => Promise<void> {
  const { adapter, authenticate } = opts;
  const scopes = opts.runScopes ?? runScopes();
  const warn = opts.warn ?? ((message: string) => console.warn(message));
  const advertisedMethods = opts.methods ?? adapterProtocolMethods(adapter);

  return async function handle(req: IncomingMessage, res: ServerResponse): Promise<void> {
    if (authenticate && !authenticate(req.headers)) {
      sendAnswer(res, UNAUTHORIZED);
      return;
    }
    const read = await readProtocolRequest(req);
    if (!read.ok) {
      sendAnswer(res, read.answer);
      return;
    }
    const request = read.request;
    sendAnswer(
      res,
      await underKitCall(kitCallLabel(req.headers), () => scopes.around(request.cacheScopeId, () =>
        answerAdapterRequest(
          {
            adapter,
            warn,
            manifest: () => adapterManifestResult(adapter, advertisedMethods),
            ...(opts.exposeFile !== undefined ? { exposeFile: opts.exposeFile } : {}),
          },
          request,
        ),
      )),
    );
  };
}
