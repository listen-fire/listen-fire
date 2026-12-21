// Fake Google Drive (v3 REST subset) — serves the googleapis client with its
// rootUrl pointed here, so BOTH the JSON endpoints (/drive/v3/…) and the
// upload endpoint (/upload/drive/v3/…, multipart and resumable) work. Entities: one 'file'
// per Drive item (folders are files with the folder mimeType), fields
// mirroring the real API: { id, name, mimeType, parents, size, md5Checksum,
// sha256Checksum, webViewLink }, beside the bytes (`contentBase64`, exact)
// and their text (`content`, only when the bytes are utf-8 text). A file
// seeded with `granted: false` stands for one outside the app's drive.file
// grant: like the real API, the fake answers 404 for it.

import { createHash } from 'node:crypto';
import { Router, type RequestHandler } from 'express';
import express from 'express';
import type { EntityStore } from '../store';
import { bearerOf, isRefusedBearer } from './oauth';

const SVC = 'gdrive';
const FOLDER_MIME = 'application/vnd.google-apps.folder';

function fileOut(data: Record<string, unknown>): Record<string, unknown> {
  const { content: _content, contentBase64: _bytes, granted: _granted, ...rest } = data;
  return rest;
}

/** A seeded file may carry only `content` (text); an upload carries its bytes. */
function bytesOfFile(data: Record<string, unknown>): Buffer {
  if (typeof data.contentBase64 === 'string') return Buffer.from(data.contentBase64, 'base64');
  return Buffer.from(String(data.content ?? ''), 'utf8');
}

function textOf(bytes: Buffer): string | null {
  const text = bytes.toString('utf8');
  return Buffer.from(text, 'utf8').equals(bytes) ? text : null;
}

/** One part of a multipart body: its `Content-Type`, when it names one. */
interface Part {
  contentType?: string;
  body: Buffer;
}

/** One multipart body split on its boundary as BYTES: a binary part decoded
 *  to a string and back is no longer the file that was sent. */
function multipartBodies(raw: Buffer, boundary: string): Part[] {
  const delimiter = Buffer.from(`--${boundary}`);
  const bodies: Part[] = [];
  let at = raw.indexOf(delimiter);
  while (at >= 0) {
    const start = at + delimiter.length;
    const next = raw.indexOf(delimiter, start);
    if (next < 0) break;
    const part = raw.subarray(start, next);
    const headEnd = part.indexOf('\r\n\r\n');
    if (headEnd >= 0) {
      const body = part.subarray(headEnd + 4);
      const contentType = /^content-type:\s*(.+)$/im.exec(part.subarray(0, headEnd).toString('utf8'))?.[1]?.trim();
      // The CRLF before the next delimiter belongs to the delimiter.
      const trimmed = body.subarray(0, body.length - (body.subarray(-2).toString() === '\r\n' ? 2 : 0));
      bodies.push({ ...(contentType ? { contentType } : {}), body: trimmed });
    }
    at = next;
  }
  return bodies;
}

/** Parse the exact `q` patterns the api client composes. */
function matchesQuery(data: Record<string, unknown>, q: string): boolean {
  const parent = /'((?:[^'\\]|\\')*)' in parents/.exec(q)?.[1]?.replace(/\\'/g, "'");
  if (parent !== undefined) {
    const parents = (data.parents ?? []) as string[];
    if (!parents.includes(parent)) return false;
  }
  const name = /name = '((?:[^'\\]|\\')*)'/.exec(q)?.[1]?.replace(/\\'/g, "'");
  if (name !== undefined && data.name !== name) return false;
  const mimeEq = /mimeType = '([^']*)'/.exec(q)?.[1];
  if (mimeEq !== undefined && data.mimeType !== mimeEq) return false;
  const mimeNeq = /mimeType != '([^']*)'/.exec(q)?.[1];
  if (mimeNeq !== undefined && data.mimeType === mimeNeq) return false;
  if (/trashed = false/.test(q) && data.trashed === true) return false;
  return true;
}

export function gdriveRoutes(store: EntityStore): Router {
  const r = Router();

  // Like the real API, refuse an access token the fake OAuth provider has
  // expired; a token it never issued is a fixture credential and passes.
  const refuseExpired: RequestHandler = (req, res, next) => {
    if (isRefusedBearer(store, bearerOf(req))) {
      return res.status(401).json({ error: { code: 401, message: 'Request had invalid authentication credentials.', status: 'UNAUTHENTICATED' } });
    }
    next();
  };
  r.use('/drive/v3', refuseExpired);
  r.use('/upload/drive/v3', refuseExpired);

  r.get('/drive/v3/files', (req, res) => {
    const q = String(req.query.q ?? '');
    const files = store
      .list(SVC, 'file')
      .filter((f) => matchesQuery(f.data, q))
      .map((f) => fileOut(f.data));
    // Pages as Drive's list does: `pageSize` children at a time and a
    // `nextPageToken` while more remain. With no `pageSize` every match is one
    // page (Drive's own default is 100), so other fakes' readers stay unpaged.
    const pageSize = Number(req.query.pageSize);
    if (!Number.isInteger(pageSize) || pageSize < 1) return res.json({ files });
    const from = req.query.pageToken === undefined ? 0 : Number(String(req.query.pageToken).replace(/^page-/, ''));
    if (!Number.isInteger(from) || from < 0) return res.status(400).json({ error: { code: 400, message: 'Invalid Value', status: 'INVALID_ARGUMENT' } });
    const next = from + pageSize;
    res.json({ files: files.slice(from, next), ...(next < files.length ? { nextPageToken: `page-${next}` } : {}) });
  });

  // Metadata-only create (folders).
  r.post('/drive/v3/files', (req, res) => {
    const id = store.nextId(SVC, 'file');
    const entity = store.create(
      SVC,
      'file',
      {
        id,
        name: req.body.name ?? 'Untitled',
        mimeType: req.body.mimeType ?? FOLDER_MIME,
        parents: req.body.parents ?? ['root'],
        webViewLink: `https://drive.google.com/drive/folders/${id}`,
        content: null,
        size: null,
      },
      id,
    );
    res.json(fileOut(entity.data));
  });

  /** A file made by an upload: its metadata, its media's type and its bytes. */
  const created = (input: { metadata: Record<string, unknown>; mediaType: string | undefined; bytes: Buffer }) => {
    const { metadata, mediaType, bytes } = input;
    const id = store.nextId(SVC, 'file');
    return store.create(
      SVC,
      'file',
      {
        id,
        name: (metadata.name as string) ?? 'Untitled',
        // As real Drive: the metadata's type, else the media's.
        mimeType: (metadata.mimeType as string | undefined) ?? mediaType ?? 'application/octet-stream',
        parents: (metadata.parents as string[]) ?? ['root'],
        webViewLink: `https://drive.google.com/file/d/${id}`,
        content: textOf(bytes),
        contentBase64: bytes.toString('base64'),
        size: bytes.length,
        md5Checksum: createHash('md5').update(bytes).digest('hex'),
        sha256Checksum: createHash('sha256').update(bytes).digest('hex'),
      },
      id,
    );
  };

  // Resumable upload, as Google documents it: a POST with the metadata opens
  // a session and answers its URI in `Location`; a PUT of the whole file to it,
  // with its `Content-Length`, makes the file. The session's media type is
  // `X-Upload-Content-Type`, else the PUT's own type; a PUT whose length is not
  // the one the session declared is refused, as is one to a session that is
  // gone. Sessions are numbered, so a recorded request reads the same each run.
  //
  // An empty PUT with `Content-Range: bytes */<total>` asks a session what it
  // holds: the file once it is made (200), else 308 with `Range: bytes=0-<last>`
  // (no `Range` when it holds nothing). A PUT with `Content-Range: bytes
  // <first>-<last>/<total>` sends the rest from the byte the session holds.
  //
  // Faults, seeded as `upload_fault` rows through the control door, each used
  // by the next request it names: `put` { keep: <bytes> | 'all', then: 'cut' |
  // <status> } keeps that much of the next data PUT (all of it makes the file)
  // and then cuts the connection or answers the status; `status` { status,
  // times } answers that many status requests with the status; `resume`
  // { status } answers the next PUT that sends the rest (it carries a
  // `Content-Range`) with the status, the session keeping what it held;
  // `answer` { body } answers the next PUT that makes a file with that text,
  // not JSON.
  // (A download's fault is a `download_fault` row, at `alt=media` below.)
  interface Session {
    metadata: Record<string, unknown>;
    mediaType?: string;
    length?: number;
    held: Buffer;
    fileId?: string;
  }
  const sessions = new Map<string, Session>();
  let sessionCount = 0;
  // The host's own limit for one file is 100 MiB.
  const uploadBody = express.raw({ type: () => true, limit: '110mb' });
  const openSession: RequestHandler = (req, res) => {
    const metadata: unknown = req.body ?? {};
    if (typeof metadata !== 'object' || metadata === null || Array.isArray(metadata)) {
      return res.status(400).json({ error: { code: 400, message: 'The metadata is not a JSON object.', errors: [{ reason: 'parseError' }] } });
    }
    const declared = req.headers['x-upload-content-length'];
    const length = declared === undefined ? undefined : Number(declared);
    const mediaType = req.headers['x-upload-content-type'];
    const upload = `upload-${++sessionCount}`;
    sessions.set(upload, {
      metadata: { ...metadata },
      ...(typeof mediaType === 'string' ? { mediaType } : {}),
      ...(length !== undefined && Number.isSafeInteger(length) ? { length } : {}),
      held: Buffer.alloc(0),
    });
    res.setHeader('Location', `${req.protocol}://${req.get('host')}/upload/drive/v3/files?uploadType=resumable&upload_id=${upload}`);
    res.status(200).end();
  };
  /** The fault row `id`, used up as it is read (`times` counts down). */
  const fault = (id: string): Record<string, unknown> | undefined => {
    const row = store.get(SVC, 'upload_fault', id);
    if (row === null) return undefined;
    const times = typeof row.data.times === 'number' ? row.data.times : 1;
    if (times <= 1) store.delete(SVC, 'upload_fault', id);
    else store.create(SVC, 'upload_fault', { ...row.data, times: times - 1 }, id);
    return row.data;
  };
  const notFound = (res: express.Response) => res.status(404).json({ error: { code: 404, message: 'The upload session was not found.', errors: [{ reason: 'notFound' }] } });
  r.put('/upload/drive/v3/files', uploadBody, (req, res) => {
    const upload = String(req.query.upload_id ?? '');
    const session = sessions.get(upload);
    if (session === undefined) return notFound(res);
    const range = String(req.headers['content-range'] ?? '');
    if (/^bytes \*\/(\d+|\*)$/.test(range)) {
      const asked = fault('status');
      if (asked !== undefined) return res.status(Number(asked.status)).json({ error: { code: Number(asked.status), message: 'Backend Error' } });
      const made = session.fileId === undefined ? null : store.get(SVC, 'file', session.fileId);
      if (made !== null) return res.status(200).json(fileOut(made.data));
      if (session.held.length > 0) res.setHeader('Range', `bytes=0-${session.held.length - 1}`);
      return res.status(308).end();
    }
    if (session.fileId !== undefined) return notFound(res);
    const sent = Buffer.isBuffer(req.body) ? req.body : Buffer.alloc(0);
    const part = /^bytes (\d+)-(\d+)\/(\d+)$/.exec(range);
    const refused = part === null ? undefined : fault('resume');
    if (refused !== undefined) return res.status(Number(refused.status)).json({ error: { code: Number(refused.status), message: 'Refused' } });
    const first = part === null ? 0 : Number(part[1]);
    if (first !== (part === null ? 0 : session.held.length)) {
      return res.status(400).json({ error: { code: 400, message: `The session holds ${session.held.length} bytes; the PUT starts at ${first}.`, errors: [{ reason: 'badContent' }] } });
    }
    const bytes = Buffer.concat([session.held.subarray(0, first), sent]);
    if (session.length !== undefined && bytes.length !== session.length) {
      return res.status(400).json({ error: { code: 400, message: `The upload declared ${session.length} bytes and sent ${bytes.length}.`, errors: [{ reason: 'badContent' }] } });
    }
    const broken = fault('put');
    const keep = broken === undefined || broken.keep === 'all' ? bytes.length : Number(broken.keep);
    session.held = bytes.subarray(0, keep);
    if (keep === bytes.length) {
      const put = req.headers['content-type'];
      session.fileId = created({ metadata: session.metadata, mediaType: session.mediaType ?? (typeof put === 'string' ? put : undefined), bytes }).id;
    }
    if (broken !== undefined) {
      if (broken.then === 'cut') return req.socket.destroy();
      return res.status(Number(broken.then)).json({ error: { code: Number(broken.then), message: 'Backend Error' } });
    }
    const unreadable = fault('answer');
    if (unreadable !== undefined) return res.status(200).send(String(unreadable.body));
    const made = store.get(SVC, 'file', session.fileId ?? '');
    res.status(200).json(made === null ? {} : fileOut(made.data));
  });

  // Multipart create (documents / uploads): part 1 = JSON metadata,
  // part 2 = the content bytes.
  const rawBody = express.raw({ type: '*/*', limit: '50mb' });
  r.post('/upload/drive/v3/files', (req, res, next) => (req.query.uploadType === 'resumable' ? openSession(req, res, next) : next()));
  r.post('/upload/drive/v3/files', rawBody, (req, res) => {
    const contentType = String(req.headers['content-type'] ?? '');
    const boundary = /boundary=([^;]+)/.exec(contentType)?.[1]?.replace(/^"|"$/g, '');
    if (!boundary) return res.status(400).json({ error: 'missing multipart boundary' });
    const raw = Buffer.isBuffer(req.body) ? req.body : Buffer.from(String(req.body ?? ''), 'utf8');
    const parts = multipartBodies(raw, boundary);
    if (parts.length < 2) return res.status(400).json({ error: 'expected two multipart parts' });
    let metadata: Record<string, unknown>;
    try {
      metadata = JSON.parse(parts[0].body.toString('utf8'));
    } catch {
      return res.status(400).json({ error: 'part 1 is not JSON metadata' });
    }
    const { body: bytes, contentType: mediaType } = parts[1];
    res.json(fileOut(created({ metadata, mediaType, bytes }).data));
  });

  r.get('/drive/v3/files/:id', (req, res) => {
    const file = store.get(SVC, 'file', req.params.id);
    if (!file || file.data.granted === false) return res.status(404).json({ error: 'not found' });
    if (req.query.alt === 'media') {
      res.setHeader(
        'Content-Type',
        (file.data.mimeType as string) === FOLDER_MIME
          ? 'application/octet-stream'
          : (file.data.mimeType as string) || 'application/octet-stream',
      );
      // A `download_fault` row for the file answers the bytes it keeps (all of
      // them, or the first `keep`) with no Content-Length, and ends cleanly:
      // a download cut short that the transport does not see.
      const cut = store.get(SVC, 'download_fault', file.id);
      if (cut !== null) {
        store.delete(SVC, 'download_fault', file.id);
        const bytes = bytesOfFile(file.data);
        res.write(cut.data.keep === 'all' ? bytes : bytes.subarray(0, Number(cut.data.keep)));
        return res.end();
      }
      return res.send(bytesOfFile(file.data));
    }
    res.json(fileOut(file.data));
  });

  // files.copy: the copy lands in `parents` (the source's own when none are
  // given), named `name` (or "Copy of <source>"). A source or destination
  // folder outside the grant is a 404, as under drive.file. The copy is the
  // app's own, so it is granted. It carries the source's bytes and checksums.
  r.post('/drive/v3/files/:id/copy', (req, res) => {
    const notFound = (id: string) => res.status(404).json({ error: { code: 404, message: `File not found: ${id}.` } });
    const source = store.get(SVC, 'file', req.params.id);
    if (!source || source.data.granted === false) return notFound(req.params.id);
    const parents = (req.body?.parents as string[] | undefined) ?? (source.data.parents as string[]);
    for (const parent of parents) {
      const folder = store.get(SVC, 'file', parent);
      if (parent !== 'root' && (!folder || folder.data.granted === false)) return notFound(parent);
    }
    const id = store.nextId(SVC, 'file');
    const entity = store.create(
      SVC,
      'file',
      {
        ...source.data,
        id,
        name: req.body?.name ?? `Copy of ${String(source.data.name)}`,
        parents,
        webViewLink: `https://drive.google.com/file/d/${id}`,
      },
      id,
    );
    res.json(fileOut(entity.data));
  });

  return r;
}
