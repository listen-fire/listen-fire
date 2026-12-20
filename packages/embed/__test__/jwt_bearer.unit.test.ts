// A module loaded in process that declares a `jwtBearer` credential is refused
// by name when the embedder builds its connection: this host does not make the
// credential's token yet, so it would have to hand the module the key.

import type { Adapter } from 'movement-engine/public/adapter';
import { BASE_RUNTIME_CAPABILITIES } from 'engine-contracts';
import { defineModule } from 'module-kit';

import { createEmbeddedHost } from '..';

function signerModule(created: string[]) {
  return defineModule({
    kind: 'adapter',
    name: '@test/signer',
    manifest: {
      adapterType: 'signer',
      displayName: 'Signer',
      description: 'A module whose credential is a key.',
      supportedTriggers: [],
      methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated'],
      declaredCredentials: ['gsa'],
    },
    credentials: [
      {
        name: 'gsa',
        kind: 'jwtBearer',
        fields: [{ name: 'client_email', secret: false }, { name: 'private_key' }],
        jwtBearer: {
          key: 'private_key',
          algorithm: 'RS256',
          claims: { iss: { field: 'client_email' } },
          audience: 'tokenAddress',
          statementSeconds: 300,
          tokenAddress: [{ text: 'https://oauth2.googleapis.com/token' }],
          statementIn: 'assertionForm',
          answer: { token: 'access_token', expiresIn: 'expires_in' },
        },
      },
    ],
    create: () => {
      created.push('signer');
      const adapter: Adapter = {
        adapterType: 'signer',
        supportedTriggers: [],
        runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
        listEntryPoints: async () => [],
        describe: async () => null,
        resolveEntity: async () => ({ candidates: [] }),
        getFieldValue: async () => null,
        getRelated: async () => [],
        createRecord: async () => {
          throw new Error('not used');
        },
        updateRecord: async () => {
          throw new Error('not used');
        },
        deleteRecord: async () => {
          throw new Error('not used');
        },
      };
      return adapter;
    },
  });
}

test('a jwtBearer credential is refused by name when the connection is built, and the module is never made', async () => {
  const created: string[] = [];
  const signer = signerModule(created);
  const host = createEmbeddedHost({ modules: [signer] });
  await host.connect('acme', { name: 'gsa', module: signer, credential: { client_email: 'a@b.example', private_key: 'a key' } });
  await expect(host.catalog('acme')).rejects.toThrow(
    'module "@test/signer" declares credential "gsa" of kind jwtBearer: this host cannot hold a credential of kind jwtBearer yet',
  );
  expect(created).toEqual([]);
});
