// Imported for its effect, first, by a component's own file: a module's
// dependencies may use the globals as they load (one builds a `TextEncoder`),
// and every import loads before the importing file's own statements run.

import { installComponentGlobals } from './globals';

installComponentGlobals();
