// A third-party ocr module for the tests: the ocr slot's methods (docs/contracts/ocr-slot.md) served
// as adapter protocol 2 over HTTP, on the socket listen-fire names (`MODULE_SOCKET`). It reads a PDF
// or an image as `PAGE <n> TEXT` for each page (a PDF's pages are counted in its bytes, an image is
// one page), priced at 0.0015 dollars a page. `ACME_OCR_TEXTS` (a JSON list) replaces the pages'
// text; `ACME_OCR_LOG` names a file each read's content type and bytes (base64) are appended to,
// one JSON line a read. The `watermark` setting, when given, is appended to each page.

import { appendFileSync } from 'node:fs';

import { OCR_METHODS, OCR_PRICES_METHOD, OCR_UNSUPPORTED_TYPE_CODE, OcrReadRequest } from 'engine-contracts/slots';
import { SlotRefusal, serveSlot } from 'movement-engine/public/module-wire';

import { PAGE_MICRODOLLARS, WATERMARK_SETTING, pageText } from './project';

const READABLE = ['application/pdf', 'image/png', 'image/jpeg'];

function pagesIn(bytes: Buffer, contentType: string): number {
  if (contentType !== 'application/pdf') return 1;
  return bytes.toString('latin1').match(/\/Type\s*\/Page(?![s\w])/g)?.length ?? 0;
}

void serveSlot({
  manifest: { protocolVersion: 2, name: 'acme_ocr', kind: 'core', slot: 'ocr', methods: [...OCR_METHODS, OCR_PRICES_METHOD] },
  print: true,
  answer: async (method, params, settings) => {
    switch (method) {
      case 'ocr.read': {
        const request = OcrReadRequest.safeParse(params);
        if (!request.success) throw new SlotRefusal('bad_request', `ocr.read: ${request.error.issues.map((issue) => `${issue.path.join('.') || 'request'}: ${issue.message}`).join('; ')}`);
        const contentType = request.data.contentType.split(';')[0]?.trim().toLowerCase() ?? '';
        if (!READABLE.includes(contentType)) throw new SlotRefusal(OCR_UNSUPPORTED_TYPE_CODE, `acme_ocr reads ${READABLE.join(', ')}, not ${request.data.contentType}`);
        if (process.env.ACME_OCR_LOG) appendFileSync(process.env.ACME_OCR_LOG, `${JSON.stringify({ contentType, bytes: request.data.bytes })}\n`);
        const pages = pagesIn(Buffer.from(request.data.bytes, 'base64'), contentType);
        const texts: string[] = process.env.ACME_OCR_TEXTS ? JSON.parse(process.env.ACME_OCR_TEXTS) : [];
        const watermark = typeof settings[WATERMARK_SETTING] === 'string' ? ` ${settings[WATERMARK_SETTING]}` : '';
        const text = Array.from({ length: pages }, (_, index) => `${texts[index] ?? pageText(index + 1)}${watermark}`)
          .map((page) => `>>PAGE_START<<\n${page}\n`)
          .join('');
        return { text, pages, cost: [{ label: 'acme_ocr/page', microdollars: pages * PAGE_MICRODOLLARS }] };
      }
      case OCR_PRICES_METHOD:
        return { perPage: PAGE_MICRODOLLARS / 1_000_000 };
      default:
        throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
    }
  },
});
