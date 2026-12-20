// Drive moves a file's bytes through the host's file store, and keeps its
// grants as the host's kept state: its package declares both, and its
// definition is the kind a host lends file streams to.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { declaresFileStreams } from 'module-kit/define';
import { googleDriveModule } from '../drive_module';

describe('what Drive declares', () => {
  it('declares files beside kept state', () => {
    const pkg: unknown = JSON.parse(readFileSync(join(__dirname, '..', 'package.json'), 'utf8'));
    const capabilities = typeof pkg === 'object' && pkg !== null && 'lf' in pkg && typeof pkg.lf === 'object' && pkg.lf !== null && 'capabilities' in pkg.lf ? pkg.lf.capabilities : undefined;
    expect(capabilities).toEqual(['state', 'files']);
  });

  it('is defined as a module lent file streams', () => {
    expect(declaresFileStreams(googleDriveModule)).toBe(true);
  });
});
