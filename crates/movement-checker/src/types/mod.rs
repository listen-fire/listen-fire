//! The type core (PORT.md, "Type core"): value types and their fit, record
//! positions, closures, narrowing, the standard library's signatures, and
//! the typing of one expression. Every family except names, imports and
//! versions builds on it.
//!
//! - `field`: value types (`Ty`) — absence, unions, tuples, equality, fit, spelling.
//! - `position`: where a record stands (`Position`), closures, edge landings, property reads.
//! - `narrowing`: what a condition proves present.
//! - `union_walk`: what an edge off a union lands on, where its members' edges land apart.
//! - `pinned_member`: the member of a discriminated type a hop's WHERE pins.
//! - `stdlib`: built-in signatures.
//! - `infer`: `Typing`, which types an expression against a `TypeEnv`.
//! - `declared`: node declarations as schemas, and the structural comparator.
//! - `scope_env`: the `TypeEnv` the checker's scope chain answers.

pub mod declared;
pub mod event_address;
pub mod field;
pub mod infer;
pub mod list_functions;
pub mod narrowing;
pub mod pinned_member;
pub mod position;
pub mod text_functions;
pub mod scope_env;
pub mod stdlib;
pub mod union_walk;
pub mod unions;

pub use field::Ty;
pub use infer::{TypeEnv, Typing};
pub use position::{Position, PlaneType, ReturnShape, ClosureParam, ClosureType, Instance, InstanceRef};
