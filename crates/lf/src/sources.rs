//! The project's movement files, as the movements slot's module answers
//! them (crate::movements_slot): by default every `.mvt` under the movements
//! folder, entries in sorted order, folders walked depth first.

use std::path::PathBuf;
use std::rc::Rc;

use movement_parser::ast::Program;

use crate::check::ParseError;
use crate::project::Project;

pub const MOVEMENT_EXTENSION: &str = ".mvt";

#[derive(Debug, Clone)]
pub struct MovementFile {
    /// The path an import names: relative to the movements folder, no extension.
    pub name: String,
    /// Where it is on disk; under a served module, where it would be.
    pub path: PathBuf,
    pub source: String,
    /// The version the movements module answered it at.
    pub version: Option<String>,
}

/// One movement file's text read once: its program. A set refreshed keeps the parse of each file whose text did not
/// change (`Parsed::each`), so a refresh parses only what moved.
pub struct Parsed {
    /// The file's name, as an import names it.
    pub name: String,
    pub path: PathBuf,
    /// The text it was read from.
    source: String,
    pub program: Result<Program, ParseError>,
}

impl Parsed {
    pub fn of(file: &MovementFile) -> Parsed {
        let program = crate::check::parse(&file.source);
        Parsed { name: file.name.clone(), path: file.path.clone(), source: file.source.clone(), program }
    }

    /// The text the file was read from.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Each file read, in order: `held`'s reading of a file kept while its
    /// name and text are the ones it was read from.
    pub fn each(files: &[MovementFile], held: &[Rc<Parsed>]) -> Vec<Rc<Parsed>> {
        files
            .iter()
            .map(|file| match held.iter().find(|p| p.name == file.name && p.source == file.source) {
                Some(kept) => kept.clone(),
                None => Rc::new(Parsed::of(file)),
            })
            .collect()
    }
}

pub fn scan_movements(project: &Project) -> Result<Vec<MovementFile>, String> {
    scan_movements_with(project, &std::env::vars().collect::<Vec<_>>())
}

/// `scan_movements` under `env`: where a movements module's own settings may come from.
pub fn scan_movements_with(project: &Project, env: &[(String, String)]) -> Result<Vec<MovementFile>, String> {
    crate::movements_slot::of_project(project, env)?.files(&project.movements_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, source: &str) -> MovementFile {
        MovementFile { name: name.into(), path: PathBuf::from(format!("{name}.mvt")), source: source.into(), version: None }
    }

    #[test]
    fn a_file_whose_text_is_unchanged_keeps_its_parse() {
        let hello = "import { bell } from adapters\nb = connect bell\nfunction hello() {\n  return \"v1\"\n}\nlisten to b-[:Rings]-> fire hello\n";
        // With no catalog each listen is read, and named as planned for nothing.
        let read = |parsed: &[Rc<Parsed>]| crate::routing::listens_across(parsed, &crate::json::Js::Null).unwatched;
        let held = Parsed::each(&[file("hello", hello), file("other", hello.replace("hello", "other").as_str())], &[]);
        assert_eq!(read(&held).len(), 2, "each file's listen is read");
        let again = Parsed::each(&[file("hello", hello), file("other", "function other(")], &held);
        assert!(Rc::ptr_eq(&again[0], &held[0]), "the unchanged file is not parsed again");
        assert!(!Rc::ptr_eq(&again[1], &held[1]), "the changed one is");
        assert!(again[1].program.is_err() && read(&again).len() == 1, "a file that does not parse routes nothing");
        let moved = Parsed::each(&[file("renamed", hello)], &held);
        assert!(!Rc::ptr_eq(&moved[0], &held[0]) && read(&moved)[0].starts_with("renamed.mvt:"), "a parse is kept by its file and its text");
    }
}
