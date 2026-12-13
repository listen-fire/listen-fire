// Reading addresses off a message: the key it was routed by, and a bare
// address out of a header.
//
// Shared: `@lf/resend` and `@lf/mailgun` each hold this file, byte for byte
// the same (scripts/check-email-shared.cjs).

/**
 * The plus-suffix of the address a message was delivered to (its
 * `recipient`, `<box>+<key>@<domain>`, possibly `Name <…>` or a comma list),
 * lowercased: a mail server hands the address back in whatever case the
 * sender typed. The empty string for mail sent to the box itself. Any
 * address the user set up at the provider: the key is what follows the `+`.
 */
export function inboxKeyOf(recipient: string | undefined): string {
  for (const part of (recipient ?? '').split(',')) {
    const trimmed = part.trim();
    const address = trimmed.includes('<') ? trimmed.slice(trimmed.lastIndexOf('<') + 1).replace(/>$/, '') : trimmed;
    const at = address.lastIndexOf('@');
    if (at < 0) continue;
    const local = address.slice(0, at);
    const plus = local.indexOf('+');
    if (plus >= 0 && plus < local.length - 1) return local.slice(plus + 1).toLowerCase();
  }
  return '';
}

/** The bare address out of an RFC 5322 field: `"Ada" <ada@example.com>` →
 *  `ada@example.com`, lower case; null when there is no `@`. */
export function parseEmailAddress(raw: string | undefined | null): string | null {
  if (!raw) return null;
  const match = raw.match(/<([^>]+)>/);
  const candidate = (match ? match[1] : raw).trim().toLowerCase();
  if (!candidate.includes('@')) return null;
  return candidate;
}
