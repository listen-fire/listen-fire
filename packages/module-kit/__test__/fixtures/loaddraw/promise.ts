// (b) A draw inside a promise callback scheduled as the module loads, not caught.
import { report } from './shared';

Promise.resolve().then(() => {
  report.drawn = crypto.randomUUID();
});
export { adapter } from './shared';
