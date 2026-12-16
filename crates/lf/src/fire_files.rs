//! The files a `fire` passes, stored before the fired run can start. A fired run may start much later, in
//! another process, when a vendor's link has expired or its module is no longer connected, so the run is
//! handed files this host holds, never a file that still lives at a vendor. The walk is the one a park
//! uses (`park_files`); the files are fetched and stored in the firing run, one `fire` statement at a time.

use std::collections::HashMap;

use crate::documents::PutBytes;
use crate::json::{Js, Obj};
use crate::park_files::{MakesFiles, fire_arg_files};
use crate::remote::{FireFetched, SegmentAdapters};
use crate::credential_calls::CallOrigin;
use crate::wire::Hv;

pub const FILES: usize = 200;
pub const BYTES: u64 = 1_073_741_824;

/// What one `fire` may store.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub files: usize,
    pub bytes: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { files: FILES, bytes: BYTES }
    }
}

/// The first pass: every file value the arguments hold, in the order the walk meets them.
struct Found(Vec<Obj>);

impl MakesFiles for Found {
    fn file(&mut self, descriptor: Obj) -> Hv {
        self.0.push(descriptor.clone());
        Hv::of_js(&Js::Obj(descriptor))
    }
}

/// The second pass: each file value, in the same order, becomes what was stored for it.
struct Swap {
    stored: std::vec::IntoIter<Obj>,
    ran_out: bool,
}

impl MakesFiles for Swap {
    fn file(&mut self, descriptor: Obj) -> Hv {
        match self.stored.next() {
            Some(stored) => Hv::of_js(&Js::Obj(stored)),
            None => {
                self.ran_out = true;
                Hv::of_js(&Js::Obj(descriptor))
            }
        }
    }
}

fn refused(name: &str, why: impl std::fmt::Display) -> String {
    format!("fire cannot pass the file \"{name}\": {why}")
}

/// What a fire's storing has done so far.
struct Tally {
    files: usize,
    bytes: u64,
}

/// `args` (a fired run's arguments, as a run keeps them) with each file that lives at a vendor stored and
/// replaced by the descriptor of its stored copy; a file the host holds is passed as it is. Any failure fails
/// the whole fire: the files stored before it are left to the collector.
pub async fn stored_for_fire(adapters: &SegmentAdapters<'_>, args: &[Js], limits: Limits) -> Result<Vec<Js>, String> {
    let mut walked: Vec<Hv> = args.iter().map(Hv::of_js).collect();
    let mut found = Found(Vec::new());
    fire_arg_files(&mut found, &mut walked);
    if found.0.is_empty() {
        return Ok(args.to_vec());
    }
    let CallOrigin::Run(in_run) = adapters.origin() else {
        return Err("fire stores its file arguments inside the run that fires".into());
    };
    let tenant = adapters.externals().tenant;
    let mut tally = Tally { files: 0, bytes: 0 };
    // One file named twice in the arguments is stored once.
    let mut stored_already: HashMap<String, Obj> = HashMap::new();
    let mut stored = Vec::with_capacity(found.0.len());
    for descriptor in &found.0 {
        let key = Js::Obj(descriptor.clone()).to_json();
        if let Some(stored_before) = stored_already.get(&key) {
            stored.push(stored_before.clone());
            continue;
        }
        let name = descriptor.get("name").and_then(Js::as_str).unwrap_or("file");
        let made = match adapters.fetch_for_fire(descriptor).await.map_err(|why| refused(name, why))? {
            FireFetched::Held(held) => held,
            FireFetched::Copy(copy) => {
                let size = match copy.get("size") {
                    Some(Js::Num(n)) => n.as_u64().unwrap_or_default(),
                    _ => 0,
                };
                counted(&mut tally, name, size, limits)?;
                copy
            }
            FireFetched::Bytes { name, bytes, content_type } => {
                counted(&mut tally, &name, bytes.len() as u64, limits)?;
                let content_type = content_type.unwrap_or_else(|| "application/octet-stream".into());
                let put = PutBytes { tenant, name: &name, content_type: &content_type, run: Some(in_run.id), bytes: &bytes };
                in_run.documents.put_bytes(put).map_err(|e| refused(&name, format!("it could not be stored ({e})")))?
            }
        };
        stored_already.insert(key, made.clone());
        stored.push(made);
    }
    let mut swap = Swap { stored: stored.into_iter(), ran_out: false };
    fire_arg_files(&mut swap, &mut walked);
    if swap.ran_out || swap.stored.next().is_some() {
        return Err("fire found a different set of files the second time it walked its arguments".into());
    }
    Ok(walked.iter().map(Hv::js).collect())
}

fn counted(tally: &mut Tally, name: &str, size: u64, limits: Limits) -> Result<(), String> {
    if tally.files + 1 > limits.files {
        return Err(refused(name, format!("a fire passes at most {} files that are stored for it", limits.files)));
    }
    let would_hold = tally.bytes.saturating_add(size);
    if would_hold > limits.bytes {
        return Err(refused(name, format!("a fire passes at most {} bytes of files that are stored for it, and with this one it would pass {would_hold}", limits.bytes)));
    }
    tally.files += 1;
    tally.bytes = would_hold;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::obj;

    fn vendor_file(handle: &str) -> Js {
        Js::Obj(obj! { "__brand" => Js::str("FileRef"), "name" => Js::str(format!("{handle}.txt")), "source" => Js::Obj(obj! { "adapterType" => Js::str("vendor"), "handle" => Js::str(handle) }) })
    }

    fn arg_holding(files: &[Js]) -> Js {
        let items: Vec<Js> = files.iter().map(|file| Js::Obj(obj! { "kind" => Js::str("recordValue"), "value" => Js::Obj(obj! { "kind" => Js::str("file"), "file" => file.clone() }) })).collect();
        Js::Obj(obj! { "kind" => Js::str("tuple"), "slots" => Js::Arr(items) })
    }

    #[test]
    fn the_walk_finds_each_file_value_in_order_and_the_swap_puts_back_what_was_stored_for_it() {
        let args = [arg_holding(&[vendor_file("a"), vendor_file("b")]), Js::Obj(obj! { "kind" => Js::str("value"), "value" => vendor_file("data-not-a-file") })];
        let mut walked: Vec<Hv> = args.iter().map(Hv::of_js).collect();
        let mut found = Found(Vec::new());
        fire_arg_files(&mut found, &mut walked);
        let names: Vec<_> = found.0.iter().map(|d| d.get("name").and_then(Js::as_str).unwrap().to_string()).collect();
        assert_eq!(names, ["a.txt", "b.txt"], "a file shaped value among data is data, and is not walked");

        let stored: Vec<Obj> = ["one", "two"].iter().map(|id| obj! { "__brand" => Js::str("FileRef"), "name" => Js::str(*id), "source" => Js::Obj(obj! { "store" => Js::str("document"), "objectUri" => Js::str(*id) }) }).collect();
        let mut swap = Swap { stored: stored.into_iter(), ran_out: false };
        fire_arg_files(&mut swap, &mut walked);
        assert!(!swap.ran_out && swap.stored.next().is_none());
        let after = walked.iter().map(Hv::js).collect::<Vec<_>>();
        let text = after[0].to_json();
        assert!(text.contains(r#""objectUri":"one""#) && text.contains(r#""objectUri":"two""#) && !text.contains("vendor"), "{text}");
        assert_eq!(after[1], args[1], "the data beside them is as it was");
    }

    #[test]
    fn a_file_over_the_files_bound_or_the_bytes_bound_is_refused_by_name_and_counts_nothing() {
        let limits = Limits { files: 2, bytes: 10 };
        let mut tally = Tally { files: 0, bytes: 0 };
        counted(&mut tally, "a.txt", 4, limits).unwrap();
        counted(&mut tally, "b.txt", 6, limits).unwrap();
        let third = counted(&mut tally, "c.txt", 0, limits).unwrap_err();
        assert_eq!(third, "fire cannot pass the file \"c.txt\": a fire passes at most 2 files that are stored for it");
        let mut tally = Tally { files: 0, bytes: 5 };
        let over = counted(&mut tally, "d.txt", 6, limits).unwrap_err();
        assert_eq!(over, "fire cannot pass the file \"d.txt\": a fire passes at most 10 bytes of files that are stored for it, and with this one it would pass 11");
        assert_eq!((tally.files, tally.bytes), (0, 5));
        assert_eq!(Limits::default(), Limits { files: 200, bytes: 1_073_741_824 });
    }
}
