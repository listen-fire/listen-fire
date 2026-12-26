//! Every diagnostic code the checker raises, named as the TypeScript checker
//! names it (`DiagnosticCodes` in checker/check.ts, `TypedDiagnosticCodes`
//! in checker/typing.ts, `LanguageVersionDiagnosticCodes` in
//! language_version.ts). A code is an identity: compared, never parsed.

pub const IMPORT_UNKNOWN: &str = "MOV_IMPORT_UNKNOWN";
pub const IMPORT_DUPLICATE: &str = "MOV_IMPORT_DUPLICATE";
pub const IMPORT_FILE_UNSUPPORTED: &str = "MOV_IMPORT_FILE_UNSUPPORTED";
pub const EXPR_PARSE: &str = "MOV_EXPR_PARSE";
/// The current surface\'s findings, raised by the parser
/// (movement_parser::surface) and reported as they come.
pub const V5_SPELLING: &str = movement_parser::surface::SPELLING_CODE;
pub const V5_UNKNOWN_MEMBER: &str = movement_parser::surface::UNKNOWN_MEMBER_CODE;
pub const V5_NOT_YET: &str = movement_parser::surface::NOT_YET_CODE;
pub const V5_IMPORT_NEEDS_ALIAS: &str = movement_parser::surface::IMPORT_NEEDS_ALIAS_CODE;
/// a name bound that hides a core word or a namespace.
pub const V5_HIDES_BUILTIN: &str = movement_parser::stmt::NAMES_A_WORD_CODE;
pub const EXPR_CLOSURE_POSITION: &str = "MOV_EXPR_CLOSURE_POSITION";
pub const NAME_UNRESOLVED: &str = "MOV_NAME_UNRESOLVED";
pub const USE_BEFORE_BIND: &str = "MOV_USE_BEFORE_BIND";
pub const CONSTRUCT_NOT_ADAPTER: &str = "MOV_CONSTRUCT_NOT_ADAPTER";
pub const CONSTRUCT_BAD_ARG: &str = "MOV_CONSTRUCT_BAD_ARG";
pub const CONSTRUCT_UNKNOWN_OPTION: &str = "MOV_CONSTRUCT_UNKNOWN_OPTION";
pub const CONSTRUCT_MISSING_CRED: &str = "MOV_CONSTRUCT_MISSING_CRED";
pub const CRED_WRONG_ADAPTER: &str = "MOV_CRED_WRONG_ADAPTER";
/// An import or `connect` of an adapter name no installed module has, which
/// an installed module's `replaces` names: the module that took its place.
pub const ADAPTER_RETIRED: &str = "MOV_ADAPTER_RETIRED";
pub const CREDENTIAL_NOT_A_VALUE: &str = "MOV_CREDENTIAL_NOT_A_VALUE";
pub const DUPLICATE_DECL: &str = "MOV_DUPLICATE_DECL";
pub const SHADOWED_NAME: &str = "MOV_SHADOWED_NAME";
/// One walk naming two of its hops alike (`-[c:Channels]->-[c:Messages]->`).
pub const HOP_ALIAS_REPEATED: &str = "MOV_HOP_ALIAS_REPEATED";
/// Raised by nothing after 0.13.0: a hop's WHERE or ORDER BY reads an
/// earlier hop's alias (`-[t:Tables]->-[c:History WHERE c.Id == t.Name]->`)
/// in a run as on a listen, each path's hops naming its own records. The
/// name is never reused.
pub const HOP_READS_EARLIER_HOP: &str = "MOV_HOP_READS_EARLIER_HOP";
pub const CALL_NOT_MOVEMENT: &str = "MOV_CALL_NOT_MOVEMENT";
pub const CALL_ARITY: &str = "MOV_CALL_ARITY";
pub const FUNCTION_UNKNOWN: &str = "MOV_FUNCTION_UNKNOWN";
pub const FUNCTION_NAME_COLLISION: &str = "MOV_FUNCTION_NAME_COLLISION";
pub const BUILTIN_ARGS: &str = "MOV_BUILTIN_ARGS";
pub const BUILTIN_UNUSED: &str = "MOV_BUILTIN_UNUSED";
pub const CALL_NESTED: &str = "MOV_CALL_NESTED";
pub const IF_WITHOUT_ELSE: &str = "MOV_IF_WITHOUT_ELSE";
pub const HOP_CONFIG_UNREAD: &str = "MOV_HOP_CONFIG_UNREAD";
pub const RESOURCE_WALK_UNREAD: &str = "MOV_RESOURCE_WALK_UNREAD";
pub const TRANSFORM_HOP_RETIRED: &str = "MOV_TRANSFORM_HOP_RETIRED";
pub const LINKED_HOP_RETIRED: &str = "MOV_LINKED_HOP_RETIRED";
pub const META_HOP_RETIRED: &str = "MOV_META_HOP_RETIRED";
pub const PARENT_READ_RETIRED: &str = "MOV_PARENT_READ_RETIRED";
pub const RESOURCE_READ_RETIRED: &str = "MOV_RESOURCE_READ_RETIRED";
pub const BUILTIN_NOT_RUN: &str = "MOV_BUILTIN_NOT_RUN";
pub const NESTED_CALL_SUSPENDS: &str = "MOV_NESTED_CALL_SUSPENDS";
pub const WAIT_NOT_RESUMABLE: &str = "MOV_WAIT_NOT_RESUMABLE";
pub const CALL_ARG_UNKNOWN: &str = "MOV_CALL_ARG_UNKNOWN";
pub const CALL_ARG_MISSING: &str = "MOV_CALL_ARG_MISSING";
pub const CALL_ARG_DUPLICATE: &str = "MOV_CALL_ARG_DUPLICATE";
pub const NODE_ENTRY_DUPLICATE: &str = "MOV_NODE_ENTRY_DUPLICATE";
pub const NODE_ENTRY_NODE_VALUE: &str = "MOV_NODE_ENTRY_NODE_VALUE";
pub const NODE_LANDING_MISMATCH: &str = "MOV_NODE_LANDING_MISMATCH";
pub const NODE_ARG_SHAPE: &str = "MOV_NODE_ARG_SHAPE";
pub const GRAPH_SHAPE: &str = "MOV_GRAPH_SHAPE";
pub const GRAPH_FIELD_UNKNOWN: &str = "MOV_GRAPH_FIELD_UNKNOWN";
pub const GRAPH_FIELD_TYPE: &str = "MOV_GRAPH_FIELD_TYPE";
pub const GRAPH_FIELD_MISSING: &str = "MOV_GRAPH_FIELD_MISSING";
pub const GRAPH_ENTRY_KIND: &str = "MOV_GRAPH_ENTRY_KIND";
pub const GRAPH_COPY_SHAPE: &str = "MOV_GRAPH_COPY_SHAPE";
pub const GRAPH_REFERENCE_SHAPE: &str = "MOV_GRAPH_REFERENCE_SHAPE";
pub const GRAPH_SPREAD_NOT_MAP: &str = "MOV_GRAPH_SPREAD_NOT_MAP";
pub const GRAPH_SPREAD_UNTYPED: &str = "MOV_GRAPH_SPREAD_UNTYPED";
pub const GRAPH_SPREAD_RECORD: &str = "MOV_GRAPH_SPREAD_RECORD";
pub const GRAPH_ENTRY_RECORD: &str = "MOV_GRAPH_ENTRY_RECORD";
pub const NODE_ENTRY_TYPE: &str = "MOV_NODE_ENTRY_TYPE";
pub const NODE_EDGE_UNDECLARED: &str = "MOV_NODE_EDGE_UNDECLARED";
pub const NODE_EDGE_DEFERRED: &str = "MOV_NODE_EDGE_DEFERRED";
pub const NODE_LINK_SHAPE: &str = "MOV_NODE_LINK_SHAPE";
pub const THROUGH_NOT_PLUGIN: &str = "MOV_THROUGH_NOT_PLUGIN";
pub const THROUGH_BAD_ARG: &str = "MOV_THROUGH_BAD_ARG";
pub const THROUGH_ARG_MISSING: &str = "MOV_THROUGH_ARG_MISSING";
pub const THROUGH_FORWARD_REF: &str = "MOV_THROUGH_FORWARD_REF";
pub const PLUGIN_FED_BY_EXTRACTION: &str = "MOV_PLUGIN_FED_BY_EXTRACTION";
pub const PLUGIN_OUTPUT_UNDECLARED: &str = "MOV_PLUGIN_OUTPUT_UNDECLARED";
pub const EXTRACT_FIELD_DUPLICATE: &str = "MOV_EXTRACT_FIELD_DUPLICATE";
pub const EXTRACT_SHAPE_NOT_DECLARED: &str = "MOV_EXTRACT_SHAPE_NOT_DECLARED";
pub const EXTRACT_SHAPE_COMPUTED: &str = "MOV_EXTRACT_SHAPE_COMPUTED";
pub const EXTRACT_CONTENT: &str = "MOV_EXTRACT_CONTENT";
pub const EXTRACT_CONFIG: &str = "MOV_EXTRACT_CONFIG";
pub const EXTENDS_NOT_A_NODE: &str = "MOV_EXTENDS_NOT_A_NODE";
pub const EXTENDS_CYCLE: &str = "MOV_EXTENDS_CYCLE";
pub const EXTENDS_REDEFINES: &str = "MOV_EXTENDS_REDEFINES";
pub const WRITE_SPREAD_SOURCE: &str = "MOV_WRITE_SPREAD_SOURCE";
pub const CALL_ARG_OPAQUE_RECORD: &str = "MOV_CALL_ARG_OPAQUE_RECORD";
pub const CALL_ARG_MAYBE_RECORD: &str = "MOV_CALL_ARG_MAYBE_RECORD";
pub const FILE_VALUE_RUNS: &str = "MOV_FILE_VALUE_RUNS";
pub const WALK_ROOTLESS: &str = "MOV_WALK_ROOTLESS";
pub const WRITE_MULTI_HOP: &str = "MOV_WRITE_MULTI_HOP";
pub const WRITE_SHAPE_UNIQUE: &str = "MOV_WRITE_SHAPE_UNIQUE";
pub const KG_QUERY_RETIRED: &str = "MOV_KG_QUERY_RETIRED";
pub const AWAIT_ON_LIST: &str = "MOV_AWAIT_ON_LIST";
pub const WRITE_LINK_FIELD: &str = "MOV_WRITE_LINK_FIELD";
pub const JSON_HAS_NO_EDGES: &str = "MOV_JSON_HAS_NO_EDGES";
pub const LISTEN_FILE_LEVEL: &str = "MOV_LISTEN_FILE_LEVEL";
pub const LISTEN_NOT_INSTANCE: &str = "MOV_LISTEN_NOT_INSTANCE";
pub const ADAPTER_NOT_CONSTRUCTED: &str = "MOV_ADAPTER_NOT_CONSTRUCTED";
pub const HEAD_NOT_A_POSITION: &str = "MOV_HEAD_NOT_A_POSITION";
pub const HEAD_NEEDS_A_NAME: &str = "MOV_HEAD_NEEDS_A_NAME";
/// Raised by nothing since 0.13 (the settings form it checked is retired
/// whole, MOV_LISTEN_SETTINGS_RETIRED); the name is never reused.
pub const LISTEN_CANNOT_FIRE: &str = "MOV_LISTEN_CANNOT_FIRE";
pub const LISTEN_PARAM_MISMATCH: &str = "MOV_LISTEN_PARAM_MISMATCH";
pub const LISTEN_SHAPE_MISMATCH: &str = "MOV_LISTEN_SHAPE_MISMATCH";
pub const LISTEN_DUPLICATE: &str = "MOV_LISTEN_DUPLICATE";
pub const LISTEN_ALIAS_DUPLICATE: &str = "MOV_LISTEN_ALIAS_DUPLICATE";
/// A call of the function a listen's block declares (`fire Name { … }`), or
/// a `fire` naming it: only its listen fires it.
pub const LISTEN_HANDLER_CALLED: &str = "MOV_LISTEN_HANDLER_CALLED";
/// A `fire` naming anything but a function declared with `function`.
pub const FIRE_NOT_FUNCTION: &str = "MOV_FIRE_NOT_FUNCTION";
/// A `fire` naming a function declared inside another body.
pub const FIRE_NOT_TOP_LEVEL: &str = "MOV_FIRE_NOT_TOP_LEVEL";
/// A `fire` handing over a closure or a function: a run starts on values.
pub const FIRE_CLOSURE_ARG: &str = "MOV_FIRE_CLOSURE_ARG";
/// A `fire` written at the top of a file, outside any function: no run
/// reaches it.
pub const FIRE_OUTSIDE_FUNCTION: &str = "MOV_FIRE_OUTSIDE_FUNCTION";
/// A statement at the top of a file that neither declares nor binds: code
/// runs only by an export's run, a `fire` in another function or a listen's
/// event, and none of them reaches it.
pub const FILE_STATEMENT_NEVER_RUNS: &str = "MOV_FILE_STATEMENT_NEVER_RUNS";
/// A resumed run still holds a value whose type is worked out again from
/// the program (a record, a file, a closure), and the line that made it no
/// longer gives it one (crate::resume_view). Never forgiven as past code.
pub const RESUME_LOST_TYPE: &str = "MOV_RESUME_LOST_TYPE";
/// Raised by nothing since 0.13 (the settings form it checked is retired
/// whole, MOV_LISTEN_SETTINGS_RETIRED); the name is never reused.
pub const LISTEN_BAD_CONFIG: &str = "MOV_LISTEN_BAD_CONFIG";
pub const LISTEN_MISSING: &str = "MOV_LISTEN_MISSING";
/// A listen whose last edge its module announces nothing on.
pub const LISTEN_EDGE_NOT_LISTENABLE: &str = "MOV_LISTEN_EDGE_NOT_LISTENABLE";
/// A listen passing through an edge its module cannot list.
pub const LISTEN_HOP_NOT_ITERABLE: &str = "MOV_LISTEN_HOP_NOT_ITERABLE";
/// A filter on an earlier hop that is neither carried by an arrival nor
/// cheap to re-check by listing.
pub const LISTEN_UNWATCHABLE: &str = "MOV_LISTEN_UNWATCHABLE";
/// Raised by nothing after 0.13.0: a listen through or onto a union is
/// planned once per member. The name is never reused.
pub const LISTEN_UNION_HOP: &str = "MOV_LISTEN_UNION_HOP";
/// A listen's WHERE reading something other than its hops and literals.
pub const LISTEN_IMPURE_WHERE: &str = "MOV_LISTEN_IMPURE_WHERE";
/// A settings listen (`listen to x { … }`), retired in 0.13 for a traversal.
pub const LISTEN_SETTINGS_RETIRED: &str = "MOV_LISTEN_SETTINGS_RETIRED";
pub const UNIQUE_NATIVE_REDUNDANT: &str = "MOV_UNIQUE_NATIVE_REDUNDANT";
pub const UNIQUE_FUZZY_UNSUPPORTED: &str = "MOV_UNIQUE_FUZZY_UNSUPPORTED";
pub const MATCH_NO_IDENTITY: &str = "MOV_MATCH_NO_IDENTITY";
pub const MATCH_UNNAMED: &str = "MOV_MATCH_UNNAMED";
pub const LINK_MATCH_BODY_RETIRED: &str = "MOV_LINK_MATCH_BODY_RETIRED";
pub const UNIQUE_NOT_AUTHORABLE: &str = "MOV_UNIQUE_NOT_AUTHORABLE";
pub const UNIQUE_CONJUNCT_NEEDS_WHERE: &str = "MOV_UNIQUE_CONJUNCT_NEEDS_WHERE";
pub const WRITE_TARGET_NOT_GRAPH: &str = "MOV_WRITE_TARGET_NOT_GRAPH";
pub const WRITE_SHAPE_RETIRED: &str = "MOV_WRITE_SHAPE_RETIRED";
pub const SHAPE_HOP_RETIRED: &str = "MOV_SHAPE_HOP_RETIRED";
pub const WRITE_TUPLE_MISMATCH: &str = "MOV_WRITE_TUPLE_MISMATCH";
pub const WRITE_MISSING_REQUIRED_EDGE: &str = "MOV_WRITE_MISSING_REQUIRED_EDGE";
pub const WRITE_MISSING_REQUIRED_FIELD: &str = "MOV_WRITE_MISSING_REQUIRED_FIELD";
pub const WRITE_LINK_FIELD_NUDGE: &str = "MOV_WRITE_LINK_FIELD_NUDGE";
pub const WRITE_APPEND_NOT_MULTI: &str = "MOV_WRITE_APPEND_NOT_MULTI";
pub const WRITE_MAY_BE_EMPTY: &str = "MOV_WRITE_MAY_BE_EMPTY";
pub const WRITE_EPHEMERAL_BOUND: &str = "MOV_WRITE_EPHEMERAL_BOUND";
pub const WRITE_READ_ONLY_EDGE: &str = "MOV_WRITE_READ_ONLY_EDGE";
pub const TARGET_WHERE_NOT_FINAL: &str = "MOV_TARGET_WHERE_NOT_FINAL";
pub const TARGET_WHERE_LOCAL: &str = "MOV_TARGET_WHERE_LOCAL";
pub const LINK_UNSUPPORTED_EDGE: &str = "MOV_LINK_UNSUPPORTED_EDGE";
/// A `link` or `unlink` names a record the run read (a walk's alias, what a
/// listen hands its function): the engine joins only records the run wrote
/// or matched, so every run stops there.
pub const LINK_READ_RECORD: &str = "MOV_LINK_READ_RECORD";
pub const WRITE_POSITION_NOT_RECORD: &str = "MOV_WRITE_POSITION_NOT_RECORD";
pub const UNTYPED_BINDING: &str = "MOV_INTERNAL_UNTYPED_BINDING";
pub const WRITE_POSITION_NO_UPDATE: &str = "MOV_WRITE_POSITION_NO_UPDATE";
pub const WRITE_POSITION_UNIQUE: &str = "MOV_WRITE_POSITION_UNIQUE";
pub const WRITE_BIND_RETIRED: &str = "MOV_WRITE_BIND_RETIRED";
/// `else (why) { … }` on a write no system can refuse: its record type
/// declares no refusal, nothing describes it, or it goes into a graph the run built.
pub const WRITE_REFUSAL_UNDECLARED: &str = "MOV_WRITE_REFUSAL_UNDECLARED";
/// `else (why) { … }` on a write passed straight into a call.
pub const WRITE_REFUSAL_IN_CALL: &str = "MOV_WRITE_REFUSAL_IN_CALL";
/// `else (why) { … }` on a write whose record may be one of several types.
pub const WRITE_REFUSAL_TYPE_UNKNOWN: &str = "MOV_WRITE_REFUSAL_TYPE_UNKNOWN";
pub const UNKNOWN_POSITION: &str = "MOV_UNKNOWN_POSITION";
/// A record type named by a name more than one type of the connection shows
/// (a table `Deals` in two bases): the name alone cannot say which.
pub const TYPE_NAME_AMBIGUOUS: &str = "MOV_TYPE_NAME_AMBIGUOUS";
/// A type written as a walk whose WHERE reads something other than its hops'
/// fields and literals: a value narrowed to a type must have a type the checker holds,
/// which a run's value cannot define.
pub const TYPE_WHERE_NOT_LITERAL: &str = "MOV_TYPE_WHERE_NOT_LITERAL";
pub const UNKNOWN_TYPE_NAME: &str = "MOV_UNKNOWN_TYPE_NAME";
/// `type A = <B[]>` and `type B = <A>`: an alias that names itself.
pub const TYPE_ALIAS_CYCLE: &str = "MOV_TYPE_ALIAS_CYCLE";
/// An alias whose chain of aliases is longer than the bound the checker and the engine share.
pub const TYPE_ALIAS_CHAIN_TOO_LONG: &str = "MOV_TYPE_ALIAS_CHAIN_TOO_LONG";
/// A `type` written inside a function: the engine does not run the statement, so it is written at the top of the file.
pub const TYPE_NOT_AT_FILE_LEVEL: &str = "MOV_TYPE_NOT_AT_FILE_LEVEL";
pub const BORROW_MALFORMED: &str = "MOV_BORROW_MALFORMED";
pub const BORROW_UNKNOWN_GRAPH: &str = "MOV_BORROW_UNKNOWN_GRAPH";
pub const BORROW_UNKNOWN_ROOT: &str = "MOV_BORROW_UNKNOWN_ROOT";
pub const BORROW_UNKNOWN_FIELD: &str = "MOV_BORROW_UNKNOWN_FIELD";
pub const AWAIT_NOT_AWAITABLE: &str = "MOV_AWAIT_NOT_AWAITABLE";
/// Raised by nothing since 0.13 (no catalog can say an edge resolves but
/// announces nothing); the name is never reused.
pub const AWAIT_NEEDS_CADENCE: &str = "MOV_AWAIT_NEEDS_CADENCE";
pub const UNTIL_EDGE_WATCHABLE: &str = "MOV_UNTIL_EDGE_WATCHABLE";
pub const AWAIT_BARE_WALK: &str = "MOV_AWAIT_BARE_WALK";
pub const AWAIT_UNORDERED: &str = "MOV_AWAIT_UNORDERED";
/// A warning raised only by a check for an upgrade from before the release
/// a module says changed a field's meaning (`changedIn`), where a program
/// reads the field: nothing to rewrite, the author checks each read before the
/// upgrade moves the pin.
pub const FIELD_MEANING_CHANGED: &str = "MOV_FIELD_MEANING_CHANGED";
/// A warning raised only by a check for an upgrade from before 0.13, with
/// nothing to rewrite: a wait's WHERE reads a run record's field once.
pub const AWAIT_VALUE_CAPTURED: &str = "MOV_AWAIT_VALUE_CAPTURED";
/// A warning raised only by a check for an upgrade from before 0.13, with
/// nothing to rewrite: an `await` on a record's edge that no `sleep` races,
/// which waits forever once its record is deleted; told once per way a run
/// reaches it, at the first unraced call on that way when the wait is in a
/// function.
pub const AWAIT_MAY_HANG: &str = "MOV_AWAIT_MAY_HANG";
pub const PARALLEL_RETIRED: &str = "MOV_PARALLEL_RETIRED";
pub const EXTRACT_KEYWORD_RETIRED: &str = "MOV_EXTRACT_KEYWORD_RETIRED";
pub const COMBINATOR_ARMS_ARE_ARGUMENTS: &str = "MOV_COMBINATOR_ARMS_ARE_ARGUMENTS";
pub const COMBINATOR_NO_AWAIT: &str = "MOV_COMBINATOR_NO_AWAIT";
pub const COMBINATOR_ARM_NOT_FUNCTION: &str = "MOV_COMBINATOR_ARM_NOT_FUNCTION";
pub const COMBINATOR_ARM_TAKES_NOTHING: &str = "MOV_COMBINATOR_ARM_TAKES_NOTHING";
pub const PARAM_NEEDS_TYPE: &str = "MOV_PARAM_NEEDS_TYPE";
pub const COLLECTION_OP_NOT_A_COLLECTION: &str = "MOV_COLLECTION_OP_NOT_A_COLLECTION";
pub const COLLECTION_OP_ARITY: &str = "MOV_COLLECTION_OP_ARITY";
pub const COLLECTION_OP_RETURNS_NOTHING: &str = "MOV_COLLECTION_OP_RETURNS_NOTHING";
pub const COLLECTION_OP_CONFIG: &str = movement_parser::surface::SETTINGS_CODE;
pub const MEMBERS_NOT_CLOSED: &str = "MOV_MEMBERS_NOT_CLOSED";
pub const AWAIT_BAD_DURATION: &str = "MOV_AWAIT_BAD_DURATION";
pub const UNTIL_CADENCE_TOO_SHORT: &str = "MOV_UNTIL_CADENCE_TOO_SHORT";
pub const AWAIT_IMPURE_CONDITION: &str = "MOV_AWAIT_IMPURE_CONDITION";
pub const REFRESH_UNSTABLE: &str = "MOV_REFRESH_UNSTABLE";
pub const DELETE_NOT_DECLARED: &str = "MOV_DELETE_NOT_DECLARED";
pub const DELETE_NOT_RECORD: &str = "MOV_DELETE_NOT_RECORD";
pub const RESOURCES_NOT_EXTRACTED: &str = "MOV_RESOURCES_NOT_EXTRACTED";
pub const INLINE_BLOCK_RETIRED: &str = "MOV_INLINE_BLOCK_RETIRED";
pub const RETURN_OUTSIDE_BODY: &str = "MOV_RETURN_OUTSIDE_BODY";
pub const RETURN_PLANE_MISMATCH: &str = "MOV_RETURN_PLANE_MISMATCH";
pub const RECURSIVE_RETURN_TYPE: &str = "MOV_RECURSIVE_RETURN_TYPE";
pub const RETURN_TYPE: &str = "MOV_RETURN_TYPE";
/// From 0.17: a value that does not fit its variable's declared type (`s: <T> = …`).
pub const BINDING_TYPE: &str = "MOV_BINDING_TYPE";
pub const RETURN_NOT_A_VALUE: &str = "MOV_RETURN_NOT_A_VALUE";
/// A binding, function or closure whose inferred type has more than
/// `TYPE_PARTS_LIMIT` distinct parts: a safety limit on every version.
pub const TYPE_TOO_LARGE: &str = "MOV_TYPE_TOO_LARGE";
pub const BLOCK_READ_BACK_RETIRED: &str = "MOV_BLOCK_READ_BACK_RETIRED";
pub const CALL_RETURNS_NOTHING: &str = "MOV_CALL_RETURNS_NOTHING";
pub const BLOCK_RETURNS_NOTHING: &str = "MOV_BLOCK_RETURNS_NOTHING";
pub const RESERVED_NAME: &str = "MOV_RESERVED_NAME";
pub const REBOUND_NAME: &str = "MOV_REBOUND_NAME";
/// `callback(…)`, retired at 0.13: buttons on a message, or a module of your
/// own, replaces it.
pub const CALLBACK_RETIRED: &str = "MOV_CALLBACK_RETIRED";
/// Raised by nothing since 0.13 retired `callback(…)`; the name is never reused.
pub const CALLBACK_NOT_MOVEMENT: &str = "MOV_CALLBACK_NOT_MOVEMENT";
/// Raised by nothing since 0.13 retired `callback(…)`; the name is never reused.
pub const CALLBACK_BAD_CONFIG: &str = "MOV_CALLBACK_BAD_CONFIG";
/// Raised by nothing since 0.13 retired `callback(…)`; the name is never reused.
pub const CALLBACK_PARAM_NOT_VALUE: &str = "MOV_CALLBACK_PARAM_NOT_VALUE";
pub const EXTRACT_CALL_NESTED: &str = "MOV_EXTRACT_CALL_NESTED";
pub const WRITE_UNKNOWN_ROOT: &str = "MOV_WRITE_UNKNOWN_ROOT";
pub const WRITE_UNKNOWN_FIELD: &str = "MOV_WRITE_UNKNOWN_FIELD";
pub const WRITE_FIELD_TYPE: &str = "MOV_WRITE_FIELD_TYPE";
pub const WRITE_DISCRIMINANT_NOT_LITERAL: &str = "MOV_WRITE_DISCRIMINANT_NOT_LITERAL";
pub const WRITE_GENERIC_NOT_LITERAL: &str = "MOV_WRITE_GENERIC_NOT_LITERAL";
pub const WRITE_GENERIC_UNTYPED: &str = "MOV_WRITE_GENERIC_UNTYPED";
pub const WRITE_LITERALS_EMPTY: &str = "MOV_WRITE_LITERALS_EMPTY";
pub const ANSWER_SHAPE: &str = "MOV_ANSWER_SHAPE";
pub const WRITE_UNION_UNSATISFIED: &str = "MOV_WRITE_UNION_UNSATISFIED";
pub const UNIQUE_UNKNOWN_FIELD: &str = "MOV_UNIQUE_UNKNOWN_FIELD";
pub const LINKED_UNKNOWN_EDGE: &str = "MOV_LINKED_UNKNOWN_EDGE";
pub const LINKED_NEEDS_TYPE: &str = "MOV_LINKED_NEEDS_TYPE";
pub const LINKED_TYPE_MISMATCH: &str = "MOV_LINKED_TYPE_MISMATCH";
pub const LINKED_TARGET_NOT_WRITABLE: &str = "MOV_LINKED_TARGET_NOT_WRITABLE";
pub const TRAVERSE_UNKNOWN_EDGE: &str = "MOV_TRAVERSE_UNKNOWN_EDGE";
pub const OLD_EDGE_NOT_A_WRITE: &str = "MOV_OLD_EDGE_NOT_A_WRITE";
pub const ARTIFICIAL_EDGE_UNKNOWN: &str = "MOV_ARTIFICIAL_EDGE_UNKNOWN";
pub const WRITE_ONLY_EDGE: &str = "MOV_WRITE_ONLY_EDGE";
pub const AWAIT_REQUIRED: &str = "MOV_AWAIT_REQUIRED";
pub const AWAIT_IMPURE_WHERE: &str = "MOV_AWAIT_IMPURE_WHERE";
pub const ABSENT_REQUIRED: &str = "MOV_ABSENT_REQUIRED";
pub const UNKNOWN_PROPERTY: &str = "MOV_UNKNOWN_PROPERTY";
/// From 0.14: a read, walk or write only some of the records an edge off a
/// union lands on offer (`crm-[:Subjects]->-[n:Notes]-> { x = n.Mood }`,
/// where a Person's `Notes` land on a Memo and a Company's on a Remark).
/// 0.13 typed nothing there and checked it clean.
pub const UNION_MEMBER_ONLY: &str = "MOV_UNION_MEMBER_ONLY";
/// From 0.14: `lazy` (`x = lazy W`, `return lazy W`, a node entry
/// `k: lazy W`), retired for a closure (`x = () => W`, read as `x()`).
pub const LAZY_RETIRED: &str = "MOV_LAZY_RETIRED";
/// From 0.14, a warning: an `is` test naming a record type the value can
/// never be (`n is <crm-[:Person]->>` where `n` is a Memo or a Remark), as
/// TypeScript's "no overlap"; the test is always false.
pub const IS_NO_OVERLAP: &str = "MOV_IS_NO_OVERLAP";
/// 0.18.2, a warning: a type test that walks a hop
/// (`x is <crm-[d:Deals WHERE d.Stage == "Won"]->>`) holds at run of a
/// record the same hop lands on, its WHERE satisfied; from 0.13.0 to 0.18.1
/// it held of none. Said where the test is written, for this release.
pub const IS_WHERE_MATCHES: &str = "MOV_IS_WHERE_MATCHES";
/// 0.18.2, a warning: a type test whose written type is a union
/// (`x is <crm-[:Party]->>`) holds at run of a record of any member of it;
/// from 0.13.0 to 0.18.1 it held of none, as no record's type is a union's
/// key. Kept for this release, retired with `IS_WHERE_MATCHES`.
pub const IS_UNION_MATCHES: &str = "MOV_IS_UNION_MATCHES";
/// 0.18.2: a type test written as a walk whose WHERE a run holding only the
/// record cannot decide: one on an earlier hop that selects no member (it
/// filters records, which the key cannot carry), or one on the last hop that
/// reads an earlier hop. No 0.18.1 run decided a test of a walk.
pub const IS_WALK_WHERE_UNDECIDED: &str = "MOV_IS_WALK_WHERE_UNDECIDED";
pub const READ_THROUGH_FIELD: &str = "MOV_READ_THROUGH_FIELD";
pub const WALK_OFF_HELD_RECORD: &str = "MOV_WALK_OFF_HELD_RECORD";
pub const WALK_ROOT_NOT_RECORD: &str = "MOV_WALK_ROOT_NOT_RECORD";
pub const CARRIED_WAIT_FROM_WALK: &str = "MOV_CARRIED_WAIT_FROM_WALK";
pub const HANDLE_FIELD_RETIRED: &str = "MOV_HANDLE_FIELD_RETIRED";
pub const UNDESCRIBED_POSITION: &str = "MOV_UNDESCRIBED_POSITION";
pub const EVENT_UNDESCRIBED: &str = "MOV_EVENT_UNDESCRIBED";
pub const WRITE_ONLY_PROPERTY: &str = "MOV_WRITE_ONLY_PROPERTY";
pub const AMBIGUOUS_PROPERTY: &str = "MOV_AMBIGUOUS_PROPERTY";
pub const EXTRACT_UNKNOWN_FIELD: &str = "MOV_EXTRACT_UNKNOWN_FIELD";
pub const EXTRACT_TYPE_CONFLICT: &str = "MOV_EXTRACT_TYPE_CONFLICT";
pub const EXTRACT_ANNOTATE: &str = "MOV_EXTRACT_ANNOTATE";
pub const EXTRACT_NEEDS_ANNOTATION: &str = "MOV_EXTRACT_NEEDS_ANNOTATION";
pub const NARROWING: &str = "MOV_NARROWING";
pub const CALL_ARG_TYPE: &str = "MOV_CALL_ARG_TYPE";
/// Since 0.16: a value without a brand where a branded type is asked for
/// (`text` handed to `text & Brand<"claim:email/address">`), as a plugin's
/// or a function's argument. Only a module's schema or a plugin's
/// signature makes a branded value, so the remedy is to pass one read from there.
pub const BRAND_REQUIRED: &str = "MOV_BRAND_REQUIRED";
pub const COMPARE_TYPE_MISMATCH: &str = "MOV_COMPARE_TYPE_MISMATCH";
pub const JSON_OPAQUE: &str = "MOV_JSON_OPAQUE";
pub const RECORD_NOT_A_VALUE: &str = "MOV_RECORD_NOT_A_VALUE";
pub const FILE_IN_TEXT: &str = "MOV_FILE_IN_TEXT";
pub const CLOSURE_NOT_DATA: &str = "MOV_CLOSURE_NOT_DATA";
pub const HANDLE_FILE_NOT_SENT: &str = "MOV_HANDLE_FILE_NOT_SENT";
pub const LIST_MIXED: &str = "MOV_LIST_MIXED";
pub const LIST_SPREAD_NOT_A_LIST: &str = "MOV_LIST_SPREAD_NOT_A_LIST";
pub const MAP_SPREAD_NOT_KEYED: &str = "MOV_MAP_SPREAD_NOT_KEYED";
pub const MAP_KEY_OVERWRITTEN: &str = "MOV_MAP_KEY_OVERWRITTEN";
pub const ARITH_NON_NUMERIC: &str = "MOV_ARITH_NON_NUMERIC";
pub const ENUM_UNKNOWN_VALUE: &str = "MOV_ENUM_UNKNOWN_VALUE";
pub const ENUM_EMPTY_DOMAIN: &str = "MOV_ENUM_EMPTY_DOMAIN";
/// From 0.17: plain text written where an option with fixed choices is taken.
pub const ENUM_PLAIN_TEXT: &str = "MOV_ENUM_PLAIN_TEXT";
/// From 0.17: plain text written where a date is taken.
pub const DATE_PLAIN_TEXT: &str = "MOV_DATE_PLAIN_TEXT";
pub const VALUE_UNLISTED: &str = "MOV_VALUE_UNLISTED";
pub const META_UNKNOWN_KEY: &str = "MOV_META_UNKNOWN_KEY";
pub const HOP_FILTER_UNSUPPORTED: &str = "MOV_HOP_FILTER_UNSUPPORTED";
pub const HOP_FILTER_RESIDUAL: &str = "MOV_HOP_FILTER_RESIDUAL";
pub const HOP_FILTER_ENGINE: &str = "MOV_HOP_FILTER_ENGINE";
/// From 0.18: a hop over an edge whose module cuts a walk at its own
/// ceiling, with no LIMIT within it; the run fails when there are more.
pub const WALK_CEILING: &str = "MOV_WALK_CEILING";
/// A traversal over an edge its module declares unbounded, with no filter
/// the module takes that bounds it.
pub const UNBOUNDED_EDGE: &str = "MOV_UNBOUNDED_EDGE";
/// A part of a hop's WHERE only the module can evaluate, which it cannot
/// take as written.
pub const FILTER_NOT_TAKEN: &str = "MOV_FILTER_NOT_TAKEN";
/// A literal its owned scalar's module would refuse.
pub const OWNED_VALUE_INVALID: &str = "MOV_OWNED_VALUE_INVALID";
/// A read along a root collection its module only writes to or announces on.
pub const COLLECTION_NOT_READABLE: &str = "MOV_COLLECTION_NOT_READABLE";
pub const HOP_ORDER_UNSUPPORTED: &str = "MOV_HOP_ORDER_UNSUPPORTED";
pub const HOP_ORDER_ENGINE: &str = "MOV_HOP_ORDER_ENGINE";
pub const HOP_LIMIT_UNSUPPORTED: &str = "MOV_HOP_LIMIT_UNSUPPORTED";
pub const HOP_PIN_REQUIRED: &str = "MOV_HOP_PIN_REQUIRED";
pub const FOLD_NEEDS_ORDER: &str = "MOV_FOLD_NEEDS_ORDER";
pub const LIMIT_NEEDS_ORDER: &str = "MOV_LIMIT_NEEDS_ORDER";
pub const ORDER_KEY_MULTI: &str = "MOV_ORDER_KEY_MULTI";
pub const AT_RECORD_KEY: &str = "MOV_AT_RECORD_KEY";
pub const ORDER_KEY_IMPURE: &str = "MOV_ORDER_KEY_IMPURE";
pub const SORT_NOT_COLLECTION: &str = "MOV_SORT_NOT_COLLECTION";
pub const SORT_KEY_ON_SCALAR: &str = "MOV_SORT_KEY_ON_SCALAR";
pub const SORT_KEY_ON_WALK: &str = "MOV_SORT_KEY_ON_WALK";
pub const SORT_NEEDS_KEY: &str = "MOV_SORT_NEEDS_KEY";
pub const STDLIB_ARG_NOT_LITERAL: &str = "MOV_STDLIB_ARG_NOT_LITERAL";
pub const STDLIB_ARG_INVALID: &str = "MOV_STDLIB_ARG_INVALID";
pub const STDLIB_ARG_NOT_RECORD: &str = "MOV_STDLIB_ARG_NOT_RECORD";
pub const STDLIB_ARG_LAZY_EDGE: &str = "MOV_STDLIB_ARG_LAZY_EDGE";
pub const BUILTIN_ARG_TYPE: &str = "MOV_BUILTIN_ARG_TYPE";
/// A list written into text, as a part of an interpolated text
/// (`"Tags: ${tags}"`) or an argument of `Text.concat`, or a part that may
/// be one (a union with a list arm): since 0.17 it is joined with
/// `Text.join` first.
pub const TEXT_PART_LIST: &str = "MOV_TEXT_PART_LIST";
/// A list that is never absent, tested as if it could be: a fallback after
/// it that is never taken (`coalesce(xs, y)`, `xs ?? y`), a null test on it
/// (`xs == null`, `exists(xs)`), or it standing as a condition (always true,
/// even empty). Since 0.17 a read over an edge that holds many is a list,
/// empty for no record, where 0.16 read it as absent.
pub const LIST_NEVER_ABSENT: &str = "MOV_LIST_NEVER_ABSENT";
pub const READ_NOT_FILE: &str = "MOV_READ_NOT_FILE";
pub const CHUNKS_NOT_TEXT: &str = "MOV_CHUNKS_NOT_TEXT";
pub const OPTION_INVALID: &str = "MOV_OPTION_INVALID";
pub const AI_TIER_LEGACY: &str = "MOV_AI_TIER_LEGACY";
pub const PRESENCE_TEST_CONSTANT: &str = "MOV_PRESENCE_TEST_CONSTANT";
pub const PRESENCE_TEST_ON_TEXT: &str = "MOV_PRESENCE_TEST_ON_TEXT";
pub const UNREACHABLE_BRANCH: &str = "MOV_UNREACHABLE_BRANCH";
pub const DICT_KEY_NOT_TEXT: &str = "MOV_DICT_KEY_NOT_TEXT";
pub const DICT_KEY_MAY_BE_ABSENT: &str = "MOV_DICT_KEY_MAY_BE_ABSENT";
pub const DICT_UNKNOWN_KEY: &str = "MOV_DICT_UNKNOWN_KEY";
/// A field read off a value that has none (`t.foo`, `d.foo`): text, a
/// number, a true/false value, a date, a date and time or a file, or a list
/// of them. The name is older than the dates and files (0.17).
pub const TEXT_HAS_NO_FIELDS: &str = "MOV_TEXT_HAS_NO_FIELDS";
pub const LANGUAGE_VERSION_UNSUPPORTED: &str = "MOV_LANGUAGE_VERSION_UNSUPPORTED";
// MOV_LANGUAGE_VERSION_DEPRECATED is retired: a pin is read or refused, and a
// deprecation is the CHANGELOG's to announce.
pub const IMPORT_FILE_UNRESOLVED: &str = "MOV_IMPORT_FILE_UNRESOLVED";
pub const IMPORT_FILE_INVALID: &str = "MOV_IMPORT_FILE_INVALID";
pub const IMPORT_CYCLE: &str = "MOV_IMPORT_CYCLE";
pub const IMPORT_NOT_EXPORTED: &str = "MOV_IMPORT_NOT_EXPORTED";
/// A warning raised only by a check for an upgrade from before the release a
/// module says its listens stopped being limited (`listensLimitedBefore`,
/// Slack's 0.16): a listen on it whose filter calls no pure function taking a
/// claim. A host may have let only registered senders set it off; only its
/// filter decides now. Nothing to rewrite on `lf`; a host that knows the
/// function that limits a listen offers the check as an unsafe fix.
pub const LISTEN_NOW_OPEN: &str = "MOV_LISTEN_NOW_OPEN";
/// From 0.16: a read of `Actor`, the field `lf` offered on what lands until
/// 0.15, off a record that declares no such field. The record's claims (its
/// branded fields) say who acted.
pub const ACTOR_RETIRED: &str = "MOV_ACTOR_RETIRED";
/// From 0.16: `@user_*` and `@actor_*`. Who acted is a claim on the event,
/// and who they are to a host is a host function's answer.
pub const ACTING_USER_RETIRED: &str = "MOV_ACTING_USER_RETIRED";
