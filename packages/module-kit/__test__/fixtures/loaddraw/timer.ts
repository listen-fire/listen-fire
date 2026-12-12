// (c) A draw inside a setTimeout callback scheduled as the module loads, not caught.
import { report } from './shared';

setTimeout(() => {
  report.drawn = crypto.randomUUID();
}, 0);
export { adapter } from './shared';
