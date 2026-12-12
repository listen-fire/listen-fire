// What every end to end test shares to wait on a child by naming its step.

import { ok as okUntimed, type Running } from './interactive';

/** Every wait on a child fails by naming its step, so a prompt that never comes cannot hang the run. */
export function within<T>(step: string, waiting: Promise<T>, ms = 60_000): Promise<T> {
  let timer: NodeJS.Timeout | undefined;
  const late = new Promise<never>((_, failed) => {
    timer = setTimeout(() => failed(new Error(`timed out after ${ms / 1000}s: ${step}`)), ms);
  });
  return Promise.race([waiting, late]).finally(() => clearTimeout(timer));
}

export async function ok(step: string, running: Running): Promise<string> {
  try {
    return await within(step, okUntimed(running));
  } catch (e) {
    running.stop();
    throw e;
  }
}
