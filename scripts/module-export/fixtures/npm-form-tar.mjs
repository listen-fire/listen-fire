#!/usr/bin/env node
// Tar files for the tests, written by hand and not by the reader's own encoder, in the form `npm pack` (npm 11.21.3) and `pnpm pack` (pnpm 9.5.0)
// write (see fixtures/real-packs/, the two real packs these were read from). Each entry may bend one field, so a test can hand the reader one
// header that differs from the form in exactly one way.
//
//   as a script: node npm-form-tar.mjs <out.tgz> <folder> <top>   packs the files of <folder>/<top> as <top>/<path>, the way the pack tools do
import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';

const octal = (value, digits) => value.toString(8).padStart(digits, '0');
const MTIME = 499162500;

/**
 * A tar file of `entries`, each { name, type ('0' a file, '5' a folder, '2' a link, 'x' a pax header), body, prefix, mode, form ('npm' or
 * 'pnpm'), link (the link name of a link entry), size (what the header says, when it is not the body's), checksum (a number to write instead of the sum), checksumField (the 8 bytes
 * to write there), magic (6 bytes), version (2 bytes), edit (a function given the header's 512 bytes, to bend any other field, before the checksum
 * is made) }.
 */
export function rawTarball(entries, { end = Buffer.alloc(1024), gzip = true } = {}) {
  const blocks = [];
  for (const entry of entries) {
    const { name, type = '0', body = '', prefix = '', form = 'npm', mode = type === '5' ? 0o755 : 0o644, size } = entry;
    const data = Buffer.from(body);
    const header = Buffer.alloc(512);
    header.write(name, 0, 100, 'utf8');
    header.write(`${octal(mode, 6)} \0`, 100);
    if (form === 'pnpm') {
      header.write('000000 \0', 108);
      header.write('000000 \0', 116);
    }
    const said = size ?? data.length;
    header.write(form === 'pnpm' ? `${octal(said, 11)} ` : `${octal(said, 10)} \0`, 124);
    header.write(form === 'pnpm' ? `${octal(MTIME, 11)} ` : `${octal(MTIME, 10)} \0`, 136);
    header.write(type, 156);
    if (entry.link !== undefined) header.write(entry.link, 157, 100, 'utf8');
    header.write(entry.magic ?? 'ustar\0', 257, 6, 'latin1');
    header.write(entry.version ?? '00', 263, 2, 'latin1');
    header.write('000000 \0', 329);
    header.write('000000 \0', 337);
    header.write(prefix, 345, 155, 'utf8');
    entry.edit?.(header);
    header.write('        ', 148);
    let sum = 0;
    for (const byte of header) sum += byte;
    if (entry.checksumField !== undefined) entry.checksumField.copy(header, 148);
    else header.write(`${octal(entry.checksum ?? sum, 6)} \0`, 148);
    blocks.push(header, data, Buffer.alloc((512 - (data.length % 512)) % 512));
  }
  blocks.push(end);
  const bytes = Buffer.concat(blocks);
  return gzip ? zlib.gzipSync(bytes) : bytes;
}

/** The entries for the files under `folder/top`, in name order, as the pack tools list them: files only (a link as its own entry). */
export function entriesOfFolder(folder, top) {
  const entries = [];
  const walk = (inside) => {
    for (const each of fs.readdirSync(path.join(folder, inside), { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : 1))) {
      const here = `${inside}/${each.name}`;
      if (each.isSymbolicLink()) entries.push({ name: here, type: '2' });
      else if (each.isDirectory()) walk(here);
      else entries.push({ name: here, body: fs.readFileSync(path.join(folder, here)), mode: fs.statSync(path.join(folder, here)).mode & 0o111 ? 0o755 : 0o644 });
    }
  };
  walk(top);
  return entries;
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url))) {
  const [out, folder, top] = process.argv.slice(2);
  fs.writeFileSync(out, rawTarball(entriesOfFolder(folder, top)));
}
