// What a credential's address lends a call on a Node host: its origin, over
// https on port 443 unless the embedding program sets lendAnyAddress, and why
// not, by name, never repeating more of the address than its origin.

import { lentAddress, originOf, originText } from '../lent_address';

const lent = (address: string, lendAnyAddress = false) => {
  const answer = lentAddress({ module: 'mcp', field: 'url', address, lendAnyAddress });
  return answer.kind === 'lent' ? originText(answer.origin) : answer.why;
};

test('an https address on port 443 is lent its origin, with the option off', () => {
  expect(lent('https://mcp.acme.com/v1?key=1')).toBe('https://mcp.acme.com');
  expect(lent('HTTPS://MCP.Acme.com:443/')).toBe('https://mcp.acme.com');
});

test('any other scheme or port is refused by name with the option off, and lent with it on', () => {
  expect(lent('http://127.0.0.1:9001/mcp')).toBe(
    'module "mcp": the address in "url" is http://127.0.0.1:9001; this host lends a credential\'s address over https on port 443 only (the embedding program allows others with lendAnyAddress)',
  );
  expect(lent('https://mcp.acme.com:8443/x')).toBe(
    'module "mcp": the address in "url" is https://mcp.acme.com:8443; this host lends a credential\'s address over https on port 443 only (the embedding program allows others with lendAnyAddress)',
  );
  expect(lent('http://mcp.acme.com/')).toMatch(/is http:\/\/mcp\.acme\.com; this host lends/);
  expect(lent('http://127.0.0.1:9001/mcp', true)).toBe('http://127.0.0.1:9001');
  expect(lent('https://mcp.acme.com:8443/x', true)).toBe('https://mcp.acme.com:8443');
});

test('an address with a user name or password is refused, with the option on too, and never repeated', () => {
  for (const lendAnyAddress of [false, true]) {
    const why = lent('https://ann:hunter2@mcp.acme.com/', lendAnyAddress);
    expect(why).toBe('module "mcp": the address in "url" may not hold a user name or password: put them in the credential\'s own fields');
    expect(why).not.toMatch(/hunter2|ann/);
  }
});

test('an address that lends nothing says why, without the address', () => {
  expect(lent('mcp.acme.com/v1?token=secret')).toBe('module "mcp": the address in "url" must be an http or https URL with a host');
  expect(lent('ftp://mcp.acme.com/')).toBe('module "mcp": the address in "url" must be an http or https URL with a host');
  for (const port of ['99999', '0', 'abc']) {
    expect(lent(`https://mcp.acme.com:${port}/?token=secret`, true)).toBe('module "mcp": the address in "url" must write its port as a number from 1 to 65535');
  }
});

// listen-fire's rows (module-component's `an_address_is_read_as_a_request_is`): both hosts read an address alike.
test.each<[string, string | undefined]>([
  ['http://127.0.0.1:9001/mcp', 'http://127.0.0.1:9001'],
  ['http://10.0.0.5:99999/', undefined],
  ['http://10.0.0.5:0/', undefined],
  ['http://10.0.0.5:abc/', undefined],
  ['http://[::1]:65536/', undefined],
  ['http://10.0.0.5:/', 'http://10.0.0.5'],
  ['http://10.0.0.5:65535/', 'http://10.0.0.5:65535'],
  ['http://10.0.0.5:0080/', 'http://10.0.0.5'],
  ['http://me:hunter2@127.0.0.1:9001/', 'http://127.0.0.1:9001'],
  ['HTTP://LocalHost:9', 'http://localhost:9'],
  ['http://127.0.0.1:80/', 'http://127.0.0.1'],
  ['https://mcp.example:443/', 'https://mcp.example'],
  ['http://mcp.example:443/', 'http://mcp.example:443'],
  ['https://mcp.example./', 'https://mcp.example.'],
  ['http://[::1]:9/', 'http://[::1]:9'],
  ['http://[0:0:0:0:0:0:0:1]:9/', 'http://[0:0:0:0:0:0:0:1]:9'],
  ['http://[::1]/', 'http://[::1]'],
  ['http://127.0.0.1\\x/', undefined],
  ['http://%31%32%37.0.0.1:9/', undefined],
  ['http://bücher.example/', undefined],
  ['file:///etc/passwd', undefined],
  ['http:///x', undefined],
  ['http://', undefined],
  ['127.0.0.1:9', undefined],
  ['http://a b/', undefined],
])('%s is read as the origin %s', (typed, shown) => {
  const origin = originOf(typed);
  expect(origin === undefined ? undefined : originText(origin)).toBe(shown);
});
