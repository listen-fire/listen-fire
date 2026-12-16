// What an Attio adapter test builds it over: a tenant, a client every test
// replaces, and files the host holds by handle.

import type { FileRef } from 'movement-engine/public/adapter';

import type { AttioHost } from '../adapter';

const heldFiles = new Map<string, Uint8Array>();

const testFiles: AttioHost['files'] = {
  read: async function* (ref: FileRef) {
    const source = ref.source;
    const bytes = source !== undefined && 'handle' in source && typeof source.handle === 'string' ? heldFiles.get(source.handle) : undefined;
    if (bytes === undefined) throw new Error(`no such file: ${ref.name ?? '(unnamed)'}`);
    yield bytes;
  },
};

export function testHost(tenant: string): AttioHost {
  return {
    tenant,
    client: async () => {
      throw new Error('this test replaces the client');
    },
    files: testFiles,
  };
}

export function testFileStore(): { file(bytes: Uint8Array | string, meta: { name?: string; contentType?: string }): FileRef } {
  return {
    file(bytes, meta) {
      const handle = `held-${heldFiles.size + 1}`;
      const held = typeof bytes === 'string' ? new TextEncoder().encode(bytes) : bytes;
      heldFiles.set(handle, held);
      return { __brand: 'FileRef', ...meta, size: held.byteLength, source: { adapterType: 'test', handle } };
    },
  };
}
