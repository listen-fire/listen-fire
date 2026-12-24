// A write a kit module answers with `warnings` keeps them through the kit's dispatcher: the envelope's
// result carries the list the module returned.

import { BASE_RUNTIME_CAPABILITIES, PROTOCOL_VERSION } from 'engine-contracts';
import type { Adapter } from 'module-runtime/adapter';

import { answerEnvelope, type EnvelopeHost } from '../answer_envelope';
import { defineModule } from '../define';
import { refusingFiles, refusingKv } from '../in_process';

const quietLog = { debug: () => undefined, info: () => undefined, warn: () => undefined, error: () => undefined };
const host: EnvelopeHost = { fetch, log: quietLog, files: refusingFiles('no files'), kv: refusingKv('no kv') };

function writing(warnings: string[] | undefined) {
  return defineModule({
    kind: 'adapter',
    name: '@lf/warning',
    manifest: { adapterType: 'warning', displayName: 'Warning', supportedTriggers: [], methods: [] },
    credentials: [],
    create: (): Adapter => ({
      adapterType: 'warning',
      supportedTriggers: [],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [],
      describe: async () => null,
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async () => null,
      getRelated: async () => [],
      createRecord: async ({ recordType }) => ({ adapterType: 'warning', externalId: 'r1', recordType, data: {}, ...(warnings === undefined ? {} : { warnings }) }),
      updateRecord: async () => {
        throw new Error('read-only');
      },
      deleteRecord: async () => {
        throw new Error('read-only');
      },
    }),
  });
}

const create = {
  protocolVersion: PROTOCOL_VERSION,
  cacheScopeId: 's',
  method: 'createRecord',
  params: { recordType: 'T', fields: {}, mutationContext: { source: {}, occurredAt: '2026-10-11T00:00:00.000Z' } },
};

test('a write answering warnings keeps them in the envelope result', async () => {
  const answer = await answerEnvelope(writing(['w']), { tenant: 't', envelope: create }, host);
  expect(answer.body).toMatchObject({ ok: true, result: { externalId: 'r1', warnings: ['w'] } });
});

test('a write answering none carries none', async () => {
  const answer = await answerEnvelope(writing(undefined), { tenant: 't', envelope: create }, host);
  expect(answer.body).toMatchObject({ ok: true });
  expect(JSON.stringify(answer.body)).not.toContain('warnings');
});
