// The numbers of a connection to an MCP server an install may change: how long
// one request may take, how much a server may send, how many redirects are
// followed and how many tools a server may list. They are read from the
// install's settings when a call makes its connection; a value that is not a
// whole number in its range fails by the setting's name and is never replaced
// by the default.

import type { AdapterModuleDefinition } from 'module-kit/define';

import { MAX_KEPT_LISTING_BYTES, MAX_LISTING_BYTES, MAX_TOOL_PAGES, MAX_TOOLS, type ConnectionOptions } from './client';
import { MCP_MAX_ANSWER_BYTES, MCP_MAX_EVENT_BYTES, MCP_MAX_REDIRECTS, MCP_REQUEST_TIMEOUT_MS } from './mcp_http';

const MEBIBYTE = 1024 * 1024;

/** The range of each setting, said once: the error text and the label read from it. */
const RANGES = {
  request_timeout_ms: { least: 1000, most: 3_600_000, fallback: MCP_REQUEST_TIMEOUT_MS, what: 'How long, in milliseconds, one request to the server may take' },
  answer_bytes: { least: 1024, most: 256 * MEBIBYTE, fallback: MCP_MAX_ANSWER_BYTES, what: 'The most bytes of a JSON body, or of a whole event stream, a server may answer with' },
  event_bytes: { least: 1024, most: 256 * MEBIBYTE, fallback: MCP_MAX_EVENT_BYTES, what: 'The most bytes of one event of a server\'s event stream (above answer_bytes it changes nothing)' },
  redirects: { least: 0, most: 20, fallback: MCP_MAX_REDIRECTS, what: 'How many redirects of a request are followed' },
  tool_pages: { least: 1, most: 10_000, fallback: MAX_TOOL_PAGES, what: 'The most pages of tools one listing reads' },
  tools_listed: { least: 1, most: 1_000_000, fallback: MAX_TOOLS, what: 'The most tools one server may list' },
  listing_bytes: { least: 1024, most: 256 * MEBIBYTE, fallback: MAX_LISTING_BYTES, what: 'The most bytes, as JSON, all the pages of one tool listing may total' },
  listing_cache_bytes: { least: 1024, most: 1024 * MEBIBYTE, fallback: MAX_KEPT_LISTING_BYTES, what: 'The most bytes of tool listings kept between calls, for all servers' },
} as const;

type SettingName = keyof typeof RANGES;

export const MCP_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = (Object.keys(RANGES) as SettingName[]).map((name) => ({
  name,
  label: `${RANGES[name].what}, ${RANGES[name].least} to ${RANGES[name].most} (${RANGES[name].fallback})`,
  optional: true,
}));

/** The connection options the install's settings give. */
export function mcpSettingsFrom(settings: Readonly<Record<string, string | undefined>>): Required<Pick<ConnectionOptions, 'timeoutMs' | 'maxAnswerBytes' | 'maxEventBytes' | 'maxRedirects' | 'maxToolPages' | 'maxTools' | 'maxListingBytes' | 'maxKeptListingBytes'>> {
  const whole = (name: SettingName): number => {
    const raw = settings[name];
    const { least, most, fallback } = RANGES[name];
    if (raw === undefined) return fallback;
    const value = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
    if (!Number.isSafeInteger(value) || value < least || value > most) {
      throw new Error(`MCP setting ${name}: a whole number from ${least} to ${most} (default ${fallback}), got ${JSON.stringify(raw)}`);
    }
    return value;
  };
  return {
    timeoutMs: whole('request_timeout_ms'),
    maxAnswerBytes: whole('answer_bytes'),
    maxEventBytes: whole('event_bytes'),
    maxRedirects: whole('redirects'),
    maxToolPages: whole('tool_pages'),
    maxTools: whole('tools_listed'),
    maxListingBytes: whole('listing_bytes'),
    maxKeptListingBytes: whole('listing_cache_bytes'),
  };
}
