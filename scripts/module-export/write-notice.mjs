#!/usr/bin/env node
// Makes a module repository's NOTICE from the packages the module itself
// bundles: `pnpm licenses list --prod --json`, read in the module's folder
// after an install (it reads node_modules, so it needs no network).
//
//   node scripts/write-notice.mjs <module folder>            writes NOTICE at the repository root
//   node scripts/write-notice.mjs <module folder> --stdout   prints it instead; check-module.sh compares it with NOTICE
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HEADER = `Listen-Fire
Copyright 2026 Azava Limited

This product includes software developed by the Listen-Fire contributors,
licensed under the Apache License, Version 2.0. See LICENSE.

--------------------------------------------------------------------------------
Third-party software
--------------------------------------------------------------------------------
`;

// `licenses` is pnpm's answer: a licence name to the packages that carry it.
export function noticeText(licenses) {
  const lines = [];
  for (const [licence, packages] of Object.entries(licenses)) {
    for (const { name, versions } of packages) {
      for (const version of versions) lines.push({ name, version, licence });
    }
  }
  const byText = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
  lines.sort((a, b) => byText(a.name, b.name) || byText(a.version, b.version) || byText(a.licence, b.licence));
  const body = lines.length === 0
    ? 'This module bundles no third-party package.'
    : `The packages this module bundles at run time, from \`pnpm licenses list --prod --json\`\nin the module's folder: name, version, licence. The notice text of each ships inside\nthe package under \`node_modules\`, and inside the container image that bundles it.\n\n${lines.map(({ name, version, licence }) => `${name} ${version} ${licence}`).join('\n')}`;
  return `${HEADER}\n${body}\n`;
}

// pnpm answers a module with no production dependency in plain text, not JSON.
export function parseLicenses(text) {
  return text.trim().startsWith('No licenses in packages found') ? {} : JSON.parse(text);
}

export function readLicenses(folder) {
  const out = execFileSync('corepack', ['pnpm', 'licenses', 'list', '--prod', '--json'], { cwd: folder, maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'ignore'] });
  return parseLicenses(out.toString('utf8'));
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url))) {
  const [given, flag] = process.argv.slice(2);
  if (given === undefined || (flag !== undefined && flag !== '--stdout')) {
    console.error('usage: node scripts/write-notice.mjs <module folder> [--stdout]');
    process.exit(2);
  }
  const folder = path.resolve(given);
  const text = noticeText(readLicenses(folder));
  if (flag === '--stdout') process.stdout.write(text);
  else fs.writeFileSync(path.join(folder, '../../NOTICE'), text);
}
