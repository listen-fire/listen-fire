// The tools each server last listed, by server and sign-in: a describe lists
// them afresh and keeps them here for the describes after it. Process wide, so
// the key is a digest: the address and the sign-in may hold a key, and nothing
// kept may spell it.

import { sha256, toHex, utf8 } from 'module-kit/hashing';

import type { ServerAddress } from './client';
import type { McpTool } from './tools';

const listed = new Map<string, { tools: McpTool[]; bytes: number }>();
let total = 0;

function keyOf(address: ServerAddress): string {
  return toHex(sha256(utf8(JSON.stringify([address.url, address.header.name, address.header.value]))));
}

export function rememberedListing(address: ServerAddress): McpTool[] | undefined {
  return listed.get(keyOf(address))?.tools;
}

/** Keeps a listing of `bytes` as the newest and forgets the oldest until what
 *  is kept totals at most `most`; a listing larger than that alone is not
 *  kept (the next describe lists again), because a server cannot be allowed to
 *  hold what the setting says no one may. */
export function rememberListing(address: ServerAddress, tools: McpTool[], size: { bytes: number; most: number }): void {
  const key = keyOf(address);
  forget(key);
  if (size.bytes > size.most) return;
  listed.set(key, { tools, bytes: size.bytes });
  total += size.bytes;
  for (const oldest of listed.keys()) {
    if (total <= size.most) break;
    forget(oldest);
  }
}

function forget(key: string): void {
  const kept = listed.get(key);
  if (kept === undefined) return;
  total -= kept.bytes;
  listed.delete(key);
}

/** What is kept, for a test to look at. */
export function keptListingKeys(): string[] {
  return [...listed.keys()];
}

export function keptListingBytes(): number {
  return total;
}

export function forgetListings(): void {
  listed.clear();
  total = 0;
}
