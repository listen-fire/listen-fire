// The process transport's server half: any module served over adapter
// protocol 2. Each request builds the module afresh over a context made from
// that request — its tenant (the team header), its credential (the envelope's)
// — so nothing of one install's call outlives it. A credential the module
// changes (`ctx.credential.update`) rides back as the answer's
// `credentialUpdate`, on a failure too. A file whose bytes the module
// resolves (`resolveFileRef`) is held for one fetch at a URL of the server's
// own (`served_files.ts`).

import { ADAPTER_TEAM_HEADER } from 'engine-contracts';
import type { BrowserSlot } from 'module-runtime/browser';

import type { IncomingHttpHeaders, IncomingMessage, ServerResponse } from 'node:http';

import type { ModuleDefinition, LentFiles, ModuleKv, ModuleLog, ModuleModels, ModuleOcr, ModulePluginAnswers, ModuleRecords, ModuleSpend } from './define';

import { answerCheckedRequest } from './answer_envelope';
import { kitCallLabel, labelledFetch, underKitCall } from './kit_call';
import { fetchWithoutStreamedBodies } from './request_body';
import { runScopes, type RunScopes } from './run_scopes';
import { servedFiles, type ServedFile, type ServedFiles } from './served_files';
import { UNAUTHORIZED, readProtocolRequest, sendAnswer, type CheckedRequest, type ProtocolAnswer } from './server';

export interface ModuleServerOptions {
  definition: ModuleDefinition;
  /** Gates every request; false answers HTTP 401. */
  authenticate?: (headers: IncomingHttpHeaders) => boolean;
  log: ModuleLog;
  /** The module's `ctx.fetch` before the limits door wraps it, on a call
   *  that hands one. Default: the global fetch. */
  fetch?: typeof fetch;
  files: LentFiles;
  /** The kv of the tenant a request names. */
  kvFor: (tenant: string) => ModuleKv;
  /** The models the serving host lends; default: refused by name. Given
   *  each request's spend, so a host door's cost is charged to the call. */
  models?: ModuleModels | ((spend: ModuleSpend, call: { tenant: string }) => ModuleModels);
  /** The browser the serving host lends; default: the empty slot, refused
   *  by name. */
  browser?: BrowserSlot;
  /** The OCR the serving host lends; default: the empty slot, refused by
   *  name. Given each request's spend, as the models are. */
  ocr?: ModuleOcr | ((spend: ModuleSpend) => ModuleOcr);
  /** The serving host's records door; default: refused by name. */
  records?: ModuleRecords;
  /** The serving host's plugins door; default: a host that keeps no answers. */
  pluginAnswers?: ModulePluginAnswers;
  baseUrlOverride?: string;
  /** Construction arguments for every request (an entry position); a
   *  request's own `settings` (its install's) are laid over them. */
  constructionArgs?: Readonly<Record<string, string>>;
  /** Where callers reach this server, for the URLs of the files it holds.
   *  Never taken from a request's Host header (a caller could name any host);
   *  absent, a file without a URL of its own is not served. */
  publicUrl?: string;
  /** Where each call's run scope is kept. Default: this handler's own. */
  runScopes?: RunScopes;
}

function headerValue(headers: IncomingHttpHeaders, name: string): string | undefined {
  const value = headers[name];
  return Array.isArray(value) ? value[0] : value;
}

/** One request, answered by the module built for it. */
async function answer(
  options: ModuleServerOptions,
  req: IncomingMessage,
  request: CheckedRequest,
  files: ServedFiles,
): Promise<ProtocolAnswer> {
  const { publicUrl } = options;
  const tenant = headerValue(req.headers, ADAPTER_TEAM_HEADER) ?? '';
  const label = kitCallLabel(req.headers);
  const ownFetch = options.fetch ?? fetchWithoutStreamedBodies(fetch);
  return answerCheckedRequest(
    options.definition,
    { tenant, request },
    {
      fetch: label === undefined ? ownFetch : labelledFetch(ownFetch),
      log: options.log,
      files: options.files,
      kv: options.kvFor(tenant),
      ...(options.models !== undefined ? { models: options.models } : {}),
      ...(options.browser !== undefined ? { browser: options.browser } : {}),
      ...(options.ocr !== undefined ? { ocr: options.ocr } : {}),
      ...(options.records !== undefined ? { records: options.records } : {}),
      ...(options.pluginAnswers !== undefined ? { pluginAnswers: options.pluginAnswers } : {}),
      ...(options.baseUrlOverride !== undefined ? { baseUrlOverride: options.baseUrlOverride } : {}),
      ...(options.constructionArgs !== undefined ? { constructionArgs: options.constructionArgs } : {}),
      ...(publicUrl !== undefined ? { exposeFile: (file: ServedFile) => files.expose(file, publicUrl) } : {}),
    },
  );
}

/** The HTTP handler that serves one module over adapter protocol 2. */
export function createModuleProtocolHandler(options: ModuleServerOptions): (req: IncomingMessage, res: ServerResponse) => Promise<void> {
  const files = servedFiles();
  const scopes = options.runScopes ?? runScopes();
  return async function handle(req, res) {
    if (files.serve(req, res)) return;
    if (options.authenticate && !options.authenticate(req.headers)) {
      sendAnswer(res, UNAUTHORIZED);
      return;
    }
    const read = await readProtocolRequest(req);
    if (!read.ok) {
      sendAnswer(res, read.answer);
      return;
    }
    const request = read.request;
    sendAnswer(res, await underKitCall(kitCallLabel(req.headers), () => scopes.around(request.cacheScopeId, () => answer(options, req, request, files))));
  };
}
