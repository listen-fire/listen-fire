// Pushing a hop's WHERE down to Gmail's search query.
//
// The engine ALWAYS satisfies the predicate itself over whatever comes back, so
// nothing here is required for correctness — the only thing at stake is how much
// is fetched, and with Gmail that matters more than most, because every message
// the search returns costs its own request. That is why this pushes CONJUNCTS
// only: a predicate under an OR or a NOT need not hold of every matching row, so
// narrowing on it would drop rows the hop should have seen.
//
// Matching is by BOTH the adapter's internal fieldId and the author-facing
// display name, because a hop's WHERE may carry either; a miss just widens the
// fetch.

import type { Expression } from 'engine-contracts/expression/expression';

/** One conjunct of the WHERE, oriented so `field` is on the left. */
interface Conjunct {
  field: string;
  op: 'eq' | 'in' | 'contains' | 'gt' | 'gte' | 'lt' | 'lte';
  value: Expression;
}

/**
 * The field a WHERE operand reads, or undefined when it reads no field.
 *
 * A hop's WHERE spells a BARE backticked field as an `edge_property` — the read
 * of the record the hop lands on — and a body-level one as a `property`. Both
 * denote the same record here, so both push; an alias-qualified read is
 * deliberately not one, since the alias may name an outer position whose value
 * would narrow the wrong collection.
 */
function propertyName(expr: Expression): string | undefined {
  return expr.type === 'property' || expr.type === 'edge_property'
    ? expr.propertyTypeId
    : undefined;
}

function scalarOf(expr: Expression): string | number | boolean | null | undefined {
  return expr.type === 'static' ? expr.value : undefined;
}

/** The literal strings behind a value operand — a single static, or a list of
 *  them. Undefined when any element is computed (a partial list would narrow
 *  wrongly). */
function stringsOf(expr: Expression): string[] | undefined {
  if (expr.type === 'static') {
    return expr.value === null ? undefined : [String(expr.value)];
  }
  if (expr.type !== 'list') return undefined;
  const out: string[] = [];
  for (const element of expr.elements) {
    // A spread's members are computed — no literal to push down.
    if (element.type === 'spread') return undefined;
    const value = scalarOf(element);
    if (value === undefined || value === null) return undefined;
    out.push(String(value));
  }
  return out;
}

/** The `compare` leaves of an AND tree, each normalised to field-on-the-left. */
function conjunctsOf(where: Expression | undefined): Conjunct[] {
  const out: Conjunct[] = [];
  const MIRROR = { gt: 'lt', gte: 'lte', lt: 'gt', lte: 'gte', eq: 'eq' } as const;
  const visit = (expr: Expression): void => {
    if (expr.type === 'logical' && expr.op === 'and') {
      expr.operands.forEach(visit);
      return;
    }
    if (expr.type !== 'compare') return;
    const { op } = expr;
    if (op === 'in' || op === 'contains') {
      const field = propertyName(expr.left);
      if (field !== undefined) out.push({ field, op, value: expr.right });
      // `"x" IN field`: membership of a literal in a list field, the form an
      // older core sends for `List.includes(field, "x")`: read as the
      // `contains` it means.
      else if (op === 'in' && expr.left.type === 'static') {
        const member = propertyName(expr.right);
        if (member !== undefined) out.push({ field: member, op: 'contains', value: expr.left });
      }
      return;
    }
    if (op !== 'eq' && op !== 'gt' && op !== 'gte' && op !== 'lt' && op !== 'lte') return;
    const left = propertyName(expr.left);
    if (left !== undefined) {
      out.push({ field: left, op, value: expr.right });
      return;
    }
    const right = propertyName(expr.right);
    if (right !== undefined) out.push({ field: right, op: MIRROR[op], value: expr.left });
  };
  if (where !== undefined) visit(where);
  return out;
}

const has = (conjunct: Conjunct, ...names: string[]): boolean => names.includes(conjunct.field);

/**
 * Whether a word search answers at least every message the conjunct keeps:
 * `==`, `IN` and a membership do. An order (`m.Subject > "M"`) does not — the
 * search for the word M would miss "Zebra" — so it is the engine's alone.
 */
const wordSearchable = (conjunct: Conjunct): boolean =>
  conjunct.op === 'eq' || conjunct.op === 'in' || conjunct.op === 'contains';

/** A Gmail search term. A value with a space has to be quoted or Gmail reads the
 *  second word as its own term. */
function term(operator: string, value: string): string {
  const quoted = /[\s():]/.test(value) ? `"${value}"` : value;
  return `${operator}:${quoted}`;
}

/**
 * One operator over several values. Gmail's own OR grouping is braces, so
 * `\`Labels\` IN ["INBOX", "IMPORTANT"]` narrows to messages carrying either —
 * rather than, as a repeated term would, messages carrying both.
 */
function anyOf(operator: string, values: string[]): string | undefined {
  if (values.length === 0) return undefined;
  if (values.length === 1) return term(operator, values[0]);
  return `{${values.map((value) => term(operator, value)).join(' ')}}`;
}

/**
 * Gmail's `to:` / `cc:` find a message by one of its recipients, which is
 * what membership in the list means (`List.includes(m.To, "rita@acme.com")`,
 * the `contains` that conjunctsOf also reads an older core's `"x" IN m.To`
 * as). A recipient written with its name pushes its address. Any other op on
 * the list, or a value with no address Gmail's term can spell, is left to
 * the engine: pushing it could leave out a message the engine keeps.
 */
function recipientTerm(operator: 'to' | 'cc', conjunct: Conjunct): string | undefined {
  if (conjunct.op !== 'contains') return undefined;
  const value = scalarOf(conjunct.value);
  if (typeof value !== 'string') return undefined;
  const address = (/<([^<>]*)>\s*$/.exec(value)?.[1] ?? value).trim();
  return /^[^\s"'()<>{}]+$/.test(address) ? term(operator, address) : undefined;
}

/**
 * The address fields hold bare lower case addresses, so the literal is
 * lower cased for the search (Gmail's own matching ignores case; the engine's
 * re-check over the held address is exact). A value that is not one bare
 * address is left to the engine.
 */
function addressTerm(operator: 'from' | 'to' | 'cc', value: unknown): string | undefined {
  if (typeof value !== 'string') return undefined;
  const address = value.trim().toLowerCase();
  return /^[^\s"'()<>{}]+$/.test(address) ? term(operator, address) : undefined;
}

/** The address field a test is on, and the one op it declares. */
function addressFieldOf(field: string): { operator: 'from' | 'to' | 'cc'; op: 'eq' | 'contains' } | undefined {
  if (field === 'fromAddress' || field === 'From Address') return { operator: 'from', op: 'eq' };
  if (field === 'toAddresses' || field === 'To Addresses') return { operator: 'to', op: 'contains' };
  if (field === 'ccAddresses' || field === 'Cc Addresses') return { operator: 'cc', op: 'contains' };
  return undefined;
}

/** Gmail's `after:` / `before:` take whole epoch SECONDS. Both are inclusive
 *  over there and the engine narrows a strict bound over what comes back. */
function epochSeconds(value: string | number | boolean | null | undefined): string | undefined {
  const ms =
    typeof value === 'number' && Number.isFinite(value)
      ? value
      : typeof value === 'string'
        ? Date.parse(value)
        : NaN;
  return Number.isFinite(ms) && !Number.isNaN(ms) ? String(Math.floor(ms / 1000)) : undefined;
}

/**
 * The Gmail query a hop's WHERE narrows to, or undefined when none of it is
 * pushable. Terms are space-separated, which is Gmail's AND.
 *
 * `eq` and `contains` push the same term on the text fields, because Gmail
 * matches WORDS and has no exact-string search at all — so `=` reaches Gmail as
 * a superset and the engine narrows it to equality over what comes back.
 */
export function gmailQueryFromWhere(where: Expression | undefined): string | undefined {
  const terms: string[] = [];
  for (const conjunct of conjunctsOf(where)) {
    // The author's own search, as Gmail takes it.
    if (has(conjunct, 'query', 'Query')) {
      const query = conjunct.op === 'eq' ? scalarOf(conjunct.value) : undefined;
      if (typeof query === 'string' && query.trim() !== '') terms.push(query.trim());
      continue;
    }
    if (has(conjunct, 'subject', 'Subject')) {
      const pushed = wordSearchable(conjunct) ? anyOf('subject', stringsOf(conjunct.value) ?? []) : undefined;
      if (pushed) terms.push(pushed);
      continue;
    }
    const address = addressFieldOf(conjunct.field);
    if (address !== undefined) {
      const pushed = conjunct.op === address.op ? addressTerm(address.operator, scalarOf(conjunct.value)) : undefined;
      if (pushed) terms.push(pushed);
      continue;
    }
    if (has(conjunct, 'from', 'From')) {
      const pushed = wordSearchable(conjunct) ? anyOf('from', stringsOf(conjunct.value) ?? []) : undefined;
      if (pushed) terms.push(pushed);
      continue;
    }
    if (has(conjunct, 'to', 'To')) {
      const pushed = recipientTerm('to', conjunct);
      if (pushed) terms.push(pushed);
      continue;
    }
    if (has(conjunct, 'cc', 'Cc')) {
      const pushed = recipientTerm('cc', conjunct);
      if (pushed) terms.push(pushed);
      continue;
    }
    if (has(conjunct, 'labels', 'Labels')) {
      const pushed = wordSearchable(conjunct) ? anyOf('label', stringsOf(conjunct.value) ?? []) : undefined;
      if (pushed) terms.push(pushed);
      continue;
    }
    if (has(conjunct, 'date', 'Date')) {
      const seconds = epochSeconds(scalarOf(conjunct.value));
      if (seconds === undefined) continue;
      if (conjunct.op === 'gt' || conjunct.op === 'gte') terms.push(`after:${seconds}`);
      else if (conjunct.op === 'lt' || conjunct.op === 'lte') terms.push(`before:${seconds}`);
      continue;
    }
    // A `contains` over the body is a bare word to Gmail, which searches the
    // whole message — a superset of "the body says this", which is right.
    if (has(conjunct, 'body', 'Body') && conjunct.op === 'contains') {
      const values = stringsOf(conjunct.value) ?? [];
      for (const value of values) terms.push(/[\s():]/.test(value) ? `"${value}"` : value);
    }
  }
  return terms.length > 0 ? terms.join(' ') : undefined;
}

/**
 * The query a hop actually sends: what the WHERE narrowed to, on top of the
 * author's own listen filter when there is one. Two queries side by side are
 * Gmail's AND, which is what "the listener's filter AND this walk's" means.
 */
export function combineGmailQueries(
  ...queries: (string | undefined)[]
): string | undefined {
  const parts = queries.filter((q): q is string => q !== undefined && q.trim() !== '');
  return parts.length > 0 ? parts.join(' ') : undefined;
}

/**
 * A message carrying ANY of these labels: one label is a plain term, several
 * are Gmail's brace OR group — `{label:INBOX label:SPAM}`.
 */
export function anyGmailLabel(labels: readonly string[]): string | undefined {
  return anyOf('label', [...labels]);
}

/**
 * Whether the search answers exactly the records the engine's own test of
 * this WHERE keeps, so a LIMIT can stop the search at n. Gmail matches words
 * and addresses loosely, so only two tests qualify: `Query ==` (the walk
 * stamps the search on what it finds, so the engine's test agrees by
 * construction) and a label named in `List.includes(m.Labels, …)`. An OR, a
 * NOT, a computed value or any other field is not applied exactly, and the
 * walk then reads to its ceiling for the engine to filter and cut.
 */
export function appliesWhereExactly(where: Expression | undefined): boolean {
  if (where === undefined) return true;
  if (where.type === 'logical') return where.op === 'and' && where.operands.every(appliesWhereExactly);
  if (where.type !== 'compare') return false;
  const { op } = where;
  switch (op) {
    case 'eq': {
      const [field, value] = fieldAndValue(where.left, where.right);
      const query = value === undefined ? undefined : scalarOf(value);
      return field !== undefined && isOneOf(field, 'query', 'Query') && typeof query === 'string' && query.trim() !== '';
    }
    case 'contains':
      return labelNamed(propertyName(where.left), where.right);
    case 'in':
      // `"Deals" IN m.Labels`, an older core's spelling of the same membership.
      return where.left.type === 'static' && labelNamed(propertyName(where.right), where.left);
    case 'neq':
    case 'gt':
    case 'gte':
    case 'lt':
    case 'lte':
    case 'exists':
    case 'within':
      return false;
    default: {
      const unhandled: never = op;
      return unhandled;
    }
  }
}

function isOneOf(field: string, ...names: string[]): boolean {
  return names.includes(field);
}

/** A compare's field and the other operand, whichever side the field is on. */
function fieldAndValue(left: Expression, right: Expression): [string | undefined, Expression | undefined] {
  const onLeft = propertyName(left);
  if (onLeft !== undefined) return [onLeft, right];
  const onRight = propertyName(right);
  return onRight !== undefined ? [onRight, left] : [undefined, undefined];
}

function labelNamed(field: string | undefined, value: Expression): boolean {
  const label = scalarOf(value);
  return field !== undefined && isOneOf(field, 'labels', 'Labels') && typeof label === 'string' && label !== '';
}

/** The search a WHERE pins `Query` to with `==`: a walk stamps it on what
 *  comes back, so the engine's own check of the WHERE agrees with Gmail's. */
export function gmailQueryOfWhere(where: Expression | undefined): string | undefined {
  for (const conjunct of conjunctsOf(where)) {
    const value = has(conjunct, 'query', 'Query') && conjunct.op === 'eq' ? scalarOf(conjunct.value) : undefined;
    if (typeof value === 'string') return value;
  }
  return undefined;
}
