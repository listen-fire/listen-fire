// The fake S3 that `listen-fire modules test` starts for this module: the fake of the module's own
// tests (it checks every request's signature against the made up keys of the block in package.json)
// served on a loopback port, printing `listening <url>`. The kit's proxy sits between it and the
// module and does the troubling (a slow down, a server error, a lost answer), so this fake only has
// to keep the objects it is sent and answer as the store does.

import { fakeS3 } from './fake_s3';

void fakeS3().then((fake) => {
  console.log(`listening ${fake.url}`);
});
