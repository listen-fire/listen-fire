// The tools each server last listed, by server and sign-in: a describe lists
// them afresh and keeps them here for the describes after it. Process wide, so
// the key is a digest: the address and the sign-in may hold a key, and nothing
// kept may spell it.

import { sha256, toHex, utf8 } from 'module-kit/hashing';

import type { ServerAddress } from './client';
import type { McpTool } from './tools';

/** Servers whose tool lists are kept at once; the oldest is forgotten past it. */
const KEPT = 64;

const listed = new Map<string, McpTool[]>();

function keyOf(address: ServerAddress): string {
  return toHex(sha256(utf8(JSON.stringify([address.url, address.header.name, address.header.value]))));
}

export function rememberedListing(address: ServerAddress): McpTool[] | undefined {
  return listed.get(keyOf(address));
}

export function rememberListing(address: ServerAddress, tools: McpTool[]): void {
  const key = keyOf(address);
  listed.delete(key);
  listed.set(key, tools);
  if (listed.size > KEPT) {
    const [oldest] = listed.keys();
    if (oldest !== undefined) listed.delete(oldest);
  }
}

/** What is kept, by key, for a test to look at. */
export function keptListingKeys(): string[] {
  return [...listed.keys()];
}
