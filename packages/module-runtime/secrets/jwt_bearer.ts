// A `jwtBearer` credential's token, made by a Node host (RFC 7523): the host
// signs a statement with the key field (RS256), posts it once to the declared
// token address, and keeps the answer's token on the credential with its end
// and the fields the declaration keeps. The module is sent the token, never
// the key. The same rules as listen-fire's own host (crates/lf/src/oauth2.rs,
// jwt_bearer.rs, token_pin.rs), with the same names and texts: the shared
// cases in crates/lf/testdata/jwt_bearer/declarations.json are read by a test
// on each side, so the two cannot drift apart.
//
// The key, the signed statement and the token appear in no text this file
// makes: a failure names fields, origins, lengths and counts.

import { createHash, createPrivateKey, sign, type KeyObject } from 'node:crypto';
import type { WireCredentialDeclarationShape } from 'engine-contracts';

import { redactSecrets, RefreshFailure, type Refresher, type SecretFields, type SecretRecord } from './family';

type Declaration = WireCredentialDeclarationShape;
export type JwtBearerCredential = Extract<Declaration, { kind: 'jwtBearer' }>;
export type JwtBearerBlock = JwtBearerCredential['jwtBearer'];

export const DECLARATION_REFUSED = 'CREDENTIAL_DECLARATION_REFUSED';
export const UPDATE_REFUSED = 'CREDENTIAL_UPDATE_REFUSED';
export const TOKEN_DECLARATION_CHANGED = 'TOKEN_DECLARATION_CHANGED';
export const SIGNING_KEY_INVALID = 'SIGNING_KEY_INVALID';
export const TOKEN_ADDRESS_REFUSED = 'TOKEN_ADDRESS_REFUSED';
export const PRIVATE_KEY_IN_FIELD = 'PRIVATE_KEY_IN_FIELD';

/** Host fields stored beside a `jwtBearer` credential; no module writes them. */
export const TOKEN_DECLARATION_FIELD = 'lf_token_declaration';
export const TOKEN_KEY_FIELD_FIELD = 'lf_token_key_field';
export const TOKEN_KEPT_FIELDS_FIELD = 'lf_token_kept_fields';
export const TOKEN_ATTEMPTED_AT_FIELD = 'lf_token_attempted_at';
export const TOKEN_LAST_FAILURE_FIELD = 'lf_token_last_failure';
const TOKEN_HOST_FIELDS: readonly string[] = [TOKEN_DECLARATION_FIELD, TOKEN_KEY_FIELD_FIELD, TOKEN_KEPT_FIELDS_FIELD, TOKEN_ATTEMPTED_AT_FIELD, TOKEN_LAST_FAILURE_FIELD];
const TOKEN_FIELD_PREFIX = 'lf_token_';
/** The operator's replacement of the whole token address, as listen-fire's install field is named. */
export const TOKEN_URL_OVERRIDE_FIELD = 'oauth_token_url';
export const JWT_BEARER_TOKEN_FIELDS: readonly string[] = ['access_token', 'expires_at'];

/** Names of other tokens a vendor's answer may carry; a `jwtBearer` credential keeps one token, `answer.token`. */
const OTHER_TOKEN_FIELDS: readonly string[] = ['refresh_token', 'id_token'];

// ── Settings (docs/contracts/adapter-protocol.md; listen-fire's LF_TOKEN_* variables) ──

export interface TokenSettings {
  /** Not an `LF_TOKEN_` variable: the embedding program's own option, because on a Node host the credential's
   *  `oauth_token_url` is a field a tenant may type. Off: a credential whose `oauth_token_url` differs from the
   *  declared address is refused by name. */
  allowTokenAddressOverride: boolean;
  callTimeoutMs: number;
  mostSeconds: number;
  shortestSeconds: number;
  attemptGapMs: number;
  backdateSeconds: number;
  mostBytes: number;
  mostKeptFields: number;
  keptFieldBytes: number;
}

type NumberedSetting = Exclude<keyof TokenSettings, 'allowTokenAddressOverride'>;

const SETTING_VARIABLES: Readonly<Record<NumberedSetting, { name: string; what: string; default: number }>> = {
  callTimeoutMs: { name: 'LF_TOKEN_CALL_TIMEOUT_MS', what: 'how many milliseconds one token call may take, whole', default: 10_000 },
  mostSeconds: { name: 'LF_TOKEN_MOST_SECONDS', what: 'how many seconds listen-fire keeps a token it made from a key', default: 3_600 },
  shortestSeconds: { name: 'LF_TOKEN_SHORTEST_SECONDS', what: 'the fewest seconds a token made from a key may live', default: 120 },
  attemptGapMs: { name: 'LF_TOKEN_ATTEMPT_GAP_MS', what: 'how many milliseconds pass between two attempts at a token for one credential', default: 10_000 },
  backdateSeconds: { name: 'LF_TOKEN_BACKDATE_SECONDS', what: "how many seconds back a signed statement's iat is set", default: 60 },
  mostBytes: { name: 'LF_TOKEN_MOST_BYTES', what: 'the most bytes a token made from a key may hold', default: 16_384 },
  mostKeptFields: { name: 'LF_TOKEN_MOST_KEPT_FIELDS', what: 'how many answer fields a jwtBearer credential may keep beside its token', default: 4 },
  keptFieldBytes: { name: 'LF_TOKEN_KEPT_FIELD_BYTES', what: 'the most bytes each kept answer field may hold', default: 2_048 },
};

const SETTING_KEYS: readonly NumberedSetting[] = ['callTimeoutMs', 'mostSeconds', 'shortestSeconds', 'attemptGapMs', 'backdateSeconds', 'mostBytes', 'mostKeptFields', 'keptFieldBytes'];

export const DEFAULT_TOKEN_SETTINGS: TokenSettings = {
  allowTokenAddressOverride: false,
  callTimeoutMs: SETTING_VARIABLES.callTimeoutMs.default,
  mostSeconds: SETTING_VARIABLES.mostSeconds.default,
  shortestSeconds: SETTING_VARIABLES.shortestSeconds.default,
  attemptGapMs: SETTING_VARIABLES.attemptGapMs.default,
  backdateSeconds: SETTING_VARIABLES.backdateSeconds.default,
  mostBytes: SETTING_VARIABLES.mostBytes.default,
  mostKeptFields: SETTING_VARIABLES.mostKeptFields.default,
  keptFieldBytes: SETTING_VARIABLES.keptFieldBytes.default,
};

/** What a token endpoint answers is small; this only stops a runaway one (listen-fire's `MOST_TOKEN_ANSWER_BYTES`). */
const MOST_TOKEN_ANSWER_BYTES = 1 << 20;

/** The credential lock's lease (listen-fire's `LEASE_TTL_MS`): a token call must end well inside it. */
const LEASE_MS = 30_000;
const REFRESH_WINDOW_MS = 30_000;

/** The settings, each by its `LF_TOKEN_*` name from `read` (an embedder's options, else the environment),
 *  read once at start. A value that is set and cannot be read refuses the start by its name. */
export function tokenSettingsOf(read: (name: string) => string | number | undefined): TokenSettings {
  const settings = { ...DEFAULT_TOKEN_SETTINGS };
  for (const key of SETTING_KEYS) {
    const { name, what, default: example } = SETTING_VARIABLES[key];
    const raw = read(name);
    if (raw === undefined) continue;
    const text = String(raw).trim();
    const value = /^[0-9]+$/.test(text) ? Number(text) : Number.NaN;
    if (!Number.isSafeInteger(value) || value <= 0) {
      throw new Error(`${name}="${String(raw)}" is not a positive whole number. Set it to ${what} (e.g. ${name}=${example}), or leave it unset for the default.`);
    }
    settings[key] = value;
  }
  const underLease = LEASE_MS - 5_000;
  if (settings.callTimeoutMs >= underLease) {
    throw new Error(
      `LF_TOKEN_CALL_TIMEOUT_MS="${settings.callTimeoutMs}" is ${underLease} or more. A token call must end well inside the credential lock's ${LEASE_MS / 1000} second lease, or a second listen-fire makes a token at the same time: set it under ${underLease}, or leave it unset for the default.`,
    );
  }
  const gapUnder = Math.max(0, settings.shortestSeconds - REFRESH_WINDOW_MS / 1000) * 1000;
  if (settings.attemptGapMs >= gapUnder) {
    throw new Error(
      `LF_TOKEN_ATTEMPT_GAP_MS="${settings.attemptGapMs}" is ${gapUnder} or more: a token of the shortest lifetime listen-fire keeps (LF_TOKEN_SHORTEST_SECONDS, ${settings.shortestSeconds} seconds) is refreshed from ${REFRESH_WINDOW_MS / 1000} seconds before it ends, so it could end inside the gap and still be sent. Set it under ${gapUnder}, or leave it unset for the default.`,
    );
  }
  if (settings.shortestSeconds > settings.mostSeconds) {
    throw new Error(
      `LF_TOKEN_SHORTEST_SECONDS="${settings.shortestSeconds}" is more than LF_TOKEN_MOST_SECONDS="${settings.mostSeconds}", so no token could be kept: set the shortest at or under the most.`,
    );
  }
  return settings;
}

// ── Names ───────────────────────────────────────────────────────────────────

/** Two field names are one to listen-fire, which matches them ignoring case. */
export function sameName(one: string, other: string): boolean {
  return one.toLowerCase() === other.toLowerCase();
}

/** The fields listen-fire reads as its user's configuration (its `CONFIGURATION_FIELDS`), and an install's
 *  outgoing auth. Kept as listen-fire's list, so that a declaration reads the same on both hosts. */
const CONFIGURATION_FIELDS: readonly string[] = [
  'baseUrl',
  'base_url_override',
  'oauth_authorize_url',
  TOKEN_URL_OVERRIDE_FIELD,
  'token_url',
  'client_id',
  'client_secret',
  'redirect_port',
  'external',
  'module',
  'credential',
  'lf_state_id',
  ...TOKEN_HOST_FIELDS,
];
const OUTGOING_FIELDS: readonly string[] = ['outgoing_auth', 'outgoing_audience', 'outgoing_header', 'outgoing_token'];

const isLfName = (name: string): boolean => name.toLowerCase().startsWith('lf_');
const isTokenField = (name: string): boolean => JWT_BEARER_TOKEN_FIELDS.some((field) => sameName(field, name));
const isHostField = (name: string): boolean => isLfName(name) || CONFIGURATION_FIELDS.some((field) => sameName(field, name)) || isTokenField(name);
const readsAsConfiguration = (name: string): boolean => !sameName(name, 'baseUrl') && [...CONFIGURATION_FIELDS, ...OUTGOING_FIELDS].some((field) => sameName(field, name));

// ── Reading a declaration (section 4's rules) ───────────────────────────────

const RESERVED_EXCHANGE_HEADERS: readonly string[] = [
  'authorization', 'host', 'content-length', 'content-type', 'content-encoding', 'cookie', 'proxy-authorization', 'x-serverless-authorization',
  'transfer-encoding', 'te', 'connection', 'user-agent', 'keep-alive', 'proxy-connection', 'trailer', 'upgrade',
];
const MOST_DECLARED_NAME_CHARS = 128;
const MOST_DECLARED_TEXT_CHARS = 2048;
const MOST_DECLARED_CLAIMS = 32;
const MOST_DECLARED_ITEMS = 16;
const HOST_CLAIMS: readonly string[] = ['aud', 'iat', 'exp', 'nbf'];

class Refused extends Error {}

/** A character that could end a printed line, move the cursor, hide what follows, reorder what is shown or show
 *  nothing (listen-fire's `misleads_when_printed`). */
function misleadsWhenPrinted(code: number): boolean {
  return (
    code <= 0x1f || (code >= 0x7f && code <= 0x9f) || code === 0xad || code === 0x61c || code === 0x180e || (code >= 0x200b && code <= 0x200f) ||
    (code >= 0x2028 && code <= 0x202e) || (code >= 0x2060 && code <= 0x2069) || code === 0xfeff
  );
}

function printableAsItIs(value: unknown, member: string, held: 'name' | 'text'): void {
  if (typeof value === 'string') {
    for (const char of value) {
      const code = char.codePointAt(0) ?? 0;
      // A lone surrogate prints as a replacement character, while the text sent and digested keeps the escape.
      if (code >= 0xd800 && code <= 0xdfff) {
        throw new Refused(
          `${member}: holds U+${code.toString(16).toUpperCase()}, a lone surrogate, which is not a character; listen-fire prints a jwtBearer declaration for a person to approve, so its texts must print as they are`,
        );
      }
      if (misleadsWhenPrinted(code)) {
        throw new Refused(
          `${member}: holds U+${code.toString(16).toUpperCase().padStart(4, '0')}, a control, invisible or direction changing character; listen-fire prints a jwtBearer declaration for a person to approve, so its texts must print as they are`,
        );
      }
    }
    const [most, what] = held === 'name' ? [MOST_DECLARED_NAME_CHARS, 'a name'] : [MOST_DECLARED_TEXT_CHARS, 'a text'];
    if ([...value].length > most) throw new Refused(`${member}: is longer than ${most} characters, the most ${what} in a jwtBearer declaration may be`);
    return;
  }
  if (Array.isArray(value)) {
    value.forEach((item, at) => printableAsItIs(item, `${member}[${at}]`, held));
    return;
  }
  if (value !== null && typeof value === 'object') {
    for (const [name, item] of Object.entries(value)) {
      printableAsItIs(name, `${member}: a member's name`, 'name');
      const itemHeld = name === 'text' || name === 'label' || member.endsWith('.exchangeHeaders') ? 'text' : 'name';
      printableAsItIs(item, `${member}.${name}`, itemHeld);
    }
  }
}

/** The origin `text` begins with, whole and followed by `/`, with no user name or password. */
function wholeOrigin(text: string): URL | undefined {
  let url: URL;
  try {
    url = new URL(text);
  } catch {
    return undefined;
  }
  const plain = url.username === '' && url.password === '' && url.hostname !== '' && url.origin !== 'null';
  return plain && text.startsWith(`${url.origin}/`) ? url : undefined;
}

/** A `URL`'s hostname that is a loopback address: `localhost`, 127/8 or `[::1]` (listen-fire's `Ipv4Addr::is_loopback`). */
export function isLoopbackHost(hostname: string): boolean {
  return hostname === 'localhost' || hostname === '[::1]' || /^127\.\d+\.\d+\.\d+$/.test(hostname);
}

/** Whether a `URL`'s hostname is this machine under any spelling the parser leaves (the parser has already rewritten
 *  `127.1`, `2130706433` and `0x7f.0.0.1` to dotted form): `localhost` with a trailing dot or as the last label of a
 *  name, a loopback or unspecified address, and either mapped into IPv6. Private network ranges are not checked.
 *  Rust's `names_this_machine` (crates/lf/src/oauth2.rs) is the same test, and the shared cases in
 *  crates/lf/testdata/jwt_bearer/declarations.json hold both to it. */
export function namesThisMachine(hostname: string): boolean {
  const name = hostname.toLowerCase().replace(/\.+$/, '');
  if (name === 'localhost' || name.endsWith('.localhost') || isLoopbackHost(name) || name === '0.0.0.0' || name === '[::]') return true;
  const mapped = /^\[::ffff:([0-9a-f]{1,4}):([0-9a-f]{1,4})\]$/.exec(name);
  if (mapped === null) return false;
  const high = Number.parseInt(mapped[1] ?? '', 16);
  const low = Number.parseInt(mapped[2] ?? '', 16);
  return high >> 8 === 127 || (high === 0 && low === 0);
}

/** The token address's host, from its first part. */
export function tokenHostOf(jwt: JwtBearerBlock): string | undefined {
  const first = jwt.tokenAddress[0];
  return first !== undefined && 'text' in first ? wholeOrigin(first.text)?.hostname : undefined;
}

type Field = JwtBearerCredential['fields'][number];

function plainField(fields: readonly Field[], key: string, name: string): Field | undefined {
  return fields.find((f) => f.name === name && f.secret === false && !sameName(f.name, key) && !isHostField(name));
}

function notPlain(member: string, field: string): Refused {
  return new Refused(`${member}: names ${field}, which is secret, the key or a field listen-fire keeps; a claim or an address may only name a declared field marked "secret": false`);
}

/** Every field the signing reads: the key, and each field a claim or the token address names. */
export function signingFields(jwt: JwtBearerBlock): string[] {
  const claims = Object.values(jwt.claims).flatMap((claim) => ('field' in claim ? [claim.field] : []));
  const address = jwt.tokenAddress.flatMap((part) => ('field' in part ? [part.field] : []));
  return [jwt.key, ...claims, ...address];
}

/** Every field the host writes from the exchange's answer. */
export function answerFields(jwt: JwtBearerBlock): string[] {
  return [...JWT_BEARER_TOKEN_FIELDS, ...(jwt.answer.keep ?? [])];
}

/** Section 4's rules on one `jwtBearer` declaration, already held to the protocol's shape. Throws the refusal's
 *  text, which names a member and never a value (the part after `module "…": ` in listen-fire's). */
function refuseBlock(declaration: JwtBearerCredential, settings: TokenSettings): void {
  printableAsItIs(declaration, 'credentials', 'name');
  const { fields, jwtBearer: jwt } = declaration;
  const counted = (member: string, count: number, most: number) => {
    if (count > most) throw new Refused(`${member}: holds ${count} entries, more than the ${most} a jwtBearer declaration may, which is printed for a person to read whole`);
  };
  counted('credentials.fields', fields.length, MOST_DECLARED_ITEMS);
  counted('credentials.jwtBearer.claims', Object.keys(jwt.claims).length, MOST_DECLARED_CLAIMS);
  counted('credentials.jwtBearer.tokenAddress', jwt.tokenAddress.length, MOST_DECLARED_ITEMS);
  counted('credentials.jwtBearer.exchangeHeaders', Object.keys(jwt.exchangeHeaders ?? {}).length, MOST_DECLARED_ITEMS);
  fields.forEach((field, at) => {
    const earlier = fields.slice(0, at).find((e) => sameName(e.name, field.name));
    if (earlier !== undefined) throw new Refused(`credentials.fields: ${earlier.name} and ${field.name} are one field to listen-fire, which matches field names ignoring case`);
  });
  const configuration = fields.find((f) => readsAsConfiguration(f.name));
  if (configuration !== undefined) throw new Refused(`credentials.fields: ${configuration.name} is read by listen-fire as its user's configuration, so a jwtBearer credential cannot declare it`);
  const tokenField = fields.find((f) => isTokenField(f.name));
  if (tokenField !== undefined) throw new Refused(`credentials.fields: ${tokenField.name} is written by listen-fire on a jwtBearer credential, so it cannot be declared`);
  const { key } = jwt;
  if (!fields.some((f) => f.name === key && f.secret !== false)) throw new Refused(`credentials.jwtBearer.key: names ${key}, which is not a declared secret field`);
  for (const [claim, value] of Object.entries(jwt.claims)) {
    if (HOST_CLAIMS.includes(claim)) throw new Refused('credentials.jwtBearer.claims: aud, iat, exp and nbf are set by listen-fire, not declared');
    if ('field' in value && plainField(fields, key, value.field) === undefined) throw notPlain(`credentials.jwtBearer.claims.${claim}`, value.field);
  }
  if (jwt.statementSeconds <= settings.backdateSeconds) {
    throw new Refused(
      `credentials.jwtBearer.statementSeconds: ${jwt.statementSeconds} is not more than LF_TOKEN_BACKDATE_SECONDS (${settings.backdateSeconds}), the seconds iat is set back by, so every statement would end before it is made`,
    );
  }
  for (const part of jwt.tokenAddress) {
    if ('field' in part && plainField(fields, key, part.field) === undefined) throw notPlain('credentials.jwtBearer.tokenAddress', part.field);
  }
  const head = jwt.tokenAddress[0];
  const first = head !== undefined && 'text' in head ? wholeOrigin(head.text) : undefined;
  if (first === undefined) throw new Refused('credentials.jwtBearer.tokenAddress: the first part must be fixed text that starts with the whole origin, https://host/');
  if (first.protocol !== 'https:') throw new Refused(`credentials.jwtBearer.tokenAddress: the address must be https; plain http is taken only from the install's ${TOKEN_URL_OVERRIDE_FIELD}`);
  if (first.port !== '') throw new Refused(`credentials.jwtBearer.tokenAddress: the first part names a port, which only the install's ${TOKEN_URL_OVERRIDE_FIELD} may`);
  if (namesThisMachine(first.hostname)) throw new Refused(`credentials.jwtBearer.tokenAddress: the address names this machine, which only the install's ${TOKEN_URL_OVERRIDE_FIELD} may`);
  for (const [name, value] of Object.entries(jwt.exchangeHeaders ?? {})) {
    const tokenCharacters = /^[A-Za-z0-9!#$%&'*+\-.^_`|~]+$/.test(name);
    if (!tokenCharacters || !/^[\x21-\x7e]*$/.test(value)) {
      throw new Refused('credentials.jwtBearer.exchangeHeaders: a header name must be HTTP token characters and its value visible ASCII');
    }
    if (RESERVED_EXCHANGE_HEADERS.includes(name.toLowerCase())) throw new Refused(`credentials.jwtBearer.exchangeHeaders: ${name} is set by listen-fire or carries a credential, so it cannot be declared`);
  }
  const keep = jwt.answer.keep ?? [];
  if (keep.length > settings.mostKeptFields) {
    throw new Refused(`credentials.jwtBearer.answer.keep: keeps ${keep.length} fields, more than ${settings.mostKeptFields} (LF_TOKEN_MOST_KEPT_FIELDS)`);
  }
  const answerNames = [jwt.answer.token, jwt.answer.expiresIn ?? jwt.answer.expiresAt].filter((name): name is string => name !== undefined);
  keep.forEach((kept, at) => {
    if (OTHER_TOKEN_FIELDS.some((token) => sameName(token, kept))) {
      throw new Refused(`credentials.jwtBearer.answer.keep: ${kept} is the name of a token; a jwtBearer credential keeps one token, the one answer.token names`);
    }
    const namedInBlock = [...signingFields(jwt), ...answerNames, ...keep.slice(0, at)].some((f) => sameName(f, kept));
    if (namedInBlock || fields.some((f) => sameName(f.name, kept)) || isHostField(kept)) {
      throw new Refused(
        `credentials.jwtBearer.answer.keep: ${kept} is a declared field, a name used elsewhere in the declaration or a field listen-fire keeps; a kept answer field must be a new name`,
      );
    }
  });
}

/** How a module is reached, as far as what its credentials may declare. */
export type Reaching =
  /** A WebAssembly module, held to the hosts its package lists; none given refuses a `jwtBearer` declaration. */
  | { kind: 'component'; hosts: { hosts: readonly string[]; anyHost: boolean } | undefined }
  /** Code an embedder passed in, run in the embedder's own process, as a module served as its own process is. */
  | { kind: 'inProcess' }
  /** Reached at its URL: on this machine (a loopback address), or not. */
  | { kind: 'url'; thisMachine: boolean };

/** What a module's declarations may say given how it is reached and its methods (listen-fire's
 *  `declarations_of` and `refuse_declarations`). Throws `CREDENTIAL_DECLARATION_REFUSED` by name. */
export function refuseDeclarations(
  declaring: {
    module: string;
    package: string;
    reaching: Reaching;
    methods: readonly string[];
    /** The names under which the module is handed a value of its install, beside its credentials' fields. */
    settings?: readonly string[];
    positionArgs?: readonly string[];
    /** The field of its install a served module is sent as its bearer. */
    authField?: string;
  },
  declarations: readonly Declaration[],
  settings: TokenSettings = DEFAULT_TOKEN_SETTINGS,
): void {
  const { module, package: pkg, reaching, methods } = declaring;
  const refused = (why: string) => new Error(`${DECLARATION_REFUSED}: module "${module}": ${why}`);
  for (const declaration of declarations) {
    if (declaration.kind !== 'jwtBearer') continue;
    try {
      refuseBlock(declaration, settings);
    } catch (error) {
      if (error instanceof Refused) throw refused(error.message);
      throw error;
    }
  }
  const lf = declarations.flatMap((d) => d.fields).find((f) => isLfName(f.name));
  if (lf !== undefined) throw new Error(`${DECLARATION_REFUSED}: module "${module}" declares a credential field named ${lf.name.toLowerCase()}, which listen-fire keeps for itself`);
  for (const declaration of declarations) {
    if (declaration.kind !== 'jwtBearer') continue;
    const key = declaration.jwtBearer.key;
    const namesTheKey = (member: string, name: string) =>
      refused(`${member}: ${name} names the key of the jwtBearer credential "${declaration.name}"; listen-fire signs with that field and does not send it to the module`);
    const setting = declaring.settings?.find((name) => sameName(name, key));
    if (setting !== undefined) throw namesTheKey('settings', setting);
    const positionArg = declaring.positionArgs?.find((name) => sameName(name, key));
    if (positionArg !== undefined) throw namesTheKey('positionArgs', positionArg);
    if (declaring.authField !== undefined && sameName(declaring.authField, key)) throw namesTheKey('auth.field', declaring.authField);
    for (const other of declarations.filter((d) => d !== declaration)) {
      const field = other.fields.find((f) => sameName(f.name, key));
      if (field !== undefined) throw namesTheKey(`credentials.${other.name}.fields`, field.name);
    }
  }
  for (const declaration of declarations) {
    if (declaration.kind !== 'jwtBearer') continue;
    if (methods.includes('refreshCredential')) throw refused(`credentials.kind: ${pkg} answers refreshCredential, so it cannot declare a jwtBearer credential, whose token listen-fire makes`);
    switch (reaching.kind) {
      case 'inProcess':
        continue;
      case 'url':
        if (reaching.thisMachine) continue;
        throw refused(`credentials.kind: ${pkg} is reached at a URL that is not this machine, so it cannot declare a jwtBearer credential`);
      case 'component': {
        const { hosts } = reaching;
        if (hosts === undefined) throw refused(`credentials.kind: listen-fire was given no list of the hosts ${pkg} reaches, so it cannot hold a jwtBearer credential's token address to it`);
        if (hosts.anyHost) throw refused(`credentials.kind: ${pkg} may reach any host, so it cannot declare a jwtBearer credential, whose token it would be sent`);
        const host = tokenHostOf(declaration.jwtBearer) ?? '';
        if (!hosts.hosts.some((listed) => listed.toLowerCase() === host.toLowerCase())) throw refused(`credentials.jwtBearer.tokenAddress: ${host} is not among the hosts ${pkg} lists`);
        continue;
      }
      default:
        return reaching satisfies never;
    }
  }
}

/** The credential's `oauth_token_url` in place of the declared token address. listen-fire's own host takes the
 *  override from an install field an operator typed, so it may name any https address or plain HTTP to this machine.
 *  On a Node host the field is stored with the credential, which a tenant may set: it is used only when the
 *  embedding program switched overrides on (`allowTokenAddressOverride`, set by its own code), and a field that
 *  differs from the declared address is otherwise refused by name, so a tenant who typed one learns it does nothing. */
export function withTokenAddressOverride(module: string, declaration: JwtBearerCredential, url: string, options: { allowOverride?: boolean } = {}): JwtBearerCredential {
  const field = TOKEN_URL_OVERRIDE_FIELD;
  if (options.allowOverride !== true) {
    const declared = declaration.jwtBearer.tokenAddress;
    const [only] = declared;
    if (declared.length === 1 && only !== undefined && 'text' in only && only.text === url) return declaration;
    throw new Error(
      `module "${module}": the credential's ${field} is not accepted on this host; the host's operator sets allowTokenAddressOverride to accept it (for example createEmbeddedHost({ allowTokenAddressOverride: true }))`,
    );
  }
  if (declaration.jwtBearer.tokenAddress.some((part) => 'field' in part)) {
    throw new Error(`module "${module}": the credential's ${field} replaces the whole token address, so it is taken only when every part of the declared address is fixed text`);
  }
  const parsed = wholeOrigin(url);
  if (parsed === undefined) throw new Error(`module "${module}": the credential's ${field} must start with the whole origin, https://host/`);
  if (!(parsed.protocol === 'https:' || (parsed.protocol === 'http:' && isLoopbackHost(parsed.hostname)))) {
    throw new Error(`module "${module}": the credential's ${field} must be https, or http to this machine (127.0.0.1, [::1] or localhost)`);
  }
  return { ...declaration, jwtBearer: { ...declaration.jwtBearer, tokenAddress: [{ text: url }] } };
}

/** The declaration as the host holds it for a credential: after the credential's `oauth_token_url`, if set. */
export function heldDeclaration(module: string, declaration: JwtBearerCredential, fields: SecretFields, options: { allowOverride?: boolean } = {}): JwtBearerCredential {
  const override = fieldOf(fields, TOKEN_URL_OVERRIDE_FIELD);
  return override === undefined || override === '' ? declaration : withTokenAddressOverride(module, declaration, override, options);
}

// ── The pin ─────────────────────────────────────────────────────────────────

/** What is stored beside a `jwtBearer` credential (listen-fire's `Pin`). */
export interface TokenPin {
  digest: string;
  keyField: string;
  /** The kept answer fields' names, as a JSON list. */
  keptFields: string;
}

/** Compact JSON with every object's keys sorted by their UTF-8 bytes, as serde_json writes a map. */
function canonicalJson(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonicalJson).join(',')}]`;
  if (value !== null && typeof value === 'object') {
    const entries = Object.entries(value).sort(([a], [b]) => Buffer.compare(Buffer.from(a), Buffer.from(b)));
    return `{${entries.map(([key, item]) => `${JSON.stringify(key)}:${canonicalJson(item)}`).join(',')}}`;
  }
  return JSON.stringify(value);
}

/** The declaration as one canonical JSON text, approved for `module` (listen-fire's `token_pin::canonical`). */
export function canonicalDeclaration(declaration: JwtBearerCredential, module: string): string {
  const jwt = declaration.jwtBearer;
  const answer: Record<string, unknown> = { token: jwt.answer.token, keep: jwt.answer.keep ?? [] };
  if (jwt.answer.expiresIn !== undefined) answer.expiresIn = jwt.answer.expiresIn;
  else if (jwt.answer.expiresAt !== undefined) answer.expiresAt = jwt.answer.expiresAt;
  return canonicalJson({
    module,
    name: declaration.name,
    kind: 'jwtBearer',
    fields: declaration.fields.map((f) => ({ name: f.name, secret: f.secret !== false, optional: f.optional === true })),
    jwtBearer: {
      key: jwt.key,
      algorithm: jwt.algorithm,
      claims: Object.fromEntries(Object.entries(jwt.claims).map(([name, claim]) => [name, 'field' in claim ? { field: claim.field, optional: claim.optional === true } : { text: claim.text }])),
      audience: jwt.audience,
      statementSeconds: jwt.statementSeconds,
      tokenAddress: jwt.tokenAddress.map((part) => ('field' in part ? { field: part.field } : { text: part.text })),
      statementIn: jwt.statementIn,
      exchangeHeaders: jwt.exchangeHeaders ?? {},
      answer,
    },
  });
}

/** The name a package is approved under: as written, without a version range (`@acme/wake@^1` is `@acme/wake`),
 *  as listen-fire's own host names it. */
export function approvedModuleName(written: string): string {
  return /^(@[^/@\s]+\/[^/@\s]+)@.+$/.exec(written)?.[1] ?? written;
}

/** The pin of a declaration as the host holds it, approved for `module`: an adapter's written name without its
 *  version (`@acme/wake`), else its installed name; a role module's `role=@publisher/name`. */
export function tokenPinOf(declaration: JwtBearerCredential, module: string): TokenPin {
  return {
    digest: createHash('sha256').update(canonicalDeclaration(declaration, module), 'utf8').digest('hex'),
    keyField: declaration.jwtBearer.key,
    keptFields: JSON.stringify(declaration.jwtBearer.answer.keep ?? []),
  };
}

/** The pin as the three host fields an embedder stores on the credential. */
export function pinFields(pin: TokenPin): Record<string, string> {
  return { [TOKEN_DECLARATION_FIELD]: pin.digest, [TOKEN_KEY_FIELD_FIELD]: pin.keyField, [TOKEN_KEPT_FIELDS_FIELD]: pin.keptFields };
}

/** Whether the credential's stored pin is the declaration's; else `TOKEN_DECLARATION_CHANGED` by name. */
export function refuseUnapproved(input: { module: string; credential: string; pin: TokenPin }, fields: SecretFields): void {
  const { module, credential, pin } = input;
  const stored = (name: string) => fieldOf(fields, name);
  const digest = stored(TOKEN_DECLARATION_FIELD);
  const keyHeld = stored(TOKEN_KEY_FIELD_FIELD) === undefined || sameName(stored(TOKEN_KEY_FIELD_FIELD) ?? '', pin.keyField);
  const keptHeld = stored(TOKEN_KEPT_FIELDS_FIELD) === undefined || stored(TOKEN_KEPT_FIELDS_FIELD) === pin.keptFields;
  if (digest === pin.digest && keyHeld && keptHeld) return;
  const remedy = `store the digest tokenDeclarationOf(${module}) answers in its ${TOKEN_DECLARATION_FIELD} field`;
  if (digest === undefined || digest === '') throw new Error(`${TOKEN_DECLARATION_CHANGED}: credential "${credential}" has no pinned token declaration; ${remedy}`);
  throw new Error(`${TOKEN_DECLARATION_CHANGED}: ${module}'s credential "${credential}" declares a token address or claims that were not approved: ${remedy}`);
}

// ── What a module is sent, and what it may change ───────────────────────────

/** A stored field by its declared name, as listen-fire matches names (ignoring case). */
function fieldOf(fields: SecretFields, name: string): string | undefined {
  if (fields[name] !== undefined) return fields[name];
  return Object.entries(fields).find(([stored]) => sameName(stored, name))?.[1];
}

/** Whether `value` holds a PEM private key, or is Google's key file (listen-fire's `holds_private_key`). */
export function holdsPrivateKey(value: string): boolean {
  const at = value.indexOf('-----BEGIN');
  if (at >= 0 && value.slice(at).includes('PRIVATE KEY-----')) return true;
  if (!value.trimStart().startsWith('{')) return false;
  try {
    const file: unknown = JSON.parse(value);
    return typeof file === 'object' && file !== null && Reflect.get(file, 'type') === 'service_account' && Reflect.get(file, 'private_key') !== undefined;
  } catch {
    return false;
  }
}

/** `fields` as a module is handed them: without each `jwtBearer` declaration's key, the key field's name stored
 *  on the credential (either one), and every `lf_token_` field. A value shaped like a private key in a field
 *  that is left fails the call with `PRIVATE_KEY_IN_FIELD`, never saying the value. */
export function sentFields(module: string, declarations: readonly Declaration[], fields: SecretFields): Record<string, string> {
  const keys = declarations.flatMap((d) => (d.kind === 'jwtBearer' ? [d.jwtBearer.key] : []));
  const storedKey = fieldOf(fields, TOKEN_KEY_FIELD_FIELD);
  if (storedKey !== undefined && storedKey !== '' && !keys.some((key) => sameName(key, storedKey))) keys.push(storedKey);
  const sent: Record<string, string> = {};
  for (const [name, value] of Object.entries(fields)) {
    if (keys.some((key) => sameName(key, name)) || name.toLowerCase().startsWith(TOKEN_FIELD_PREFIX)) continue;
    sent[name] = value;
  }
  const holding = Object.entries(sent).find(([, value]) => holdsPrivateKey(value));
  if (holding !== undefined) {
    const but = keys.length > 0 ? ` but ${keys.join(', ')}` : '';
    throw new Error(`${PRIVATE_KEY_IN_FIELD}: the field ${holding[0]} holds a private key; ${module} is sent every field${but}`);
  }
  return sent;
}

/** A module that declares a `jwtBearer` credential is sent no setting shaped like a private key (listen-fire's role
 *  settings, `RoleCall::Declaring`): the call fails with `PRIVATE_KEY_IN_FIELD`, never saying the value. */
export function refuseKeyInSettings(module: string, declarations: readonly Declaration[], settings: Readonly<Record<string, string>>): void {
  const keys = declarations.flatMap((d) => (d.kind === 'jwtBearer' ? [d.jwtBearer.key] : []));
  if (keys.length === 0) return;
  const holding = Object.entries(settings).find(([, value]) => holdsPrivateKey(value));
  if (holding !== undefined) throw new Error(`${PRIVATE_KEY_IN_FIELD}: the field ${holding[0]} holds a private key; ${module} is sent every field but ${keys.join(', ')}`);
}

/** The fields a person connecting a `jwtBearer` credential may not give: the token and its end, and every
 *  `lf_token_` field but the three of the pin. The host writes them, and a given token would be sent to the module
 *  on a credential nobody approved. */
export function refuseTokenFieldsGiven(input: { connection: string; module: string; declarations: readonly Declaration[]; given: SecretFields }): void {
  const { connection, module, declarations, given } = input;
  if (!declarations.some((d) => d.kind === 'jwtBearer')) return;
  const pinFieldNames = [TOKEN_DECLARATION_FIELD, TOKEN_KEY_FIELD_FIELD, TOKEN_KEPT_FIELDS_FIELD];
  const written = Object.keys(given).find((name) => isTokenField(name) || (name.toLowerCase().startsWith(TOKEN_FIELD_PREFIX) && !pinFieldNames.some((pinned) => sameName(pinned, name))));
  if (written !== undefined) throw new Error(`the credential for connection "${connection}" names ${written}, which this host writes itself on the jwtBearer credential of ${module}`);
}

/** A module's update to a `jwtBearer` credential: refused by name when it names a field the signing reads, one
 *  the host writes from the exchange, the token address override or a host field. */
export function refuseTokenUpdate(module: string, declaration: Declaration, fields: SecretFields): void {
  if (declaration.kind !== 'jwtBearer') return;
  const jwt = declaration.jwtBearer;
  const reserved = [...signingFields(jwt), ...answerFields(jwt), TOKEN_URL_OVERRIDE_FIELD];
  const held = Object.keys(fields).filter((name) => reserved.some((f) => sameName(f, name)) || name.toLowerCase().startsWith(TOKEN_FIELD_PREFIX));
  if (held.length > 0) {
    throw new Error(`${UPDATE_REFUSED}: module "${module}" answered an update to its credential's ${held.join(', ')}: listen-fire signs with them, and only the person who connected the credential sets them`);
  }
}

/** Google's downloaded key file typed into the key field: its `private_key`, and its `client_email` when the
 *  declaration has a field of that name. The rest of the file is not kept. */
export function fromKeyFile(declaration: JwtBearerCredential, typed: string): Record<string, string> | undefined {
  if (!typed.trimStart().startsWith('{')) return undefined;
  let file: unknown;
  try {
    file = JSON.parse(typed);
  } catch {
    return undefined;
  }
  if (typeof file !== 'object' || file === null || Reflect.get(file, 'type') !== 'service_account') return undefined;
  const key: unknown = Reflect.get(file, 'private_key');
  if (typeof key !== 'string') return undefined;
  const kept: Record<string, string> = { [declaration.jwtBearer.key]: key };
  const email: unknown = Reflect.get(file, 'client_email');
  if (declaration.fields.some((f) => f.name === 'client_email') && typeof email === 'string') kept.client_email = email;
  return kept;
}

/** A credential holds no token until one is made, and one with no end is never stale by time. */
export function holdsNoToken(fields: SecretFields): boolean {
  return !JWT_BEARER_TOKEN_FIELDS.every((field) => (fields[field] ?? '') !== '');
}

// ── Making the token ────────────────────────────────────────────────────────

/** The key as Node holds it: PKCS #8 or PKCS #1 RSA PEM, 2048 to 4096 bits, its line breaks real or written `\n`. */
export function signingKey(credential: string, keyField: string, value: string | undefined): KeyObject {
  const refused = () => new Error(`${SIGNING_KEY_INVALID}: credential "${credential}": the field ${keyField} is not a private key listen-fire can sign with (PKCS #8 or PKCS #1 RSA, 2048 to 4096 bits)`);
  if (value === undefined) throw refused();
  const text = value.replaceAll('\\n', '\n');
  const forms = [['PRIVATE KEY', 'pkcs8'], ['RSA PRIVATE KEY', 'pkcs1']] as const;
  for (const [label, type] of forms) {
    const der = pemBody(text, label);
    if (der === undefined) continue;
    let key: KeyObject;
    try {
      key = createPrivateKey({ key: der, format: 'der', type });
    } catch {
      throw refused();
    }
    const bits = key.asymmetricKeyDetails?.modulusLength ?? 0;
    if (key.asymmetricKeyType !== 'rsa' || bits < 2048 || bits > 4096) throw refused();
    return key;
  }
  throw refused();
}

function pemBody(text: string, label: string): Buffer | undefined {
  const begin = `-----BEGIN ${label}-----`;
  const end = `-----END ${label}-----`;
  const at = text.indexOf(begin);
  if (at < 0) return undefined;
  const after = text.slice(at + begin.length);
  const stop = after.indexOf(end);
  if (stop < 0) return undefined;
  const body = after.slice(0, stop).replace(/\s/g, '');
  return body.length % 4 === 0 && /^[A-Za-z0-9+/]*={0,2}$/.test(body) ? Buffer.from(body, 'base64') : undefined;
}

/** The token address assembled from its parts and parsed once. */
export function tokenAddressOf(credential: string, jwt: JwtBearerBlock, fields: SecretFields): URL {
  const head = jwt.tokenAddress[0];
  const first = head !== undefined && 'text' in head ? parsedOrUndefined(head.text) : undefined;
  if (first === undefined) throw new Error(`${TOKEN_ADDRESS_REFUSED}: credential "${credential}": the token address does not start with fixed text holding its origin`);
  let text = '';
  let named: string | undefined;
  for (const part of jwt.tokenAddress) {
    if ('text' in part) {
      text += part.text;
      continue;
    }
    const value = fieldOf(fields, part.field) ?? '';
    if (!/^[A-Za-z0-9\-_.]*$/.test(value) || value === '' || value === '.' || value === '..') {
      throw new Error(
        `${TOKEN_ADDRESS_REFUSED}: credential "${credential}": the field ${part.field} goes into the token address, so it may hold only letters, digits, -, _ and ., and may not be empty, . or ..`,
      );
    }
    named ??= part.field;
    text += value;
  }
  const parsed = parsedOrUndefined(text);
  if (parsed === undefined || parsed.origin !== first.origin || parsed.username !== '' || parsed.password !== '') {
    throw new Error(`${TOKEN_ADDRESS_REFUSED}: credential "${credential}": the token address built from ${named ?? 'its fixed text'} leaves ${first.origin}`);
  }
  return parsed;
}

function parsedOrUndefined(text: string): URL | undefined {
  try {
    return new URL(text);
  } catch {
    return undefined;
  }
}

const base64url = (bytes: Buffer | string): string => Buffer.from(bytes).toString('base64url');

/** The signed statement: `iat` backdated, `exp` `statementSeconds` after it, `aud` from the address posted to. */
export function signedStatement(input: { credential: string; jwt: JwtBearerBlock; fields: SecretFields; address: URL; nowMs: number; backdateSeconds: number; key: KeyObject }): string {
  const { credential, jwt, fields, address, nowMs, backdateSeconds, key } = input;
  // No prototype, so a claim's name is only ever a member.
  const claims: Record<string, string | number> = Object.create(null);
  for (const [claim, value] of Object.entries(jwt.claims)) {
    if ('text' in value) {
      claims[claim] = value.text;
      continue;
    }
    const held = fieldOf(fields, value.field);
    if (held !== undefined && held !== '') {
      if (holdsPrivateKey(held)) {
        throw new Error(`${PRIVATE_KEY_IN_FIELD}: credential "${credential}": the field ${value.field} holds a private key, and the claim ${claim} would send it to the token address`);
      }
      claims[claim] = held;
    } else if (value.optional !== true) {
      throw new Error(`credential "${credential}": the claim ${claim} names the field ${value.field}, which is empty`);
    }
  }
  const issued = Math.floor(nowMs / 1000) - backdateSeconds;
  // A vendor bounds exp - iat as sent (Google at one hour), so the declared lifetime counts from the backdated iat.
  claims.iat = issued;
  claims.exp = issued + jwt.statementSeconds;
  const audience = { tokenAddress: address.href, tokenOrigin: address.origin, tokenHost: address.hostname, none: undefined }[jwt.audience];
  if (audience !== undefined) claims.aud = audience;
  const unsigned = `${base64url(canonicalJson({ alg: 'RS256', typ: 'JWT' }))}.${base64url(canonicalJson(claims))}`;
  return `${unsigned}.${base64url(sign('sha256', Buffer.from(unsigned), key))}`;
}

class AnswerTooLong extends Error {}

/** The answer's body read as it arrives, and cut off once it is past the cap, so a long one is never held. */
async function readWithinCap(response: Response, shownAddress: string): Promise<string> {
  const tooLong = () => new AnswerTooLong(`${shownAddress}: the answer was longer than ${MOST_TOKEN_ANSWER_BYTES >> 20} MiB`);
  const declared = Number(response.headers.get('content-length'));
  if (Number.isFinite(declared) && declared > MOST_TOKEN_ANSWER_BYTES) {
    await response.body?.cancel();
    throw tooLong();
  }
  if (response.body === null) return '';
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let held = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    held += value.byteLength;
    if (held > MOST_TOKEN_ANSWER_BYTES) {
      await reader.cancel();
      throw tooLong();
    }
    chunks.push(value);
  }
  return Buffer.concat(chunks).toString('utf8');
}

/** What a vendor's error body is said as: control characters taken out, every hidden value redacted, cut. */
function echoed(body: string, hidden: readonly string[]): string {
  // Redacted before the line ends are taken out too: a value of several lines (a key) is matched whole only then.
  const plain = [...redactSecrets(body, hidden)].filter((c) => !/\p{Cc}/u.test(c)).join('');
  return [...redactSecrets(plain, hidden)].slice(0, 200).join('');
}

/** An instant listen-fire's own host reads (`parse_instant_ms`): a date, or a time with a `Z` or an offset. `Date.parse`
 *  alone would read a time with no zone as the host's local time. */
function readsAsAnInstant(text: string): boolean {
  return /^\d{4}-\d{2}-\d{2}$/.test(text) || /^\d{4}-\d{2}-\d{2}[Tt ]\d{2}:\d{2}:\d{2}(\.\d+)?([Zz]|[+-]\d{2}:\d{2})$/.test(text);
}

const visible = (text: string): boolean => text !== '' && /^[\x21-\x7e]+$/.test(text);

/** The fields a 2xx answer writes: the token, its end (capped, and refused under the shortest), the kept fields. */
function readAnswer(input: { origin: string; jwt: JwtBearerBlock; settings: TokenSettings; nowMs: number }, body: string): Record<string, string> {
  const { origin, jwt, settings, nowMs } = input;
  let answer: unknown;
  try {
    answer = JSON.parse(body);
  } catch {
    answer = undefined;
  }
  if (typeof answer !== 'object' || answer === null || Array.isArray(answer)) throw new Error(`the answer from ${origin} is not a JSON object`);
  const member = (name: string): unknown => Reflect.get(answer, name);
  const named = jwt.answer.token;
  const token = member(named);
  if (typeof token !== 'string') throw new Error(`the answer from ${origin} has no text ${named}`);
  const bytes = Buffer.byteLength(token);
  if (bytes > settings.mostBytes) throw new Error(`the token from ${origin} is ${bytes} bytes, more than ${settings.mostBytes} (LF_TOKEN_MOST_BYTES)`);
  if (!visible(token)) throw new Error(`the token from ${origin} (${bytes} bytes) is empty or holds a space, a line end or another character that is not visible ASCII`);
  let seconds: number | undefined;
  const unreadable = (field: string) => new Error(`the answer from ${origin} gives no lifetime listen-fire can read in ${field}`);
  if (jwt.answer.expiresIn !== undefined) {
    const raw = member(jwt.answer.expiresIn);
    const read = typeof raw === 'number' ? raw : typeof raw === 'string' && raw.trim() !== '' ? Number(raw.trim()) : Number.NaN;
    if (!Number.isFinite(read)) throw unreadable(jwt.answer.expiresIn);
    seconds = read;
  } else if (jwt.answer.expiresAt !== undefined) {
    const raw = member(jwt.answer.expiresAt);
    const at = typeof raw === 'string' && readsAsAnInstant(raw) ? Date.parse(raw) : Number.NaN;
    if (Number.isNaN(at)) throw unreadable(jwt.answer.expiresAt);
    seconds = Math.trunc((at - nowMs) / 1000);
  }
  if (seconds !== undefined && seconds < 0) throw new Error(`the token from ${origin} lives a negative time`);
  const keptFor = Math.min(seconds === undefined ? settings.mostSeconds : Math.floor(seconds), settings.mostSeconds);
  if (keptFor < settings.shortestSeconds) throw new Error(`the token from ${origin} lives ${keptFor} seconds, under the shortest listen-fire keeps (${settings.shortestSeconds})`);
  const changed: Record<string, string> = Object.assign(Object.create(null), { access_token: token, expires_at: new Date(nowMs + keptFor * 1000).toISOString() });
  for (const kept of jwt.answer.keep ?? []) {
    const value = member(kept);
    if (typeof value !== 'string') throw new Error(`the answer from ${origin} has no text ${kept}, which the credential keeps`);
    const length = Buffer.byteLength(value);
    if (length > settings.keptFieldBytes || !visible(value)) {
      throw new Error(`the answer from ${origin} gives ${kept} as ${length} bytes; a kept field is visible ASCII, at most ${settings.keptFieldBytes} bytes (LF_TOKEN_KEPT_FIELD_BYTES)`);
    }
    changed[kept] = value;
  }
  return changed;
}

/** One exchange: a token, or a failure already redacted of every value of the credential and of the statement. */
async function minted(input: { credential: string; jwt: JwtBearerBlock; fields: SecretFields; settings: TokenSettings; nowMs: number; fetch: typeof fetch; onAttempt: () => void; userAgent: string }): Promise<Record<string, string>> {
  const { credential, jwt, fields, settings, nowMs } = input;
  const key = signingKey(credential, jwt.key, fieldOf(fields, jwt.key));
  const address = tokenAddressOf(credential, jwt, fields);
  const signed = signedStatement({ credential, jwt, fields, address, nowMs, backdateSeconds: settings.backdateSeconds, key });
  const hidden = [...Object.entries(fields).filter(([name]) => !TOKEN_HOST_FIELDS.includes(name) && name !== TOKEN_URL_OVERRIDE_FIELD).map(([, value]) => value), signed, ...signed.split('.')];
  const headers: Record<string, string> = { ...(jwt.exchangeHeaders ?? {}), 'user-agent': input.userAgent };
  let body: string | undefined;
  if (jwt.statementIn === 'assertionForm') {
    headers['content-type'] = 'application/x-www-form-urlencoded';
    body = new URLSearchParams({ grant_type: 'urn:ietf:params:oauth:grant-type:jwt-bearer', assertion: signed }).toString();
  } else {
    headers.authorization = `Bearer ${signed}`;
    body = '';
  }
  const origin = address.origin;
  input.onAttempt();
  let status: number;
  let text: string;
  try {
    const signal = AbortSignal.timeout(settings.callTimeoutMs);
    const response = await input.fetch(address.href, { method: 'POST', headers, body, redirect: 'manual', signal });
    status = response.status;
    text = await readWithinCap(response, `${address.origin}${address.pathname}`);
  } catch (error) {
    // A timeout's reason is a DOMException, which another realm's `instanceof Error` does not recognise.
    if (error instanceof AnswerTooLong) throw new Error(redactSecrets(error.message, hidden));
    const name: unknown = typeof error === 'object' && error !== null ? Reflect.get(error, 'name') : undefined;
    const why = name === 'TimeoutError' || name === 'AbortError'
      ? `the token call to ${origin} took more than ${settings.callTimeoutMs} ms (LF_TOKEN_CALL_TIMEOUT_MS)`
      : `the token call to ${origin} failed: ${error instanceof Error ? error.message : String(error)}`;
    throw new Error(redactSecrets(why, hidden));
  }
  if (status < 200 || status >= 300) throw new Error(`HTTP ${status} from ${origin}: ${echoed(text, hidden)}`);
  return readAnswer({ origin, jwt, settings, nowMs }, text);
}

/**
 * The refresher of a `jwtBearer` credential (listen-fire's `jwt_bearer::refreshed`). Before anything is signed it
 * compares the credential's stored pin with the pin of the very declaration it signs from (after the credential's
 * `oauth_token_url`). Within `LF_TOKEN_ATTEMPT_GAP_MS` of the last attempt, by any process, it makes none: the
 * last failure again, or no change, so the token held is used. Every attempt is written on the credential.
 */
export function jwtBearerRefresher(input: {
  module: string;
  declaration: JwtBearerCredential;
  settings?: TokenSettings;
  fetch?: typeof fetch;
  now?: () => number;
  /** Called once an exchange is about to be made. */
  onAttempt?: () => void;
  /** `listen-fire/{version}`, the host's release; nothing about the tenant. */
  userAgent?: string;
}): Refresher {
  const settings = input.settings ?? DEFAULT_TOKEN_SETTINGS;
  const doFetch = input.fetch ?? fetch;
  const now = input.now ?? Date.now;
  const credential = input.declaration.name;
  return async (current: SecretRecord) => {
    const nowMs = now();
    const held = heldDeclaration(input.module, input.declaration, current.fields, { allowOverride: settings.allowTokenAddressOverride });
    refuseUnapproved({ module: input.module, credential, pin: tokenPinOf(held, input.module) }, current.fields);
    const attempted = Date.parse(fieldOf(current.fields, TOKEN_ATTEMPTED_AT_FIELD) ?? '');
    if (!Number.isNaN(attempted) && nowMs - attempted >= 0 && nowMs - attempted < settings.attemptGapMs) {
      const failure = fieldOf(current.fields, TOKEN_LAST_FAILURE_FIELD);
      if (failure === undefined || failure === '') return {};
      throw new Error(`${failure} (the last attempt, ${nowMs - attempted} ms ago; listen-fire makes no other within ${settings.attemptGapMs} ms, LF_TOKEN_ATTEMPT_GAP_MS)`);
    }
    const attempt = new Date(nowMs).toISOString();
    try {
      const changed = await minted({ credential, jwt: held.jwtBearer, fields: current.fields, settings, nowMs, fetch: doFetch, onAttempt: input.onAttempt ?? (() => {}), userAgent: input.userAgent ?? 'listen-fire' });
      return { ...changed, [TOKEN_ATTEMPTED_AT_FIELD]: attempt, [TOKEN_LAST_FAILURE_FIELD]: '' };
    } catch (error) {
      const why = error instanceof Error ? error.message : String(error);
      throw new RefreshFailure(why, { [TOKEN_ATTEMPTED_AT_FIELD]: attempt, [TOKEN_LAST_FAILURE_FIELD]: why });
    }
  };
}
