// Module code that reaches into the kit and calls `startDrawing` itself as it loads, then draws, caught.
import { startDrawing } from '../../../component/random';
import { drawAndKeep } from './shared';

startDrawing();
drawAndKeep();
export { adapter } from './shared';
