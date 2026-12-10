// The environment services the Rust engine asks its JavaScript host for
// (crates/movement-engine/src/env_services.rs, `EnvServices`): the zone
// database, locale number formatting and Unicode normalisation, answered by
// the very runtime the TypeScript engine runs on, so the two engines read
// zones and text alike by construction. URLs the engine parses itself, so a
// Node release whose parser moved cannot move the language's answers.
//
// The loader hands every instance `answerEnvRequest` as its `movement_env`
// import; crates/movement-engine/tests/env/generate.ts writes the native
// implementation's fixture through it too. Each answer is `{value}`.

/** The wall-clock reading of an instant in a zone. */
export interface ZonedFields {
  year: number;
  month: number;
  day: number;
  hour: number;
  minute: number;
  second: number;
  millisecond: number;
  offsetMinutes: number;
  weekday: number;
}

export type EnvRequest =
  | { op: 'tz_convert'; instantIso: string; zone: string }
  | { op: 'normalize'; text: string; form: NormalForm };

export type NormalForm = 'NFC' | 'NFD' | 'NFKC' | 'NFKD';

const FORMATTERS = new Map<string, Intl.DateTimeFormat | null>();

/** As packages/movement-lang/timezone's `formatterFor`, and null for a zone `Intl`
 *  refuses (cron's `isValidTimeZone`). */
function formatterFor(zone: string): Intl.DateTimeFormat | null {
  let formatter = FORMATTERS.get(zone);
  if (formatter === undefined) {
    try {
      formatter =
        zone.length === 0
          ? null
          : new Intl.DateTimeFormat('en-US', {
              timeZone: zone,
              hourCycle: 'h23',
              year: 'numeric',
              month: '2-digit',
              day: '2-digit',
              hour: '2-digit',
              minute: '2-digit',
              second: '2-digit',
            });
    } catch {
      formatter = null;
    }
    FORMATTERS.set(zone, formatter);
  }
  return formatter;
}

/** packages/movement-lang/timezone's `localFields`, with the instant's milliseconds
 *  and its offset beside. */
export function tzConvert(instantIso: string, zone: string): ZonedFields | null {
  const formatter = formatterFor(zone);
  if (formatter === null) return null;
  const instant = new Date(instantIso).getTime();
  const parts = formatter.formatToParts(new Date(instant));
  const get = (type: string): number => {
    const part = parts.find((p) => p.type === type);
    return part === undefined ? 0 : Number(part.value);
  };
  const [year, month, day, hour, minute, second] = ['year', 'month', 'day', 'hour', 'minute', 'second'].map(get);
  const millisecond = ((instant % 1000) + 1000) % 1000;
  const wall = Date.UTC(year, month - 1, day, hour, minute, second);
  return {
    year,
    month,
    day,
    hour,
    minute,
    second,
    millisecond,
    offsetMinutes: (wall + millisecond - instant) / 60_000,
    weekday: new Date(Date.UTC(year, month - 1, day)).getUTCDay(),
  };
}

/** One request's answer, `{value}`. Throws for a request it cannot read. */
export function answerEnvRequest(request: unknown): { value: unknown } {
  const r = readRequest(request);
  switch (r.op) {
    case 'tz_convert':
      return { value: tzConvert(r.instantIso, r.zone) };
    case 'normalize':
      return { value: r.text.normalize(r.form) };
    default: {
      const unread: never = r;
      throw new Error(`no environment service ${JSON.stringify(unread)}`);
    }
  }
}

function readRequest(request: unknown): EnvRequest {
  if (typeof request !== 'object' || request === null) throw new Error('an environment request is an object');
  const field = (name: string): unknown => Reflect.get(request, name);
  const text = (name: string): string => {
    const value = field(name);
    if (typeof value !== 'string') throw new Error(`an environment request's ${name} is a string`);
    return value;
  };
  const op = text('op');
  switch (op) {
    case 'tz_convert':
      return { op, instantIso: text('instantIso'), zone: text('zone') };
    case 'normalize': {
      const form = text('form');
      if (form !== 'NFC' && form !== 'NFD' && form !== 'NFKC' && form !== 'NFKD') {
        throw new Error(`no normalisation form ${form}`);
      }
      return { op, text: text('text'), form };
    }
    default:
      throw new Error(`no environment service ${op}`);
  }
}
