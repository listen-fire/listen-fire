// The cap on one message (25,000,000 bytes) is checked on the files' sizes
// before any file is encoded, and again on the exact total before the message
// is joined, so a message past it is never held whole.

import { GMAIL_MAX_MESSAGE_BYTES } from '../api_client';
import * as base64 from '../base64';
import { buildRfc2822Bytes } from '../compose';

const base = { from: 'me@example.com', to: ['a@example.com'], subject: 'Files', bodyText: 'See attached' };
const file = (length: number) => ({ filename: 'a.bin', contentType: 'application/octet-stream', content: new Uint8Array(length) });

describe('the length of encoded lines', () => {
  it.each([0, 1, 2, 3, 56, 57, 58, 113, 114, 115, 5000, 1_000_000])('is what the encoder gives for %i bytes', (length) => {
    expect(base64.base64LinesLength(length)).toBe(base64.encodeBase64LineBytes(new Uint8Array(length)).length);
  });
});

describe('a message past the cap', () => {
  it('is refused before a file is encoded', () => {
    const encoder = jest.spyOn(base64, 'encodeBase64LineBytes');
    try {
      expect(() => buildRfc2822Bytes({ ...base, attachments: [file(10_000_000), file(10_000_000)] })).toThrow(
        expect.objectContaining({ writeOutcome: 'not_applied', message: expect.stringContaining(`the module sends at most ${GMAIL_MAX_MESSAGE_BYTES} bytes`) }),
      );
      expect(encoder).not.toHaveBeenCalled();
    } finally {
      encoder.mockRestore();
    }
  });

  it('is refused before a body is encoded when the bodies and files together pass it', () => {
    const encoder = jest.spyOn(base64, 'encodeBase64Lines');
    try {
      const text = 'a'.repeat(9_000_000);
      expect(() => buildRfc2822Bytes({ ...base, bodyText: text, bodyHtml: text, attachments: [file(1_000_000)] })).toThrow(
        expect.objectContaining({ writeOutcome: 'not_applied', message: expect.stringContaining(`the module sends at most ${GMAIL_MAX_MESSAGE_BYTES} bytes`) }),
      );
      expect(encoder).not.toHaveBeenCalled();
    } finally {
      encoder.mockRestore();
    }
  });

  it('is refused on the exact total when the files alone fit', () => {
    let length = 18_000_000;
    while (base64.base64LinesLength(length + 1) <= GMAIL_MAX_MESSAGE_BYTES - 50) length += 1;
    expect(base64.base64LinesLength(length)).toBeLessThanOrEqual(GMAIL_MAX_MESSAGE_BYTES - 50);
    expect(() => buildRfc2822Bytes({ ...base, attachments: [file(length)] })).toThrow(
      expect.objectContaining({ writeOutcome: 'not_applied', message: expect.stringMatching(/the message is \d+ bytes and the module sends at most 25000000 bytes/) }),
    );
  });

  it('is not refused when it is under', () => {
    expect(buildRfc2822Bytes({ ...base, attachments: [file(1_000_000)] }).length).toBeGreaterThan(1_000_000);
  });
});
