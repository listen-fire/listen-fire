// The in-process transport: a module loaded into the host's own process (the
// platform's built-ins). The host builds the context; the module's methods
// are called directly, with no wire between. What the process transport
// guarantees by construction — every answer is the protocol's shape — is held
// here by validating each answer against the same schema, when the host asks
// (`validateResults`): always in tests and development, where recorded parity
// gates each module, and off in hosted production for the built-ins
// (`inProcessValidationDefault`), where it would only cost time.

import { emptyBrowserSlot, type BrowserSlot } from 'module-runtime/browser';

import type {
  CredentialFields,
  ModuleContext,
  ModuleCredential,
  ModuleSpend,
  ModuleFiles,
  LentFiles,
  ModuleIdentities,
  ModuleKv,
  ModuleLog,
  ModuleModels,
  ModuleOcr,
  ModulePluginAnswers,
  ModuleRecords,
} from './define';

import { keepingNoAnswers } from './host_plugins';
import { fetchWithoutStreamedBodies } from './request_body';
import type { FileLimits } from './file_limits';
import type { ModuleFileStore } from './file_store';
import type { ModelsFor } from './host_models';
import type { ModuleStateCalls } from './module_state';
import { refusingRecords } from './host_records';

/** What a host hands a module it loads in process. */
export interface ModuleHost<Files extends LentFiles = ModuleFiles> {
  tenant: string;
  credential: ModuleCredential;
  /** Where the module's spend is charged. Default: nowhere (a host that meters nothing). */
  spend?: ModuleSpend;
  /** Default: the global fetch. */
  fetch?: typeof fetch;
  log: ModuleLog;
  files: Files;
  kv: ModuleKv;
  /** Default: refused by name (a host with no models to lend). A `ModelsFor` is given each step's call its own models, carrying the figure the call was made with (`stepCallBudget`) less what the call's own asks cost, so an ask past the run's cap is refused as a served module's is. */
  models?: ModuleModels | ModelsFor;
  /** Default: none kept (`refusingIdentities`). */
  identities?: ModuleIdentities;
  /** Default: the empty slot, refused by name (a host with no browser). */
  browser?: BrowserSlot;
  /** Default: the empty slot, refused by name (a host with no OCR). */
  ocr?: ModuleOcr;
  /** Default: refused by name (a host that serves no records door). */
  records?: ModuleRecords;
  /** The answers the host keeps of the module's pure plugins. Default: none kept. */
  pluginAnswers?: ModulePluginAnswers;
  baseUrlOverride?: string;
  constructionArgs?: Readonly<Record<string, string>>;
  credentialRef?: string;
  /** Where the install's inbound requests reach the module, when the host serves its door. */
  inboundUrl?: string;
  /** The store a module that keeps state is lent from, the embedder's wrapped
   *  by limitedModuleState: the raw store would let a definition written in
   *  TypeScript pass any limit, or keep a key a component is refused. A
   *  module never sees it: `create` is given it beside the context, which
   *  does not carry it. Default: none kept. */
  moduleState?: ModuleStateCalls;
  /** Where the files a component moves are kept. A component that declares files is refused without it. A module never sees it: `create` is given it beside the context. */
  fileStore?: ModuleFileStore;
  /** What of the file limits this host changes from `DEFAULT_FILE_LIMITS`. */
  fileLimits?: Partial<FileLimits>;
  /** Check every answer against the protocol's result schema. */
  validateResults: boolean;
}

/**
 * Whether an in-process built-in's answers are validated by default: yes,
 * except in hosted production. `ADAPTER_VALIDATE=1` turns it on there (a
 * suspected bad answer), `ADAPTER_VALIDATE=0` off anywhere. A module served
 * as a process is always validated, by the client that calls it.
 */
export function inProcessValidationDefault(env: Readonly<Record<string, string | undefined>>): boolean {
  if (env.ADAPTER_VALIDATE === '1') return true;
  if (env.ADAPTER_VALIDATE === '0') return false;
  return env.NODE_ENV !== 'production';
}

/** A host whose models are the module's own, as a context is built from: `adapterInProcess` and `pluginsInProcess` turn a `ModelsFor` into one. */
export type ContextHost<Files extends LentFiles = ModuleFiles> = Omit<ModuleHost<Files>, 'models'> & { models?: ModuleModels };

export function moduleContext(host: ContextHost): ModuleContext {
  return lentContext(host);
}

/** `moduleContext` for a host that may lend a component's streams. */
export function lentContext<Files extends LentFiles>(host: ContextHost<Files>): ModuleContext<Files> {
  return {
    credential: host.credential,
    spend: host.spend ?? { charge: () => undefined },
    fetch: host.fetch ?? fetchWithoutStreamedBodies(fetch),
    log: host.log,
    files: host.files,
    kv: host.kv,
    models: host.models ?? refusingModels('this host lends no models to its modules'),
    identities: host.identities ?? refusingIdentities('this host keeps no linked identities'),
    browser: host.browser ?? emptyBrowserSlot('this host has no browser to lend its modules'),
    ocr: host.ocr ?? emptyOcrSlot('this host has no OCR to lend its modules'),
    records: host.records ?? refusingRecords('this host serves no records door to its modules'),
    host: host.pluginAnswers ?? keepingNoAnswers,
    config: {
      tenant: host.tenant,
      ...(host.baseUrlOverride !== undefined ? { baseUrlOverride: host.baseUrlOverride } : {}),
      constructionArgs: host.constructionArgs ?? {},
      ...(host.credentialRef !== undefined ? { credentialRef: host.credentialRef } : {}),
      ...(host.inboundUrl !== undefined ? { inboundUrl: host.inboundUrl } : {}),
    },
  };
}

/** An answer that is not the protocol's shape for its method. */
export class ModuleAnswerInvalid extends Error {
  constructor(module: string, method: string, detail: string) {
    super(`module ${module}: ${method} answered outside the protocol's shape: ${detail}`);
    this.name = 'ModuleAnswerInvalid';
  }
}

// ── Context parts a host does not have ──────────────────────────────────────
// A host without one says so when it is used, naming the module: never a
// silent stand-in that loses what the module stored.

/** The credential of a module that declares none, or of a host that holds
 *  none for it. */
export function noCredential(reason: string): ModuleCredential {
  const refuse = (): never => {
    throw new Error(reason);
  };
  return { name: '', fields: async () => refuse(), update: async (_fields: CredentialFields) => refuse() };
}

export function refusingFiles(reason: string): ModuleFiles {
  return {
    put: async () => {
      throw new Error(reason);
    },
    read: async () => {
      throw new Error(reason);
    },
    expose: async () => {
      throw new Error(reason);
    },
  };
}

export function refusingModels(reason: string): ModuleModels {
  return {
    chat: async () => {
      throw new Error(reason);
    },
    chatStructured: async () => {
      throw new Error(reason);
    },
  };
}

/** An OCR slot nothing fills: every read refuses, saying why. */
export function emptyOcrSlot(reason: string): ModuleOcr {
  const because = `the ocr slot is empty: ${reason}`;
  return {
    emptyBecause: because,
    read: async () => {
      throw new Error(because);
    },
  };
}

export function refusingKv(reason: string): ModuleKv {
  return {
    get: async () => {
      throw new Error(reason);
    },
    set: async () => {
      throw new Error(reason);
    },
    delete: async () => {
      throw new Error(reason);
    },
    list: async () => {
      throw new Error(reason);
    },
    compareAndSet: async () => {
      throw new Error(reason);
    },
  };
}

export function refusingIdentities(reason: string): ModuleIdentities {
  return {
    list: async () => {
      throw new Error(reason);
    },
    find: async () => {
      throw new Error(reason);
    },
  };
}
