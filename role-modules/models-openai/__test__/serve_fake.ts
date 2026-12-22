// The fake Chat Completions API that `listen-fire modules test` starts for this module: the one the module's own tests use
// (fake_vendor.ts), here on a port of its own, printing `listening <url>`. The kit's proxy sits
// between it and the module and does the troubling (a slow down, a server error, a lost answer), so
// this fake only has to answer as the vendor does.

import { fakeOpenAi } from './fake_vendor';

void fakeOpenAi().then((vendor) => {
  console.log(`listening ${vendor.url}/v1`);
});
