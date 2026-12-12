// Module code that imports the kit's random file before anything else of the kit
// (so before the globals install), then calls `startDrawing` and draws, caught.
import { startDrawing } from '../../../component/random';
import { drawAndKeep } from './shared';

startDrawing();
drawAndKeep();
export { adapter } from './shared';
