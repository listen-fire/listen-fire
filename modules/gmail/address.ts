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
const LOCAL_PART_LENGTH = 64;

/** RFC 5322's dot-atom of atext, without `%` and `!`, which route mail through
 *  another host. */
const LOCAL_PART = /^[A-Za-z0-9#$&'*+/=?^_`{|}~-]+(?:\.[A-Za-z0-9#$&'*+/=?^_`{|}~-]+)*$/;
const LABEL = '[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?';
const DOMAIN = new RegExp(`^${LABEL}(?:\\.${LABEL})*$`);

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
  if (/=\?|\?=/.test(local)) return { kind: 'refused', reason: 'its local part holds =? or ?=, which a mail program can read as an encoded word, and an address can be written no other way: this module cannot write this address' };
  if (local.length > LOCAL_PART_LENGTH) return { kind: 'refused', reason: `its local part is longer than ${LOCAL_PART_LENGTH} characters` };
  if (!DOMAIN.test(domain)) {
    return { kind: 'refused', reason: 'its domain is not labels of letters, digits and hyphens joined by dots (each at most 63 characters, with no hyphen at its start or end)' };
  }
  if (text.length > MAILBOX_LENGTH) return { kind: 'refused', reason: `its address is longer than ${MAILBOX_LENGTH} characters` };
  return { kind: 'mailbox', local, domain };
}

/** Characters that change how a name is shown without being text: C1
 *  controls, direction marks, overrides and isolates, zero width characters and
 *  the byte order mark. A name holding one can pass for another address. */
const CHANGES_HOW_SHOWN = /[\u0080-\u009f\u061c\u200b-\u200f\u202a-\u202e\u2060-\u2064\u2066-\u2069\ufeff]/;

/** The full width and small forms of `@ < >`: U+FF20, U+FE6B, U+FF1C, U+FF1E,
 *  U+FE64, U+FE65. Unicode compatibility folding turns each into the plain one. */
const FULL_WIDTH_AT_OR_ANGLE = /[\uff20\ufe6b\uff1c\uff1e\ufe64\ufe65]/;

/**
 * Whether a name, as a reader shows it, can go out so that three readers each
 * find the one mailbox: one that follows the standard, one that decodes every
 * encoded word before it reads addresses (even inside quotes), and one that
 * ends a quoted string at the next quote whatever stands before it. A name that
 * is the mailbox itself, in any letter case, goes out as the mailbox alone.
 */
function fitName(name: string, mailbox: { local: string; domain: string }): { kind: 'name'; name: string } | { kind: 'refused'; reason: string } {
  if (name.toLowerCase() === `${mailbox.local}@${mailbox.domain}`.toLowerCase()) return { kind: 'name', name: '' };
  if (/["\\]/.test(name)) {
    return { kind: 'refused', reason: 'its name holds a " or a \\, which mail programs read differently: send the address alone, or the name without them' };
  }
  if (name.includes('=?')) {
    return {
      kind: 'refused',
      reason:
        'its name holds =?, the start of an encoded word this module did not write (one in quotes, in a charset other than UTF-8 or US-ASCII, or not well formed), which a mail program could decode: send the address alone, or the name as plain text',
    };
  }
  if (name.includes('@')) return { kind: 'refused', reason: 'its name holds an @, which a mail program can read as a second address: send the address alone, or the name without it' };
  if (FULL_WIDTH_AT_OR_ANGLE.test(name)) {
    return {
      kind: 'refused',
      reason:
        'its name holds a full width @ < or > (or the small forms of them), which a mail program that folds them to plain characters reads as a second address: send the address alone, or the name without them',
    };
  }
  if (/[^\x20-\x7e]/.test(name) && /[<>]/.test(name)) {
    return {
      kind: 'refused',
      reason:
        'its name is outside ASCII and holds < or > (it goes out encoded, and a mail program that decodes it first reads those as an address): send the address alone, or the name without them',
    };
  }
  if (CHANGES_HOW_SHOWN.test(name)) {
    return {
      kind: 'refused',
      reason:
        'its name holds a character that changes how text is shown (a C1 control, a direction mark or override, a zero width character or a byte order mark): send the address alone, or the name without it',
    };
  }
  return { kind: 'name', name };
}

function withName(name: string, mailbox: MailboxReading): AddressReading {
  if (mailbox.kind === 'refused') return mailbox;
  const fit = fitName(name, mailbox);
  if (fit.kind === 'refused') return fit;
  return { kind: 'address', address: { name: fit.name, local: mailbox.local, domain: mailbox.domain } };
}

/** `<mailbox>` and nothing after it. */
function readAngled(text: string): MailboxReading {
  const close = text.indexOf('>');
  if (close < 0) return { kind: 'refused', reason: 'its angle bracket is not closed' };
  if (text.slice(close + 1).trim() !== '') return { kind: 'refused', reason: 'text follows its address (a second address, or a comment after it)' };
  return readMailbox(text.slice(1, close));
}

/** A name in quotes: `\x` stands for `x`. The name is not decoded: an encoded
 *  word inside quotes is text (RFC 2047 section 5), so one there is refused
 *  with the rest of the name's checks. */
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
  const unfit = NOT_IN_UNQUOTED_NAME.test(raw.replace(/@/g, '')) || (raw.includes('@') && (mailbox.kind !== 'mailbox' || raw.toLowerCase() !== `${mailbox.local}@${mailbox.domain}`.toLowerCase()));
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
