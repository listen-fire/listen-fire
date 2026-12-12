// Bytes without `Buffer`: a WebAssembly component has no Node, only the web's
// own `Uint8Array` and `btoa`.

/** `btoa` is given this many bytes at a time, so a large file neither overflows the call stack nor builds its string one character at a time. */
const CHUNK = 0x8000;

/** The bytes of a string whose characters are all 0 to 255 (what Node calls "latin1"). */
export function latin1Bytes(text: string): Uint8Array {
  const bytes = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i);
  return bytes;
}

export function base64Of(bytes: Uint8Array): string {
  const pieces: string[] = [];
  for (let at = 0; at < bytes.length; at += CHUNK) pieces.push(String.fromCharCode(...bytes.subarray(at, at + CHUNK)));
  return btoa(pieces.join(''));
}
