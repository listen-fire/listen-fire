// The files a host keeps for the components it lends files to. A Node product passes a
// `ModuleFileStore` (`fileStore` to `adapterInProcess`);
// the kit lends a component `call-files` over it, one call at a time, with the limits of
// `crates/module-component/src/files.rs` as defaults and `fileLimits` to change each.

import { randomUUID } from 'node:crypto';

import type { FileRef } from 'engine-contracts';

import { CHUNK_BYTES } from './file_limits';

/** Where files are kept. Every call names the tenant whose file it is; a refusal is a thrown `Error`, whose message the module is told as `the file store failed: <message>`. */
export interface ModuleFileStore {
  /**
   * Stores `body` as a file of `tenant` and answers its file value. A body that throws means
   * nothing is stored: the kit ends a body that breaks a limit, that is not the size its module
   * declared, or whose call ended, by throwing into it.
   */
  store(input: { tenant: string; name: string; contentType: string; size?: number; body: AsyncIterable<Uint8Array> }): Promise<FileRef>;
  /** The bytes of `file`, a file value of `tenant`, in chunks of at most 65,536 bytes. */
  read(input: { tenant: string; file: FileRef }): Promise<AsyncIterable<Uint8Array>>;
  /**
   * Removes `file`, a file value of `tenant` that `store` answered for a put that did not end whole:
   * one the kit refused after the store answered, or one the store answered after its call ended. A
   * file that is not there is no error. A removal that throws is said in the host's log and does not
   * change the call's outcome.
   */
  remove(input: { tenant: string; file: FileRef }): Promise<void>;
}

/** Files kept in memory, for a test or a trial: every file stays until `remove` or the end of the process. */
export function memoryFileStore(): ModuleFileStore {
  const kept = new Map<string, { tenant: string; bytes: Uint8Array }>();
  return {
    async store({ tenant, name, contentType, body }) {
      const parts: Uint8Array[] = [];
      for await (const chunk of body) parts.push(chunk);
      const bytes = new Uint8Array(parts.reduce((total, part) => total + part.length, 0));
      let at = 0;
      for (const part of parts) {
        bytes.set(part, at);
        at += part.length;
      }
      const objectUri = `memory:${tenant}/${randomUUID()}`;
      kept.set(objectUri, { tenant, bytes });
      return { __brand: 'FileRef', name, contentType, size: bytes.length, source: { store: 'document', objectUri } };
    },
    async read({ tenant, file }) {
      const source = file.source;
      if (source === undefined || !('store' in source) || source.store !== 'document') throw new Error('this value names no file this host stores');
      const found = kept.get(source.objectUri);
      if (found === undefined || found.tenant !== tenant) throw new Error(`no stored document ${source.objectUri}`);
      const { bytes } = found;
      return (async function* () {
        for (let at = 0; at < bytes.length; at += CHUNK_BYTES) yield bytes.slice(at, at + CHUNK_BYTES);
      })();
    },
    async remove({ tenant, file }) {
      const source = file.source;
      if (source === undefined || !('store' in source) || source.store !== 'document') return;
      if (kept.get(source.objectUri)?.tenant === tenant) kept.delete(source.objectUri);
    },
  };
}
