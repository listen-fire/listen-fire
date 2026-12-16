// A module that moves a vendor's files through `ctx.fetch` and `ctx.files`, written with the kit. One write does one
// thing and says what happened in its log:
// - `ping:<base>` (an empty base is the connection's base address): sends the five byte body "hello" to `<base>/echo` and says what came back;
// - `roundtrip:<base>`: downloads `<base>/big` as a stream into the store, uploads the stored file plain to
//   `<base>/up` (the vendor may answer 429 once: the body is opened again), then as a multipart form to `<base>/form`;
// - `push:<base>:<mib>`: streams `<mib>` MiB of zeros to `<base>/sink` with no length declared, and says the status or why it failed.

import { BASE_RUNTIME_CAPABILITIES, META_RECORD_TYPE, type SchemaTypeDescriptor, type WriteInput } from 'engine-contracts';

import { multipartForm } from '../../../../../packages/module-kit/multipart';
import { streamingFetch } from '../../../../../packages/module-kit/request_body';
import { retryingFetch } from '../../../../../packages/module-kit/retry_fetch';
import { defineFilesModule } from '../../../../../packages/module-kit/define';

const NOTES = 'Notes';
const NOTE = 'Note';
const OWNER = 'files-keeper';

export const filesKeeperModule = defineFilesModule({
  kind: 'adapter',
  name: '@lf/files-keeper',
  manifest: { adapterType: OWNER, displayName: 'Files keeper', supportedTriggers: [], methods: ['listEntryPoints', 'describe', 'createRecord'] },
  credentials: [{ name: 'token', kind: 'static', fields: [{ name: 'token' }] }],
  create: (ctx) => ({
    adapterType: OWNER,
    supportedTriggers: [],
    runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
    listEntryPoints: async () => [{ typeId: NOTE, displayName: NOTE, collectionName: NOTES, readable: true, writable: true, listenable: false, identity: 'Text' }],
    async describe(typeId: string): Promise<SchemaTypeDescriptor | null> {
      if (typeId === META_RECORD_TYPE) {
        return { typeId, displayName: 'Files keeper', fields: [], references: [{ fieldId: NOTES, name: NOTES, targetTypeId: NOTE, cardinality: 'many', direction: 'outgoing' }] };
      }
      if (typeId !== NOTE) return null;
      return { typeId, displayName: NOTE, references: [], fields: [{ fieldId: 'text', displayName: 'Text', kind: 'string', required: true, writable: true }] };
    },
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => null,
    getRelated: async () => [],
    async createRecord(input: WriteInput) {
      const text = String(input.fields.Text);
      const colon = text.indexOf(':');
      const [op, named] = colon < 0 ? [text, ''] : [text.slice(0, colon), text.slice(colon + 1)];
      // `modules test` names no address in a program: the vendor is the connection's base address.
      const base = named !== '' ? named : (ctx.config.baseUrlOverride ?? '');
      const say = (what: string) => ctx.log.info(`fileskeeper ${what}`);
      const send = streamingFetch(retryingFetch(ctx.fetch));
      try {
        switch (op) {
          case 'ping': {
            const answer = await send(`${base}/echo`, { method: 'POST', body: 'hello' });
            say(`ping=${answer.status}:${await answer.text()}`);
            break;
          }
          case 'roundtrip': {
            const down = await send(`${base}/big`);
            const length = Number(down.headers.get('content-length'));
            if (down.body === null) throw new Error('the answer has no body');
            const stored = await ctx.files.put(down.body, { name: 'big.bin', contentType: 'application/octet-stream', size: length });
            say(`down=${length}`);
            const plain = await send(`${base}/up`, {
              method: 'POST',
              headers: { 'content-type': 'application/octet-stream', 'content-length': String(length) },
              body: () => ctx.files.read(stored),
            });
            say(`up=${plain.status}`);
            const form = multipartForm({
              fields: { title: 'big "file"' },
              files: [{ name: 'file', filename: 'big "one".bin', contentType: 'application/octet-stream', length, source: () => ctx.files.read(stored) }],
            });
            const formed = await send(`${base}/form`, { method: 'POST', headers: form.headers, body: form.body });
            say(`form=${formed.status}`);
            break;
          }
          case 'push': {
            const split = named.lastIndexOf(':');
            const target = named.slice(0, split);
            const pieces = Number(named.slice(split + 1));
            const piece = new Uint8Array(1024 * 1024);
            const answer = await send(`${target}/sink`, {
              method: 'POST',
              body: async function* () {
                for (let sent = 0; sent < pieces; sent += 1) yield piece;
              },
            });
            say(`push${pieces}=${answer.status}`);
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
      throw new Error('files-keeper updates nothing');
    },
    deleteRecord: async () => {
      throw new Error('files-keeper deletes nothing');
    },
  }),
});
