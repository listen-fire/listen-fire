// Imported for its effect, first, by a component's own file: a module's
// dependencies may use the globals as they load (one builds a `TextEncoder`),
// and every import loads before the importing file's own statements run.
//
// The imports' declarations come along with it, since this is the file a
// module's own type check meets first.
/// <reference path="./wasi.ts" preserve="true" />

import { installComponentGlobals } from './globals';

installComponentGlobals();
