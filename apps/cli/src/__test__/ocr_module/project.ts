// A project whose ocr slot is filled by the test ocr module (serve.ts).

import { appendFileSync, mkdirSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

const SERVE = resolve(__dirname, 'serve.ts');

/** What the module charges for one page. */
export const PAGE_MICRODOLLARS = 1500;

export const pageText = (n: number) => `PAGE ${n} TEXT`;

/** The text the module answers for a deck of `pages` pages and no replacement text; `watermark` is what each page ends with when the setting is given. */
export const deckText = (pages: number, watermark = '') => Array.from({ length: pages }, (_, index) => `>>PAGE_START<<\n${pageText(index + 1)}${watermark}\n`).join('');

/** The one setting the module declares: when set, it is appended to each page's text. */
export const WATERMARK_SETTING = 'watermark';

export function withOcrModule(dir: string, env: Record<string, string> = {}): void {
  mkdirSync(join(dir, 'externals/acme_ocr'), { recursive: true });
  const command = [process.execPath, '--conditions=movement-engine-internals', '--require', require.resolve('tsx/cjs'), SERVE];
  const envLines = Object.entries(env).map(([name, value]) => `  ${name}: ${JSON.stringify(value)}`);
  writeFileSync(
    join(dir, 'externals/acme_ocr/lf-external.yaml'),
    ['name: acme_ocr', 'kind: core', 'slot: ocr', 'settings:', `  - { name: ${WATERMARK_SETTING}, label: text appended to each page }`, `command: [${command.map((part) => JSON.stringify(part)).join(', ')}]`, ...(envLines.length > 0 ? ['env:', ...envLines] : []), ''].join('\n'),
  );
  appendFileSync(join(dir, 'lf.yaml'), '\ncore:\n  ocr: acme_ocr\n');
}
