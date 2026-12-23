// Embedding the engine in another product's own process: the in-process host
// to fill with the embedder's own parts (its adapters, models, files, parks),
// the write locks it starts from, the instance schema it reads off each
// adapter it loaded, and an in-memory store for runs that `await` or
// `sleep`. docs/embedding.md walks through it.

export { inProcessHost, type InProcessHostOptions } from '../services/embed/in_process_host';
export { CredentialNotTenants, type CredentialOwnership } from '../services/translation_graph/engine/adapter_table';
export { runIdOfSegment } from '../services/translation_graph/segment_scope';
export { introspectAdapter } from '../services/embed/introspect';
export { memoryRunHostStore } from '../services/run_host/memory_store';
export { InMemoryWriteLocks, type WriteLocks } from '../services/write_locks/write_locks';
export { MovementEngineError, isCheckFailure, type MovementEngineErrorCode } from '../services/movement_engine/errors';
export { pricedModels, type ExtractCallModelClient } from '../services/embed/models';
export type { LlmCallResult } from '../services/translation_graph/engine/batched_extraction/llm_call';
export type { ExtractCallLlmInput, ExtractCallLlmResult } from '../services/translation_graph/engine/batched_extraction/llm_call';
export type { SegmentLimits } from 'engine-contracts';
