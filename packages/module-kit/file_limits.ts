// What a host may limit about the files a component moves, and the refusals of a host that was not
// given what files need. Apart from `file_store.ts` so a module of the component build can name the
// limits without the store's Node imports.

export interface FileLimits {
  /** The most bytes one file may hold. */
  fileBytes: number;
  /** The most files one call may store and read, together. */
  filesPerCall: number;
  /** The most bytes of files one call may store and read, together. */
  bytesPerCall: number;
  /** The most streams, stores and reads together, one call may have open at once. */
  streamsPerCall: number;
  /** The bytes of files streams may hold at once, every call's together; one tenant holds at most half. */
  inFlightBytes: number;
  /** The longest name a store takes, in bytes. */
  nameBytes: number;
  /** The longest content type a store takes, in bytes. */
  contentTypeBytes: number;
}

/** The numbers `listen-fire` itself holds (`crates/module-component/src/files.rs`). */
export const DEFAULT_FILE_LIMITS: FileLimits = {
  fileBytes: 104_857_600,
  filesPerCall: 200,
  bytesPerCall: 1_073_741_824,
  streamsPerCall: 8,
  inFlightBytes: 268_435_456,
  nameBytes: 1_024,
  contentTypeBytes: 255,
};

/** The most bytes moved at once, either way. */
export const CHUNK_BYTES = 65_536;

const isLimitName = (name: string): name is keyof FileLimits => Object.hasOwn(DEFAULT_FILE_LIMITS, name);

/** What a host says when a module that moves files is given no store: written here once, for the kit and for a host built on it. */
export function noFileStoreRefusal(module: string): string {
  return `${module} declares files, and this host was given no file store (fileStore)`;
}

/**
 * The limits a host gave, each a whole number above zero and each one the kit knows, or the first
 * that is not, refused by name. Asked as the host is made, so a mistyped limit is not found at the
 * first connection of a module that moves files, or never.
 */
export function checkFileLimits(given: unknown): Partial<FileLimits> {
  if (typeof given !== 'object' || given === null || Array.isArray(given)) {
    throw new Error(`fileLimits must be an object of limits; this is ${given === null ? 'null' : Array.isArray(given) ? 'a list' : typeof given}`);
  }
  const known = Object.keys(DEFAULT_FILE_LIMITS);
  const checked: Partial<FileLimits> = {};
  for (const [name, value] of Object.entries(given)) {
    if (!isLimitName(name)) throw new Error(`fileLimits has no limit named "${name}"; the limits are ${known.join(', ')}`);
    if (value === undefined) continue;
    if (typeof value !== 'number' || !Number.isSafeInteger(value) || value < 1) throw new Error(`fileLimits.${name} must be a whole number above zero; this is ${String(value)}`);
    checked[name] = value;
  }
  return checked;
}

/** The defaults with `overrides` on top, checked as `checkFileLimits` says. */
export function fileLimitsOf(overrides: Partial<FileLimits> | undefined): FileLimits {
  return { ...DEFAULT_FILE_LIMITS, ...(overrides === undefined ? {} : checkFileLimits(overrides)) };
}
