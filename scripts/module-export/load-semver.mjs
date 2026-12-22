// What a script needs to judge a version against a range, with no dependency of its own: the semver package from an install on this machine
// (the engine checkout's, or the written repository's, whose jest brings one), else the copy npm itself carries beside the node that runs
// this script, so that a checkout with nothing installed (a release's verify job) runs no package's code but Node's and npm's own.
// `root` is the folder that holds the install.
import fs from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';

export class Refusal extends Error {}

export function loadSemver(root) {
  const from = createRequire(path.join(root, 'package.json'));
  try {
    return from('semver');
  } catch (error) {
    if (error?.code !== 'MODULE_NOT_FOUND') throw error;
  }
  const store = path.join(root, 'node_modules', '.pnpm');
  const held = fs.existsSync(store) ? fs.readdirSync(store).filter((entry) => /^semver@7\./.test(entry)).sort((a, b) => a.localeCompare(b, 'en', { numeric: true })) : [];
  if (held.length > 0) return createRequire(path.join(store, held[held.length - 1], 'node_modules', 'semver', 'package.json'))('.');
  const npmOwn = path.resolve(path.dirname(process.execPath), '..', 'lib', 'node_modules', 'npm', 'node_modules', 'semver', 'package.json');
  if (fs.existsSync(npmOwn)) return createRequire(npmOwn)('.');
  throw new Refusal(`Expected ${root} to hold an install of the semver package (node_modules/.pnpm/semver@7.x), or npm beside ${process.execPath} to carry one (${npmOwn}), which judges whether a version satisfies a range; found neither. Run pnpm install there.`);
}
