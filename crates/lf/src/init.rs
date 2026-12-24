//! `listen-fire init [dir]`: scaffold a starter project (lf.yaml, the movements and
//! externals folders, and one movement that checks clean with no external and
//! runs with `listen-fire run hello`).
//! Existing files are never overwritten; a re-run reports what it made.

use std::fs;
use std::io::Write;
use std::path::Path;

use movement_parser::version::LANGUAGE_VERSION;

use crate::movements_slot::{self, WriteError, Written};

const STARTER_MOVEMENT: &str = r#"# A movement is a program the host runs when something happens. This one runs
# when you ask: `listen-fire run hello`. `manual` and `cron` are the host's own, so they
# need no import; to run on a schedule instead, write
#
#   listen to cron-[t:Ticks WHERE t.Schedule == "0 9 * * 1"]-> fire hello
#
# (and type the parameter `<cron-[:Ticks]->>`). To react to a system's events,
# add its module (`listen-fire add @lf/attio`) and connect it by name:
#
#   crm = connect `@lf/attio` using acme
#   listen to crm-[:Companies]->-[c:Changes WHERE c.Kind == "created"]-> fire greet
function hello(run: <manual-[:Invocations]->>) {
  return "Hello, ${run.`Run by (name)`}!"
}

listen to manual-[:Invocations]-> fire hello
"#;

const PROJECT_TAIL: &str = "# Who presses run on this machine (a manual run's `Run by (name)` and `Run by (email)`).
# Defaults to the OS user; LF_USER and LF_USER_EMAIL override.
# user: { name: Your Name, email: you@example.com }
# Where this listen-fire is reached from outside; a module's page or link and a webhook's door are
# under it. Defaults to where `listen-fire serve` listens.
# publicUrl: https://lf.example.com
";

/// What a project keeps out of version control: run state, and credentials.
const FOLDERS: [&str; 2] = [".lf", "externals"];

const IGNORED: &[&str] = &[".lf/", "secrets.yaml", ".env", ".env.*"];

/// What `scaffold` did.
#[derive(Debug)]
enum Scaffolded {
    /// What it made, and the lines saying what it left alone, in the order it met them.
    Made { made: Vec<String>, notes: Vec<String> },
    /// The movements module holds the files read-only: the refusal, with nothing else made.
    Refused(String),
}

pub fn run(dir: &Path, out: &mut impl Write) -> Result<i32, String> {
    let (made, notes) = match scaffold(dir)? {
        Scaffolded::Made { made, notes } => (made, notes),
        Scaffolded::Refused(refusal) => {
            eprintln!("listen-fire: {refusal}");
            return Ok(2);
        }
    };
    let line = if made.is_empty() { "already a project".to_string() } else { format!("made {}", made.join(", ")) };
    writeln!(out, "{line}").map_err(|e| e.to_string())?;
    for note in notes {
        writeln!(out, "{note}").map_err(|e| e.to_string())?;
    }
    Ok(0)
}

/// What `ensure_ignored` did to `.gitignore`.
#[derive(Debug, PartialEq)]
pub(crate) enum Ignoring {
    /// The entries it added; none when every one was there.
    Added(Vec<String>),
    /// It changed nothing: the line for the caller to print, saying why.
    LeftAlone(String),
}

/// Appends each entry `.gitignore` lacks, creating the file when absent.
/// A `.gitignore` that is a link, or that cannot be read or written, is left as it is: a cloned
/// project may link it to a file elsewhere, and writing back what could not be read loses it.
/// It is only a convenience, so it never fails the command that asked for it.
pub(crate) fn ensure_ignored(root: &Path, entries: &[&str]) -> Ignoring {
    let gitignore = root.join(".gitignore");
    let left_alone = |why: String| Ignoring::LeftAlone(format!(".gitignore was not changed ({why}). Add {} to it yourself.", entries.join(", ")));
    let existing = match fs::symlink_metadata(&gitignore) {
        Ok(meta) if meta.file_type().is_symlink() => return left_alone("it is a link".into()),
        Ok(_) => match fs::read_to_string(&gitignore) {
            Ok(text) => Some(text),
            Err(e) => return left_alone(e.to_string()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return left_alone(e.to_string()),
    };
    let text = existing.as_deref().unwrap_or_default();
    let present: Vec<&str> = text.lines().map(str::trim).collect();
    let missing: Vec<&str> = entries.iter().copied().filter(|entry| !present.contains(entry) && !present.contains(&entry.trim_end_matches('/'))).collect();
    if missing.is_empty() {
        return Ignoring::Added(Vec::new());
    }
    let lead = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
    let appended = format!("{text}{lead}{}\n", missing.join("\n"));
    let written = match existing {
        Some(_) => fs::write(&gitignore, appended),
        // Created new, so a link put there since it was looked at is not followed.
        None => fs::OpenOptions::new().write(true).create_new(true).open(&gitignore).and_then(|mut file| file.write_all(appended.as_bytes())),
    };
    match written {
        Ok(()) => Ignoring::Added(missing.iter().map(|entry| entry.to_string()).collect()),
        Err(e) => left_alone(e.to_string()),
    }
}

fn scaffold(root: &Path) -> Result<Scaffolded, String> {
    let mut made = Vec::new();
    let mut notes = Vec::new();
    // Loading the project (below) makes `.lf`, so what was there is noted first.
    let had: Vec<bool> = FOLDERS.iter().map(|folder| root.join(folder).exists()).collect();
    let write = |relative: &str, content: &str, made: &mut Vec<String>| -> Result<(), String> {
        let path = root.join(relative);
        // A link counts as there, dangling or not: writing through one would make or fill a file elsewhere.
        if fs::symlink_metadata(&path).is_ok() {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut file| file.write_all(content.as_bytes()))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        made.push(relative.to_string());
        Ok(())
    };
    fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let project_file = format!("engine: {LANGUAGE_VERSION}\nmovements: movements\nexternals: externals\n{PROJECT_TAIL}");
    write("lf.yaml", &project_file, &mut made)?;
    // A project that names a movements module keeps its files there; otherwise they are this folder's.
    if crate::project::named_core_module(root, "movements").is_some() {
        let project = crate::project::load_project(root)?;
        let store = movements_slot::of_project(&project, &std::env::vars().collect::<Vec<_>>())?;
        match store.write("hello.mvt", STARTER_MOVEMENT, None) {
            Ok(Written::Written { .. }) => made.push("movements/hello.mvt".to_string()),
            // Already there, as when the file exists on disk.
            Ok(Written::Conflict { .. }) => {}
            Err(refused @ WriteError::ReadOnly { .. }) => return Ok(Scaffolded::Refused(refused.refusal())),
            Err(WriteError::Failed(message)) => return Err(message),
        }
    } else if fs::symlink_metadata(root.join("movements")).is_ok_and(|meta| meta.file_type().is_symlink()) {
        // Creating a file inside a linked folder would write where the link points, which may be outside the project.
        notes.push("movements/ is a link, so the example program was not written.".to_string());
    } else {
        write("movements/hello.mvt", STARTER_MOVEMENT, &mut made)?;
    }
    for (folder, had) in FOLDERS.iter().zip(had) {
        let path = root.join(folder);
        if !had {
            fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            made.push(format!("{folder}/"));
        }
    }
    match ensure_ignored(root, IGNORED) {
        Ignoring::Added(added) => {
            if !added.is_empty() {
                made.push(format!(".gitignore entries {}", added.join(" ")));
            }
        }
        Ignoring::LeftAlone(note) => notes.push(note),
    }
    Ok(Scaffolded::Made { made, notes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(root: &Path) -> Vec<String> {
        match scaffold(root).unwrap() {
            Scaffolded::Made { made, .. } => made,
            Scaffolded::Refused(refusal) => panic!("{refusal}"),
        }
    }

    #[test]
    fn a_fresh_folder_becomes_a_project_and_a_second_run_changes_nothing() {
        let root = std::env::temp_dir().join(format!("lf-init-{}", uuid::Uuid::new_v4())).join("nested");
        assert!(!made(&root).is_empty());
        let project = crate::project::load_project(&root).unwrap();
        assert_eq!(project.engine, LANGUAGE_VERSION);
        let ignored = fs::read_to_string(root.join(".gitignore")).unwrap();
        assert!(ignored.lines().any(|l| l == ".lf/") && ignored.lines().any(|l| l == "secrets.yaml"));
        assert!(made(&root).is_empty());
        fs::remove_dir_all(root.parent().unwrap()).ok();
    }

    #[test]
    fn the_starter_shows_a_module_added_from_the_list_and_connected_by_its_name() {
        assert!(STARTER_MOVEMENT.contains("#   crm = connect `@lf/attio` using acme\n"), "{STARTER_MOVEMENT}");
        assert!(STARTER_MOVEMENT.contains("add its module (`listen-fire add @lf/attio`)"), "{STARTER_MOVEMENT}");
        assert!(!STARTER_MOVEMENT.contains("externals/"), "{STARTER_MOVEMENT}");
    }

    #[cfg(unix)]
    const LINKED_NOTE: &str = ".gitignore was not changed (it is a link). Add lf-modules/ to it yourself.";

    #[cfg(unix)]
    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lf-init-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn a_planted_link_at_gitignore_to_a_file_that_is_not_text_leaves_it_byte_for_byte() {
        let root = temp_dir();
        let outside = temp_dir().join("photo.bin");
        let bytes: &[u8] = &[0xff, 0xfe, 0x00, 0x9f, b'x', 0xc3];
        fs::write(&outside, bytes).unwrap();
        std::os::unix::fs::symlink(&outside, root.join(".gitignore")).unwrap();
        assert_eq!(ensure_ignored(&root, &["lf-modules/"]), Ignoring::LeftAlone(LINKED_NOTE.into()));
        assert_eq!(fs::read(&outside).unwrap(), bytes);
    }

    #[cfg(unix)]
    #[test]
    fn a_planted_link_at_gitignore_to_a_text_file_leaves_it_alone() {
        let root = temp_dir();
        let outside = temp_dir().join("notes.txt");
        fs::write(&outside, "mine\n").unwrap();
        std::os::unix::fs::symlink(&outside, root.join(".gitignore")).unwrap();
        assert_eq!(ensure_ignored(&root, &["lf-modules/"]), Ignoring::LeftAlone(LINKED_NOTE.into()));
        assert_eq!(fs::read_to_string(&outside).unwrap(), "mine\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_planted_dangling_link_at_gitignore_creates_nothing_at_its_target() {
        let root = temp_dir();
        let outside = temp_dir().join("not-there");
        std::os::unix::fs::symlink(&outside, root.join(".gitignore")).unwrap();
        assert_eq!(ensure_ignored(&root, &["lf-modules/"]), Ignoring::LeftAlone(LINKED_NOTE.into()));
        assert!(!outside.exists());
    }

    #[test]
    fn a_gitignore_that_is_not_text_is_left_alone_and_the_note_says_why() {
        let root = std::env::temp_dir().join(format!("lf-init-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let bytes: &[u8] = &[0xff, 0xfe, b'\n'];
        fs::write(root.join(".gitignore"), bytes).unwrap();
        let Ignoring::LeftAlone(note) = ensure_ignored(&root, &["lf-modules/"]) else { panic!("expected the file left alone") };
        assert!(note.starts_with(".gitignore was not changed (") && note.ends_with("). Add lf-modules/ to it yourself."), "{note}");
        assert_eq!(fs::read(root.join(".gitignore")).unwrap(), bytes);
    }

    #[cfg(unix)]
    #[test]
    fn init_over_a_linked_movements_folder_writes_nothing_behind_the_link_and_says_so() {
        let root = temp_dir();
        let outside = temp_dir();
        std::os::unix::fs::symlink(&outside, root.join("movements")).unwrap();
        let mut out = Vec::new();
        assert_eq!(run(&root, &mut out).unwrap(), 0);
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("\nmovements/ is a link, so the example program was not written.\n"), "{out}");
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "nothing made behind the link");
        assert!(!out.contains("movements/hello.mvt"), "{out}");
    }

    #[cfg(unix)]
    #[test]
    fn init_over_a_linked_gitignore_and_movement_prints_the_note_and_writes_nothing_through_them() {
        let root = temp_dir();
        let outside = temp_dir();
        std::os::unix::fs::symlink(outside.join("ignore"), root.join(".gitignore")).unwrap();
        fs::create_dir_all(root.join("movements")).unwrap();
        std::os::unix::fs::symlink(outside.join("hello"), root.join("movements/hello.mvt")).unwrap();
        let mut out = Vec::new();
        assert_eq!(run(&root, &mut out).unwrap(), 0);
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("\n.gitignore was not changed (it is a link). Add .lf/, secrets.yaml, .env, .env.* to it yourself.\n"), "{out}");
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "nothing made behind either link");
    }
}
