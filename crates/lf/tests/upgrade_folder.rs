//! `listen-fire upgrade` over a project folder: an `lf.yaml` pinning an
//! older release, and movements that import each other. `lib.mvt` has only
//! rewrites that keep the meaning (applied unasked); `main.mvt` imports it
//! and has one that waits for `--all` (a list's length written as text's).
//! The pin moves only when every file validates clean under this release.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const LIB: &str = "export function shout(t: <text>) {\n  return LOWER(t)\n}\n";
const LIB_AFTER: &str = "export function shout(t: <text>) {\n  return Text.lower(t)\n}\n";
const MAIN: &str = "import { shout } from \"lib\"\nfunction go(t: <text>, ys: <text[]>) {\n  n = Text.length(ys)\n  return shout(t)\n}\n";
const MAIN_AFTER: &str = "import { shout } from \"lib\"\nfunction go(t: <text>, ys: <text[]>) {\n  n = count(ys)\n  return shout(t)\n}\n";
const OLD_PIN: &str = "0.15.3";

/// A folder removed when dropped.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// A project made by `listen-fire init` under a folder named `name`,
/// pinned at `OLD_PIN`, holding `files` (name, text) in its movements
/// folder; and this release's pin.
fn project(name: &str, files: &[(&str, &str)]) -> (Folder, PathBuf, String) {
    let dir = Folder(std::env::temp_dir().join(format!("lf-upgrade-folder-{name}-{}", std::process::id())));
    std::fs::remove_dir_all(&dir.0).ok();
    let root = dir.0.join("up");
    assert!(lf().arg("init").arg(&root).output().unwrap().status.success());
    std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
    let lf_yaml = std::fs::read_to_string(root.join("lf.yaml")).unwrap();
    let current = lf_yaml.lines().find_map(|line| line.strip_prefix("engine: ")).expect("init pins the engine").to_string();
    std::fs::write(root.join("lf.yaml"), lf_yaml.replace(&format!("engine: {current}"), &format!("engine: {OLD_PIN}"))).unwrap();
    for (name, text) in files {
        std::fs::write(root.join("movements").join(name), text).unwrap();
    }
    (dir, root, current)
}

fn lf() -> Command {
    Command::new(env!("CARGO_BIN_EXE_listen-fire"))
}

fn upgrade(root: &Path, all: bool) -> (i32, String) {
    let mut command = lf();
    command.current_dir(root).arg("upgrade");
    if all {
        command.arg("--all");
    }
    let Output { status, stdout, stderr } = command.output().unwrap();
    (status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&stdout), String::from_utf8_lossy(&stderr)))
}

fn read(root: &Path, name: &str) -> String {
    std::fs::read_to_string(root.join("movements").join(name)).unwrap()
}

fn pin(root: &Path) -> String {
    std::fs::read_to_string(root.join("lf.yaml")).unwrap().lines().find_map(|line| line.strip_prefix("engine: ")).unwrap().to_string()
}

/// Plain `upgrade` rewrites the file whose rewrites keep the meaning,
/// leaves the one that waits for `--all`, holds the pin and says why;
/// `--all` then rewrites it too and moves the pin.
#[test]
fn upgrade_rewrites_what_it_may_and_holds_the_pin_until_all() {
    let (_dir, root, current) = project("held", &[("lib.mvt", LIB), ("main.mvt", MAIN)]);
    let (code, said) = upgrade(&root, false);
    assert_eq!(code, 1, "{said}");
    assert_eq!(read(&root, "lib.mvt"), LIB_AFTER, "{said}");
    assert_eq!(read(&root, "main.mvt"), MAIN, "{said}");
    assert_eq!(pin(&root), OLD_PIN, "{said}");
    assert!(said.contains("movements/main.mvt:3:7 error MOV_BUILTIN_ARG_TYPE `Text.length` takes text; a list's length is `count(ys)`"), "{said}");
    assert!(said.contains("fix (not applied, may change meaning; --all applies it): \"count\""), "{said}");
    assert!(said.contains(&format!("lf.yaml: engine: left at {OLD_PIN} until the 1 remaining diagnostic(s) are fixed")), "{said}");
    assert!(said.contains("2 file(s), 1 rewritten, 1 left to change by hand"), "{said}");

    let (code, said) = upgrade(&root, true);
    assert_eq!(code, 0, "{said}");
    assert_eq!(read(&root, "main.mvt"), MAIN_AFTER, "{said}");
    assert_eq!(read(&root, "lib.mvt"), LIB_AFTER, "{said}");
    assert_eq!(pin(&root), current, "{said}");
    assert!(said.contains(&format!("lf.yaml: engine: {current} (was {OLD_PIN})")), "{said}");
}

/// `--all` over the whole folder at once: both files rewritten, the pin
/// moved, in one run.
#[test]
fn upgrade_all_rewrites_every_file_and_moves_the_pin() {
    let (_dir, root, current) = project("all", &[("lib.mvt", LIB), ("main.mvt", MAIN)]);
    let (code, said) = upgrade(&root, true);
    assert_eq!(code, 0, "{said}");
    assert_eq!((read(&root, "lib.mvt"), read(&root, "main.mvt")), (LIB_AFTER.to_string(), MAIN_AFTER.to_string()), "{said}");
    assert_eq!(pin(&root), current, "{said}");
    assert!(said.contains("2 file(s), 2 rewritten, 0 left to change by hand"), "{said}");
}

/// A file with an error no rewrite fixes holds the pin under `--all` too;
/// the rest is rewritten.
#[test]
fn an_error_no_rewrite_fixes_holds_the_pin_under_all() {
    let broken = "import { shout } from \"lib\"\nfunction odd(t: <text>) {\n  return nosuch(shout(t))\n}\n";
    let (_dir, root, _) = project("broken", &[("lib.mvt", LIB), ("main.mvt", MAIN), ("odd.mvt", broken)]);
    let (code, said) = upgrade(&root, true);
    assert_eq!(code, 1, "{said}");
    assert_eq!((read(&root, "lib.mvt"), read(&root, "main.mvt"), read(&root, "odd.mvt")), (LIB_AFTER.to_string(), MAIN_AFTER.to_string(), broken.to_string()), "{said}");
    assert_eq!(pin(&root), OLD_PIN, "{said}");
    assert!(said.contains("movements/odd.mvt:3:10 error MOV_FUNCTION_UNKNOWN"), "{said}");
    assert!(said.contains(&format!("lf.yaml: engine: left at {OLD_PIN} until the 1 remaining diagnostic(s) are fixed")), "{said}");
}
