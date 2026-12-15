// The models role, asked by a component that fills the judge role and declares
// the capability `models` (`lf.capabilities: ["models"]`). Each call is handed
// to the host through `lf:module/host-models`; the host makes it on its own
// thread, through whatever fills its models role, and answers the models
// door's answer. The module never sees the models module's key, settings or
// address. A component that does not declare `models` is built without the
// import, so importing this file fails its build.

import { call } from 'lf:module/host-models@0.1.0';

import type { ModuleModels } from '../define';
import { modelsAsking } from '../host_models';

// The host charges what each asked call cost to the run whose judgment asked it, so the module reports
// none of it: a cost line the module put on its own answer would be counted a second time.
const chargedByTheHost = { charge: () => {} };

/** The host's models role. What each call cost is charged by the host; the module reports none of it. */
export const componentModels: ModuleModels = modelsAsking(async (request) => {
  let answer: string;
  try {
    answer = await call(JSON.stringify(request));
  } catch (refused) {
    // The import throws the host's text as an Error's message; anything else is made one.
    throw refused instanceof Error ? refused : new Error(String(refused));
  }
  return JSON.parse(answer);
})(chargedByTheHost);
