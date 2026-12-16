// A module that moves files, written with the module kit's `ctx.files` (not by hand against the host's
// imports). Each write does one thing and says what happened in its log, so a test reads it back:
// - `put:<n>`: stores n bytes (byte i is i % 251) from an async iterable of 100,000 byte chunks;
// - `show:<text>`: says the length and checksum of the text it was given;
// - `read`: reads the file the write carries, and says its length and checksum;
// - `early:<n>`: starts n reads of the written file and stops each after its first chunk;
// - `collect:<limit>`: collects the written file under that limit.
// `resolveFileRef` answers a stream (`VENDOR_BYTES` letters) and says which handle it was asked for; `gone` throws, `short-` ends before its stated size, `huge-` states a size over the store's limit.

import type { FileRef } from 'engine-contracts';
import { BASE_RUNTIME_CAPABILITIES, META_RECORD_TYPE, makeStablePosition, type GetRelatedInput, type SchemaTypeDescriptor, type WriteInput } from 'engine-contracts';

import { collect } from '../../../../../packages/module-kit/component/files';
import { defineFilesModule } from '../../../../../packages/module-kit/define';

const NOTES = 'Notes';
const NOTE = 'Note';
const OWNER = 'kitfiles';

const servedOnce = new Set<string>();

export const VENDOR_BYTES = 300_000;
export const PUT_CHUNK = 100_000;

/** Byte i of every file this module makes is i % 251. */
async function* pattern(total: number, chunk: number): AsyncGenerator<Uint8Array> {
  for (let at = 0; at < total; at += chunk) {
    yield Uint8Array.from({ length: Math.min(chunk, total - at) }, (_, i) => (at + i) % 251);
  }
}

/** The owner's stream: text, so a program can read it back as text. Byte i is a letter, 'A' + i % 26. */
async function* letters(total: number, chunk: number): AsyncGenerator<Uint8Array> {
  for (let at = 0; at < total; at += chunk) {
    yield Uint8Array.from({ length: Math.min(chunk, total - at) }, (_, i) => 65 + ((at + i) % 26));
  }
}

function checksum(sum: number, chunk: Uint8Array): number {
  let next = sum;
  for (const byte of chunk) next = (Math.imul(next, 31) + byte) >>> 0;
  return next;
}

function isFileRef(value: unknown): value is FileRef {
  return typeof value === 'object' && value !== null && Reflect.get(value, '__brand') === 'FileRef';
}

/** A `link-` file carries the URL it is served at, under the base the credential's token names: the module answers `resolveFileRef` with that URL, and the host fetches it. */
function ownedFile(handle: string, base: string): Record<string, unknown> {
  const link = handle.startsWith('link-') ? { url: `${base}/${handle}` } : {};
  return { __brand: 'FileRef', name: `${handle}.txt`, contentType: 'text/plain', source: { ownerAdapterType: OWNER, handle }, ...link };
}

export const kitFilesModule = defineFilesModule({
  kind: 'adapter',
  name: '@lf/kitfiles',
  manifest: { adapterType: OWNER, displayName: 'Kit files', supportedTriggers: [], methods: ['listEntryPoints', 'describe', 'getRelated', 'getFieldValue', 'createRecord', 'resolveFileRef'] },
  credentials: [{ name: 'token', kind: 'static', fields: [{ name: 'token' }] }],
  create: (ctx) => ({
    adapterType: OWNER,
    supportedTriggers: [],
    runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
    listEntryPoints: async () => [{ typeId: NOTE, displayName: NOTE, collectionName: NOTES, readable: true, writable: true, listenable: false, identity: 'Text' }],
    async describe(typeId: string): Promise<SchemaTypeDescriptor | null> {
      if (typeId === META_RECORD_TYPE) {
        return { typeId, displayName: 'Kit files', fields: [], references: [{ fieldId: NOTES, name: NOTES, targetTypeId: NOTE, cardinality: 'many', direction: 'outgoing' }] };
      }
      if (typeId !== NOTE) return null;
      return {
        typeId,
        displayName: NOTE,
        references: [],
        fields: [
          { fieldId: 'text', displayName: 'Text', kind: 'string', required: true, writable: true },
          { fieldId: 'attachment', displayName: 'Attachment', kind: 'file', required: false, writable: true },
          { fieldId: 'extra', displayName: 'Extra', kind: 'json', required: false, writable: true },
        ],
      };
    },
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async ({ position, fieldId }) => (position.identity.kind === 'stable' ? ((position.identity.data as Record<string, unknown> | undefined)?.[fieldId] ?? null) : null),
    // Three notes hold one file the module owns, so a walk over them reads one file three times.
    async getRelated(input: GetRelatedInput) {
      if (input.position.recordType !== META_RECORD_TYPE || input.fieldId !== NOTES) return [];
      const base = String((await ctx.credential.fields()).token ?? '');
      return ['h-1', 'h-1', 'h-1', 'once-1', 'once-2', 'gone', 'link-a', 'link-a', 'link-big', 'link-endless', 'link-stall', 'link-drip', 'link-missing', 'link-drop', 'link-garbled', 'short-1', 'huge-1'].map((handle, at) => ({
        position: makeStablePosition({ adapterType: OWNER, recordType: NOTE, recordId: `r${at}`, data: { Text: handle, Attachment: ownedFile(handle, base) } }),
      }));
    },
    async createRecord(input: WriteInput) {
      const text = String(input.fields.Text);
      const attachment = input.fields.Attachment;
      const colon = text.indexOf(':');
      const [op, argument] = colon < 0 ? [text, ''] : [text.slice(0, colon), text.slice(colon + 1)];
      const say = (what: string) => ctx.log.info(`kitfiles ${what}`);
      try {
        switch (op) {
          case 'put': {
            const stored = await ctx.files.put(pattern(Number(argument), PUT_CHUNK), { name: 'made.bin', contentType: 'application/octet-stream', size: Number(argument) });
            say(`put=ok`);
            return { adapterType: OWNER, externalId: text, recordType: NOTE, data: { text, Extra: stored } };
          }
          case 'read': {
            if (!isFileRef(attachment)) throw new Error('no file was given');
            let length = 0;
            let sum = 0;
            for await (const chunk of ctx.files.read(attachment)) {
              length += chunk.length;
              sum = checksum(sum, chunk);
            }
            say(`read=${length}:${sum}`);
            break;
          }
          case 'show': {
            const bytes = new TextEncoder().encode(argument);
            say(`show=${bytes.length}:${checksum(0, bytes)}`);
            break;
          }
          case 'early': {
            if (!isFileRef(attachment)) throw new Error('no file was given');
            for (let at = 0; at < Number(argument); at++) {
              for await (const _chunk of ctx.files.read(attachment)) break;
            }
            say(`early=${argument} stopped`);
            break;
          }
          case 'collect': {
            if (!isFileRef(attachment)) throw new Error('no file was given');
            const whole = await collect(ctx.files.read(attachment), { limit: Number(argument) });
            say(`collect=${whole.length}`);
            break;
          }
          default:
        }
      } catch (error) {
        say(`${op}=err:${error instanceof Error ? `${error.name}: ${error.message}` : String(error)}`);
      }
      return { adapterType: OWNER, externalId: text, recordType: NOTE, data: { text } };
    },
    updateRecord: async () => {
      throw new Error('kitfiles updates nothing');
    },
    deleteRecord: async () => {
      throw new Error('kitfiles deletes nothing');
    },
    // `gone` is never served and a `once-` file is served to the first ask only, as a vendor's expiring link is.
    async resolveFileRef({ ref }) {
      const asked = String(ref.source !== undefined && 'handle' in ref.source ? ref.source.handle : '');
      ctx.log.info(`kitfiles resolveFileRef=${asked}`);
      // `short-` states 5000 bytes and ends after 1000; `huge-` states more than the store holds of one file.
      if (asked.startsWith('short-')) return { source: letters(1000, 1000), contentType: 'text/plain', size: 5000 };
      if (asked.startsWith('huge-')) return { source: letters(1000, 1000), contentType: 'text/plain', size: 200_000_000 };
      if (asked === 'gone') throw new Error(`the vendor answered 404 Not Found for ${asked}`);
      if (asked.startsWith('once-')) {
        if (servedOnce.has(asked)) throw new Error(`the vendor answered 410 Gone for ${asked}`);
        servedOnce.add(asked);
      }
      return { source: letters(VENDOR_BYTES, 70_000), contentType: 'text/plain', size: VENDOR_BYTES };
    },
  }),
});

export { checksum };
