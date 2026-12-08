//! What the kit found, as text for the author and as `kit-report.json`.

use crate::json::Js;
use crate::obj;

use super::coverage::{Count, Coverage};

pub struct Report {
    pub module: String,
    /// Where `kit-report.json` is written.
    pub written_to: String,
    pub coverage: Coverage,
    pub passes: Vec<PassReport>,
}

pub struct PassReport {
    /// `clean`, or the trouble the pass caused.
    pub pass: String,
    pub programs: Vec<ProgramReport>,
}

pub struct ProgramReport {
    pub program: String,
    /// `None` when the program never ran.
    pub run_id: Option<String>,
    pub failures: Vec<String>,
    pub note: Option<String>,
}

const LABEL_WIDTH: usize = 21;

impl PassReport {
    fn label(&self) -> String {
        match self.pass.as_str() {
            "clean" => "clean run".into(),
            other => other.replace('-', " "),
        }
    }

    fn ok(&self) -> bool {
        self.programs.iter().all(|p| p.failures.is_empty())
    }
}

fn count(count: &Count) -> Js {
    Js::Obj(obj! { "done" => Js::Num(count.done.into()), "of" => Js::Num(count.of.into()) })
}

fn text_or_null(text: Option<&String>) -> Js {
    text.map_or(Js::Null, Js::str)
}

impl Report {
    pub fn failure_count(&self) -> usize {
        self.coverage.failures.len() + self.passes.iter().flat_map(|p| &p.programs).map(|p| p.failures.len()).sum::<usize>()
    }

    pub fn ok(&self) -> bool {
        self.failure_count() == 0
    }

    pub fn to_text(&self) -> String {
        let line = |label: &str, value: &str| format!("{label:<LABEL_WIDTH$}{value}\n");
        let mut out = format!("{} tested by listen-fire {}\n\n", self.module, env!("CARGO_PKG_VERSION"));
        let c = &self.coverage;
        out.push_str(&line("covered", &format!("{} of {} collections, {} of {} links, {} of {} creates", c.collections.done, c.collections.of, c.links.done, c.links.of, c.writes.done, c.writes.of)));
        for failure in &c.failures {
            out.push_str(&format!("  FAIL  {failure}\n"));
        }
        for pass in &self.passes {
            let passed = pass.programs.iter().filter(|p| p.failures.is_empty()).count();
            let value = if pass.ok() { "pass".to_string() } else { format!("{passed} of {} programs pass", pass.programs.len()) };
            out.push_str(&line(&pass.label(), &value));
            for program in &pass.programs {
                for failure in &program.failures {
                    out.push_str(&format!("  FAIL  {}: {failure}\n", program.program));
                }
            }
        }
        let failures = match self.failure_count() {
            0 => "no failures".to_string(),
            1 => "1 failure".to_string(),
            n => format!("{n} failures"),
        };
        out.push_str(&format!("\n{failures}. Report written to {}\n", self.written_to));
        out
    }

    pub fn to_json(&self) -> Js {
        let c = &self.coverage;
        let passes = self
            .passes
            .iter()
            .map(|pass| {
                let programs = pass
                    .programs
                    .iter()
                    .map(|p| {
                        Js::Obj(obj! {
                            "program" => Js::str(&p.program),
                            "runId" => text_or_null(p.run_id.as_ref()),
                            "ok" => Js::Bool(p.failures.is_empty()),
                            "failures" => Js::strings(&p.failures),
                            "note" => text_or_null(p.note.as_ref()),
                        })
                    })
                    .collect();
                Js::Obj(obj! { "pass" => Js::str(&pass.pass), "programs" => Js::Arr(programs) })
            })
            .collect();
        Js::Obj(obj! {
            "module" => Js::str(&self.module),
            "listenFire" => Js::str(env!("CARGO_PKG_VERSION")),
            "ok" => Js::Bool(self.ok()),
            "failureCount" => Js::Num(self.failure_count().into()),
            "restsOn" => Js::Null,
            "coverage" => Js::Obj(obj! {
                "collections" => count(&c.collections),
                "links" => count(&c.links),
                "writes" => count(&c.writes),
                "secondPage" => Js::Bool(c.second_page),
                "failures" => Js::strings(&c.failures),
            }),
            "messages" => Js::Null,
            "passes" => Js::Arr(passes),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(coverage_failures: Vec<String>, program_failures: Vec<String>) -> Report {
        Report {
            module: "@lf/kit-fixture".into(),
            written_to: "test-modules/kit-fixture/kit-report.json".into(),
            coverage: Coverage { collections: Count { done: 2, of: 2 }, links: Count { done: 1, of: 1 }, writes: Count { done: 1, of: 1 }, second_page: false, failures: coverage_failures },
            passes: vec![PassReport {
                pass: "clean".into(),
                programs: vec![
                    ProgramReport { program: "kit_reads".into(), run_id: Some("r1".into()), failures: vec![], note: None },
                    ProgramReport { program: "create_thing".into(), run_id: Some("r2".into()), failures: program_failures, note: None },
                ],
            }],
        }
    }

    #[test]
    fn the_text_has_one_line_per_section_and_the_failure_count() {
        let text = report(vec!["no list needed a second page: seed more records than one page holds".into()], vec!["the run says it wrote, but no write reached the vendor".into()]).to_text();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[2..].to_vec(),
            vec![
                "covered              2 of 2 collections, 1 of 1 links, 1 of 1 creates",
                "  FAIL  no list needed a second page: seed more records than one page holds",
                "clean run            1 of 2 programs pass",
                "  FAIL  create_thing: the run says it wrote, but no write reached the vendor",
                "",
                "2 failures. Report written to test-modules/kit-fixture/kit-report.json",
            ]
        );
        let clean = report(vec![], vec![]).to_text();
        assert!(clean.contains("\nclean run            pass\n"), "{clean}");
        assert!(clean.ends_with("\nno failures. Report written to test-modules/kit-fixture/kit-report.json\n"), "{clean}");
    }

    #[test]
    fn the_json_has_the_documented_members() {
        let json = report(vec!["x".into()], vec![]).to_json();
        let Js::Obj(members) = &json else { panic!("an object") };
        assert_eq!(members.keys().map(String::as_str).collect::<Vec<_>>(), vec!["module", "listenFire", "ok", "failureCount", "restsOn", "coverage", "messages", "passes"]);
        assert_eq!(json.get("listenFire").and_then(Js::as_str), Some(env!("CARGO_PKG_VERSION")));
        assert_eq!(json.get("ok"), Some(&Js::Bool(false)));
        assert_eq!(json.get("failureCount").map(Js::to_json).as_deref(), Some("1"));
        let coverage = json.get("coverage").unwrap();
        assert_eq!(coverage.to_json(), r#"{"collections":{"done":2,"of":2},"links":{"done":1,"of":1},"writes":{"done":1,"of":1},"secondPage":false,"failures":["x"]}"#);
        let program = &json.get("passes").and_then(Js::as_array).unwrap()[0].get("programs").and_then(Js::as_array).unwrap()[1];
        assert_eq!(program.to_json(), r#"{"program":"create_thing","runId":"r2","ok":true,"failures":[],"note":null}"#);
    }
}
