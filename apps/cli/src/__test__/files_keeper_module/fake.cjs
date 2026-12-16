// The fake vendor for the module test kit (`lf.kit.fake`): serves a 3 MB file at /big, takes a body at /up (the first
// upload is answered 429, as a vendor that wants the whole file again) and a multipart form at /form, and echoes /echo; lists /notes (two pages, each naming where /served is) and serves /served, a file the host fetches itself.
// Prints `listening <url>` once it answers. The same shapes module_kit_fetch_files.test.ts checks by checksum.

const { appendFileSync } = require('node:fs');
const { createServer } = require('node:http');

const SIZE = 3 * 1024 * 1024;
const PIECE = 65536;
let uploads = 0;

createServer(async (request, response) => {
  try {
    const path = (request.url ?? '').split('?')[0];
    // A test that wants to know what the fake was asked names a file; each request is one line.
    if (process.env.FILES_KEEPER_ASKED) appendFileSync(process.env.FILES_KEEPER_ASKED, `${request.method} ${path}\n`);
    if (path.endsWith('/notes')) {
      response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ link: `http://127.0.0.1:${request.socket.localPort}/served` }));
      return;
    }
    if (path.endsWith('/served')) {
      response.writeHead(200, { 'content-type': 'text/plain' }).end('served by the vendor');
      return;
    }
    if (path.endsWith('/big')) {
      response.writeHead(200, { 'content-length': String(SIZE) });
      for (let at = 0; at < SIZE; at += PIECE) {
        const piece = Buffer.from(Uint8Array.from({ length: Math.min(PIECE, SIZE - at) }, (_, i) => (at + i) % 251));
        if (!response.write(piece)) await new Promise((resume) => response.once('drain', resume));
      }
      response.end();
      return;
    }
    const chunks = [];
    for await (const chunk of request) chunks.push(chunk);
    const body = Buffer.concat(chunks);
    if (path.endsWith('/up') && (uploads += 1) === 1) {
      response.writeHead(429, { 'retry-after': '1' }).end('{}');
    } else if (path.endsWith('/echo')) {
      response.end(`got ${body.toString('utf8')}`);
    } else {
      response.end('{}');
    }
  } catch {
    response.destroy();
  }
}).listen(0, '127.0.0.1', function listening() {
  console.log(`listening http://127.0.0.1:${this.address().port}`);
});
