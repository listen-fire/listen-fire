import { createServer } from 'node:http';

const cities = [
  { name: 'Lisbon', temperature: 19 },
  { name: 'Oslo', temperature: 4 },
  { name: 'Lagos', temperature: 31 },
];

const server = createServer((request, response) => {
  const url = new URL(request.url, 'http://localhost');
  response.setHeader('Content-Type', 'application/json');
  if (request.headers.authorization !== 'Bearer test-token') {
    response.writeHead(401).end('{}');
  } else if (url.pathname === '/v1/cities') {
    const start = Number(url.searchParams.get('page') || 0);
    const next = start + 2 < cities.length ? String(start + 2) : '';
    response.end(JSON.stringify({ cities: cities.slice(start, start + 2), next }));
  } else {
    response.writeHead(404).end('{}');
  }
});

server.listen(0, '127.0.0.1', () => console.log(`listening http://127.0.0.1:${server.address().port}/v1`));
