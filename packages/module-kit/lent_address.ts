// The address a credential lends a component's call: the origin (scheme, host
// and port) of the field its package names as `lf.addressField`, read as
// listen-fire's host reads it (module-component's `Origin::of`), so both lend
// the same origin for the same text. One Node host serves many tenants, and a
// credential's fields are a tenant's, so what a tenant types is lent to that
// tenant's call only, and over https on port 443 only unless the embedding
// program's own code sets `lendAnyAddress`. Nothing here checks whether an
// address is on a private network.

/** An origin as listen-fire's host compares one: scheme and host in lower case, the port always written. */
export interface Origin {
  readonly scheme: 'http' | 'https';
  readonly host: string;
  readonly port: number;
}

const DEFAULT_PORT = { http: 80, https: 443 } as const;

/** The authority of `text`, between `//` and the path, query or fragment; '' when it writes no scheme and `//`. */
export function authorityOf(text: string): string {
  return /^[a-z][a-z0-9+.-]*:\/\/([^/?#]*)/i.exec(text)?.[1] ?? '';
}

/**
 * `new URL`, except that text WHATWG would quietly rewrite is refused, as listen-fire's host refuses a
 * URL its `http` crate cannot read: white space, control characters and backslashes anywhere, and a
 * percent escape or a character outside ASCII in the authority. Throws as `new URL` does.
 */
export function urlAsTheHostReadsIt(text: string): URL {
  const authority = authorityOf(text);
  if (/[\s\\\u0000-\u001f\u007f]/.test(text) || /[%\u0080-￿]/.test(authority)) throw new TypeError('a URL listen-fire\'s host does not read');
  const url = new URL(text);
  // An address written short (127.1) or as one number (2130706433) is rewritten by WHATWG to the dotted four; listen-fire's host compares the host as written.
  const written = authority.slice(authority.lastIndexOf('@') + 1).replace(/:\d*$/, '').toLowerCase();
  if (/^\d+(\.\d+){3}$/.test(url.hostname) && written !== url.hostname) throw new TypeError('a URL listen-fire\'s host does not read');
  return url;
}

/**
 * The origin of `text` (`http://127.0.0.1:8080/v1`), its scheme's own port when it writes none or an empty
 * one; undefined for text that is no http or https URL with a host, or whose port is not a number from 1 to
 * 65535. The host is compared as written, in lower case (an IPv6 literal keeps its brackets and spelling, a
 * trailing dot stays), as listen-fire's host compares it.
 */
export function originOf(text: string): Origin | undefined {
  let url: URL;
  try {
    url = urlAsTheHostReadsIt(text);
  } catch {
    return undefined;
  }
  const scheme = url.protocol === 'http:' ? 'http' : url.protocol === 'https:' ? 'https' : undefined;
  if (scheme === undefined) return undefined;
  const authority = authorityOf(text);
  const hostAndPort = authority.slice(authority.lastIndexOf('@') + 1);
  const afterHost = hostAndPort.startsWith('[') ? hostAndPort.indexOf(']') + 1 : 0;
  const colon = hostAndPort.indexOf(':', afterHost);
  const host = (colon === -1 ? hostAndPort : hostAndPort.slice(0, colon)).toLowerCase();
  const written = colon === -1 ? '' : hostAndPort.slice(colon + 1);
  const port = written === '' ? DEFAULT_PORT[scheme] : /^\d+$/.test(written) ? Number(written) : Number.NaN;
  if (host === '' || !(port >= 1 && port <= 65535)) return undefined;
  // Read as written, never as WHATWG rewrote it: a name it would rewrite is not the one compared.
  if (!host.startsWith('[') && host !== url.hostname) return undefined;
  return { scheme, host, port };
}

/** Written as a browser writes an origin: the port only when it is not its scheme's own. */
export function originText(origin: Origin): string {
  const { scheme, host, port } = origin;
  return port === DEFAULT_PORT[scheme] ? `${scheme}://${host}` : `${scheme}://${host}:${port}`;
}

/** What a message may say of a URL: its origin, never its path or query (a signed link's query can be a key). */
export function originShown(url: string): string {
  const origin = originOf(url);
  return origin === undefined ? 'an address that is not an http or https URL with a host' : originText(origin);
}

export function sameOrigin(one: Origin, other: Origin): boolean {
  return one.scheme === other.scheme && one.host === other.host && one.port === other.port;
}

/** Every credential field name listen-fire's hosts read or write as their own (Rust's `is_read_by_the_host`): an address field may name none of them. */
const FIELDS_THE_HOST_READS: readonly string[] = [
  'base_url_override',
  'oauth_authorize_url',
  'oauth_token_url',
  'token_url',
  'client_id',
  'client_secret',
  'redirect_port',
  'external',
  'module',
  'credential',
  'outgoing_auth',
  'outgoing_audience',
  'outgoing_header',
  'outgoing_token',
  'access_token',
  'expires_at',
  'refresh_token',
  'id_token',
];

/** Why `name` cannot be a module's `lf.addressField`, as listen-fire's `address_field_name` says it; undefined when it can. */
export function addressFieldRefusal(name: string): string | undefined {
  if (!/^[A-Za-z0-9_]+$/.test(name)) return "lf.addressField must be the name of one of the module's credential fields: letters, digits and _";
  const folded = name.toLowerCase();
  if (folded.startsWith('lf_') || FIELDS_THE_HOST_READS.includes(folded)) {
    return `lf.addressField must name a credential field of the module's own, not "${name}", which listen-fire reads`;
  }
  return undefined;
}

/** The value of the field `field` among `fields`, its name compared without letter case as listen-fire's `same_name` compares. */
export function addressIn(fields: Readonly<Record<string, string>>, field: string): string | undefined {
  const folded = field.toLowerCase();
  return Object.entries(fields).find(([name]) => name.toLowerCase() === folded)?.[1];
}

/** What a credential's address lends a call: its origin, or why it lends nothing (never repeating the address beyond its origin). */
export type AddressLent = { kind: 'lent'; origin: Origin } | { kind: 'refused'; why: string };

/**
 * What the address `address` in the credential field `field` lends a call of module `module`. Refused, by
 * name: an address with a user name or password, one that is no http or https URL with a host, one whose
 * port is no port (the texts of these three are listen-fire's `typed_address_origin`, after the module's
 * name), and, unless `lendAnyAddress`, any but https on port 443.
 */
export function lentAddress(input: { module: string; field: string; address: string; lendAnyAddress: boolean }): AddressLent {
  const { module, field, address, lendAnyAddress } = input;
  const refused = (why: string): AddressLent => ({ kind: 'refused', why: `module "${module}": the address in "${field}" ${why}` });
  const authority = authorityOf(address);
  if (authority.includes('@')) return refused("may not hold a user name or password: put them in the credential's own fields");
  const origin = originOf(address);
  if (origin === undefined) return refused(writesAPortThatIsNone(authority) ? 'must write its port as a number from 1 to 65535' : 'must be an http or https URL with a host');
  if (!lendAnyAddress && !(origin.scheme === 'https' && origin.port === 443)) {
    return refused(`is ${originText(origin)}; this host lends a credential's address over https on port 443 only (the embedding program allows others with lendAnyAddress)`);
  }
  return { kind: 'lent', origin };
}

function writesAPortThatIsNone(authority: string): boolean {
  const afterHost = authority.includes(']') ? authority.slice(authority.lastIndexOf(']') + 1) : authority;
  const colon = afterHost.indexOf(':');
  if (colon === -1) return false;
  const port = afterHost.slice(colon + 1);
  return port !== '' && !(/^\d+$/.test(port) && Number(port) >= 1 && Number(port) <= 65535);
}
