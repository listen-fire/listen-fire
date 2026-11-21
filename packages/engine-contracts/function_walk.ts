// The walks each function of a program makes from a connection, as its check
// answers them (`walks`, crates/movement-checker/src/walk_list.rs): which
// lookups a host's modules will be asked, read as a listen's plan is read,
// never by scanning the source. A walk is the checker's own, so one written
// in `exists(…)`, in a call's argument, in a hop's WHERE or in a closure is
// listed, and text in a string never is.
//
// Each hop is written as a listen plan's (`PlanHop`): its edge, the record
// types it leaves and lands on, its alias, and its WHERE whole. The engine
// hands that WHERE to the module only when it is pure (`isPurePredicate`: it
// calls no function and walks no edge), and checks it on what comes back
// otherwise.

import { z } from 'zod';

import type { Span } from 'movement-lang';

import type { Expression } from './expression/expression';

import { listenFilterSchema } from './expression/expression';

export interface WalkHop {
  edge: string;
  /** `incoming` for a hop written `<-[:E]-`; absent for an outgoing one. */
  direction?: 'incoming';
  /** The record type the hop leaves: empty off the connection (one of its
   *  root collections), as a plan's; absent where the walk stands on several
   *  record types at once (on through a union's members). */
  from?: string;
  /** The record type, or the union, it lands on; absent where it lands on
   *  several. */
  to?: string;
  alias?: string;
  /** Its WHERE, whole. */
  filter?: Expression;
}

export interface FunctionWalk {
  /** The function it is written in, by its name in the program. */
  movement: string;
  /** The connection it starts from, by its name in the program. */
  connection: string;
  /** That connection's module. */
  adapter: string;
  /** Outermost first, up to its last edge. */
  hops: WalkHop[];
  /** A wait (`await x-[:E]->`): answered by what arrives on its last edge,
   *  its WHERE judged by the host, never sent. Absent for a read. */
  awaited?: true;
  /** The expression or statement head it is written in. */
  span: Span;
}

const locSchema = z.object({ line: z.number(), col: z.number() }).strict();

export const walkHopSchema: z.ZodType<WalkHop> = z
  .object({
    edge: z.string(),
    direction: z.literal('incoming').optional(),
    from: z.string().optional(),
    to: z.string().optional(),
    alias: z.string().optional(),
    filter: listenFilterSchema.optional(),
  })
  .strict();

export const functionWalkSchema: z.ZodType<FunctionWalk> = z
  .object({
    movement: z.string(),
    connection: z.string(),
    adapter: z.string(),
    hops: z.array(walkHopSchema).min(1),
    awaited: z.literal(true).optional(),
    span: z.object({ start: locSchema, end: locSchema }).strict(),
  })
  .strict();
