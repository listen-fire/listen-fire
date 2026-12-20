// What a credential's address lends a call on a Node host: its origin, over
// https on port 443 unless the embedding program sets lendAnyAddress, and why
// not, by name, never repeating more of the address than its origin.

import { lentAddress, originText } from '../lent_address';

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
