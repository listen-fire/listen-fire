// Shared, low-dependency ORDER BY / LIMIT evaluation. Pure sorting/slicing over
// a yielded set; the only impurity (reading an item's order key) is INJECTED
// via `options.value`, so this stays free of engine, KG, adapter, and AI
// dependencies. What a walk hands to a module is decided by the Rust engine,
// not here.

import type { EdgeCapability, EdgeStep, Expression, NaturalOrder } from './types';

/** Total order for ORDER BY keys: numbers numerically, else lexicographically;
 *  empty (null/undefined) sorts last regardless of direction. */
export function compareOrderValues(a: unknown, b: unknown): number {
  const aEmpty = a === null || a === undefined;
  const bEmpty = b === null || b === undefined;
  if (aEmpty && bEmpty) return 0;
  if (aEmpty) return 1;
  if (bEmpty) return -1;
  if (typeof a === 'number' && typeof b === 'number') return a - b;
  return String(a) < String(b) ? -1 : String(a) > String(b) ? 1 : 0;
}

/** The hop cardinality shape the bracket grammar produces. */
export type HopCardinality = EdgeStep['cardinality'];

/** The ORDER BY key a hop carries, when it carries one — an expression over the
 *  element, evaluated once per element before the sort. */
export function hopOrderKey(cardinality: HopCardinality): Expression | undefined {
  return cardinality?.orderBy;
}

/**
 * The bare property of the LANDED RECORD an ordering key names, when it names
 * one. That is the only key shape an adapter can be asked to sort by: anything
 * else (a path through the element's own alias, a computed key) is a walk of
 * this engine's, not a column of the source's.
 *
 */
export function orderKeyProperty(key: Expression | undefined): string | undefined {
  return key !== undefined && key.type === 'property' ? key.propertyTypeId : undefined;
}

/**
 * Whether an ORDER BY asks for exactly the order the edge already delivers its
 * records in (`EdgeCapability.naturalOrder`) — same field, same direction. Such
 * an ORDER BY is satisfied at the source: nothing to sort afterwards, so a
 * LIMIT taken there keeps the right records. Anything else — another field, the
 * opposite direction, an edge that declares no natural order — is not.
 *
 * `order.field` must already be in the surface spelling the declaration uses;
 * the checker holds that spelling, an adapter resolves to it first.
 */
export function isNaturalOrder(
  capability: Pick<EdgeCapability, 'naturalOrder'> | undefined,
  order: NaturalOrder,
): boolean {
  const natural = capability?.naturalOrder;
  return natural !== undefined && natural.field === order.field && natural.direction === order.direction;
}

/** The ORDER BY property a hop cardinality names, when its key is a bare
 *  property of the landed record. */
export function hopOrderProperty(cardinality: HopCardinality): string | undefined {
  return orderKeyProperty(hopOrderKey(cardinality));
}

/**
 * Sort `items` by an ASYNCHRONOUS key read, stably. Empty keys sort last
 * regardless of direction (an element nobody can rank goes to the end either
 * way), and ties keep the order the items arrived in.
 */
export async function sortByOrderKey<T>(
  items: T[],
  direction: 'asc' | 'desc' | undefined,
  options: { value: (item: T) => Promise<unknown> },
): Promise<T[]> {
  // Every key read settles before any failure is thrown, and the failure is
  // the earliest by position, not the first to arrive: the Rust engine and
  // lf-platform's apps/api settle-all (fans.ts, which this package cannot import) fail the
  // same way, so a run fails identically whatever order the reads land in.
  const outcomes = await Promise.allSettled(
    items.map(async (item, index) => ({ item, index, key: await options.value(item) })),
  );
  const keyed: Array<{ item: T; index: number; key: unknown }> = [];
  for (const outcome of outcomes) {
    if (outcome.status === 'rejected') throw outcome.reason;
    keyed.push(outcome.value);
  }
  const sign = direction === 'desc' ? -1 : 1;
  keyed.sort((a, b) => {
    const byKey = compareOrderValues(a.key, b.key);
    if (byKey !== 0) {
      const aEmpty = a.key === null || a.key === undefined;
      const bEmpty = b.key === null || b.key === undefined;
      if (aEmpty || bEmpty) return byKey;
      return byKey * sign;
    }
    return a.index - b.index;
  });
  return keyed.map((k) => k.item);
}

/**
 * Apply one hop's ORDER BY / LIMIT to the records it yielded from ONE origin
 * position. `value` evaluates the hop's ordering KEY against an item — a
 * property of the landed record, a short path off it, anything the element
 * scope can answer — through whatever seam the item reads by.
 */
export async function applyHopOrderLimit<T>(
  items: T[],
  cardinality: HopCardinality,
  options: { value: (item: T) => Promise<unknown> },
): Promise<T[]> {
  if (!cardinality) return items;
  let result = items;
  if (cardinality.orderBy !== undefined) {
    result = await sortByOrderKey(result, cardinality.orderDirection, options);
  }
  if (cardinality.limit !== undefined) {
    result = result.slice(0, cardinality.limit);
  }
  return result;
}
