#!/usr/bin/env node
// Makes a module repository's NOTICE from the packages the module's component bundles: the files the bundler (the module kit's
// lf-build-component, which runs esbuild) read when it bundled component.ts, grouped by package, each with the version and licence its
// own package.json gives. The bundler writes each file's path above its code, so this is the bundler's own list of inputs. It needs the
// install (the packages are read from node_modules) and no network.
//
//   node scripts/write-notice.mjs <module folder>            writes NOTICE at the repository root
//   node scripts/write-notice.mjs <module folder> --stdout   prints it instead; check-module.sh compares it with NOTICE
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';

const HEADER = `Listen-Fire
Copyright 2026 Azava Limited

This product includes software developed by the Listen-Fire contributors,
licensed under the Apache License, Version 2.0. See LICENSE.

--------------------------------------------------------------------------------
Third-party software
--------------------------------------------------------------------------------
`;

// `licenses`: a licence name to the packages that carry it, each with the versions bundled.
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
    : `The packages this module's component bundles, from the files the bundler read\n(lf-build-component, over component.ts): name, version, licence. The notice text of each\nships inside the package under \`node_modules\`, and inside the container image that bundles it.\n\n${lines.map(({ name, version, licence }) => `${name} ${version} ${licence}`).join('\n')}`;
  return `${HEADER}\n${body}\n`;
}

const FILE = /\.(?:[cm]?[jt]sx?|json|md|txt|wasm|html|css)$/;

/** The files a bundle's text names, each from the comment the bundler writes above that file's code. */
export function bundledFiles(bundle) {
  return [...bundle.matchAll(/^\/\/ (\S+)$/gm)].map((match) => match[1]).filter((file) => FILE.test(file));
}

const licenceOf = (manifest) => {
  if (typeof manifest.license === 'string') return manifest.license;
  if (typeof manifest.license?.type === 'string') return manifest.license.type;
  if (Array.isArray(manifest.licenses)) return manifest.licenses.map((each) => each?.type ?? each).join(' OR ');
  return 'UNKNOWN';
};

/**
 * The packages that own the files, as the licences shape `noticeText` takes. A file of the module itself is its own;
 * a file that is neither the module's nor in a package under node_modules is refused by name, so no code goes unlisted.
 * `folder` is the module's real path; the files are named relative to it.
 */
export function packagesOf(files, folder) {
  const found = new Map();
  const marker = `${path.sep}node_modules${path.sep}`;
  for (const file of files) {
    if (file.startsWith('host-interface:')) continue;
    const absolute = path.resolve(folder, file);
    const at = absolute.lastIndexOf(marker);
    if (at < 0) {
      if (absolute.startsWith(`${folder}${path.sep}`)) continue;
      throw new Error(`Expected every file in the bundle to be the module's own or in a package under node_modules, so NOTICE can list it; found ${file} (${absolute}).`);
    }
    const parts = absolute.slice(at + marker.length).split(path.sep);
    const dir = path.join(absolute.slice(0, at + marker.length), ...parts.slice(0, parts[0].startsWith('@') ? 2 : 1));
    if (found.has(dir)) continue;
    const manifest = JSON.parse(fs.readFileSync(path.join(dir, 'package.json'), 'utf8'));
    found.set(dir, { name: manifest.name, version: manifest.version, licence: licenceOf(manifest) });
  }
  const licences = {};
  for (const { name, version, licence } of found.values()) {
    const packages = (licences[licence] ??= []);
    const same = packages.find((each) => each.name === name);
    if (same === undefined) packages.push({ name, versions: [version] });
    else if (!same.versions.includes(version)) same.versions.push(version);
  }
  return licences;
}

/** The packages the module's component bundles, found by running the module kit's own bundling over component.ts. */
export async function readLicenses(given) {
  const folder = fs.realpathSync(given);
  const entry = path.join(folder, 'component.ts');
  if (!fs.existsSync(entry)) {
    throw new Error(`Expected ${folder} to have a component.ts, which the bundler reads; found none, so NOTICE cannot list what its component bundles (a module built from another language lists its own packages by hand).`);
  }
  const kit = fs.realpathSync(path.join(folder, 'node_modules', '@listen-fire', 'module-kit'));
  const build = JSON.parse(fs.readFileSync(path.join(kit, 'package.json'), 'utf8')).bin?.['lf-build-component'];
  if (typeof build !== 'string') throw new Error(`Expected ${kit}/package.json to give a bin lf-build-component, the bundler; found none.`);
  const { bundleComponent } = await import(pathToFileURL(path.join(kit, build)).href);
  return packagesOf(bundledFiles(await bundleComponent({ entry })), folder);
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url))) {
  const [given, flag] = process.argv.slice(2);
  if (given === undefined || (flag !== undefined && flag !== '--stdout')) {
    console.error('usage: node scripts/write-notice.mjs <module folder> [--stdout]');
    process.exit(2);
  }
  const folder = path.resolve(given);
  try {
    const text = noticeText(await readLicenses(folder));
    if (flag === '--stdout') process.stdout.write(text);
    else fs.writeFileSync(path.join(folder, '../../NOTICE'), text);
  } catch (error) {
    console.error(error.message);
    process.exit(1);
  }
}
