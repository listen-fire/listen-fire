// An MCP server's tools as the types of a graph. A tool that changes things is
// a type a movement WRITES: its arguments are the fields written, and the
// call's result is read off the write's handle. A read-only tool is a type a
// movement READS from the connection's root: its arguments are the equality
// pins of the hop's WHERE, and the call answers one record carrying the
// arguments (so the engine's own WHERE keeps it) and the result.

import type { Expression } from 'engine-contracts/expression/expression';
import type { SchemaEntryPoint, SchemaFieldDescriptor, SchemaTypeDescriptor } from 'engine-contracts';

import { sha256, toHex, utf8 } from 'module-kit/hashing';

import { propertiesOf } from './schema';

/** The part of an MCP tool this module reads (the SDK's `Tool`). */
export interface McpTool {
  name: string;
  description?: string;
  inputSchema: unknown;
  outputSchema?: unknown;
  annotations?: { readOnlyHint?: boolean; destructiveHint?: boolean };
}

/** The part of an MCP tool call's answer this module reads. */
export interface McpCallResult {
  content?: unknown[];
  structuredContent?: unknown;
  isError?: boolean;
}

/** The result fields every tool's type carries. */
export const TEXT_FIELD = 'text';
export const CONTENT_FIELD = 'content';
/** Present when the tool declares an `outputSchema`: its whole answer. */
export const STRUCTURED_FIELD = 'structured';

/** Read-only by its own annotations, and not destructive. Anything else is
 *  marked a write, so the run's story shows it changing something. */
export function isReadOnly(tool: McpTool): boolean {
  return tool.annotations?.readOnlyHint === true && tool.annotations.destructiveHint !== true;
}

export function entryPointOf(tool: McpTool): SchemaEntryPoint {
  const readOnly = isReadOnly(tool);
  return {
    typeId: tool.name,
    displayName: tool.name,
    writable: !readOnly,
    readable: readOnly,
    ...(tool.description ? { description: tool.description } : {}),
  };
}

/**
 * A tool's type. Its arguments come first and keep their names; a result
 * field an argument already names is left out (its value is still in
 * `content`, and in `structured` when the tool declares an output schema).
 */
export function descriptorOf(tool: McpTool): SchemaTypeDescriptor {
  const writes = !isReadOnly(tool);
  const fields: SchemaFieldDescriptor[] = propertiesOf(tool.inputSchema).map((p) => ({
    fieldId: p.name,
    displayName: p.name,
    ...p.shape,
    writable: writes,
    required: writes && p.required,
    // A read's required argument comes from the hop's WHERE: `listen-fire check`
    // refuses a read that does not pin it there.
    ...(!writes && p.required ? { pinned: true } : {}),
    ...(p.description !== undefined ? { description: p.description } : {}),
  }));
  const taken = new Set(fields.map((f) => f.fieldId));
  const result = (field: Omit<SchemaFieldDescriptor, 'displayName' | 'writable' | 'required'>): void => {
    if (taken.has(field.fieldId)) return;
    taken.add(field.fieldId);
    fields.push({ ...field, displayName: field.fieldId, writable: false, required: false });
  };
  result({ fieldId: TEXT_FIELD, kind: 'string', description: 'The text parts of the answer, joined by new lines.' });
  result({ fieldId: CONTENT_FIELD, kind: 'json', description: 'Every part of the answer, as the server sent it.' });
  if (tool.outputSchema !== undefined) {
    result({ fieldId: STRUCTURED_FIELD, kind: 'json', description: 'The structured answer, whole.' });
    for (const p of propertiesOf(tool.outputSchema)) {
      result({ fieldId: p.name, ...p.shape, ...(p.description !== undefined ? { description: p.description } : {}) });
    }
  }
  return {
    typeId: tool.name,
    displayName: tool.name,
    ...(tool.description ? { description: tool.description } : {}),
    fields,
    references: [],
  };
}

/** The text of an answer's text parts. */
function textOf(content: unknown[]): string {
  return content
    .filter((part): part is { type: 'text'; text: string } => typeof part === 'object' && part !== null && (part as { type?: unknown }).type === 'text' && typeof (part as { text?: unknown }).text === 'string')
    .map((part) => part.text)
    .join('\n');
}

/** A refused call (`isError`), as the server worded it. */
export class ToolFailed extends Error {}

/** A call's answer as the result fields of the tool's type; a refused call
 *  throws with the server's own text. */
export function resultFieldsOf(tool: McpTool, answer: McpCallResult): Record<string, unknown> {
  const content = Array.isArray(answer.content) ? answer.content : [];
  if (answer.isError === true) {
    const text = textOf(content);
    throw new ToolFailed(`${tool.name}: ${text === '' ? 'the server refused the call and said nothing more' : text}`);
  }
  const fields: Record<string, unknown> = { [TEXT_FIELD]: textOf(content), [CONTENT_FIELD]: content };
  const structured = answer.structuredContent;
  if (tool.outputSchema !== undefined && structured !== undefined) {
    fields[STRUCTURED_FIELD] = structured;
    if (typeof structured === 'object' && structured !== null && !Array.isArray(structured)) {
      for (const [name, value] of Object.entries(structured)) {
        if (!(name in fields)) fields[name] = value;
      }
    }
  }
  return fields;
}

/** `value` as JSON text with every object's keys in order, so two answers that say the same thing spell the same.
 *  Walked with a stack of its own, not by recursion: an answer can nest deeper than the call stack allows. */
function canonicalJson(value: unknown): string {
  type Frame = { items: unknown[]; index: number } | { object: Record<string, unknown>; keys: string[]; index: number; wrote: boolean };
  const text: string[] = [];
  const stack: Frame[] = [];
  const isContainer = (item: unknown): item is object => typeof item === 'object' && item !== null;
  const open = (item: object): void => {
    if (Array.isArray(item)) {
      text.push('[');
      stack.push({ items: item, index: 0 });
    } else {
      text.push('{');
      const object = item as Record<string, unknown>;
      stack.push({ object, keys: Object.keys(object).sort(), index: 0, wrote: false });
    }
  };
  if (!isContainer(value)) return JSON.stringify(value);
  open(value);
  while (stack.length > 0) {
    const frame = stack[stack.length - 1]!;
    if ('items' in frame) {
      if (frame.index >= frame.items.length) {
        text.push(']');
        stack.pop();
        continue;
      }
      if (frame.index > 0) text.push(',');
      const item = frame.items[frame.index++];
      if (isContainer(item)) open(item);
      else text.push(JSON.stringify(item) ?? 'null');
      continue;
    }
    let nested: object | undefined;
    let closed = true;
    while (frame.index < frame.keys.length) {
      const key = frame.keys[frame.index++]!;
      const member = frame.object[key];
      const leaf = isContainer(member) ? undefined : JSON.stringify(member);
      if (!isContainer(member) && leaf === undefined) continue;
      if (frame.wrote) text.push(',');
      frame.wrote = true;
      text.push(`${JSON.stringify(key)}:`);
      closed = false;
      if (isContainer(member)) nested = member;
      else text.push(leaf!);
      break;
    }
    if (nested !== undefined) open(nested);
    else if (closed) {
      text.push('}');
      stack.pop();
    }
  }
  return text.join('');
}

/** The id of the record a tool call created. An MCP server names no created thing, so the id is the tool and a digest of
 *  what the server answered: no clock and no random number, so a call made again reads as the record it made before. */
export function createdRecordId(toolName: string, answer: Record<string, unknown>): string {
  return `${toolName}:${toHex(sha256(utf8(canonicalJson(answer)))).slice(0, 16)}`;
}

/** The value a WHERE operand pins, when it is a literal (or a value the engine
 *  closed over and wrote as one). */
function literalOf(e: Expression): { value: unknown } | undefined {
  return e.type === 'static' ? { value: e.value } : undefined;
}

/** The field a WHERE operand reads off the hop's own record (`r.query`, which
 *  the engine pushes as an `edge_property`). */
function fieldOf(e: Expression): string | undefined {
  return e.type === 'edge_property' || e.type === 'property' ? e.propertyTypeId : undefined;
}

/**
 * A read's arguments: each `field == literal` conjunct of the hop's WHERE (the
 * engine pushes a WHERE whose leaves it can close over, with the values in
 * scope written in). An OR, a NOT or another comparison pins nothing.
 */
export function argumentsOf(where: Expression | undefined): Record<string, unknown> {
  const args: Record<string, unknown> = {};
  const visit = (e: Expression): void => {
    if (e.type === 'logical' && e.op === 'and') {
      e.operands.forEach(visit);
      return;
    }
    if (e.type !== 'compare' || e.op !== 'eq') return;
    for (const [field, value] of [[e.left, e.right], [e.right, e.left]] as const) {
      const name = fieldOf(field);
      const literal = literalOf(value);
      if (name !== undefined && literal !== undefined) {
        args[name] = literal.value;
        return;
      }
    }
  };
  if (where !== undefined) visit(where);
  return args;
}

/** The required arguments a read left unpinned, refused by name. `listen-fire check`
 *  already refuses a read that does not pin one (they are `pinned`); this
 *  catches what it cannot see, such as a value in scope that is empty at
 *  run time, which the engine does not write into the WHERE it sends. */
export function missingArguments(tool: McpTool, args: Record<string, unknown>): string[] {
  return propertiesOf(tool.inputSchema)
    .filter((p) => p.required && !Object.hasOwn(args, p.name))
    .map((p) => p.name);
}

/** How a call's arguments differ from the tool as the server lists it now, by
 *  names and required ones only (never values or types), or nothing when they
 *  agree. A tool without declared properties takes none: that is how `check`
 *  typed it. */
export function changesSince(tool: McpTool, args: Record<string, unknown>): string | undefined {
  const names = new Set(propertiesOf(tool.inputSchema).map((p) => p.name));
  const unknown = Object.keys(args).filter((name) => !names.has(name));
  const missing = missingArguments(tool, args);
  const quoted = (list: string[]): string => list.map((n) => `"${n}"`).join(', ');
  const parts = [
    ...(unknown.length > 0 ? [`it has no argument ${quoted(unknown)}`] : []),
    ...(missing.length > 0 ? [`it now requires ${quoted(missing)}`] : []),
  ];
  return parts.length === 0 ? undefined : parts.join(' and ');
}

/** The longest tool name MCP recommends. */
export const MAX_TOOL_NAME_CHARS = 128;

/** A name as printed: quoted, control characters escaped, and cut when long, so a name can never move a terminal or fill a screen. JSON escapes only the C0 ones, so DEL and the C1 ones (U+0080 to U+009F, which some terminals obey) are escaped here. */
function shown(name: string): string {
  // eslint-disable-next-line no-control-regex
  return JSON.stringify(name.length > 40 ? `${name.slice(0, 40)}…` : name).replace(/[\u007f-\u009f]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, '0')}`);
}

function whyUnusable(name: string): string | undefined {
  if (name === '') return 'empty';
  if (name.length > MAX_TOOL_NAME_CHARS) return `longer than ${MAX_TOOL_NAME_CHARS} characters`;
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f\u007f-\u009f]/.test(name)) return 'has a control character';
  return undefined;
}

/**
 * The tools a program can use: those whose names can be used, in the order the
 * server listed them, with a sentence about those left out (a type id and a
 * display name come from the name). Two usable tools of one name fail by name:
 * every lookup is by name, so one of them could never be told from the other.
 */
export function usableTools(tools: McpTool[]): { tools: McpTool[]; leftOut: string | undefined } {
  const usable: McpTool[] = [];
  const leftOut: string[] = [];
  const names = new Set<string>();
  for (const tool of tools) {
    const why = whyUnusable(tool.name);
    if (why !== undefined) {
      leftOut.push(`${shown(tool.name)} (${why})`);
      continue;
    }
    if (names.has(tool.name)) throw new Error(`the server lists two tools named ${shown(tool.name)}: a program could call the wrong one`);
    names.add(tool.name);
    usable.push(tool);
  }
  const some = leftOut.slice(0, 5).join(', ');
  return { tools: usable, leftOut: leftOut.length === 0 ? undefined : `left out ${leftOut.length} tools whose names cannot be used: ${some}${leftOut.length > 5 ? ', …' : ''}` };
}
