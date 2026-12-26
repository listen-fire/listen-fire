//! One module per diagnostic family (PORT.md, "Diagnostic families"). Each
//! adds the rules of its family to the walk (`crate::checker`) as methods on
//! the `Checker`; a family not yet ported reports nothing, and the parity
//! harness counts what it misses.

pub mod arg_fit;
pub mod calls;
pub mod claims;
pub mod closures;
pub mod collection_config;
pub mod extract_keyword;
pub mod extraction;
pub mod file_values;
pub mod filter_split;
pub mod fit;
pub mod hop_read;
pub mod flow;
pub mod imports;
pub mod lazy_retired;
pub mod list_for_one;
pub mod listens;
pub mod members;
pub mod names;
pub mod nodes;
pub mod plain_text;
pub mod typed_variables;
pub mod plugin_calls;
pub mod records;
pub mod returns;
pub mod systems;
pub mod typed_spelling;
pub mod unknown_member;
pub mod value_itself;
pub mod values;
pub mod versions;
pub mod wait_entries;
pub mod walks;
pub mod writes;
