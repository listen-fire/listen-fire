//! Why a program does not reach its first statement: each program run once
//! straight, with what stopped it (the failure's code and, for a check, its
//! diagnostic codes), so a log can be grouped by first failure and by where
//! the source comes from.

use serde_json::Value as Json;

use crate::corpus::Program;
use crate::host::{self, Kept};
use crate::pause;

/// What stopped a run before its first statement: the failure's code, the
/// diagnostic codes a check named, and the message's first line.
fn stopped_by(done: &Json) -> String {
    let failure = done.get("thrown").or_else(|| done.pointer("/failed/error"));
    let Some(failure) = failure else {
        return format!("OTHER\t\t{}", done.to_string().chars().take(160).collect::<String>());
    };
    let code = failure["code"].as_str().unwrap_or("?");
    let message = failure["message"].as_str().unwrap_or_default();
    let mut diagnostics: Vec<&str> = message.split(|c: char| !(c.is_ascii_uppercase() || c == '_' || c.is_ascii_digit())).filter(|w| w.starts_with("MOV_")).collect();
    diagnostics.dedup();
    let first_line = message.lines().find(|l| !l.trim().is_empty() && !l.contains("failed checking")).unwrap_or_default();
    format!("{code}\t{}\t{}", diagnostics.join(","), first_line.chars().take(140).collect::<String>())
}

pub struct Verdict {
    pub name: String,
    pub reached: bool,
    pub why: String,
}

pub fn judge(program: &Program) -> Verdict {
    let input = pause::with_recording(&program.input);
    let mut kept = Kept::new(program.cancel_after);
    let driven = host::drive(&input, &mut kept);
    let reached = pause::trace_entries(&driven).iter().any(|e| e["kind"] == "statement");
    let failed = driven.done.get("thrown").is_some() || driven.done.pointer("/failed/error").is_some() || driven.done.get("begin").is_some() || driven.done.get("start").is_some();
    // A run that did reach a statement and then failed names why too, so what the host cannot answer shows.
    let why = if failed { stopped_by(&driven.done) } else { "\t\t".to_string() };
    Verdict { name: program.name.clone(), reached, why }
}
