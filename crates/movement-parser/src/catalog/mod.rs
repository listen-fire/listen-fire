//! The catalog the checker consults: the schema types, a snapshot's lookups
//! (`fromCatalogSnapshot`), and the pure catalog helpers — ported from
//! lf-platform's packages/legacy-lang/checker/catalog.ts and service/snapshot.ts, proven
//! against them by checker/__test__/catalog_differential.unit.test.ts.

pub mod helpers;
pub mod packages;
pub mod plugin_signature;
pub mod query;
pub mod snapshot;
pub mod types;
pub mod written_type;

#[cfg(test)]
mod tests;
