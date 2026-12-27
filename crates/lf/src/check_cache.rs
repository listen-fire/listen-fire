//! The check cache within one command (docs/contracts/host-families.md, "The
//! check cache"): the first stretch of a text checks it, and each later
//! stretch of that text in the same command is handed the entry the first
//! handed back. The engine computes the key from each stretch's own input,
//! so a stretch whose catalog or engine changed checks as before. Nothing is
//! kept across commands: what a run stores is unchanged.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{Value as Json, json};

/// How many texts' entries one command keeps; past it, the oldest goes.
const TEXTS_KEPT: usize = 256;

/// Each text's last entry, by its source and pin, in the order kept.
static KEPT: Mutex<Vec<((String, String), Json)>> = Mutex::new(Vec::new());

/// The `checkCache` a stretch of `source` under `pin` is handed: the entry
/// kept for it in this command, or none, which asks the engine for one.
pub fn handed(source: &str, pin: &str) -> Json {
    let kept = KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match kept.iter().find(|((s, p), _)| s == source && p == pin) {
        Some((_, entry)) => json!({ "kept": entry }),
        None => json!({}),
    }
}

/// Keep the entry `done` hands back, and say how the stretch came by its check.
pub fn keep(run_id: &str, source: &str, pin: &str, done: &Json) {
    if let Some(made) = done.get("check").and_then(Json::as_str) {
        crate::log::debug(|| format!("run {run_id}: its check was {}", said(made)));
    }
    let Some(fresh) = done.get("freshCheck") else { return };
    let mut kept = KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    kept.retain(|((s, p), _)| !(s == source && p == pin));
    if kept.len() >= TEXTS_KEPT {
        kept.remove(0);
    }
    kept.push(((source.to_string(), pin.to_string()), fresh.clone()));
}

/// How a stretch came by its check, as the debug line says it.
fn said(made: &str) -> &str {
    match made {
        "cached" => "the one an earlier stretch of this command made (no check)",
        "whole" => "of the whole text",
        "stillAhead" => "of the code still ahead",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_stretch_of_the_same_text_is_handed_the_first_ones_entry() {
        assert_eq!(handed("a text only this test runs", "0.18.3"), json!({}));
        keep("r1", "a text only this test runs", "0.18.3", &json!({ "check": "whole", "freshCheck": { "key": "k" } }));
        assert_eq!(handed("a text only this test runs", "0.18.3"), json!({ "kept": { "key": "k" } }));
        assert_eq!(handed("a text only this test runs", "0.18.2"), json!({}), "another pin is another text");
        // A stretch that matched hands nothing back: the entry stands.
        keep("r1", "a text only this test runs", "0.18.3", &json!({ "check": "cached" }));
        assert_eq!(handed("a text only this test runs", "0.18.3"), json!({ "kept": { "key": "k" } }));
    }
}
