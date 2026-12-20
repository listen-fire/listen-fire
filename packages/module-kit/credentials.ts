// A credential a module declares, as data. The host reads the declaration, compares it with what the person approved
// at `connect`, and makes the token itself; the module is sent the token and never the key.

import type { WireCredentialDeclarationShape } from 'engine-contracts';

export type JwtBearerCredentialDeclaration = Extract<WireCredentialDeclarationShape, { kind: 'jwtBearer' }>;

/**
 * The declaration of a Google service account: the host signs a statement with the account's private key, posts it
 * to `https://oauth2.googleapis.com/token` and keeps the token that comes back for an hour. `scope` is the text of
 * Google's `scope` claim (one scope, or several separated by spaces), for example
 * `https://www.googleapis.com/auth/cloud-platform`.
 *
 * A package that declares it lists `oauth2.googleapis.com` in `lf.reaches` and the hosts its own requests go to, and
 * does not declare `lf.reachesAnyHost`; the module reads `ctx.credential.fields()` for `access_token` and
 * `expires_at`, and puts the token on its own request.
 */
export function googleServiceAccountCredential(scope: string): JwtBearerCredentialDeclaration {
  if (scope.trim() === '') throw new Error('googleServiceAccountCredential needs the scope the token is for');
  return {
    name: 'google_service_account',
    kind: 'jwtBearer',
    fields: [
      { name: 'client_email', secret: false },
      { name: 'private_key' },
      { name: 'subject', secret: false, optional: true },
    ],
    jwtBearer: {
      key: 'private_key',
      algorithm: 'RS256',
      claims: { iss: { field: 'client_email' }, scope: { text: scope }, sub: { field: 'subject', optional: true } },
      audience: 'tokenAddress',
      statementSeconds: 300,
      tokenAddress: [{ text: 'https://oauth2.googleapis.com/token' }],
      statementIn: 'assertionForm',
      answer: { token: 'access_token', expiresIn: 'expires_in' },
    },
  };
}
