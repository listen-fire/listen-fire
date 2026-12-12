// `ctx.kv` over the handle a host lends a component for one call. The handle
// moves JSON as text; the module's side keeps the values as values.

import type { ModuleKv } from '../define';

/** The handle's methods as componentize-qjs hands them to a component: an
 *  `option` is the value or `undefined`, and an `err` is a thrown `Error`
 *  carrying the host's text. */
export interface CallCtx {
  get(key: string): Promise<string | undefined>;
  set(key: string, value: string): Promise<void>;
  delete(key: string): Promise<void>;
  entries(prefix: string, after: string | undefined): Promise<{ entries: Array<{ key: string; value: string }>; next: string | undefined }>;
  compareAndSet(key: string, expected: string | undefined, value: string): Promise<boolean>;
}

// JSON has no undefined, so a value set to it is stored as null.
function encode(value: unknown): string {
  return JSON.stringify(value === undefined ? null : value);
}

export function kvOverHandle(cx: CallCtx): ModuleKv {
  return {
    async get(key) {
      const text = await cx.get(key);
      return text === undefined ? undefined : JSON.parse(text);
    },
    set: (key, value) => cx.set(key, encode(value)),
    delete: (key) => cx.delete(key),
    async list(prefix) {
      const found: Array<{ key: string; value: unknown }> = [];
      let after: string | undefined;
      do {
        const page = await cx.entries(prefix, after);
        for (const entry of page.entries) found.push({ key: entry.key, value: JSON.parse(entry.value) });
        after = page.next;
      } while (after !== undefined);
      return found;
    },
    compareAndSet: (key, expected, value) => cx.compareAndSet(key, expected === undefined ? undefined : encode(expected), encode(value)),
  };
}
