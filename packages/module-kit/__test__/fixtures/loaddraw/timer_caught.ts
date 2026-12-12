// (c) A draw inside a setTimeout callback scheduled as the module loads, caught by the module.
import { drawAndKeep } from './shared';

setTimeout(drawAndKeep, 0);
export { adapter } from './shared';
