// A module that moves a vendor's files through `ctx.fetch` and `ctx.files`, written with the kit. One write does one
// thing and says what happened in its log:
// - `ping:<base>` (an empty base is the connection's base address): sends the five byte body "hello" to `<base>/echo` and says what came back;
// - `roundtrip:<base>`: downloads `<base>/big` as a stream into the store, uploads the stored file plain to
//   `<base>/up` (the vendor may answer 429 once: the body is opened again), then as a multipart form to `<base>/form`;
// - reading `Notes` gives one note whose `Attachment` lives at the vendor: the file carries a link to the vendor's `/served` at the address the
//   module was given (the proxy, under `modules test`), for the host to fetch itself (a `fire` passes the file on);
// - `push:<base>:<mib>`: streams `<mib>` MiB of zeros to `<base>/sink` with no length declared, and says the status or why it failed.

import { BASE_RUNTIME_CAPABILITIES, META_RECORD_TYPE, makeStablePosition, type GetRelatedInput, type SchemaTypeDescriptor, type WriteInput } from 'engine-contracts';

import { multipartForm } from '../../../../../packages/module-kit/multipart';
import { retryingFetch } from '../../../../../packages/module-kit/retry_fetch';
import { CredentialRefusedError } from '../../../../../packages/module-kit/adapter_protocol';
import { defineFilesModule } from '../../../../../packages/module-kit/define';

const NOTES = 'Notes';
const NOTE = 'Note';
// A module's adapter type is its name's last part with underscores: `modules test` finds the module's folder by it.
const OWNER = 'files_keeper';

export const filesKeeperModule = defineFilesModule({
  kind: 'adapter',
  name: '@lf/files-keeper',
  manifest: { adapterType: OWNER, displayName: 'Files keeper', supportedTriggers: [], methods: ['listEntryPoints', 'describe', 'getRelated', 'getFieldValue', 'createRecord', 'resolveFileRef'] },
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
      return { typeId, displayName: NOTE, references: [], fields: [
          { fieldId: 'text', displayName: 'Text', kind: 'string', required: true, writable: true },
          { fieldId: 'attachment', displayName: 'Attachment', kind: 'file', required: false, writable: true },
        ],
      };
    },
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async ({ position, fieldId }) => (position.identity.kind === 'stable' ? ((position.identity.data as Record<string, unknown> | undefined)?.[fieldId] ?? null) : null),
    // One note holds the file that lives at the vendor. The vendor lists it over two pages and names the link its file is
    // served at (its own address, which the host fetches itself, not the kit's proxy).
    async getRelated(input: GetRelatedInput) {
      if (input.position.recordType !== META_RECORD_TYPE || input.fieldId !== NOTES) return [];
      const retrying = retryingFetch(ctx.fetch);
      const base = ctx.config.baseUrlOverride ?? '';
      const pages: Array<{ link: string }> = [];
      for (const page of [1, 2]) {
        const answer = await retrying(`${base}/notes?page=${page}`);
        if (answer.status === 401) throw new CredentialRefusedError('Files keeper refused the token (401): check the credential.');
        if (!answer.ok) throw new Error(`the vendor answered ${answer.status}`);
        pages.push(await answer.json());
      }
      // Under `modules test` the vendor is the proxy, which injects trouble: the link is the vendor's path at the address the module was given, so the host's fetch of it meets the same trouble.
      const named = pages[0]?.link;
      const link = base === '' || named === undefined ? named : `${base}${new URL(named).pathname}`;
      const attachment = { __brand: 'FileRef', name: 'served.txt', contentType: 'text/plain', source: { ownerAdapterType: OWNER, handle: 'served' }, url: link };
      return [{ position: makeStablePosition({ adapterType: OWNER, recordType: NOTE, recordId: 'served', data: { Text: 'served', Attachment: attachment } }) }];
    },
    async createRecord(input: WriteInput) {
      const text = String(input.fields.Text);
      const colon = text.indexOf(':');
      const [op, named] = colon < 0 ? [text, ''] : [text.slice(0, colon), text.slice(colon + 1)];
      // `modules test` names no address in a program: the vendor is the connection's base address.
      const base = named !== '' ? named : (ctx.config.baseUrlOverride ?? '');
      const say = (what: string) => ctx.log.info(`fileskeeper ${what}`);
      const retrying = retryingFetch(ctx.fetch);
      // A push says what the vendor answered as its result; every other write fails when the vendor does not accept it.
      const send: typeof retrying = async (input, init) => {
        const answer = await retrying(input, init);
        if (op === 'push' || answer.ok) return answer;
        if (answer.status === 401) throw new CredentialRefusedError('Files keeper refused the token (401): check the credential.');
        throw new Error(`the vendor answered ${answer.status}`);
      };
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
        // A push says how it failed as its result; every other write fails when its transfer does.
        if (op !== 'push') throw error;
      }
      return { adapterType: OWNER, externalId: text, recordType: NOTE, data: { text } };
    },
    // The file carries its own link, which the kit answers for it: the host asks for the link, and fetches it itself.
    async resolveFileRef() {
      throw new Error('files-keeper serves its file by the link the file carries');
    },
    updateRecord: async () => {
      throw new Error('files-keeper updates nothing');
    },
    deleteRecord: async () => {
      throw new Error('files-keeper deletes nothing');
    },
  }),
});
