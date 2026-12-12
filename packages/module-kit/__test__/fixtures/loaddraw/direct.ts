// (a) A draw as the module's top level runs, not caught.
import { report } from './shared';

report.drawn = crypto.randomUUID();
export { adapter } from './shared';
