// A module that fills the ocr role, for the tests of the host's OCR role and its tool tests. It
// reads no scan: a file of an image type is one page, a PDF is as many pages as it names, and its
// text says how many bytes it was sent. When the host lends a base URL (the operator's
// `base_url_override`), the text is what that address answers to `POST /read`, so a test reads
// what the host let the module reach. The price of a page is 0.001 dollars.

import { baseUrlOverride } from 'lf:module/host@0.1.0';
import type { WireSlotManifestShape } from 'engine-contracts/slots';
import { SlotRefusal, type SlotAnswer } from 'module-runtime/module_wire/slot_answer';

import { fromBase64 } from '../../../hashing';
import { componentRole } from '../../../component/role_entry';

const manifest: WireSlotManifestShape = { protocolVersion: 2, name: '@acme/reading', kind: 'core', slot: 'ocr', methods: ['ocr.read', 'ocr.prices'] };

const PER_PAGE_MICRODOLLARS = 1000;

function pagesOf(contentType: string, bytes: Uint8Array): number {
  if (contentType.startsWith('image/')) return 1;
  if (contentType !== 'application/pdf') throw new SlotRefusal('unsupported_type', `ocr-reading does not read ${contentType}`);
  let latin1 = '';
  for (const byte of bytes) latin1 += String.fromCharCode(byte);
  return (latin1.match(/\/Type \/Page(?![A-Za-z])/g) ?? []).length;
}

export const answer: SlotAnswer = async (method, params) => {
  if (method === 'ocr.prices') return { perPage: PER_PAGE_MICRODOLLARS / 1_000_000 };
  if (method !== 'ocr.read') throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
  const bytes = typeof params.bytes === 'string' ? fromBase64(params.bytes) : undefined;
  if (bytes === undefined) throw new SlotRefusal('bad_request', 'ocr.read: bytes: expected the file bytes, base64');
  const contentType = String(params.contentType);
  const pages = pagesOf(contentType, bytes);
  const base = baseUrlOverride();
  let text = `read ${bytes.length} bytes of ${contentType}`;
  if (base !== undefined) {
    const fetched = await fetch(`${base.replace(/\/+$/, '')}/read`, { method: 'POST', body: JSON.stringify({ contentType, size: bytes.length, pages }) });
    text = String(JSON.parse(await fetched.text()).text);
  }
  return { text, pages, cost: [{ label: 'ocr-reading', microdollars: pages * PER_PAGE_MICRODOLLARS }] };
};

export const ocr = componentRole({ manifest, answer });
