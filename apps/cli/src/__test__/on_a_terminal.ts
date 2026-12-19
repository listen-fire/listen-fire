// Running `listen-fire` on a terminal in a test: Python's standard pty module gives it one.

import { existsSync } from 'node:fs';
import { join } from 'node:path';

/** A small runner on Python's standard pty module: a terminal for `listen-fire`, the input
 *  given up front. `pty.spawn` itself never returns on macOS once its child has exited. */
export const ON_A_TERMINAL = `
import os, pty, sys
pid, fd = pty.fork()
if pid == 0:
    os.execvp(sys.argv[1], sys.argv[1:])
os.write(fd, sys.stdin.buffer.read())
while True:
    try:
        data = os.read(fd, 4096)
    except OSError:
        break
    if not data:
        break
    os.write(1, data)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
`;

function hasPython(): boolean {
  return (process.env.PATH ?? '').split(':').some((dir) => dir !== '' && existsSync(join(dir, 'python3')));
}

// In CI a missing python3 must fail the test: it is the only one that answers the question as a person would.
export const SKIP_WITHOUT_PYTHON = hasPython() || process.env.CI !== undefined ? false : 'python3 is not on the path, and its pty module is what gives listen-fire a terminal here';
