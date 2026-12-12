// (b) A draw inside a promise callback scheduled as the module loads, caught by the module.
import { drawAndKeep } from './shared';

Promise.resolve().then(drawAndKeep);
export { adapter } from './shared';
