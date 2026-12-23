//! A module that runs as a Node process and is installed with npm: the forms its list entry and its
//! `lf.lock` entry share (an npm package name, an install entry, npm's `integrity` value, a Node
//! version range). Every form is checked as it is read, because each one ends up on npm's command
//! line or names a file inside the installed package.

use base64::Engine as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use semver::{Comparator, Op, Version, VersionReq};

/// A program in a folder the path names by its full path: an entry such as `.` or `node_modules/.bin` would let
/// the folder the command runs in, the project, choose the program.
pub(crate) fn on_path(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).filter(|folder| folder.is_absolute()).map(|folder| folder.join(program)).find(|candidate| candidate.is_file())
}

/// A program's `--version`, read as a version with or without a leading `v`; `Err` when it does not start. It runs
/// outside the project, so no project file is read for it.
pub(crate) fn version_of(program: &Path) -> Result<Option<Version>, std::io::Error> {
    let out = Command::new(program).arg("--version").current_dir(std::env::temp_dir()).stdin(Stdio::null()).stderr(Stdio::null()).output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(out.status.success().then(|| Version::parse(text.trim().trim_start_matches('v')).ok()).flatten())
}

/// What `lf.lock` pins for a Node module: the npm package at the entry's version, the install entry
/// inside it, npm's checksum of the package's file, and the Node versions it runs on.
#[derive(Debug, Clone, PartialEq)]
pub struct NodePin {
    pub package: String,
    pub start: String,
    pub integrity: String,
    pub engines: Engines,
}

/// npm's rules for a package name, narrowed to what a published name can be: lower case, an optional
/// scope, nothing npm's command line could read as an option, a path or a version.
pub fn is_package_name(text: &str) -> bool {
    let part = |part: &str| {
        part.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && part.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.' | '_' | '~'))
    };
    if text.len() > 214 {
        return false;
    }
    match text.strip_prefix('@') {
        Some(scoped) => matches!(scoped.split_once('/'), Some((scope, name)) if part(scope) && part(name)),
        None => part(text),
    }
}

/// The install entry is a file directly inside the package, such as `lf-external.yaml`: never a path,
/// so it cannot name a file outside the package.
pub fn is_install_entry(text: &str) -> bool {
    text.strip_suffix(".yaml").is_some_and(|stem| {
        stem.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && stem.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
    })
}

/// npm's `integrity` for a package file: `sha512-` and the base64 of a 64 byte SHA-512, in the one
/// spelling npm writes, so two equal checksums are equal as text.
pub fn is_integrity(text: &str) -> bool {
    let Some(encoded) = text.strip_prefix("sha512-") else { return false };
    let engine = base64::engine::general_purpose::STANDARD;
    engine.decode(encoded).is_ok_and(|bytes| bytes.len() == 64 && engine.encode(&bytes) == encoded)
}

/// A Node version range as a package's `engines.node` states it, such as `>=24.20.0 <25`: comparators
/// joined by spaces, alternatives by `||`. Each comparator carries its operator, because a bare version
/// means one thing to npm and another to Rust's semver. The tool reads only the lowest version a range
/// names: a package written for Node 24 is not known to break on 26, so an upper limit does not refuse a newer one.
#[derive(Debug, Clone, PartialEq)]
pub struct Engines {
    text: String,
    /// Each alternative as its lower bounds alone: a `<` or `<=` is dropped, and `^`, `~`, `=` give `>=`.
    floors: Vec<VersionReq>,
}

impl Engines {
    pub fn parse(text: &str) -> Option<Engines> {
        let floors = text
            .split("||")
            .map(|alternative| {
                let comparators: Vec<&str> = alternative.split_whitespace().collect();
                let operated = comparators.iter().all(|comparator| comparator.starts_with(['>', '<', '=', '^', '~']));
                if comparators.is_empty() || !operated {
                    return None;
                }
                let whole = VersionReq::parse(&comparators.join(", ")).ok()?;
                let lower = whole.comparators.into_iter().filter_map(floor_of).collect();
                Some(VersionReq { comparators: lower })
            })
            .collect::<Option<Vec<VersionReq>>>()?;
        Some(Engines { text: text.to_string(), floors })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether `version` is at or above the lowest version some alternative names. An alternative with
    /// no lower bound admits every version.
    pub fn admits(&self, version: &Version) -> bool {
        self.floors.iter().any(|floor| floor.matches(version))
    }
}

fn floor_of(comparator: Comparator) -> Option<Comparator> {
    match comparator.op {
        Op::Less | Op::LessEq => None,
        Op::Greater => Some(comparator),
        _ => Some(Comparator { op: Op::GreaterEq, ..comparator }),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// npm's integrity of a made up file, for tests elsewhere.
    pub(crate) fn integrity(byte: u8) -> String {
        format!("sha512-{}", base64::engine::general_purpose::STANDARD.encode([byte; 64]))
    }

    #[test]
    fn a_package_name_is_one_npm_publishes_and_nothing_its_command_line_reads_otherwise() {
        for good in ["@listen-fire/document-ai", "left-pad", "a", "@a1/b.c_d~e"] {
            assert!(is_package_name(good), "{good}");
        }
        for bad in ["", "-g", "--prefix=/", "@scope", "@scope/", "@/x", "Upper", "x@1.0.0", "../x", "x/y", "@a/b/c", ".hidden", "_x", "a b", &"a".repeat(215)] {
            assert!(!is_package_name(bad), "{bad}");
        }
    }

    #[test]
    fn an_install_entry_is_a_file_in_the_package_never_a_path() {
        for good in ["lf-external.yaml", "lf-external.ocr.yaml"] {
            assert!(is_install_entry(good), "{good}");
        }
        for bad in ["", ".yaml", "../lf-external.yaml", "x/lf-external.yaml", "/etc/x.yaml", "lf-external.yml", "lf-external", ".lf.yaml", "a b.yaml"] {
            assert!(!is_install_entry(bad), "{bad}");
        }
    }

    #[test]
    fn an_integrity_is_sha512_of_64_bytes_in_npms_spelling() {
        assert!(is_integrity(&integrity(7)));
        let sha1 = format!("sha1-{}", base64::engine::general_purpose::STANDARD.encode([7u8; 20]));
        let short = format!("sha512-{}", base64::engine::general_purpose::STANDARD.encode([7u8; 32]));
        let unpadded = integrity(7).trim_end_matches('=').to_string();
        let sha256 = format!("sha256:{}", "a".repeat(64));
        for bad in [sha1, short, unpadded, sha256, "sha512-".to_string(), format!("{} ", integrity(7))] {
            assert!(!is_integrity(&bad), "{bad}");
        }
    }

    #[test]
    fn engines_admit_every_node_at_or_above_their_floor() {
        let admits = |range: &str, version: &str| Engines::parse(range).unwrap().admits(&Version::parse(version).unwrap());
        assert!(admits(">=24.20.0 <25", "26.14.0"));
        assert!(admits(">=24.20.0 <25", "24.23.0"));
        assert!(!admits(">=24.20.0 <25", "24.19.9"));
        assert!(admits(">=24", "26.1.0"));
        assert!(admits("^22.12.0 || >=24", "22.13.0"));
        assert!(admits("^22.12.0 || >=24", "23.0.0"));
        assert!(!admits("^22.12.0 || >=24", "22.11.0"));
        assert!(!admits(">=27", "26.14.0"));
        assert!(admits("<25", "18.0.0"));
        assert!(!admits(">24.20.0", "24.20.0"));
        assert!(admits(">24.20.0", "24.20.1"));
        assert!(admits("~24.20.0", "26.0.0"));
        for bad in ["", "24", ">=24 25", "node 24", ">=x", "||", ">=24 ||"] {
            assert!(Engines::parse(bad).is_none(), "{bad}");
        }
        assert_eq!(Engines::parse(">=24.20.0 <25").unwrap().text(), ">=24.20.0 <25");
    }
}
