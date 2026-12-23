//! A run never fails because of what it returned: a value that would take the
//! segment's result past its size limit (`MOVEMENT_MAX_RESULT_BYTES`) is left
//! out, the run completes, and its history says why.
//!
//! `LF_BIN` names the binary to drive, as in apps/cli's tests.

use std::path::PathBuf;
use std::process::Command;

fn binary() -> String {
    std::env::var("LF_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_listen-fire").to_string())
}

/// A project whose function `b` returns 2^12 copies of a 30 character text,
/// built by holding the same list twice at each level: about 130 KB written
/// out.
fn project() -> PathBuf {
    let root = std::env::temp_dir().join(format!("lf-returned-size-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&root);
    assert!(Command::new(binary()).arg("init").arg(&root).output().unwrap().status.success());
    std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
    let levels = vec!["1"; 12].join(",");
    let movement = format!(
        "function b(run: <manual-[:Invocations]->>) {{\n  x = reduce([{levels}], (acc, i) => {{ return [acc, acc] }}, \"{}\")\n  return x\n}}\nlisten to manual-[:Invocations]-> fire b\n",
        "x".repeat(30)
    );
    std::fs::write(root.join("movements/b.mvt"), movement).unwrap();
    root
}

fn lf(dir: &PathBuf, script: &str) -> (Option<i32>, String) {
    let out = Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .arg(binary())
        .current_dir(dir)
        .env("MOVEMENT_MAX_RESULT_BYTES", "50000")
        .output()
        .unwrap();
    (out.status.code(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn a_returned_value_larger_than_the_result_may_be_is_recorded_unwritable_and_the_run_completes() {
    let dir = project();
    let reason = "a value that makes the result larger than its limit of 50000 bytes can not be handed to the host";
    let (code, said) = lf(&dir, "exec \"$0\" run b --ephemeral");
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains("completed"), "{said}");
    assert!(said.contains(&format!("returned a value listen-fire cannot record: {reason}")), "{said}");
    assert!(!said.contains("MOVENG_LIMIT_RESULT_SIZE"), "{said}");
    // The run kept in the project's history says the same.
    let (code, said) = lf(&dir, "\"$0\" run b >/dev/null && \"$0\" runs show \"$(\"$0\" runs | head -1 | cut -d' ' -f1)\"");
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains(reason), "{said}");
}
