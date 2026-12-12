import { createServer } from 'node:http';

const meanings = { ember: 'A small piece of burning wood or coal.', kindle: 'To set alight.' };

const server = createServer((request, response) => {
  const word = /^\/v1\/words\/([^/]+)$/.exec(new URL(request.url, 'http://localhost').pathname)?.[1];
  response.setHeader('Content-Type', 'application/json');
  if (request.headers.authorization !== 'Bearer test-token') {
    response.writeHead(401).end('{}');
  } else if (word !== undefined && decodeURIComponent(word) in meanings) {
    response.end(JSON.stringify({ meaning: meanings[decodeURIComponent(word)] }));
  } else {
    response.writeHead(404).end('{}');
  }
});

server.listen(0, '127.0.0.1', () => console.log(`listening http://127.0.0.1:${server.address().port}/v1`));
