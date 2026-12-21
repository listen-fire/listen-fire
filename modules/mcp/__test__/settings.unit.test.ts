// The numbers of a connection to a server an install may change, read from its
// settings: today's number when nothing is given, a value outside its range
// refused by the setting's name.

import { MAX_KEPT_LISTING_BYTES, MAX_LISTING_BYTES, MAX_TOOL_PAGES, MAX_TOOLS } from '../client';
import { MCP_MAX_ANSWER_BYTES, MCP_MAX_EVENT_BYTES, MCP_MAX_REDIRECTS, MCP_REQUEST_TIMEOUT_MS } from '../mcp_http';
import { mcpSettingsFrom } from '../settings';

describe('mcpSettingsFrom', () => {
  it('gives today\'s numbers when nothing is set', () => {
    expect(mcpSettingsFrom({})).toEqual({
      timeoutMs: MCP_REQUEST_TIMEOUT_MS,
      maxAnswerBytes: MCP_MAX_ANSWER_BYTES,
      maxEventBytes: MCP_MAX_EVENT_BYTES,
      maxRedirects: MCP_MAX_REDIRECTS,
      maxToolPages: MAX_TOOL_PAGES,
      maxTools: MAX_TOOLS,
      maxListingBytes: MAX_LISTING_BYTES,
      maxKeptListingBytes: MAX_KEPT_LISTING_BYTES,
    });
    expect([MCP_REQUEST_TIMEOUT_MS, MCP_MAX_ANSWER_BYTES, MCP_MAX_EVENT_BYTES, MCP_MAX_REDIRECTS, MAX_TOOL_PAGES, MAX_TOOLS, MAX_LISTING_BYTES, MAX_KEPT_LISTING_BYTES]).toEqual([
      60_000, 4_194_304, 4_194_304, 5, 100, 10_000, 16_777_216, 33_554_432,
    ]);
  });

  it('reads each setting', () => {
    expect(mcpSettingsFrom({ request_timeout_ms: '5000', answer_bytes: '2048', event_bytes: '1024', redirects: '0', tool_pages: '7', tools_listed: '20', listing_bytes: '4096', listing_cache_bytes: '2048' })).toEqual({
      timeoutMs: 5000,
      maxAnswerBytes: 2048,
      maxEventBytes: 1024,
      maxRedirects: 0,
      maxToolPages: 7,
      maxTools: 20,
      maxListingBytes: 4096,
      maxKeptListingBytes: 2048,
    });
  });

  it.each([
    ['request_timeout_ms', '999'],
    ['request_timeout_ms', '3600001'],
    ['answer_bytes', '1023'],
    ['answer_bytes', '268435457'],
    ['event_bytes', '12.5'],
    ['redirects', '21'],
    ['redirects', '-1'],
    ['tool_pages', '0'],
    ['tools_listed', '1000001'],
    ['tools_listed', 'many'],
    ['listing_bytes', '1023'],
    ['listing_bytes', '268435457'],
    ['listing_cache_bytes', '1023'],
    ['listing_cache_bytes', '1073741825'],
  ])('refuses %s of %j by name', (name, value) => {
    expect(() => mcpSettingsFrom({ [name]: value })).toThrow(`MCP setting ${name}: a whole number from`);
  });
});
