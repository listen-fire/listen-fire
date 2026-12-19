// What the tool tests of the ocr role share: a project whose run reads a deck of screenshots compiled
// into a PDF with no text layer (a plugin hands the run the file), its run through the real binary, and
// what the run spent.

import { spawn } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

import { scannedPdfOf, textImage } from 'movement-engine/public/module-wire';

import { lfCommand } from './example';

export const DECK = scannedPdfOf([textImage(['ACME ROBOTICS']), textImage(['SERIES A'])]);

/** A plugin handing the run the scanned deck as a file (`scanner.scan()`). */
export function withScanner(dir: string): void {
  mkdirSync(join(dir, 'externals/scanner'));
  writeFileSync(join(dir, 'externals/scanner/deck.pdf'), DECK);
  writeFileSync(join(dir, 'externals/scanner/lf-external.yaml'), 'name: scanner\nkind: plugin\nmodule: ./scanner.ts\n');
  const scan = "{ priced: false, signature: { name: 'scan', description: 'scan the deck.', params: [], dataDependency: 'none', additions: {}, effects: {}, output: { kind: 'value', type: { kind: 'file' } } } }";
  writeFileSync(
    join(dir, 'externals/scanner/scanner.ts'),
    `const deck = require('node:fs').readFileSync(require('node:path').join(__dirname, 'deck.pdf'));
module.exports = {
  kind: 'plugin',
  name: '@acme/scanner',
  credentials: [],
  plugins: [${scan}],
  create: () => ({ invokePlugin: async () => ({ files: { value: { name: 'deck.pdf', contentType: 'application/pdf', base64: deck.toString('base64') } } }) }),
};
`,
  );
}

export function readDeck(dir: string): void {
  rmSync(join(dir, 'movements/companies.mvt'));
  writeFileSync(
    join(dir, 'movements/deck.mvt'),
    [
      'import { acme_crm } from adapters',
      'import { `@acme/scanner` as scanner } from plugins',
      'import { acme } from credentials',
      '',
      'crm = connect acme_crm using acme',
      '',
      'function read_deck(company: <crm-[:Company]->>) {',
      '  deck = scanner.scan()',
      '  write crm-[:Company]-> { Name: coalesce(File.read(deck), "none") }',
      '}',
      '',
      'listen to crm-[:Company]-> fire read_deck',
      '',
    ].join('\n'),
  );
}

export function lfRun(dir: string, env: Record<string, string>): Promise<{ code: number; out: string }> {
  return new Promise((done) => {
    const child = spawn(...lfCommand(['run', '--event', 'events/company_created.json']), { cwd: dir, env: { ...process.env, NODE_NO_WARNINGS: '1', ...env } });
    let out = '';
    child.stdout.on('data', (chunk: Buffer) => (out += chunk.toString()));
    child.stderr.on('data', (chunk: Buffer) => (out += chunk.toString()));
    child.on('close', (code) => done({ code: code ?? -1, out }));
  });
}

export function spent(dir: string): number[] {
  const db = new DatabaseSync(join(dir, '.lf', 'state.db'));
  try {
    return (db.prepare('select spent_microdollars as spent from run').all() as Array<{ spent: number }>).map((r) => r.spent).sort((a, b) => a - b);
  } finally {
    db.close();
  }
}
