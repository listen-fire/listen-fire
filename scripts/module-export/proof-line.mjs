#!/usr/bin/env node
// The last line of the offline proof (against-local-engine.sh). It is always qualified: this proof runs against a local engine checkout
// with no network, so it can never print the bare "every step passed", which is for a proof with the network and released packages.
//
//   node scripts/proof-line.mjs --skips <file> --stand-ins <file> [--pins <pins.json>]
//       each file holds one entry per line; the pins file is the record offline-pins.mjs keeps.
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';

export const OFFLINE_CLAUSE =
  "offline against a local engine (not run: npm staging, the other platforms' tools; stood in: one tool binary for every release platform, a fake registry on this machine, the engine's packages packed from the checkout, made up setting values)";

export function lastLine({ skips, standIns, pins }) {
  const said = [];
  if (skips.length > 0) said.push(`skipped: ${skips.join('; ')}.`);
  if (standIns.length > 0) said.push(`stood in for: ${standIns.join('; ')}.`);
  if (pins !== undefined) {
    const count = (kind) => pins.filter((pin) => pin.kind === kind).length;
    said.push(`offline pins (${count('direct')} direct, ${count('held')} held): each printed above, none written into the module.`);
  }
  return `every step passed, ${OFFLINE_CLAUSE}${said.length === 0 ? '' : `, but ${said.join(' ')}`}`;
}

const lines = (file) => fs.readFileSync(file, 'utf8').split('\n').filter((line) => line !== '');

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url))) {
  const given = {};
  const args = process.argv.slice(2);
  for (let at = 0; at < args.length; at += 2) given[args[at].replace(/^--/, '')] = args[at + 1];
  if (given.skips === undefined || given['stand-ins'] === undefined) {
    console.error('usage: node scripts/proof-line.mjs --skips <file> --stand-ins <file> [--pins <file>]');
    process.exit(2);
  }
  console.log(
    lastLine({
      skips: lines(given.skips),
      standIns: lines(given['stand-ins']),
      pins: given.pins !== undefined && fs.existsSync(given.pins) ? JSON.parse(fs.readFileSync(given.pins, 'utf8')) : undefined,
    }),
  );
}
