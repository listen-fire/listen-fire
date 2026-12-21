/** A character below 0x20, DEL, or one of the three non ASCII line separators
 *  (U+0085, U+2028, U+2029). In a header it ends the line, adds one, or is not
 *  text a reader can show, so a value that holds one is refused. */
export function holdsControlCharacter(text: string): boolean {
  // eslint-disable-next-line no-control-regex
  return /[\x00-\x1f\x7f\u0085\u2028\u2029]/.test(text);
}
