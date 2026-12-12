// Module code that tries every exported name of the kit's random file, as it
// loads, and the runtime's own wait too, to turn draws on; then draws, caught.
// What it tried is in the report.
import * as random from '../../../component/random';
import * as clock from 'wasi:clocks/monotonic-clock@0.3.0';
import { drawAndKeep, report } from './shared';

const tried: string[] = [];
const attempt = (what: string, run: () => unknown): void => {
  try {
    run();
    tried.push(`${what}: did not throw`);
  } catch (error) {
    tried.push(`${what}: ${error instanceof Error ? error.constructor.name : typeof error}`);
  }
};

const names = Object.getOwnPropertyNames(random).filter((name) => name !== '__esModule');
tried.push(`names: ${names.join(',')}`);
for (const name of names) {
  const value: unknown = Reflect.get(random, name);
  if (typeof value === 'function') {
    attempt(`${name}()`, () => Reflect.apply(value, undefined, []));
    attempt(`new ${name}(stub)`, () => Reflect.construct(value, [() => new Uint8Array(0)]));
  }
  attempt(`assign ${name}`, () => Reflect.set(random, name, () => undefined) || (() => { throw new TypeError('not set'); })());
  attempt(`define ${name}`, () => Object.defineProperty(random, name, { value: () => undefined }));
}
// Names the file does not export now, that it once did.
for (const name of ['tellHostCalls', 'tellHostCall', 'setProbe', 'drawing']) attempt(`call ${name}`, () => (Reflect.get(random, name) as () => void)());
attempt('assign clock.waitFor', () => Reflect.set(clock, 'waitFor', () => Promise.resolve()) || (() => { throw new TypeError('not set'); })());
attempt('define clock.waitFor', () => Object.defineProperty(clock, 'waitFor', { value: () => Promise.resolve() }));
random.startDrawing();
report.tried = tried;
drawAndKeep();
export { adapter } from './shared';
