// A module that fills the files role, for the tests of the host's files role and its tool tests. It
// keeps each file under the key the host hands it. When the host lends a base URL (the operator's
// `base_url_override`), the files live in a fake bucket at that address (`PUT`, `GET`, `DELETE`
// `/o/<key>`, the body the file as base64), so the files outlast the process and a test reads what
// the bucket holds; otherwise they live in this module's memory. A put of a file named
// `may-have-stored.txt` keeps the file and answers `may_have_stored`.

import type { WireSlotManifestShape } from 'engine-contracts/slots';
import { SlotRefusal, type SlotAnswer, type SlotContext } from 'module-runtime/module_wire/slot_answer';

import { componentRole, MAY_HAVE_STORED_CODE } from '../../../component/role_entry';

const manifest: WireSlotManifestShape = { protocolVersion: 2, name: '@acme/keeping', kind: 'core', slot: 'files', methods: ['files.put', 'files.owns', 'files.open', 'files.delete'] };

const held = new Map<string, string>();

function keyOf(params: Record<string, unknown>): string {
  if (typeof params.key !== 'string' || params.key === '') throw new SlotRefusal('bad_request', 'key: expected the key the host built');
  return params.key;
}

async function bucket(ctx: SlotContext, request: { method: string; key: string; body?: string }): Promise<{ status: number; text: string }> {
  const { method, key, body } = request;
  const base = ctx.config.baseUrlOverride;
  if (base === undefined) {
    if (method === 'PUT') held.set(key, body ?? '');
    if (method === 'DELETE') return { status: held.delete(key) ? 204 : 404, text: '' };
    if (method === 'GET') return held.has(key) ? { status: 200, text: held.get(key) ?? '' } : { status: 404, text: '' };
    return { status: 204, text: '' };
  }
  const answered = await ctx.fetch(`${base.replace(/\/+$/, '')}/o/${encodeURIComponent(key)}`, { method, body });
  return { status: answered.status, text: await answered.text() };
}

export const answer: SlotAnswer = async (method, params, _settings, ctx) => {
  if (!manifest.methods.includes(method)) throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
  const key = keyOf(params);
  switch (method) {
    case 'files.put': {
      if (typeof params.bytes !== 'string') throw new SlotRefusal('bad_request', 'files.put: bytes: expected the file, base64');
      const put = await bucket(ctx, { method: 'PUT', key, body: params.bytes });
      if (put.status >= 300) throw new SlotRefusal('store_failed', `the bucket answered ${put.status}`);
      // A file named so is kept and answered as one the store may hold: the host keeps its row.
      if (key.endsWith('/may-have-stored.txt')) throw new SlotRefusal(MAY_HAVE_STORED_CODE, 'the fixture kept the file and answers as a store that may have');
      return { key };
    }
    case 'files.owns':
      return { owns: (await bucket(ctx, { method: 'GET', key })).status === 200 };
    case 'files.open': {
      const got = await bucket(ctx, { method: 'GET', key });
      if (got.status === 404) throw new SlotRefusal('not_found', 'no such file');
      if (got.status >= 300) throw new SlotRefusal('store_failed', `the bucket answered ${got.status}`);
      return { key, bytes: got.text };
    }
    case 'files.delete': {
      const gone = await bucket(ctx, { method: 'DELETE', key });
      if (gone.status === 404) throw new SlotRefusal('not_found', 'no such file');
      if (gone.status >= 300) throw new SlotRefusal('store_failed', `the bucket answered ${gone.status}`);
      return null;
    }
    default:
      throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
  }
};

export const files = componentRole({ manifest, answer });
