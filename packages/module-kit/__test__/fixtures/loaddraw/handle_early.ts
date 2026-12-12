// Module code that calls the component's own `handle` as it loads (with a message
// that is not JSON, so it answers at once), then draws, caught.
import { adapter, drawAndKeep } from './shared';

void adapter.handle('t', 'not json');
drawAndKeep();
export { adapter } from './shared';
