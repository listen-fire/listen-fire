// The kit's Google declaration is data listen-fire reads: it passes the protocol's shape, the rules a host holds
// when it reads a manifest, and means the declaration the plan wrote.

import { WireCredentialDeclaration } from 'engine-contracts';
import { refuseDeclarations, tokenPinOf } from 'module-runtime/secrets/jwt_bearer';

import { googleServiceAccountCredential } from '../credentials';

const CLOUD_PLATFORM = 'https://www.googleapis.com/auth/cloud-platform';

test('the declaration passes the protocol shape and carries the scope as the scope claim', () => {
  const declaration = googleServiceAccountCredential(CLOUD_PLATFORM);
  expect(WireCredentialDeclaration.parse(declaration)).toEqual(declaration);
  expect(declaration.jwtBearer.claims.scope).toEqual({ text: CLOUD_PLATFORM });
  expect(declaration.jwtBearer.key).toBe('private_key');
  expect(declaration.fields.find((field) => field.name === 'private_key')?.secret).toBeUndefined();
});

test('a package that lists the token host holds it, one that may reach any host or lists another does not', () => {
  const declaration = googleServiceAccountCredential(CLOUD_PLATFORM);
  const read = (hosts: string[], anyHost: boolean) =>
    refuseDeclarations({ module: 'm', package: '@acme/wake', reaching: { kind: 'component', hosts: { hosts, anyHost } }, methods: [] }, [declaration]);
  expect(() => read(['oauth2.googleapis.com', 'cloudtasks.googleapis.com'], false)).not.toThrow();
  expect(() => read(['cloudtasks.googleapis.com'], false)).toThrow('oauth2.googleapis.com is not among the hosts');
  expect(() => read(['oauth2.googleapis.com'], true)).toThrow('may reach any host, so it cannot declare a jwtBearer credential');
});

test('a scope that is empty is refused when the declaration is made, and two scopes make two pins', () => {
  expect(() => googleServiceAccountCredential(' ')).toThrow('googleServiceAccountCredential needs the scope the token is for');
  const pin = (scope: string) => tokenPinOf(googleServiceAccountCredential(scope), '@acme/wake').digest;
  expect(pin(CLOUD_PLATFORM)).toBe(pin(CLOUD_PLATFORM));
  expect(pin(CLOUD_PLATFORM)).not.toBe(pin('https://www.googleapis.com/auth/devstorage.read_only'));
});
