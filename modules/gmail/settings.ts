// The numbers an install may change about how far Gmail is read: one walk of
// `Messages`, a poll's resync, and the bytes of the files a message carries. Each is read from the install's settings once per call; a value that
// cannot be read fails the call naming the setting, and is never replaced by
// the default.

import type { AdapterModuleDefinition } from 'module-kit/define';

import { BODY_TEXT_CHARACTERS_DEFAULT, BODY_TEXT_CHARACTERS_MOST } from './html_text';

export const GMAIL_SEARCH_CEILING_DEFAULT = 100;
/** Every message is its own request, so the ceiling stays well under what one list page may hold. */
export const GMAIL_SEARCH_CEILING_MOST = 500;
export const GMAIL_SEARCH_PAGES_DEFAULT = 20;
/** A listing longer than one page is read at least twice, so 100 pages holds two passes of 5,000 messages. */
export const GMAIL_RESYNC_PAGES_DEFAULT = 100;
export const GMAIL_NARROW_PAGES_DEFAULT = 5;
/** Changes one poll delivers; Gmail's own page is at most 500. */
export const GMAIL_POLL_BATCH_DEFAULT = 100;
/** How far back a resync reaches when the cursor carries no last seen time. */
export const GMAIL_RESYNC_HOURS_DEFAULT = 24;
/** A month: past that a resync is a mailbox walk. */
export const GMAIL_RESYNC_HOURS_MOST = 31 * 24;
/** A little past Gmail's own message limit (25 MB, support.google.com/mail/answer/6584), so no attachment Gmail holds is refused for its size. */
export const GMAIL_ATTACHMENT_BYTES_DEFAULT = 25 * 1024 * 1024;
/** The host's own limit for one stored file. */
export const GMAIL_ATTACHMENT_BYTES_MOST = 100 * 1024 * 1024;
/** What a 25 MB message holds of files once they are base64 encoded (3 bytes become 4 characters, a line break every 76), less its headers and a body of some hundred KiB. */
export const GMAIL_ATTACHED_BYTES_DEFAULT = 17 * 1024 * 1024;
/** The message limit (`GMAIL_MAX_MESSAGE_BYTES`): files past it cannot be sent however they are encoded. */
export const GMAIL_ATTACHED_BYTES_MOST = 25_000_000;
export const GMAIL_PENDING_GRACE_SECONDS_DEFAULT = 15 * 60;
export const GMAIL_RESYNC_OVERLAP_SECONDS_DEFAULT = 15 * 60;
/** Both bound how late Gmail's search may index a message: under five of the
 *  module's one minute polls, a message the index has not reached yet would
 *  be decided (or passed by a resync) before the index had a fair chance. */
export const GMAIL_INDEX_WAIT_LEAST_SECONDS = 5 * 60;
/** A day: past that, ids wait in the checkpoint and cost requests on every poll for nothing. */
export const GMAIL_INDEX_WAIT_MOST_SECONDS = 24 * 60 * 60;

export interface GmailSettings {
  /** The most messages one walk of `Messages` answers. */
  searchCeiling: number;
  /** The most pages of Gmail's list one walk may read. */
  searchPages: number;
  /** The most pages of Gmail's list one resync (after Gmail dropped its change marker) may read. */
  resyncPages: number;
  /** The most pages of the listen's own search a poll reads before it checks each id it did not find by itself. */
  narrowPages: number;
  /** How long a new message the listen's query does not admit yet waits for Gmail's search before it is decided. */
  pendingGraceSeconds: number;
  /** The most changes one poll delivers; the rest arrives on the next poll. */
  pollBatch: number;
  /** How many hours back a resync reaches when the cursor has no last seen time. */
  resyncHours: number;
  /** The most bytes of one attachment read out of a message into the file store. */
  maxAttachmentBytes: number;
  /** The most bytes of the files attached to one message, all together. */
  maxAttachedBytes: number;
  /** How far before the last seen time a resync's search starts, and how long after the resync the recent stretch is searched again. */
  resyncOverlapSeconds: number;
  /** The most characters of text made from a message that has only an HTML body; past it the text ends with a line that says so. */
  bodyTextCharacters: number;
}

export const GMAIL_DEFAULT_SETTINGS: GmailSettings = {
  searchCeiling: GMAIL_SEARCH_CEILING_DEFAULT,
  searchPages: GMAIL_SEARCH_PAGES_DEFAULT,
  resyncPages: GMAIL_RESYNC_PAGES_DEFAULT,
  narrowPages: GMAIL_NARROW_PAGES_DEFAULT,
  pollBatch: GMAIL_POLL_BATCH_DEFAULT,
  resyncHours: GMAIL_RESYNC_HOURS_DEFAULT,
  pendingGraceSeconds: GMAIL_PENDING_GRACE_SECONDS_DEFAULT,
  resyncOverlapSeconds: GMAIL_RESYNC_OVERLAP_SECONDS_DEFAULT,
  maxAttachmentBytes: GMAIL_ATTACHMENT_BYTES_DEFAULT,
  maxAttachedBytes: GMAIL_ATTACHED_BYTES_DEFAULT,
  bodyTextCharacters: BODY_TEXT_CHARACTERS_DEFAULT,
};

export const GMAIL_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  {
    name: 'search_ceiling',
    label: `The most messages one walk of Messages reads, 1 to ${GMAIL_SEARCH_CEILING_MOST} (${GMAIL_SEARCH_CEILING_DEFAULT})`,
    optional: true,
  },
  {
    name: 'search_pages',
    label: `The most pages of Gmail's list one walk may read (${GMAIL_SEARCH_PAGES_DEFAULT})`,
    optional: true,
  },
  {
    name: 'resync_pages',
    label: `The most pages of 100 messages one search of Messages may read in all after Gmail dropped its change marker; a search longer than one page is read at least twice (${GMAIL_RESYNC_PAGES_DEFAULT})`,
    optional: true,
  },
  {
    name: 'narrow_pages',
    label: `The most pages of the listen's own search a poll reads before it checks each message it did not find one by one (${GMAIL_NARROW_PAGES_DEFAULT})`,
    optional: true,
  },
  {
    name: 'poll_batch',
    label: `The most changes one poll delivers, 1 to ${GMAIL_SEARCH_CEILING_MOST}; the rest arrives on the next poll (${GMAIL_POLL_BATCH_DEFAULT})`,
    optional: true,
  },
  {
    name: 'resync_hours',
    label: `How many hours back a resync reaches when its checkpoint holds no last seen time, 1 to ${GMAIL_RESYNC_HOURS_MOST} (${GMAIL_RESYNC_HOURS_DEFAULT})`,
    optional: true,
  },
  {
    name: 'pending_grace_seconds',
    label: `How long a new message the listen's query does not admit yet waits for Gmail's search before it is decided, in seconds, ${GMAIL_INDEX_WAIT_LEAST_SECONDS} to ${GMAIL_INDEX_WAIT_MOST_SECONDS} (${GMAIL_PENDING_GRACE_SECONDS_DEFAULT})`,
    optional: true,
  },
  {
    name: 'resync_overlap_seconds',
    label: `After Gmail dropped its change marker: how far before the last look the search starts, and how long after it the last stretch is searched again, in seconds, ${GMAIL_INDEX_WAIT_LEAST_SECONDS} to ${GMAIL_INDEX_WAIT_MOST_SECONDS} (${GMAIL_RESYNC_OVERLAP_SECONDS_DEFAULT})`,
    optional: true,
  },
  {
    name: 'max_attachment_bytes',
    label: `The most bytes of one attachment read out of a message, 1 to ${GMAIL_ATTACHMENT_BYTES_MOST} (${GMAIL_ATTACHMENT_BYTES_DEFAULT}); the module holds the attachment whole in memory`,
    optional: true,
  },
  {
    name: 'max_attached_bytes',
    label: `The most bytes of the files attached to one message or draft, all together, 1 to ${GMAIL_ATTACHED_BYTES_MOST} (${GMAIL_ATTACHED_BYTES_DEFAULT}); a message of more than 25,000,000 bytes (Google's 25 MB) is refused whatever this says`,
    optional: true,
  },
  {
    name: 'body_text_characters',
    label: `The most characters of text made from a message that has only an HTML body, 1 to ${BODY_TEXT_CHARACTERS_MOST} (${BODY_TEXT_CHARACTERS_DEFAULT}); past it the Body ends with a line that says the rest is not shown`,
    optional: true,
  },
];

export function gmailSettingsFrom(settings: Readonly<Record<string, string | undefined>>): GmailSettings {
  return {
    searchCeiling: wholeNumber(settings['search_ceiling'], {
      name: 'search_ceiling',
      range: { least: 1, most: GMAIL_SEARCH_CEILING_MOST },
      fallback: GMAIL_SEARCH_CEILING_DEFAULT,
    }),
    searchPages: wholeNumber(settings['search_pages'], {
      name: 'search_pages',
      range: { least: 1 },
      fallback: GMAIL_SEARCH_PAGES_DEFAULT,
    }),
    resyncPages: wholeNumber(settings['resync_pages'], {
      name: 'resync_pages',
      range: { least: 1 },
      fallback: GMAIL_RESYNC_PAGES_DEFAULT,
    }),
    narrowPages: wholeNumber(settings['narrow_pages'], {
      name: 'narrow_pages',
      range: { least: 1 },
      fallback: GMAIL_NARROW_PAGES_DEFAULT,
    }),
    pollBatch: wholeNumber(settings['poll_batch'], {
      name: 'poll_batch',
      range: { least: 1, most: GMAIL_SEARCH_CEILING_MOST },
      fallback: GMAIL_POLL_BATCH_DEFAULT,
    }),
    resyncHours: wholeNumber(settings['resync_hours'], {
      name: 'resync_hours',
      range: { least: 1, most: GMAIL_RESYNC_HOURS_MOST },
      fallback: GMAIL_RESYNC_HOURS_DEFAULT,
    }),
    pendingGraceSeconds: wholeNumber(settings['pending_grace_seconds'], {
      name: 'pending_grace_seconds',
      range: { least: GMAIL_INDEX_WAIT_LEAST_SECONDS, most: GMAIL_INDEX_WAIT_MOST_SECONDS },
      fallback: GMAIL_PENDING_GRACE_SECONDS_DEFAULT,
    }),
    resyncOverlapSeconds: wholeNumber(settings['resync_overlap_seconds'], {
      name: 'resync_overlap_seconds',
      range: { least: GMAIL_INDEX_WAIT_LEAST_SECONDS, most: GMAIL_INDEX_WAIT_MOST_SECONDS },
      fallback: GMAIL_RESYNC_OVERLAP_SECONDS_DEFAULT,
    }),
    maxAttachmentBytes: wholeNumber(settings['max_attachment_bytes'], {
      name: 'max_attachment_bytes',
      range: { least: 1, most: GMAIL_ATTACHMENT_BYTES_MOST },
      fallback: GMAIL_ATTACHMENT_BYTES_DEFAULT,
    }),
    maxAttachedBytes: wholeNumber(settings['max_attached_bytes'], {
      name: 'max_attached_bytes',
      range: { least: 1, most: GMAIL_ATTACHED_BYTES_MOST },
      fallback: GMAIL_ATTACHED_BYTES_DEFAULT,
    }),
    bodyTextCharacters: wholeNumber(settings['body_text_characters'], {
      name: 'body_text_characters',
      range: { least: 1, most: BODY_TEXT_CHARACTERS_MOST },
      fallback: BODY_TEXT_CHARACTERS_DEFAULT,
    }),
  };
}

function wholeNumber(
  raw: string | undefined,
  setting: { name: string; range: { least: number; most?: number }; fallback: number },
): number {
  if (raw === undefined) return setting.fallback;
  const { least, most } = setting.range;
  const value = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(value) || value < least || (most !== undefined && value > most)) {
    const wanted = most === undefined ? `a whole number of at least ${least}` : `a whole number from ${least} to ${most}`;
    throw new Error(`Gmail setting ${setting.name}: ${wanted} (default ${setting.fallback}), got ${JSON.stringify(raw)}`);
  }
  return value;
}
