//! The names of the files interface, and a stand-in for the host's side of it. A component that
//! moves files imports `lf:module/call-files`, whose `put` and `read` take the call's handle. The
//! host does not serve files yet: both functions close the stream they were given and answer
//! `NOT_SERVED`, so a module that calls them is told so rather than left waiting.

use wasmtime::component::{Accessor, Linker, Resource, StreamReader};

use super::Guest;
use super::state::CallCtx;

pub(crate) const CALL_FILES: &str = "lf:module/call-files@0.1.0";

/// What `put` and `read` answer until the host lends files.
pub const NOT_SERVED: &str = "listen-fire does not serve files yet";

pub(crate) fn link(linker: &mut Linker<Guest>) -> wasmtime::Result<()> {
    let mut files = linker.instance(CALL_FILES)?;
    files.func_wrap_concurrent(
        "put",
        |accessor: &Accessor<Guest>, (_cx, _name, _content_type, _size, mut body): (Resource<CallCtx>, String, String, Option<u64>, StreamReader<u8>)| {
            Box::pin(async move {
                // An unclosed reader leaves the module's writer waiting for ever.
                body.close_with(accessor)?;
                wasmtime::Result::Ok((Err::<String, String>(NOT_SERVED.to_owned()),))
            })
        },
    )?;
    files.func_wrap_concurrent("read", |_accessor: &Accessor<Guest>, (_cx, _file): (Resource<CallCtx>, String)| {
        Box::pin(async move { wasmtime::Result::Ok((Err::<StreamReader<u8>, String>(NOT_SERVED.to_owned()),)) })
    })?;
    Ok(())
}
