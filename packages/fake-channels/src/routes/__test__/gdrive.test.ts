import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import test from 'node:test';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import express from 'express';
import type { AddressInfo } from 'node:net';
import { EntityStore } from '../../store';
import { gdriveRoutes } from '../gdrive';

async function bootApp(): Promise<{ baseUrl: string; close: () => Promise<void> }> {
  const store = new EntityStore(path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'gdrive-test-')), 'fake-channels.db'));
  const app = express();
  app.use(express.json({ limit: '10mb' }));
  app.use('/', gdriveRoutes(store));
  const server = await new Promise<import('http').Server>((resolve) => {
    const s = app.listen(0, () => resolve(s));
  });
  const { port } = server.address() as AddressInfo;
  return {
    baseUrl: `http://localhost:${port}`,
    close: () => new Promise<void>((resolve, reject) => server.close((err) => (err ? reject(err) : resolve()))),
  };
}

test('gdrive upload: a binary file is stored and served back byte for byte', async () => {
  const { baseUrl, close } = await bootApp();
  try {
    const bytes = Buffer.from([0x25, 0x50, 0x44, 0x46, 0x0d, 0x0a, 0x00, 0xff, 0xfe, 0x80, 0xc3, 0x0d, 0x0a]);
    const boundary = 'b0undary';
    const body = Buffer.concat([
      Buffer.from(`--${boundary}\r\nContent-Type: application/json\r\n\r\n`),
      Buffer.from(JSON.stringify({ name: 'invoice.pdf', mimeType: 'application/pdf', parents: ['fold-x'] })),
      Buffer.from(`\r\n--${boundary}\r\nContent-Type: application/pdf\r\n\r\n`),
      bytes,
      Buffer.from(`\r\n--${boundary}--\r\n`),
    ]);
    const created = (await (
      await fetch(`${baseUrl}/upload/drive/v3/files?uploadType=multipart`, {
        method: 'POST',
        headers: { 'content-type': `multipart/related; boundary=${boundary}` },
        body,
      })
    ).json()) as { id: string; size: number; md5Checksum: string };
    assert.equal(created.size, bytes.length);
    assert.equal(created.md5Checksum, createHash('md5').update(bytes).digest('hex'));
    const served = Buffer.from(await (await fetch(`${baseUrl}/drive/v3/files/${created.id}?alt=media`)).arrayBuffer());
    assert.ok(served.equals(bytes));
  } finally {
    await close();
  }
});

test('gdrive copy: the copy holds the source\'s bytes and checksums', async () => {
  const { baseUrl, close } = await bootApp();
  try {
    const bytes = Buffer.from([0x25, 0x50, 0x44, 0x46, 0x00, 0xff, 0xfe, 0x80]);
    const boundary = 'b0undary';
    const body = Buffer.concat([
      Buffer.from(`--${boundary}\r\nContent-Type: application/json\r\n\r\n`),
      Buffer.from(JSON.stringify({ name: 'invoice.pdf', mimeType: 'application/pdf' })),
      Buffer.from(`\r\n--${boundary}\r\nContent-Type: application/pdf\r\n\r\n`),
      bytes,
      Buffer.from(`\r\n--${boundary}--\r\n`),
    ]);
    const source = (await (
      await fetch(`${baseUrl}/upload/drive/v3/files?uploadType=multipart`, { method: 'POST', headers: { 'content-type': `multipart/related; boundary=${boundary}` }, body })
    ).json()) as { id: string; md5Checksum: string; sha256Checksum: string };
    const copy = (await (
      await fetch(`${baseUrl}/drive/v3/files/${source.id}/copy`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ name: 'copy.pdf' }) })
    ).json()) as { id: string; size: number; md5Checksum: string; sha256Checksum: string; contentBase64?: string };
    assert.notEqual(copy.id, source.id);
    assert.equal(copy.size, bytes.length);
    assert.equal(copy.md5Checksum, source.md5Checksum);
    assert.equal(copy.sha256Checksum, source.sha256Checksum);
    assert.equal(copy.contentBase64, undefined, 'the bytes are served by alt=media, not in the metadata');
    const served = Buffer.from(await (await fetch(`${baseUrl}/drive/v3/files/${copy.id}?alt=media`)).arrayBuffer());
    assert.ok(served.equals(bytes));
  } finally {
    await close();
  }
});

test('gdrive upload: with no type in the metadata, the file takes the media part\'s', async () => {
  const { baseUrl, close } = await bootApp();
  try {
    const boundary = 'b0undary';
    const upload = (mediaHead: string) =>
      Buffer.concat([
        Buffer.from(`--${boundary}\r\nContent-Type: application/json\r\n\r\n`),
        Buffer.from(JSON.stringify({ name: 'invoice.pdf' })),
        Buffer.from(`\r\n--${boundary}\r\n${mediaHead}\r\n`),
        Buffer.from('%PDF-1.7'),
        Buffer.from(`\r\n--${boundary}--\r\n`),
      ]);
    const created = async (mediaHead: string) =>
      (await (
        await fetch(`${baseUrl}/upload/drive/v3/files?uploadType=multipart`, { method: 'POST', headers: { 'content-type': `multipart/related; boundary=${boundary}` }, body: upload(mediaHead) })
      ).json()) as { mimeType: string };
    assert.equal((await created('Content-Type: application/pdf\r\n')).mimeType, 'application/pdf');
    assert.equal((await created('')).mimeType, 'application/octet-stream');
  } finally {
    await close();
  }
});

test('gdrive list: pageSize pages the children with nextPageToken, and with no pageSize every child is one page', async () => {
  const { baseUrl, close } = await bootApp();
  try {
    for (const name of ['a', 'b', 'c', 'd', 'e']) {
      await fetch(`${baseUrl}/drive/v3/files`, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ name, mimeType: 'text/plain', parents: ['fold-p'] }),
      });
    }
    const q = encodeURIComponent("'fold-p' in parents and trashed = false");
    const read = async (extra: string) => (await (await fetch(`${baseUrl}/drive/v3/files?q=${q}${extra}`)).json()) as { files: { name: string }[]; nextPageToken?: string };

    const first = await read('&pageSize=2');
    assert.deepEqual(first.files.map((f) => f.name), ['a', 'b']);
    const second = await read(`&pageSize=2&pageToken=${first.nextPageToken}`);
    assert.deepEqual(second.files.map((f) => f.name), ['c', 'd']);
    const last = await read(`&pageSize=2&pageToken=${second.nextPageToken}`);
    assert.deepEqual(last.files.map((f) => f.name), ['e']);
    assert.equal(last.nextPageToken, undefined);

    const all = await read('');
    assert.equal(all.files.length, 5);
    assert.equal(all.nextPageToken, undefined);
  } finally {
    await close();
  }
});

/** A resumable session opened as Google documents it: the metadata posted, the session's URI in `Location`. */
async function openSession(baseUrl: string, input: { metadata: Record<string, unknown>; type?: string; length?: number }): Promise<string> {
  const opened = await fetch(`${baseUrl}/upload/drive/v3/files?uploadType=resumable&fields=id,webViewLink`, {
    method: 'POST',
    headers: {
      'content-type': 'application/json; charset=UTF-8',
      ...(input.type !== undefined ? { 'x-upload-content-type': input.type } : {}),
      ...(input.length !== undefined ? { 'x-upload-content-length': String(input.length) } : {}),
    },
    body: JSON.stringify(input.metadata),
  });
  assert.equal(opened.status, 200);
  const location = opened.headers.get('location');
  assert.ok(location !== null && location.startsWith(`${baseUrl}/upload/drive/v3/files?uploadType=resumable&upload_id=`), String(location));
  return location;
}

test('gdrive resumable upload: a session opened with the metadata takes the whole file in one PUT, byte for byte', async () => {
  const { baseUrl, close } = await bootApp();
  try {
    // Larger than one read chunk, and patterned so that a cut or a reorder shows.
    const bytes = Buffer.alloc(3 * 1024 * 1024 + 7, 0);
    for (let i = 0; i < bytes.length; i++) bytes[i] = (i * 31 + (i >> 16)) & 0xff;
    const session = await openSession(baseUrl, { metadata: { name: 'big.bin', parents: ['fold-x'] }, type: 'application/x-test', length: bytes.length });
    const put = await fetch(session, { method: 'PUT', headers: { 'content-type': 'application/x-test' }, body: bytes });
    assert.equal(put.status, 200);
    const created = (await put.json()) as { id: string; name: string; mimeType: string; parents: string[]; size: number; sha256Checksum: string };
    assert.deepEqual([created.name, created.mimeType, created.parents, created.size], ['big.bin', 'application/x-test', ['fold-x'], bytes.length]);
    assert.equal(created.sha256Checksum, createHash('sha256').update(bytes).digest('hex'));
    const served = Buffer.from(await (await fetch(`${baseUrl}/drive/v3/files/${created.id}?alt=media`)).arrayBuffer());
    assert.ok(served.equals(bytes));
    // The session is spent: a second PUT to it finds none.
    assert.equal((await fetch(session, { method: 'PUT', headers: { 'content-type': 'application/x-test' }, body: bytes })).status, 404);
  } finally {
    await close();
  }
});

test('gdrive resumable upload: a PUT of another length than the session declared is refused, and makes no file', async () => {
  const { baseUrl, close } = await bootApp();
  try {
    const session = await openSession(baseUrl, { metadata: { name: 'short.bin', parents: ['fold-y'] }, length: 10 });
    const put = await fetch(session, { method: 'PUT', headers: { 'content-type': 'application/octet-stream' }, body: Buffer.alloc(9) });
    assert.equal(put.status, 400);
    assert.match(((await put.json()) as { error: { message: string } }).error.message, /declared 10 bytes and sent 9/);
    const listed = (await (await fetch(`${baseUrl}/drive/v3/files?q=${encodeURIComponent("'fold-y' in parents")}`)).json()) as { files: unknown[] };
    assert.deepEqual(listed.files, []);
  } finally {
    await close();
  }
});
