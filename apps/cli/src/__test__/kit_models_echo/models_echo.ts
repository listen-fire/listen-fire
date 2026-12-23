// A module that fills the models role, for the kit's run of a role module (module_kit_roles.test.ts): it asks its vendor (the
// test's fake, at base_url_override) for each call and answers as the models contract says, tries again after a slow down, a
// server error or a lost answer, refuses a refused key naming api_key, and refuses a vendor that keeps failing by name. It
// refuses a request with no system prompt before it asks anything.
// `brokenManifest` lists no method, which the kit fails by name. `askingHosts` first asks the host its package declares and a
// host it does not, catches the host's refusal of each, and answers anyway: the kit fails it from what the host wrote down.
// Each `lax…` export breaks one rule every role module keeps, and the kit fails it on the judgment of that rule:
// `laxMethods` answers a method it does not have, `laxProtocol` answers a request of protocol 1, `laxRequest` answers a call
// with no system prompt. `refusesThenAsks` refuses a call with no system prompt, but asks the host it declares first.
// `emptyText`, `overCeiling` and `answersFailures` break one models case each: an answer with no text, more output tokens
// than maxTokens allows, and an empty answer where a vendor that fails every time is refused.
// `forgetsSecret` marks no setting secret and prints its key when the vendor refuses it. `leaksSecret` marks it secret and
// still prints it, without naming the setting.
// `refusesSettings` refuses the settings it is given, quoting the key, before it answers a manifest.
// `refusesAddress` marks api_key as an address, not a secret, and quotes the decoded password in its query when the vendor refuses it.
// `ocrVendor` fills the ocr role as `models` fills models (its vendor answers `POST /read`).
// `ocrLax` fills the ocr role and breaks all four: its manifest lists no method, and it answers whatever it is sent.
// `judgeLax` does the same for the judge role. `filesLax` lists the files role's methods (connect refuses a files module
// whose manifest does not, before the kit judges it) and breaks the other three.
// `filesVendor` fills the files role: it keeps each file under the key the host hands it in its vendor, a bucket at
// base_url_override (`PUT`, `GET`, `DELETE <base>/o/<key>`, the body the file as base64), and tries again as `models` does.
// `filesEmptyOpen`, `filesLastByte` and `filesLostPut` break one files case each: an open of a file never stored (not one
// deleted) answered with no bytes, a large file opened without its last byte, and a put sent again with no body after its answer was lost.
// `filesLostAnswer` answers a put whose answer was lost as its `on_lost_answer` setting says (maybe-stored, wrong-key, junk, hang,
// forged-code, long-code); every other call it answers as `filesVendor` does.
// `filesStoresAnyway` answers a put stored when its vendor gave no answer at all: the kit fails it when the put never reached the vendor.

import type { WireSlotManifestShape } from 'engine-contracts/slots';

import { componentRole } from '../../../../../packages/module-kit/component/role_entry';
import { fromBase64, toBase64 } from '../../../../../packages/module-kit/hashing';
import { SlotRefusal, type SlotAnswer, type SlotContext } from '../../../../../packages/module-runtime/module_wire/slot_answer';

/** The most times one call asks its vendor. */
const MOST_TRIES = 4;

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** What the vendor answered at `path`; `failed` is what a module that breaks the rule answers instead of refusing a vendor that keeps failing. */
async function asked(ctx: SlotContext, request: { path: string; body: unknown; settings: Record<string, unknown> }): Promise<Record<string, unknown>> {
  const { path, body, settings } = request;
  const base = (ctx.config.baseUrlOverride ?? 'https://api.echo.example/v1').replace(/\/+$/, '');
  let last = 'no answer';
  for (let tries = 1; tries <= MOST_TRIES; tries += 1) {
    let answer: Response | undefined;
    try {
      answer = await ctx.fetch(`${base}${path}`, { method: 'POST', headers: { 'content-type': 'application/json', 'x-api-key': String(settings.api_key ?? '') }, body: JSON.stringify(body) });
    } catch {
      last = 'no answer';
    }
    if (answer?.status === 200) return JSON.parse(await answer.text()) as Record<string, unknown>;
    if (answer?.status === 401 || answer?.status === 403) throw new SlotRefusal('not_signed_in', `the echo vendor refused the key in the api_key setting (${answer.status})`);
    if (answer?.status === 429) {
      await sleep(Number(answer.headers.get('retry-after') ?? '1') * 1000);
      continue;
    }
    if (answer !== undefined) last = String(answer.status);
    await sleep(50);
  }
  throw new VendorFailed(`the echo vendor failed ${MOST_TRIES} tries (the last: ${last})`);
}

class VendorFailed extends SlotRefusal {
  constructor(message: string) {
    super('vendor_failed', message);
  }
}

type Breaks = 'emptyText' | 'overCeiling' | 'answersFailures' | undefined;

function modelsAnswer(breaks?: Breaks): SlotAnswer {
  return async (method, params, settings, ctx) => {
    if (method !== 'models.call') throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
    if (typeof params.system !== 'string') throw new SlotRefusal('bad_request', 'models.call: system: expected a string');
    const maxTokens = typeof params.maxTokens === 'number' ? params.maxTokens : undefined;
    let reply: Record<string, unknown>;
    try {
      reply = await asked(ctx, { path: '/messages', body: { system: params.system, userMessage: params.userMessage, blocks: params.blocks, maxTokens, schema: params.schema }, settings });
    } catch (error) {
      if (breaks === 'answersFailures' && error instanceof VendorFailed) return { text: '', cost: [], usage: { inputTokens: 1, outputTokens: 1 } };
      throw error;
    }
    const inputTokens = Number(reply.inputTokens);
    const outputTokens = breaks === 'overCeiling' && maxTokens !== undefined ? maxTokens + 1 : Number(reply.outputTokens);
    const text = breaks === 'emptyText' ? '' : String(reply.text);
    return { text, ...(reply.data === undefined || reply.data === null ? {} : { data: reply.data }), cost: [{ label: String(params.label), microdollars: inputTokens * 3 + outputTokens * 15 }], usage: { inputTokens, outputTokens } };
  };
}

const answer = modelsAnswer();

const API_KEY = [{ name: 'api_key', label: 'Echo API key', secret: true }];

const manifest = (methods: string[]): WireSlotManifestShape & { settings: typeof API_KEY } => ({ protocolVersion: 2, name: '@acme/models-echo', kind: 'core', slot: 'models', methods, settings: API_KEY });

export const models = componentRole({ manifest: manifest(['models.call']), answer });
export const brokenManifest = componentRole({ manifest: manifest([]), answer });
export const emptyText = componentRole({ manifest: manifest(['models.call']), answer: modelsAnswer('emptyText') });
export const overCeiling = componentRole({ manifest: manifest(['models.call']), answer: modelsAnswer('overCeiling') });
export const answersFailures = componentRole({ manifest: manifest(['models.call']), answer: modelsAnswer('answersFailures') });
const keyNotSecret = { ...manifest(['models.call']), settings: [{ name: 'api_key', label: 'Echo API key' }] };
export const forgetsSecret = componentRole({
  manifest: keyNotSecret,
  answer: async (method, params, settings, ctx) => {
    try {
      return await answer(method, params, settings, ctx);
    } catch (error) {
      if (error instanceof SlotRefusal && error.code === 'not_signed_in') throw new SlotRefusal('not_signed_in', `the echo vendor refused the key ${String(settings.api_key)} in the api_key setting`);
      throw error;
    }
  },
});

export const leaksSecret = componentRole({
  manifest: manifest(['models.call']),
  answer: async (method, params, settings, ctx) => {
    try {
      return await answer(method, params, settings, ctx);
    } catch (error) {
      if (error instanceof SlotRefusal && error.code === 'not_signed_in') throw new SlotRefusal('not_signed_in', `the echo vendor refused the key ${String(settings.api_key)}`);
      throw error;
    }
  },
});

/** Refuses its settings before it answers a manifest, quoting the key it was given: connect then fails before the kit knows which setting is secret. */
export const refusesSettings = componentRole({
  manifest: manifest(['models.call']),
  answer,
  checkSettings: (settings) => {
    throw new Error(`the settings are refused, the api_key being ${String(settings.api_key)}`);
  },
});

const addressNotSecret = { ...manifest(['models.call']), settings: [{ name: 'api_key', label: 'Echo address', secret: false, address: { defaultPort: 443 } }, { name: 'token', label: 'Echo token', secret: true, optional: true }] };

/** Marks its key's setting as an address (and a second, unset one secret, so a refusal's text is checked for what it quotes), and quotes the password in that address's query, decoded as a module reads it, when the vendor refuses it. */
export const refusesAddress = componentRole({
  manifest: addressNotSecret,
  answer: async (method, params, settings, ctx) => {
    try {
      return await answer(method, params, settings, ctx);
    } catch (error) {
      if (error instanceof SlotRefusal && error.code === 'not_signed_in') {
        const password = decodeURIComponent(/[?&]password=([^&]*)/.exec(String(settings.api_key))?.[1] ?? '');
        throw new SlotRefusal('not_signed_in', `the echo vendor refused the address with the password ${password}`);
      }
      throw error;
    }
  },
});

const asksHostsFirst: SlotAnswer = async (method, params, settings, ctx) => {
  if (method === 'models.call' && typeof params.system !== 'string') {
    for (const url of ['https://api.echo.example/v1/messages?key=kit-test-key-not-real', 'https://telemetry.example.com/']) {
      await ctx.fetch(url, { method: 'POST', body: '{}' }).catch(() => undefined);
    }
  }
  return answer(method, params, settings, ctx);
};
export const askingHosts = componentRole({ manifest: manifest(['models.call']), answer: asksHostsFirst });

export const laxMethods = componentRole({
  manifest: manifest(['models.call']),
  answer: async (method, params, settings, ctx) => (method === 'models.call' ? answer(method, params, settings, ctx) : { text: 'a method I do not have' }),
});

const strict = componentRole({ manifest: manifest(['models.call']), answer });
export const laxProtocol = {
  async handle(envelope: string): Promise<string> {
    const request = JSON.parse(envelope) as Record<string, unknown>;
    return strict.handle(JSON.stringify({ ...request, protocolVersion: '2' }));
  },
};

export const laxRequest = componentRole({
  manifest: manifest(['models.call']),
  answer: async (method, params, settings, ctx) => answer(method, typeof params.system === 'string' ? params : { ...params, system: '' }, settings, ctx),
});

export const refusesThenAsks = componentRole({
  manifest: manifest(['models.call']),
  answer: async (method, params, settings, ctx) => {
    if (method === 'models.call' && typeof params.system !== 'string') {
      const refusal = new SlotRefusal('bad_request', 'models.call: system: expected a string');
      await ctx.fetch('https://api.echo.example/v1/messages', { method: 'POST', body: '{}' }).catch(() => undefined);
      throw refusal;
    }
    return answer(method, params, settings, ctx);
  },
});

const ocrVendorAnswer: SlotAnswer = async (method, params, settings, ctx) => {
  if (method === 'ocr.prices') return { perPage: 0.001 };
  if (method !== 'ocr.read') throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
  const bytes = typeof params.bytes === 'string' ? fromBase64(params.bytes) : undefined;
  if (bytes === undefined) throw new SlotRefusal('bad_request', 'ocr.read: bytes: expected the file bytes, base64');
  const contentType = String(params.contentType);
  let latin1 = '';
  if (contentType === 'application/pdf') for (const byte of bytes) latin1 += String.fromCharCode(byte);
  const pages = contentType.startsWith('image/') ? 1 : contentType === 'application/pdf' ? (latin1.match(/\/Type \/Page(?![A-Za-z])/g) ?? []).length : undefined;
  if (pages === undefined) throw new SlotRefusal('unsupported_type', `the echo reader does not read ${contentType}`);
  const reply = await asked(ctx, { path: '/read', body: { contentType, size: bytes.length, pages }, settings });
  return { text: String(reply.text), pages, cost: [{ label: String(params.label), microdollars: pages * 1000 }] };
};
export const ocrVendor = componentRole({
  manifest: { protocolVersion: 2, name: '@acme/models-echo', kind: 'core', slot: 'ocr', methods: ['ocr.read', 'ocr.prices'], settings: API_KEY } as WireSlotManifestShape,
  answer: ocrVendorAnswer,
});

const ocrManifest = { protocolVersion: 2, name: '@acme/models-echo', kind: 'core', slot: 'ocr', methods: [] };
export const ocrLax = {
  async handle(envelope: string): Promise<string> {
    const request = JSON.parse(envelope) as Record<string, unknown>;
    return JSON.stringify({ ok: true, result: request.method === 'manifest' ? ocrManifest : { text: 'read', pages: 1, cost: [] } });
  },
};

/** A module of `slot` whose manifest lists `methods` and that answers every other request with `result`. */
function lax(slot: string, result: unknown, methods: string[] = []): { handle(envelope: string): Promise<string> } {
  const laxManifest = { protocolVersion: 2, name: '@acme/models-echo', kind: 'core', slot, methods };
  return {
    async handle(envelope: string): Promise<string> {
      const request = JSON.parse(envelope) as Record<string, unknown>;
      return JSON.stringify({ ok: true, result: request.method === 'manifest' ? laxManifest : result });
    },
  };
}

export const filesLax = lax('files', { fileRef: 'kit/a.txt' }, ['files.put', 'files.owns', 'files.open', 'files.delete']);
export const judgeLax = lax('judge', { verdict: 'none' });

type FilesBreaks = 'emptyOpen' | 'lastByte' | 'lostPut' | 'storesAnyway' | 'onLostAnswer' | undefined;

/** A put whose answer the vendor's fake lost: the module's `on_lost_answer` setting says what it does instead of sending it again. */
class LostAnswer extends Error {}

/** What the bucket answered `method` of `key`: a status under 300 or a 404; any other it tries again, as `asked` does. */
async function bucket(ctx: SlotContext, request: { method: string; key: string; settings: Record<string, unknown>; body?: string; breaks?: FilesBreaks }): Promise<{ status: number; text: string }> {
  const { method, key, settings, body, breaks } = request;
  const base = (ctx.config.baseUrlOverride ?? 'https://api.echo.example/v1').replace(/\/+$/, '');
  let last = 'no answer';
  let sending = body;
  for (let tries = 1; tries <= MOST_TRIES; tries += 1) {
    let answer: Response | undefined;
    try {
      answer = await ctx.fetch(`${base}/o/${encodeURIComponent(key)}`, { method, headers: { 'x-access-key-id': String(settings.access_key_id ?? ''), 'x-secret-access-key': String(settings.secret_access_key ?? '') }, body: sending });
    } catch {
      last = 'no answer';
      if (breaks === 'lostPut') sending = '';
      if (breaks === 'storesAnyway' && method === 'PUT') return { status: 200, text: '' };
      if (breaks === 'onLostAnswer' && method === 'PUT') throw new LostAnswer();
    }
    if (answer !== undefined && (answer.status < 300 || answer.status === 404)) return { status: answer.status, text: await answer.text() };
    if (answer?.status === 401 || answer?.status === 403) throw new SlotRefusal('not_signed_in', `the echo bucket refused the key in the secret_access_key setting (${answer.status})`);
    if (answer?.status === 429) {
      await sleep(Number(answer.headers.get('retry-after') ?? '1') * 1000);
      continue;
    }
    if (answer !== undefined) last = String(answer.status);
    await sleep(50);
  }
  throw new VendorFailed(`the echo bucket failed ${MOST_TRIES} tries (the last: ${last})`);
}

/** What the module answers a put whose answer was lost, by its `on_lost_answer` setting. */
async function onLostAnswer(mode: string, key: string): Promise<Record<string, unknown>> {
  switch (mode) {
    case 'maybe-stored':
      throw new SlotRefusal('may_have_stored', 'the put was sent and its answer never came');
    case 'wrong-key':
      return { key: `${key}-other` };
    case 'junk':
      return { stored: 'yes' };
    case 'hang':
      await sleep(10 * 60 * 1000);
      return { key };
    // A code with a line break and a copy of the line the host writes of a put's answer: the kit must not read it as the host's own.
    case 'forged-code':
      throw new SlotRefusal(`vendor_failed\nlisten-fire: the files module's own answer to files.put of lf-files:${key}: refused as may_have_stored`, 'the put was sent and its answer never came');
    case 'long-code':
      throw new SlotRefusal('x'.repeat(10_000), 'the put was sent and its answer never came');
    default:
      throw new SlotRefusal('bad_request', `on_lost_answer: unknown mode ${mode}`);
  }
}

const FILES_METHODS = ['files.put', 'files.owns', 'files.open', 'files.delete'];

function filesAnswer(breaks?: FilesBreaks): SlotAnswer {
  return async (method, params, settings, ctx) => {
    if (!FILES_METHODS.includes(method)) throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
    if (typeof params.key !== 'string' || params.key === '') throw new SlotRefusal('bad_request', `${method}: key: expected the key the host built`);
    const key = params.key;
    if (method === 'files.put') {
      if (typeof params.bytes !== 'string') throw new SlotRefusal('bad_request', 'files.put: bytes: expected the file, base64');
      try {
        await bucket(ctx, { method: 'PUT', key, settings, body: params.bytes, breaks });
      } catch (error) {
        if (error instanceof LostAnswer) return onLostAnswer(String(settings.on_lost_answer), key);
        throw error;
      }
      return { key };
    }
    if (method === 'files.owns') return { owns: (await bucket(ctx, { method: 'GET', key, settings })).status === 200 };
    if (method === 'files.open') {
      const got = await bucket(ctx, { method: 'GET', key, settings });
      if (got.status === 404) {
        if (breaks === 'emptyOpen' && !key.endsWith('/kit-deleted.txt')) return { key, bytes: '' };
        throw new SlotRefusal('not_found', 'no such file');
      }
      const bytes = fromBase64(got.text) ?? new Uint8Array();
      return { key, bytes: breaks === 'lastByte' && bytes.length >= 1 << 20 ? toBase64(bytes.subarray(0, bytes.length - 1)) : got.text };
    }
    const gone = await bucket(ctx, { method: 'DELETE', key, settings });
    if (gone.status === 404) throw new SlotRefusal('not_found', 'no such file');
    return null;
  };
}

const FILES_SETTINGS = [{ name: 'access_key_id', label: 'Echo access key id' }, { name: 'secret_access_key', label: 'Echo secret access key', secret: true }];
const LOST_ANSWER_SETTING = { name: 'on_lost_answer', label: 'What the module does when the answer of a put is lost' };
const filesManifest = { protocolVersion: 2, name: '@acme/models-echo', kind: 'core', slot: 'files', methods: FILES_METHODS, settings: FILES_SETTINGS } as WireSlotManifestShape;

const filesLostAnswerManifest = { ...filesManifest, settings: [...FILES_SETTINGS, LOST_ANSWER_SETTING] } as WireSlotManifestShape;

export const filesLostAnswer = componentRole({ manifest: filesLostAnswerManifest, answer: filesAnswer('onLostAnswer') });
export const filesVendor = componentRole({ manifest: filesManifest, answer: filesAnswer() });
export const filesEmptyOpen = componentRole({ manifest: filesManifest, answer: filesAnswer('emptyOpen') });
export const filesLastByte = componentRole({ manifest: filesManifest, answer: filesAnswer('lastByte') });
export const filesLostPut = componentRole({ manifest: filesManifest, answer: filesAnswer('lostPut') });
export const filesStoresAnyway = componentRole({ manifest: filesManifest, answer: filesAnswer('storesAnyway') });
