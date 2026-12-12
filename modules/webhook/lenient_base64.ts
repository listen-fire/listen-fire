// The bytes of a presented signature, read as Node 24's
// `Buffer.from(text, 'base64')` reads it, which this module's check has always
// used: padding is optional, either alphabet is read, `=` ends the reading,
// any other character is skipped, and each UTF-16 code unit counts as its low
// byte. The kit's `fromBase64` refuses all of those, so a signature a sender
// sent without padding, or in the URL safe alphabet, would stop matching.

/** The value of one base64 character in either alphabet, or -1 for any other. */
function sextet(code: number): number {
  if (code >= 65 && code <= 90) return code - 65;
  if (code >= 97 && code <= 122) return code - 71;
  if (code >= 48 && code <= 57) return code + 4;
  if (code === 43 || code === 45) return 62;
  if (code === 47 || code === 95) return 63;
  return -1;
}

export function lenientBase64(text: string): Uint8Array {
  const values: number[] = [];
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i) & 0xff;
    if (code === 61) break;
    const value = sextet(code);
    if (value >= 0) values.push(value);
  }
  const out = new Uint8Array(Math.floor((values.length * 6) / 8));
  let at = 0;
  for (let i = 0; i < values.length; i += 4) {
    const chunk = (values[i] << 18) | ((values[i + 1] ?? 0) << 12) | ((values[i + 2] ?? 0) << 6) | (values[i + 3] ?? 0);
    for (const shift of [16, 8, 0]) if (at < out.length) out[at++] = (chunk >> shift) & 255;
  }
  return out;
}
