// The MCP adapter: one connection's server, its tools as types (tools.ts).
// Every method resolves the connection's server from its credential first, so
// a refreshed token or an edited URL is read by the next call.

import type {
  GetFieldValueInput,
  GetRelatedInput,
  RelatedResult,
  ResolveEntityInput,
  ResolveEntityResult,
  SchemaEntryPoint,
  SchemaTypeDescriptor,
  WriteInput,
  WriteResult,
} from 'engine-contracts';
import { META_RECORD_TYPE, makeUnstablePosition, positionData } from 'engine-contracts';
import { BaseAdapter } from 'module-kit/adapter/base';
import { WriteNotAppliedError } from 'module-kit/write_outcome';

import { McpNotSent, type McpConnection } from './client';
import { MCP_ADAPTER_TYPE } from './manifest';
import { argumentsOf, createdRecordId, descriptorOf, entryPointOf, isReadOnly, missingArguments, resultFieldsOf, ToolFailed } from './tools';

/** Where the adapter gets its connection: the module's from the context's
 *  credential, a test's a fake. */
export type ConnectionSource = () => Promise<McpConnection>;

export class McpAdapter extends BaseAdapter {
  readonly adapterType = MCP_ADAPTER_TYPE;
  readonly supportedTriggers = [] as const;

  constructor(private readonly connection: ConnectionSource) {
    super();
  }

  /** The server's tools, listed afresh: a changed tool list takes effect at
   *  the next describe. */
  async listEntryPoints(): Promise<SchemaEntryPoint[]> {
    const tools = await (await this.connection()).listTools();
    return tools.map(entryPointOf);
  }

  async describe(typeRef: string): Promise<SchemaTypeDescriptor | null> {
    const tools = await (await this.connection()).knownTools();
    const tool = tools.find((t) => t.name === typeRef);
    return tool === undefined ? null : descriptorOf(tool);
  }

  /** A tool call always creates: nothing it answers is a record found again. */
  async resolveEntity(_input: ResolveEntityInput): Promise<ResolveEntityResult> {
    return { candidates: [] };
  }

  /** A record carries its fields inline, named as the tool names them. */
  async getFieldValue(input: GetFieldValueInput): Promise<unknown> {
    const data = positionData(input.position) as Record<string, unknown> | null | undefined;
    // An own property only: a tool may have an argument called `constructor`.
    return data !== null && data !== undefined && Object.hasOwn(data, input.fieldId) ? (data[input.fieldId] ?? null) : null;
  }

  /** A read-only tool, read from the connection's root: one call with the
   *  WHERE's pinned arguments, answered as one record. */
  async getRelated(input: GetRelatedInput): Promise<RelatedResult[]> {
    if (input.position.recordType !== META_RECORD_TYPE || input.direction !== 'outgoing') return [];
    const connection = await this.connection();
    const args = argumentsOf(input.where);
    const { tool, result } = await connection.call(input.fieldId, args, (tool) => {
      if (!isReadOnly(tool)) {
        throw new Error(`${tool.name} changes things, so it is written (write <connection>-[:${tool.name}]-> { … }), not read.`);
      }
      const missing = missingArguments(tool, args);
      if (missing.length > 0) {
        throw new Error(
          `${tool.name} needs ${missing.map((m) => `"${m}"`).join(', ')}: pin ${missing.length === 1 ? 'it' : 'each'} in the read's WHERE with ==, e.g. -[r:${tool.name} WHERE r.${missing[0]} == …]->`,
        );
      }
    });
    return [{ position: makeUnstablePosition({ adapterType: MCP_ADAPTER_TYPE, recordType: tool.name, data: { ...resultFieldsOf(tool, result), ...args } }) }];
  }

  /** A tool that changes things, written: one call with the written fields as
   *  its arguments; its result is what the write's handle reads. A failure
   *  before the call left did nothing, and says so. */
  async createRecord(input: WriteInput): Promise<WriteResult> {
    // A credential or a setting that cannot be used: nothing was sent.
    const connection = await this.connection().catch((error: unknown) => {
      throw new WriteNotAppliedError(error instanceof Error ? error.message : String(error));
    });
    const args = Object.fromEntries(Object.entries(input.fields ?? {}).filter(([, value]) => value !== undefined && value !== null));
    const { made } = await connection
      .call(
        input.recordType,
        args,
        (tool) => {
          if (isReadOnly(tool)) throw new Error(`${tool.name} is read only now, so it is read, not written: its tools changed since the program was checked; run listen-fire check again.`);
        },
        // The server has answered and may have acted: whatever fails from here is worded as a write that may have been applied.
        (tool, result): WriteResult | ToolFailed => {
          try {
            const data = resultFieldsOf(tool, result);
            return { adapterType: MCP_ADAPTER_TYPE, externalId: createdRecordId(tool.name, data), recordType: tool.name, data };
          } catch (error) {
            // The server's own refusal stays its own plain error.
            if (error instanceof ToolFailed) return error;
            throw new Error(`${tool.name}: the server answered, and the answer could not be made into the written record (${error instanceof Error ? error.message : String(error)})`, { cause: error });
          }
        },
      )
      .catch((error: unknown) => {
        if (error instanceof McpNotSent) throw new WriteNotAppliedError(error.message, { cause: error });
        throw error;
      });
    if (made instanceof ToolFailed) throw made;
    return made;
  }
}
