// The configuration checks a shell runs at boot, so a setting that is set to
// nonsense refuses to start rather than letting the first run find out: the
// extraction tiers, the call depth, how deep a returned value may nest, and each segment's limits.
// `refuseUnreadableReadsReturned` is not a boot check: it refuses a caller's option where it is handed in.

export { assertExtractionTiersConfigured } from '../services/movement_engine/ai_tiers';
export { assertMaxCallDepthConfigured } from '../services/movement_engine/call_depth';
export { assertMaxReturnedDepthConfigured, refuseUnreadableReadsReturned } from '../services/movement_engine/returned_depth';
export { assertSegmentLimitsConfigured } from '../services/movement_engine/segment_limits';
