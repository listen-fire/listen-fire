// One address of a From, To or Cc header: read into its two parts, a display
// name and a mailbox, and written back from those parts only. The text a
// program gave never reaches the header, so what was checked is what is sent.

import { holdsControlCharacter } from './control_characters';
import { decodeEncodedWords, encodedWord } from './encoded_word';

export interface Address {
  /** As a reader shows it: unquoted, unescaped, encoded words decoded. Empty for none. */
  name: string;
  local: string;
  domain: string;
}

export type AddressReading = { kind: 'address'; address: Address } | { kind: 'refused'; reason: string };

const refused = (reason: string): AddressReading => ({ kind: 'refused', reason });

const MAILBOX_LENGTH = 254;

/** RFC 5322's dot-atom of atext, without `%` and `!`, which route mail through
 *  another host. */
const LOCAL_PART = /^[A-Za-z0-9#$&'*+/=?^_`{|}~-]+(?:\.[A-Za-z0-9#$&'*+/=?^_`{|}~-]+)*$/;
const DOMAIN = /^[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*$/;

/** What an unquoted name cannot hold: each would end the name, start another
 *  part of the header, or be read as a second address. */
const NOT_IN_UNQUOTED_NAME = /["<>,;:()\\@]/;
/** What a comment that becomes the name cannot hold: the first three would make
 *  it more than one comment; the rest could make it read as an address. */
const NOT_IN_COMMENT = /[()\\"<>@]/;

type MailboxReading = { kind: 'mailbox'; local: string; domain: string } | { kind: 'refused'; reason: string };

function readMailbox(text: string): MailboxReading {
  if (text === '') return { kind: 'refused', reason: 'it holds no address' };
  if (text.startsWith('"')) return { kind: 'refused', reason: 'its local part is in quotes, which this module does not accept' };
  const at = text.split('@');
  if (at.length === 1) return { kind: 'refused', reason: 'it holds no address' };
  if (at.length > 2) return { kind: 'refused', reason: 'it holds more than one @ (one entry is one address)' };
  const [local = '', domain = ''] = at;
  if (domain.startsWith('[')) return { kind: 'refused', reason: 'its domain is an address literal in brackets, which this module does not accept' };
  if (/[%!]/.test(local)) return { kind: 'refused', reason: 'its local part holds % or !, a route through another host, which this module does not accept' };
  if (!LOCAL_PART.test(local)) {
    return { kind: 'refused', reason: 'its local part holds a character an address cannot hold, or a dot at its start or end or two dots together' };
  }
  if (!DOMAIN.test(domain)) return { kind: 'refused', reason: 'its domain is not labels of letters, digits and hyphens joined by dots' };
  if (text.length > MAILBOX_LENGTH) return { kind: 'refused', reason: `its address is longer than ${MAILBOX_LENGTH} characters` };
  return { kind: 'mailbox', local, domain };
}

function withName(name: string, mailbox: MailboxReading): AddressReading {
  if (mailbox.kind === 'refused') return mailbox;
  return { kind: 'address', address: { name, local: mailbox.local, domain: mailbox.domain } };
}

/** `<mailbox>` and nothing after it. */
function readAngled(text: string): MailboxReading {
  const close = text.indexOf('>');
  if (close < 0) return { kind: 'refused', reason: 'its angle bracket is not closed' };
  if (text.slice(close + 1).trim() !== '') return { kind: 'refused', reason: 'text follows its address (a second address, or a comment after it)' };
  return readMailbox(text.slice(1, close));
}

/** A name in quotes: `\x` stands for `x`. The name is not decoded: an encoded
 *  word inside quotes is text (RFC 2047 section 5). */
function readQuoted(text: string): AddressReading {
  let name = '';
  let at = 1;
  for (; at < text.length; at++) {
    const character = text[at] ?? '';
    if (character === '"') break;
    if (character === '\\') {
      at += 1;
      if (at >= text.length) break;
      name += text[at] ?? '';
      continue;
    }
    name += character;
  }
  if (at >= text.length) return refused('a quote in it is not closed');
  const rest = text.slice(at + 1).trimStart();
  if (rest.startsWith('@')) return refused('its local part is in quotes, which this module does not accept');
  if (!rest.startsWith('<')) return refused('text stands beside its quoted name (put the whole name in one pair of quotes)');
  return withName(name, readAngled(rest));
}

function decodedName(text: string): { kind: 'name'; name: string } | { kind: 'refused'; reason: string } {
  const name = decodeEncodedWords(text);
  return holdsControlCharacter(name) ? { kind: 'refused', reason: 'its name decodes to a line break or control character' } : { kind: 'name', name };
}

function readNamed(text: string): AddressReading {
  const open = text.indexOf('<');
  const raw = text.slice(0, open).trim();
  const mailbox = readAngled(text.slice(open));
  const unfit = NOT_IN_UNQUOTED_NAME.test(raw.replace(/@/g, '')) || (raw.includes('@') && (mailbox.kind !== 'mailbox' || raw !== `${mailbox.local}@${mailbox.domain}`));
  if (unfit) {
    return refused('a name not in quotes holds one of " < > , ; : ( ) \\ or an @ (an @ only when the name is the address itself): put the name in quotes');
  }
  const name = decodedName(raw);
  return name.kind === 'refused' ? name : withName(name.name, mailbox);
}

function readCommented(text: string): AddressReading {
  const open = text.indexOf('(');
  if (!text.endsWith(')')) return refused('text follows its address (a second address, or a comment after it)');
  const comment = text.slice(open + 1, -1);
  const mailbox = readMailbox(text.slice(0, open).trim());
  if (mailbox.kind === 'refused') return mailbox;
  if (NOT_IN_COMMENT.test(comment)) return refused('its comment holds one of ( ) \\ " < > @, so it is not read as a name');
  const name = decodedName(comment.trim());
  return name.kind === 'refused' ? name : withName(name.name, mailbox);
}

/**
 * The one reader of an address entry. It accepts `a@b`, `<a@b>`,
 * `Name <a@b>`, `"Any Name" <a@b>` and `a@b (Name)`, and refuses anything
 * else with a reason that does not repeat the entry.
 */
export function parseAddress(entry: string): AddressReading {
  const text = entry.trim();
  if (text.startsWith('"')) return readQuoted(text);
  if (text.includes('<')) return readNamed(text);
  if (text.includes('(')) return readCommented(text);
  return withName('', readMailbox(text));
}

/**
 * The one writer of an address. A name of printable ASCII goes in quotes with
 * `\` and `"` escaped, so no character of it can end the name early; a name
 * with any character outside ASCII is one encoded word, which a reader decodes
 * only outside quotes.
 */
export function writeAddress(address: Address): string {
  const mailbox = `${address.local}@${address.domain}`;
  if (address.name === '') return mailbox;
  const name = /^[\x20-\x7e]*$/.test(address.name) ? `"${address.name.replace(/[\\"]/g, '\\$&')}"` : encodedWord(address.name);
  return `${name} <${mailbox}>`;
}
