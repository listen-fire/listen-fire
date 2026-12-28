// Writes `handbook-claims.json`, which the pause everywhere tool reads beside
// the corpus file: every claim the handbook makes (its chapters', its unit
// chapters', its modules' sections', its front page's and its language
// search's control forms'), each with whether the handbook's own tests hold it
// to run (status `runs`, not exempt) or to be refused (`pending`). The tool
// uses it to say which programs are meant to run, and to run the claims the
// corpus file does not hold (the front page's and the control forms').
//
// Regenerate, from the repository root, with Node 24 first on the path and the
// empty user configuration the repository's notes name:
//
//   cd packages/handbook && TS_NODE_TRANSPILE_ONLY=1 \
//     TS_NODE_COMPILER_OPTIONS='{"module":"commonjs","esModuleInterop":true,"resolveJsonModule":true}' \
//     node -r ts-node/register ../../crates/movement-engine/tests/pause_everywhere/export-handbook.ts <output folder>
//
// It reads the same catalog the handbook's tests check every claim against
// (`HANDBOOK_CATALOG`), which the corpus file already carries.

import { writeFileSync } from 'node:fs';

// eslint-disable-next-line @typescript-eslint/no-require-imports
const handbook = require('../../../../packages/handbook/index');
// eslint-disable-next-line @typescript-eslint/no-require-imports
const testing = require('../../../../packages/handbook/testing');
// eslint-disable-next-line @typescript-eslint/no-require-imports
const { MODULES } = require('../../../../packages/handbook/__test__/module_manifests');

type Claim = { construct: string; status: 'runs' | 'pending'; probe: string; files?: Record<string, string> };
type Entry = { name: string; status: string; exempt: boolean; source: string; files?: Record<string, string> };

const entries: Entry[] = [];
function add(prefix: string, claims: Claim[] | undefined) {
  for (const [i, claim] of (claims ?? []).entries()) {
    entries.push({
      name: `${prefix}:claim${i}:${claim.construct}`,
      status: claim.status,
      exempt: testing.checkExemption(claim) !== undefined,
      source: claim.probe,
      ...(claim.files ? { files: { ...claim.files } } : {}),
    });
  }
}

for (const [id, chapter] of Object.entries<{ engineClaims?: Claim[] }>(handbook.CORE_CHAPTERS)) add(`core:${id}`, chapter.engineClaims);
for (const [id, chapter] of Object.entries<{ engineClaims?: Claim[] }>(handbook.UNIT_CHAPTERS)) add(`unit:${id}`, chapter.engineClaims);
for (const [name, manifest] of Object.entries<{ handbookSection?: { engineClaims?: Claim[] } }>(MODULES)) add(`module:${name}`, manifest.handbookSection?.engineClaims);
add('front', handbook.frontPageClaims());
add('search', handbook.controlFormClaims());

const folder = process.argv[2];
if (!folder) throw new Error('pass the folder to write handbook-claims.json to');
writeFileSync(`${folder}/handbook-claims.json`, JSON.stringify(entries));
console.log(`${entries.length} claims, ${entries.filter((e) => e.status === 'runs' && !e.exempt).length} held to run`);
