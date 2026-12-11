// A failed write says whether it was applied: two error classes, two codes,
// kept through a module's own wrapping error.

import { BASE_RUNTIME_CAPABILITIES, PROTOCOL_VERSION } from 'engine-contracts';
import type { Adapter } from 'module-runtime/adapter';

import { answerEnvelope, type EnvelopeHost } from '../answer_envelope';
import { errorAnswer, thrownFor } from '../adapter_protocol';
import { defineModule } from '../define';
import { refusingFiles, refusingKv } from '../in_process';
import { WriteMayHaveAppliedError, WriteNotAppliedError, WriteRefusedError } from '../write_outcome';

const quietLog = { debug: () => undefined, info: () => undefined, warn: () => undefined, error: () => undefined };

test('a write that was not applied answers write_not_applied, not retryable', () => {
  expect(errorAnswer('createRecord', new WriteNotAppliedError('x'))).toEqual({ ok: false, error: { code: 'write_not_applied', message: 'x', retryable: false } });
});

test('a write that may have been applied answers write_may_have_applied', () => {
  expect(errorAnswer('createRecord', new WriteMayHaveAppliedError('x'))).toEqual({ ok: false, error: { code: 'write_may_have_applied', message: 'x', retryable: false } });
});

test("a write error under a module's own wrapping error keeps its code", () => {
  const wrapped = new Error('Airtable POST failed', { cause: new WriteMayHaveAppliedError('500') });
  expect(errorAnswer('createRecord', wrapped)).toEqual({ ok: false, error: { code: 'write_may_have_applied', message: 'Airtable POST failed', retryable: false } });
});

// The walk looks at the error itself and three causes under it.
function wrappedTimes(layers: number): Error {
  return Array.from({ length: layers }).reduce<Error>((inner) => new Error('wrapper', { cause: inner }), new WriteMayHaveAppliedError('500'));
}

test('a write error three causes down is still found', () => {
  expect(errorAnswer('createRecord', wrappedTimes(3))).toMatchObject({ ok: false, error: { code: 'write_may_have_applied' } });
});

test('a write error four causes down is not mapped', () => {
  expect(errorAnswer('createRecord', wrappedTimes(4))).toMatchObject({ ok: false, error: { code: 'adapter_error' } });
});

// A module that loads its own copy of module-kit throws classes the host's copy does not know.
function lookAlike(name: string, message: string): Error {
  const error = new Error(message);
  error.name = name;
  return error;
}

test('an error from another copy of module-kit is told apart by its name', () => {
  expect(errorAnswer('createRecord', lookAlike('WriteNotAppliedError', 'x'))).toMatchObject({ ok: false, error: { code: 'write_not_applied', message: 'x' } });
  expect(errorAnswer('createRecord', new Error('wrapper', { cause: lookAlike('WriteMayHaveAppliedError', 'y') }))).toMatchObject({ ok: false, error: { code: 'write_may_have_applied', message: 'wrapper' } });
  expect(errorAnswer('createRecord', lookAlike('CredentialRefusedError', 'z'))).toMatchObject({ ok: false, error: { code: 'credential_refused', message: 'z' } });
  expect(errorAnswer('createRecord', lookAlike('SomeOtherError', 'w'))).toMatchObject({ ok: false, error: { code: 'adapter_error' } });
});

// A module may throw a plain object, or one made in another realm, that carries the name.
test('a thrown object that is not an Error is told apart by its name', () => {
  expect(errorAnswer('createRecord', { name: 'WriteNotAppliedError', message: 'x' })).toEqual({ ok: false, error: { code: 'write_not_applied', message: 'x', retryable: false } });
  expect(errorAnswer('createRecord', new Error('wrapper', { cause: { name: 'WriteMayHaveAppliedError', message: 'y' } }))).toMatchObject({ ok: false, error: { code: 'write_may_have_applied', message: 'wrapper' } });
  expect(errorAnswer('createRecord', { name: 'CredentialRefusedError', message: 'z' })).toEqual({ ok: false, error: { code: 'credential_refused', message: 'z', retryable: false } });
});

test('each code becomes its class again in process', () => {
  const notApplied = thrownFor({ code: 'write_not_applied', message: 'm', retryable: false });
  expect(notApplied).toBeInstanceOf(WriteNotAppliedError);
  expect(notApplied.message).toBe('m');
  const mayHave = thrownFor({ code: 'write_may_have_applied', message: 'm', retryable: false });
  expect(mayHave).toBeInstanceOf(WriteMayHaveAppliedError);
  expect(mayHave.message).toBe('m');
});

test('a component answers the same', async () => {
  const definition = defineModule({
    kind: 'adapter',
    name: '@lf/fake',
    manifest: { adapterType: 'fake', displayName: 'Fake', supportedTriggers: [], methods: [] },
    credentials: [],
    create: (): Adapter => ({
      adapterType: 'fake',
      supportedTriggers: [],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [],
      describe: async () => null,
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async () => null,
      getRelated: async () => [],
      createRecord: async () => {
        throw new WriteMayHaveAppliedError('the answer was lost');
      },
      updateRecord: async () => {
        throw new Error('read-only');
      },
      deleteRecord: async () => {
        throw new Error('read-only');
      },
    }),
  });
  const host: EnvelopeHost = { fetch, log: quietLog, files: refusingFiles('no files'), kv: refusingKv('no kv') };
  const sent = { protocolVersion: PROTOCOL_VERSION, cacheScopeId: 's', method: 'createRecord', params: { recordType: 'T', fields: {}, evidence: {}, mutationContext: { source: {}, occurredAt: '2026-10-11T00:00:00.000Z' } } };
  const answer = await answerEnvelope(definition, { tenant: 't', envelope: sent }, host);
  expect(answer.body).toMatchObject({ ok: false, error: { code: 'write_may_have_applied', retryable: false } });
});

const legalHold = { kind: 'LegalHold', message: 'Record is under legal hold', fields: { caseId: 'C-7' } };

test('a WriteRefusedError is a WriteNotAppliedError', () => {
  const refused = new WriteRefusedError(legalHold);
  expect(refused).toBeInstanceOf(WriteRefusedError);
  expect(refused).toBeInstanceOf(WriteNotAppliedError);
  expect(refused.code).toBe('write_not_applied');
  expect(refused.refusal).toEqual({ kind: 'LegalHold', fields: { caseId: 'C-7' } });
});

test('a refused write answers write_not_applied with the kind and the fields', () => {
  expect(errorAnswer('createRecord', new WriteRefusedError(legalHold))).toEqual({
    ok: false,
    error: { code: 'write_not_applied', message: 'Record is under legal hold', retryable: false, refusal: { kind: 'LegalHold', fields: { caseId: 'C-7' } } },
  });
});

test('a refusal two causes deep is answered with its own message, not the wrapper\'s', () => {
  const wrapped = new Error('outer', { cause: new Error('middle', { cause: new WriteRefusedError({ kind: 'LegalHold', message: 'held' }) }) });
  expect(errorAnswer('updateRecord', wrapped)).toEqual({
    ok: false,
    error: { code: 'write_not_applied', message: 'held', retryable: false, refusal: { kind: 'LegalHold', fields: {} } },
  });
});

test('a refused answer read back throws a WriteRefusedError', () => {
  const answer = errorAnswer('createRecord', new WriteRefusedError(legalHold));
  if (answer.ok) throw new Error('expected a failure');
  const thrown = thrownFor(answer.error);
  expect(thrown).toBeInstanceOf(WriteRefusedError);
  expect(thrown.name).toBe('WriteRefusedError');
  expect(thrown).toMatchObject({ message: 'Record is under legal hold', refusal: { kind: 'LegalHold', fields: { caseId: 'C-7' } } });
});

test('a not-applied answer with no refusal is thrown as today', () => {
  const thrown = thrownFor({ code: 'write_not_applied', message: 'x', retryable: false });
  expect(thrown).toBeInstanceOf(WriteNotAppliedError);
  expect(thrown).not.toBeInstanceOf(WriteRefusedError);
  expect(thrown).not.toHaveProperty('refusal');
});

test('a refusal with an empty kind is no refusal: the write answers as a plain not applied', () => {
  expect(errorAnswer('createRecord', new WriteRefusedError({ kind: '', message: 'held' }))).toEqual({ ok: false, error: { code: 'write_not_applied', message: 'held', retryable: false } });
  expect(thrownFor({ code: 'write_not_applied', message: 'held', retryable: false, refusal: { kind: '' } })).not.toBeInstanceOf(WriteRefusedError);
});

test('a refusal read back from an answer has its fields as an object, {} when the answer sent none or not an object', () => {
  expect(thrownFor({ code: 'write_not_applied', message: 'held', retryable: false, refusal: { kind: 'LegalHold', fields: 'C-7' } })).toMatchObject({ refusal: { kind: 'LegalHold', fields: {} } });
});

// A module's own subclass names itself, and was classified by `instanceof` before the rule was shared.
class StageLocked extends WriteNotAppliedError {
  constructor() {
    super('stage locked');
    this.name = 'StageLocked';
  }
}
class Unsent extends WriteMayHaveAppliedError {
  constructor() {
    super('unsent');
    this.name = 'Unsent';
  }
}
class OnHold extends WriteRefusedError {
  constructor() {
    super(legalHold);
    this.name = 'OnHold';
  }
}

test.each([
  ['a renamed WriteNotAppliedError', () => new StageLocked(), 'write_not_applied'],
  ['a renamed WriteMayHaveAppliedError', () => new Unsent(), 'write_may_have_applied'],
  ['a renamed WriteRefusedError', () => new OnHold(), 'write_not_applied'],
])('%s is classified by its class, bare and wrapped one deep', (_label, make, code) => {
  expect(errorAnswer('createRecord', make())).toMatchObject({ ok: false, error: { code } });
  expect(errorAnswer('createRecord', new Error('outer', { cause: make() }))).toMatchObject({ ok: false, error: { code } });
});

test('a renamed WriteRefusedError still sends its refusal', () => {
  expect(errorAnswer('createRecord', new OnHold())).toEqual({
    ok: false,
    error: { code: 'write_not_applied', message: 'Record is under legal hold', retryable: false, refusal: { kind: 'LegalHold', fields: { caseId: 'C-7' } } },
  });
});
