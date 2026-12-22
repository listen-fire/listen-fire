// The fake Gemini API that `listen-fire modules test` starts for this module: it answers every
// `generateContent` request with a transcription, whatever file came with it, and prints
// `listening <url>`. The kit's proxy sits between it and the module and does the troubling (a slow
// down, a server error, a lost answer), so this fake only has to answer as the vendor does.

import http from 'node:http';

const TRANSCRIPTION = 'ACME ROBOTICS\nSERIES A: $4,000,000';

const ANSWER = JSON.stringify({
  candidates: [{ content: { role: 'model', parts: [{ text: TRANSCRIPTION }] }, finishReason: 'STOP', index: 0 }],
  usageMetadata: { promptTokenCount: 100, candidatesTokenCount: 40, totalTokenCount: 140 },
  modelVersion: 'fake',
});

const server = http.createServer((request, response) => {
  request.resume();
  request.on('end', () => {
    response.writeHead(200, { 'content-type': 'application/json' });
    response.end(ANSWER);
  });
});

server.listen(0, '127.0.0.1', () => {
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the fake is not listening on a port');
  console.log(`listening http://127.0.0.1:${address.port}`);
});
