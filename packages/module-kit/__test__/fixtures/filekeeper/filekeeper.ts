// A module that moves files, for the tests of file bodies in listen-fire: each write does one thing
// with the call's handle, and says what the host answered in its log, so a test reads what each
// kind of call was lent.

import { put, read } from 'lf:module/call-files@0.1.0';

import { BASE_RUNTIME_CAPABILITIES, META_RECORD_TYPE, makeStablePosition, type GetRelatedInput, type SchemaTypeDescriptor, type WriteInput } from 'engine-contracts';

import type { CallCtx } from '../../../component/state';
import { defineModule } from '../../../define';

const NOTES = 'Notes';
const NOTE = 'Note';

let cx: CallCtx | undefined;
let lastFile: string | undefined;
// The file value of the last `put`, kept so a later call can answer a file another call stored.
let lastPut: unknown;
let note: (line: string) => void = () => undefined;

const OWNER = 'filekeeper';

/** A file an adapter owns: the program holds the reference, and the bytes come from `resolveFileRef`. */
function ownedFile(handle: string): Record<string, unknown> {
  return { __brand: 'FileRef', name: `${handle}.txt`, contentType: 'text/plain', source: { ownerAdapterType: OWNER, handle } };
}

/**
 * `resolveFileRef`, answered by hand as `{ stored }` (the kit does not turn a stream into one yet). The
 * handle names what to answer: `foreign` a file another call stored, `made-up` a file value nothing stored,
 * `huge` a put past the file limit, any other handle its own bytes stored by this call.
 */
export async function resolveFileRef(ref: { source?: { handle?: unknown } }): Promise<{ stored: unknown } | { error: string }> {
  const owned = String(ref.source?.handle);
  note(`filekeeper resolveFileRef=${owned}`);
  try {
    if (owned === 'foreign') return { stored: lastPut };
    if (owned === 'made-up') {
      const uri = 'lf-files:movement-files/local/0b7f0000-0000-4000-8000-0000000000aa/made-up.txt';
      return { stored: { __brand: 'FileRef', name: 'made-up.txt', contentType: 'text/plain', size: 3, source: { store: 'document', objectUri: uri } } };
    }
    if (owned === 'huge') {
      await put(handle(), 'huge.bin', 'application/octet-stream', 104_857_601n, bytesOf('x'));
    }
    const text = `vendor bytes of ${owned}`;
    const stored: unknown = JSON.parse(await put(handle(), `${owned}.txt`, 'text/plain', BigInt(new TextEncoder().encode(text).length), bytesOf(text)));
    return { stored };
  } catch (error) {
    return { error: said(error) };
  }
}

export function lend(handle: CallCtx): void {
  cx = handle;
}

function handle(): CallCtx {
  if (cx === undefined) throw new Error('no call handle');
  return cx;
}

function said(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

async function* bytesOf(text: string) {
  yield new TextEncoder().encode(text);
}

// `declared` is the size the module tells the host: the text's own length unless a test says another.
async function stored(name: string, text: string, declared = BigInt(new TextEncoder().encode(text).length)): Promise<string> {
  try {
    return `ok:${await put(handle(), name, 'text/plain', declared, bytesOf(text))}`;
  } catch (error) {
    return `err:${said(error)}`;
  }
}

// Streams a `hold` op left open, so a test sees what the host does with a read nobody finishes.
const held: unknown[] = [];

async function opened(file: string): Promise<string> {
  try {
    held.push(await read(handle(), file));
    return 'ok';
  } catch (error) {
    return `err:${said(error)}`;
  }
}

async function readAll(file: string): Promise<string> {
  try {
    const parts: Uint8Array[] = [];
    for await (const chunk of await read(handle(), file)) parts.push(chunk);
    const bytes = new Uint8Array(parts.reduce((total, part) => total + part.length, 0));
    let at = 0;
    for (const part of parts) {
      bytes.set(part, at);
      at += part.length;
    }
    return `ok:${new TextDecoder().decode(bytes)}`;
  } catch (error) {
    return `err:${said(error)}`;
  }
}

export const filekeeperModule = defineModule({
  kind: 'adapter',
  name: '@lf/filekeeper',
  manifest: { adapterType: 'filekeeper', displayName: 'Filekeeper', supportedTriggers: [], methods: ['listEntryPoints', 'describe', 'getRelated', 'getFieldValue', 'createRecord', 'checkInbound', 'resolveFileRef'] },
  credentials: [{ name: 'token', kind: 'static', fields: [{ name: 'token' }] }],
  protocolMinor: 6,
  inbound: { providerKey: 'filekeeper', scheme: 'module', secretIssuedBy: 'provider' },
  create: (ctx) => {
    note = (line) => ctx.log.info(line);
    return {
    adapterType: 'filekeeper',
    supportedTriggers: [],
    runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
    async listEntryPoints() {
      ctx.log.info(`filekeeper listEntryPoints put=${await stored('catalog.txt', 'x')}`);
      return [{ typeId: NOTE, displayName: NOTE, collectionName: NOTES, readable: true, writable: true, listenable: false, identity: 'Text' }];
    },
    async describe(typeId: string): Promise<SchemaTypeDescriptor | null> {
      if (typeId === META_RECORD_TYPE) {
        return { typeId, displayName: 'Filekeeper', fields: [], references: [{ fieldId: NOTES, name: NOTES, targetTypeId: NOTE, cardinality: 'many', direction: 'outgoing' }] };
      }
      if (typeId !== NOTE) return null;
      return {
        typeId,
        displayName: NOTE,
        references: [],
        fields: [
          { fieldId: 'text', displayName: 'Text', kind: 'string', required: true, writable: true },
          { fieldId: 'attachment', displayName: 'Attachment', kind: 'file', required: false, writable: true },
          // Plain data, so a program can put any value in it, a file shaped one included.
          { fieldId: 'extra', displayName: 'Extra', kind: 'json', required: false, writable: true },
        ],
      };
    },
    resolveEntity: async () => ({ candidates: [] }),
    // The record's data is keyed by field id, and its file is one the module owns.
    // The field `readattachment` is the one read method that reads a file: the record's attachment, read whole.
    getFieldValue: async ({ position, fieldId }) => {
      const data = position.identity.kind === 'stable' ? (position.identity.data as Record<string, unknown> | undefined) : undefined;
      if (fieldId === 'readattachment') {
        ctx.log.info(`filekeeper readattachment=${await readAll(JSON.stringify(data?.Attachment))}`);
        return 'read';
      }
      return data?.[fieldId] ?? null;
    },
    // The notes a walk reads: one Text each, and an attachment the module owns. The same file is
    // held by three of them, so a walk over those reads one adapter file three times.
    async getRelated(input: GetRelatedInput) {
      if (input.position.recordType !== META_RECORD_TYPE || input.fieldId !== NOTES) return [];
      const held = ['h-1', 'h-1', 'h-1', 'foreign', 'made-up', 'huge'];
      return held.map((handle, at) => ({ position: makeStablePosition({ adapterType: 'filekeeper', recordType: NOTE, recordId: `r${at}`, data: { Text: handle, Attachment: ownedFile(handle) } }) }));
    },
    async createRecord(input: WriteInput) {
      const text = String(input.fields.Text);
      const attachment: unknown = input.fields.Attachment ?? input.fields.Extra;
      const colon = text.indexOf(':');
      const [op, argument] = colon < 0 ? [text, ''] : [text.slice(0, colon), text.slice(colon + 1)];
      switch (op) {
        case 'read': {
          lastFile = JSON.stringify(attachment);
          ctx.log.info(`filekeeper read=${await readAll(lastFile)}`);
          break;
        }
        case 'reread':
          ctx.log.info(`filekeeper reread=${await readAll(lastFile ?? '{}')}`);
          break;
        case 'guess':
          ctx.log.info(`filekeeper guess=${await readAll(argument)}`);
          break;
        case 'show':
          ctx.log.info(`filekeeper show=${argument}`);
          break;
        // Names a file value as the one `foreign` answers, though this call stored nothing: how a test makes a module answer another tenant's file.
        case 'plant':
          lastPut = JSON.parse(argument);
          break;
        // `many:<n>`: n files stored in one call, each answered `ok` or the host's refusal.
        case 'many': {
          const answers: string[] = [];
          for (let at = 0; at < Number(argument); at += 1) {
            const answer = await stored(`m${at}.txt`, 'x');
            answers.push(answer.startsWith('ok:') ? 'ok' : answer);
          }
          ctx.log.info(`filekeeper many=${answers.join(',')}`);
          break;
        }
        // A put whose declared size (5) is not the bytes it sends (3).
        case 'short':
          ctx.log.info(`filekeeper short=${await stored('a.txt', 'abc', 5n)}`);
          break;
        // `sized:<n>:<text>`: a put that declares n bytes and sends the text.
        case 'sized': {
          const at = argument.indexOf(':');
          ctx.log.info(`filekeeper sized=${await stored('a.txt', argument.slice(at + 1), BigInt(argument.slice(0, at)))}`);
          break;
        }
        // `putfail:<text>`: a put, then the call fails.
        case 'putfail':
          ctx.log.info(`filekeeper putfail=${await stored('made.txt', argument)}`);
          throw new Error('filekeeper failed after its put');
        // Two files stored, and only the first handed on in the answer.
        case 'two': {
          const first = await stored('first.txt', 'one');
          const second = await stored('second.txt', 'two');
          ctx.log.info(`filekeeper two=${first} ${second}`);
          const kept: unknown = first.startsWith('ok:') ? JSON.parse(first.slice('ok:'.length)) : null;
          return { adapterType: 'filekeeper', externalId: text, recordType: NOTE, data: { text, Extra: kept } };
        }
        // The attachment read, then the call fails.
        case 'readfail':
          ctx.log.info(`filekeeper readfail=${await readAll(JSON.stringify(attachment))}`);
          throw new Error('filekeeper failed after its read');
        // `hold:<n>`: n reads of the attachment opened and none finished.
        case 'hold': {
          const file = JSON.stringify(attachment);
          const answers: string[] = [];
          for (let at = 0; at < Number(argument); at += 1) answers.push(await opened(file));
          ctx.log.info(`filekeeper hold=${answers.join(',')}`);
          break;
        }
        // `wait:<ms>`: answers after `ms`, touching nothing: a call that keeps its copy running.
        case 'wait':
          await new Promise((done) => setTimeout(done, Number(argument)));
          ctx.log.info('filekeeper wait=done');
          break;
        case 'put': {
          const answer = await stored('made.txt', argument);
          ctx.log.info(`filekeeper put=${answer}`);
          if (answer.startsWith('ok:')) lastPut = JSON.parse(answer.slice('ok:'.length));
          // The file the put gave is answered as the record's extra, so a later step can hand it on.
          return { adapterType: 'filekeeper', externalId: text, recordType: NOTE, data: answer.startsWith('ok:') ? { text, Extra: JSON.parse(answer.slice('ok:'.length)) } : { text } };
        }
        default:
      }
      return { adapterType: 'filekeeper', externalId: text, recordType: NOTE, data: { text } };
    },
    updateRecord: async () => {
      throw new Error('filekeeper updates nothing');
    },
    deleteRecord: async () => {
      throw new Error('filekeeper deletes nothing');
    },
    async checkInbound() {
      ctx.log.info(`filekeeper checkInbound put=${await stored('arrival.txt', 'x')}`);
      return { outcome: 'accepted' as const, events: [] };
    },
    // Never reached: the component answers resolveFileRef by hand (component.ts).
    resolveFileRef: async () => {
      throw new Error('filekeeper answers resolveFileRef by hand');
    },
    };
  },
});
