//! What the kit found, as text for the author and as `kit-report.json`.

use crate::json::Js;
use crate::obj;

use super::coverage::{Count, Coverage, FunctionCoverage, SecondPage};
use super::passes::{Pass, TROUBLE_PASSES};

pub struct Report {
    pub module: String,
    /// Where `kit-report.json` is written.
    pub written_to: String,
    pub rests_on: RestsOn,
    pub coverage: Covered,
    /// `None` when there was nothing to check the messages against.
    pub messages: Option<Messages>,
    pub passes: Vec<PassReport>,
    /// The programs a delivery started, in every pass, rather than a run by hand.
    pub delivered: Vec<String>,
    /// The deliveries the module is expected to refuse (`lf.kit.deliveries.refused`), each sent once.
    pub refused: Vec<RefusalReport>,
    /// The declarations that changed how the kit ran the module, each said in one line.
    pub used: Vec<Used>,
}

/// A declaration of `lf.kit` the run used, where a person reading the run must see it changed what was read, typed or judged.
#[derive(Debug, PartialEq)]
pub struct Used {
    /// Where it is declared, as the JSON report names it: `where`, `credential.answers`, `kindByBody`.
    pub declared: &'static str,
    /// The line's label in the text.
    pub label: &'static str,
    pub says: String,
}

pub struct RefusalReport {
    pub name: String,
    pub failures: Vec<String>,
    /// What the door answered, when it refused as expected.
    pub note: Option<String>,
}

/// What vouches for the fake.
pub enum RestsOn {
    /// The vendor's description, and shapes recorded from the real system when there are any, which check that the description is itself true.
    Description { url: String, file_name: String, sha256: String, shapes: Option<Recorded> },
    /// The answers of the real system, recorded once by `--live`.
    Shapes(Recorded),
    Documentation,
    /// A module that calls no vendor has no fake, and its trouble passes are not applicable.
    NoVendor,
}

/// What the clean run had to touch: an adapter's collections, links and creates, or a module's functions.
pub enum Covered {
    Adapter(Coverage),
    Functions(FunctionCoverage),
    /// A module that fills a role: each judgment of its answers, and what the run leaves unjudged.
    Role(RoleJudged),
}

impl Covered {
    fn failures(&self) -> Vec<String> {
        match self {
            Covered::Adapter(coverage) => coverage.failures.clone(),
            Covered::Functions(coverage) => coverage.failures.clone(),
            Covered::Role(judged) => judged.judgments.iter().flat_map(|judgment| judgment.failures.iter().map(|failure| format!("{}: {failure}", judgment.name))).collect(),
        }
    }
}

pub struct RoleJudged {
    pub role: crate::core::Slot,
    pub judgments: Vec<RoleJudgment>,
    /// Why the cases not judged were left, when the run left them for one reason it can name (a limiter given no database).
    pub left: Option<Left>,
}

/// Why a run left a role's cases not judged: said before their names, and as the run's last line when nothing failed.
pub struct Left {
    /// `no database (give one with --setting url=postgres://…?sslmode=disable)`.
    pub why: String,
    /// `22 judgments need a database, and none was given`.
    pub verdict: String,
    /// The setting a database is given through, alone, for a run left for the want of one; the report's `databaseSetting`. None when the manifest marks no setting an address, so none can be named.
    pub database_setting: Option<String>,
}

impl RoleJudged {
    /// The cases the role requires that this run made no judgment of, by name, read from the role's list here and
    /// nowhere else. While one is left the run is no verdict on the module: it fails if a judgment failed, and
    /// otherwise it is not a pass (exit 2).
    pub fn not_judged(&self) -> Vec<&'static str> {
        super::roles::not_judged(&super::roles::required_cases(self.role), &self.judgments)
    }
}

pub struct RoleJudgment {
    /// The line's label: `manifest`, `a bad request`.
    pub name: &'static str,
    /// What it found, when it passed.
    pub says: String,
    pub failures: Vec<String>,
}

impl RoleJudgment {
    pub fn of(name: &'static str, found: Result<String, Vec<String>>) -> RoleJudgment {
        match found {
            Ok(says) => RoleJudgment { name, says, failures: Vec::new() },
            Err(failures) => RoleJudgment { name, says: String::new(), failures },
        }
    }
}

const NO_VENDOR: &str = "the module calls no vendor";

/// The shapes `--live` recorded: their file and when.
pub struct Recorded {
    pub file: String,
    pub recorded_at: String,
}

impl Recorded {
    fn text(&self) -> String {
        format!("shapes recorded from the real system ({}, recorded {})", self.file, self.recorded_at.get(..10).unwrap_or(&self.recorded_at))
    }

    fn to_json(&self) -> Js {
        Js::Obj(obj! { "file" => Js::str(&self.file), "recordedAt" => Js::str(&self.recorded_at) })
    }
}

pub struct Messages {
    /// Each request and each answer held against the vendor's description.
    pub checked: usize,
    pub failures: Vec<MessageFailure>,
    pub could_not_check: Vec<Unchecked>,
    /// Why the vendor's description could not be loaded; the messages then went unchecked, which fails the kit.
    pub error: Option<String>,
}

impl Messages {
    /// These and the messages checked against something else, as one count.
    pub fn and(mut self, other: Option<Messages>) -> Messages {
        if let Some(other) = other {
            self.checked += other.checked;
            self.failures.extend(other.failures);
            self.could_not_check.extend(other.could_not_check);
            self.error = self.error.or(other.error);
        }
        self
    }
}

#[derive(Debug, PartialEq)]
pub struct MessageFailure {
    /// `GET /things answer`
    pub message: String,
    pub says: String,
}

pub struct Unchecked {
    pub what: String,
    pub at: String,
}

pub struct PassReport {
    pub pass: Pass,
    pub programs: Vec<ProgramReport>,
}

pub struct ProgramReport {
    pub program: String,
    /// `None` when there is no run to name: skipped, could not be read back (a failure), or stopped before it started.
    pub run_id: Option<String>,
    /// Not run in this pass, with a note that says why; not judged.
    pub skipped: bool,
    pub failures: Vec<String>,
    pub note: Option<String>,
    /// Ran, and the pass found nothing of its kind to trouble (no write was sent in a writes pass): it proves nothing, so it is neither a pass nor a failure.
    pub troubled_nothing: bool,
}

/// The longest label, "fails every time on writes", and two spaces.
const LABEL_WIDTH: usize = 28;

const NONE_RAN: &str = "none of its programs ran";

impl PassReport {
    /// Programs it had, none of which ran: nothing in it was judged, which the kit counts as a failure.
    fn none_ran(&self) -> bool {
        !self.programs.is_empty() && self.programs.iter().all(|p| p.skipped)
    }

    /// Every program ran, and none had a request of this pass's kind to trouble.
    fn troubled_nothing(&self) -> bool {
        let mut ran = self.programs.iter().filter(|p| !p.skipped).peekable();
        ran.peek().is_some() && ran.all(|p| p.troubled_nothing)
    }

    /// `pass (what the programs noted)`, `<k> of <n> programs pass`, `not applicable: <why>`, or `not run` when every program was skipped.
    /// A program that troubled nothing is left out of the count: a pass is claimed only for programs it was tried on.
    fn summary(&self) -> String {
        if self.troubled_nothing() {
            return format!("not applicable: {}", self.pass.nothing_to_trouble());
        }
        let ran: Vec<&ProgramReport> = self.programs.iter().filter(|p| !p.skipped && !p.troubled_nothing).collect();
        let passed = ran.iter().filter(|p| p.failures.is_empty()).count();
        if self.programs.is_empty() {
            return "not run: it has no program to run".into();
        }
        if ran.is_empty() {
            return "not run".into();
        }
        if passed < ran.len() {
            return format!("{passed} of {} programs pass", ran.len());
        }
        let mut notes: Vec<&str> = Vec::new();
        for note in ran.iter().filter_map(|p| p.note.as_deref()) {
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
        if notes.is_empty() { "pass".into() } else { format!("pass ({})", notes.join("; ")) }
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
        let messages = self.messages.as_ref().map_or(0, |m| m.failures.len() + usize::from(m.error.is_some()));
        let none_ran = self.passes.iter().filter(|p| p.none_ran()).count();
        let refused = self.refused.iter().map(|r| r.failures.len()).sum::<usize>();
        self.coverage.failures().len() + messages + none_ran + refused + self.passes.iter().flat_map(|p| &p.programs).map(|p| p.failures.len()).sum::<usize>()
    }

    /// A pass: nothing failed, and every case the module's role requires was judged.
    pub fn ok(&self) -> bool {
        self.failure_count() == 0 && self.required_not_judged().is_empty()
    }

    /// 0 a pass; 1 a failure; 2 nothing failed but a required case was not judged, which is no verdict on the module.
    pub fn exit_code(&self) -> i32 {
        match (self.failure_count(), self.required_not_judged().is_empty()) {
            (0, true) => 0,
            (0, false) => super::KIT_TROUBLE,
            _ => 1,
        }
    }

    fn required_not_judged(&self) -> Vec<&'static str> {
        match &self.coverage {
            Covered::Role(judged) => judged.not_judged(),
            Covered::Adapter(_) | Covered::Functions(_) => Vec::new(),
        }
    }

    pub fn to_text(&self) -> String {
        // A role case's name can be as long as the column: it keeps one space before what it says.
        let line = |label: &str, value: &str| format!("{label:<width$} {value}\n", width = LABEL_WIDTH - 1);
        let mut out = format!("{} tested by listen-fire {}\n\n", self.module, env!("CARGO_PKG_VERSION"));
        let rests_on = match &self.rests_on {
            RestsOn::Description { file_name, sha256, shapes, .. } => {
                let description = format!("the vendor's description ({file_name}, sha256 {})", &sha256[..sha256.len().min(12)]);
                match shapes {
                    Some(shapes) => format!("{description}, and {}", shapes.text()),
                    None => description,
                }
            }
            RestsOn::Shapes(shapes) => shapes.text(),
            RestsOn::Documentation => "documentation only: nothing a program can check, so the review must check each field against the vendor's pages".into(),
            RestsOn::NoVendor => format!("nothing: {NO_VENDOR}, so it has no fake"),
        };
        out.push_str(&line("the fake rests on", &rests_on));
        for used in &self.used {
            out.push_str(&line(used.label, &used.says));
        }
        let covered = match &self.coverage {
            Covered::Adapter(c) => Some(format!("{} of {} collections, {} of {} links, {} of {} creates", c.collections.done, c.collections.of, c.links.done, c.links.of, c.writes.done, c.writes.of)),
            Covered::Functions(c) => Some(format!("{} of {} functions", c.functions.done, c.functions.of)),
            Covered::Role(_) => None,
        };
        if let Some(covered) = covered {
            out.push_str(&line("covered", &covered));
        }
        if let Covered::Adapter(Coverage { second_page: SecondPage::NoReadableCollection, .. }) = &self.coverage {
            out.push_str(&line("second page", &format!("not applicable: {}", SecondPage::NO_READABLE_COLLECTION)));
        }
        match &self.coverage {
            Covered::Role(judged) => {
                for judgment in &judged.judgments {
                    out.push_str(&line(judgment.name, if judgment.failures.is_empty() { &judgment.says } else { "fails" }));
                    for failure in &judgment.failures {
                        out.push_str(&format!("  FAIL  {failure}\n"));
                    }
                }
                let not_applicable = super::roles::not_applicable(judged.role);
                if !not_applicable.is_empty() {
                    out.push_str(&line("not applicable", &not_applicable.iter().map(|(name, why)| format!("{name}: {why}")).collect::<Vec<_>>().join("; ")));
                }
                let not_judged = judged.not_judged();
                if !not_judged.is_empty() {
                    let names = not_judged.join("; ");
                    out.push_str(&line("not judged", &judged.left.as_ref().map_or_else(|| names.clone(), |left| format!("{}: {names}", left.why))));
                }
            }
            Covered::Adapter(_) | Covered::Functions(_) => {
                for failure in self.coverage.failures() {
                    out.push_str(&format!("  FAIL  {failure}\n"));
                }
            }
        }
        match &self.messages {
            None if matches!(self.rests_on, RestsOn::NoVendor) => out.push_str(&line("messages", &format!("not checked: {NO_VENDOR}"))),
            None => out.push_str(&line("messages", "not checked: there is no description of the vendor to check them against")),
            Some(messages) => {
                let against = match &self.rests_on {
                    RestsOn::Shapes(_) => "the shapes recorded from the real system",
                    RestsOn::Description { shapes: Some(_), .. } => "the vendor's description and the shapes recorded from the real system",
                    RestsOn::Description { shapes: None, .. } | RestsOn::Documentation | RestsOn::NoVendor => "the vendor's description",
                };
                match &messages.error {
                    Some(error) => {
                        out.push_str(&line("messages", "not checked"));
                        out.push_str(&format!("  FAIL  {error}\n"));
                    }
                    None => out.push_str(&line("messages", &format!("{} checked against {against}", messages.checked))),
                }
                for failure in &messages.failures {
                    out.push_str(&format!("  FAIL  {}: {}\n", failure.message, failure.says));
                }
                let mut places: Vec<(&str, usize)> = Vec::new();
                for unchecked in &messages.could_not_check {
                    match places.iter_mut().find(|(what, _)| *what == unchecked.what) {
                        Some((_, n)) => *n += 1,
                        None => places.push((&unchecked.what, 1)),
                    }
                }
                for (what, n) in places {
                    out.push_str(&format!("  could not check {what} ({n} {})\n", if n == 1 { "place" } else { "places" }));
                }
            }
        }
        if !self.delivered.is_empty() {
            out.push_str(&line("started by a delivery", &self.delivered.join(", ")));
        }
        if !self.refused.is_empty() {
            let as_expected = self.refused.iter().filter(|r| r.failures.is_empty()).count();
            out.push_str(&line("refused deliveries", &format!("{as_expected} of {} refused as expected", self.refused.len())));
            for refusal in &self.refused {
                for failure in &refusal.failures {
                    out.push_str(&format!("  FAIL  {}: {failure}\n", refusal.name));
                }
            }
        }
        for pass in &self.passes {
            out.push_str(&line(pass.pass.label(), &pass.summary()));
            if pass.none_ran() {
                out.push_str(&format!("  FAIL  {NONE_RAN}\n"));
            }
            for program in &pass.programs {
                for failure in &program.failures {
                    out.push_str(&format!("  FAIL  {}: {failure}\n", program.program));
                }
            }
            for program in pass.programs.iter().filter(|p| p.skipped) {
                out.push_str(&format!("  {} {}\n", program.program, program.note.as_deref().unwrap_or("did not run")));
            }
        }
        if matches!(self.rests_on, RestsOn::NoVendor) {
            for pass in TROUBLE_PASSES {
                out.push_str(&line(pass.label(), &format!("not applicable: {NO_VENDOR}")));
            }
        }
        let failures = match self.failure_count() {
            0 => "no failures".to_string(),
            1 => "1 failure".to_string(),
            n => format!("{n} failures"),
        };
        let verdict = match (&self.coverage, self.failure_count()) {
            (Covered::Role(RoleJudged { left: Some(left), .. }), 0) if !self.required_not_judged().is_empty() => format!("the kit's own error, not a verdict on the module: {}", left.verdict),
            (Covered::Role(judged), 0) if !judged.not_judged().is_empty() => {
                let not_judged = judged.not_judged();
                let made = judged.judgments.len();
                let left = not_judged.len();
                format!(
                    "no failures in {made} {}, but this is not a pass: {left} {} the {} role requires {} not judged ({})",
                    if made == 1 { "judgment" } else { "judgments" },
                    if left == 1 { "case" } else { "cases" },
                    judged.role.name(),
                    if left == 1 { "was" } else { "were" },
                    not_judged.join("; ")
                )
            }
            _ => failures,
        };
        out.push_str(&format!("\n{verdict}. Report written to {}\n", self.written_to));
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
                            "startedBy" => Js::str(if self.delivered.contains(&p.program) { "delivery" } else { "hand" }),
                            "runId" => text_or_null(p.run_id.as_ref()),
                            "ok" => if p.skipped || p.troubled_nothing { Js::Null } else { Js::Bool(p.failures.is_empty()) },
                            "failures" => Js::strings(&p.failures),
                            "note" => text_or_null(p.note.as_ref()),
                        })
                    })
                    .collect();
                let failures: Vec<String> = if pass.none_ran() { vec![NONE_RAN.to_string()] } else { Vec::new() };
                let mut judged = Js::Obj(obj! { "pass" => Js::str(pass.pass.json_name()), "programs" => Js::Arr(programs), "failures" => Js::strings(&failures) });
                if let (true, Js::Obj(judged)) = (pass.troubled_nothing(), &mut judged) {
                    judged.insert("notApplicable".into(), Js::str(pass.pass.nothing_to_trouble()));
                }
                judged
            })
            .collect();
        let mut report = Js::Obj(obj! {
            "module" => Js::str(&self.module),
            "listenFire" => Js::str(env!("CARGO_PKG_VERSION")),
            "ok" => Js::Bool(self.ok()),
            "failureCount" => Js::Num(self.failure_count().into()),
            "restsOn" => match &self.rests_on {
                RestsOn::Description { url, sha256, shapes, .. } => Js::Obj(obj! { "source" => Js::str("description"), "url" => Js::str(url), "sha256" => Js::str(sha256), "shapes" => shapes.as_ref().map_or(Js::Null, Recorded::to_json) }),
                RestsOn::Shapes(shapes) => Js::Obj(obj! { "source" => Js::str("shapes"), "file" => Js::str(&shapes.file), "recordedAt" => Js::str(&shapes.recorded_at) }),
                RestsOn::Documentation => Js::Obj(obj! { "source" => Js::str("documentation") }),
                RestsOn::NoVendor => Js::Obj(obj! { "source" => Js::str("none") }),
            },
            "coverage" => match c {
                Covered::Adapter(c) => {
                    let mut coverage = obj! {
                        "collections" => count(&c.collections),
                        "links" => count(&c.links),
                        "writes" => count(&c.writes),
                        "secondPage" => match c.second_page {
                            SecondPage::Seen => Js::Bool(true),
                            SecondPage::NotSeen => Js::Bool(false),
                            SecondPage::NoReadableCollection | SecondPage::DeclaredNeverPages => Js::Null,
                        },
                        "failures" => Js::strings(&c.failures),
                    };
                    match c.second_page {
                        SecondPage::NoReadableCollection => {
                            coverage.insert("secondPageNotApplicable".into(), Js::str(SecondPage::NO_READABLE_COLLECTION));
                        }
                        SecondPage::DeclaredNeverPages => {
                            coverage.insert("secondPageNotJudged".into(), Js::str(SecondPage::DECLARED_NEVER_PAGES));
                        }
                        SecondPage::Seen | SecondPage::NotSeen => {}
                    }
                    Js::Obj(coverage)
                }
                Covered::Functions(c) => Js::Obj(obj! { "functions" => count(&c.functions), "failures" => Js::strings(&c.failures) }),
                Covered::Role(judged) => {
                    let mut coverage = obj! {
                        "role" => Js::str(judged.role.name()),
                        "judgments" => Js::Arr(judged.judgments.iter().map(|j| Js::Obj(obj! { "name" => Js::str(j.name), "ok" => Js::Bool(j.failures.is_empty()), "says" => if j.failures.is_empty() { Js::str(&j.says) } else { Js::Null }, "failures" => Js::strings(&j.failures) })).collect()),
                        "notJudged" => Js::Arr(judged.not_judged().iter().map(|name| Js::str(*name)).collect()),
                        "notJudgedBecause" => judged.left.as_ref().map_or(Js::Null, |left| Js::str(&left.why)),
                        "notApplicable" => Js::Arr(super::roles::not_applicable(judged.role).iter().map(|(name, why)| Js::Obj(obj! { "name" => Js::str(*name), "why" => Js::str(*why) })).collect()),
                    };
                    if let Some(setting) = judged.left.as_ref().and_then(|left| left.database_setting.as_ref()) {
                        coverage.insert("databaseSetting".into(), Js::str(setting));
                    }
                    Js::Obj(coverage)
                }
            },
            "messages" => self.messages.as_ref().map_or(Js::Null, |m| {
                Js::Obj(obj! {
                    "checked" => Js::Num(m.checked.into()),
                    "failures" => Js::Arr(m.failures.iter().map(|f| Js::Obj(obj! { "message" => Js::str(&f.message), "says" => Js::str(&f.says) })).collect()),
                    "couldNotCheck" => Js::Arr(m.could_not_check.iter().map(|u| Js::Obj(obj! { "what" => Js::str(&u.what), "where" => Js::str(&u.at) })).collect()),
                    "error" => text_or_null(m.error.as_ref()),
                })
            }),
            "passes" => Js::Arr(passes),
        });
        if let (false, Js::Obj(report)) = (self.refused.is_empty(), &mut report) {
            let refused = self.refused.iter().map(|r| Js::Obj(obj! { "name" => Js::str(&r.name), "ok" => Js::Bool(r.failures.is_empty()), "failures" => Js::strings(&r.failures), "note" => text_or_null(r.note.as_ref()) })).collect();
            report.insert("refusedDeliveries".into(), Js::Arr(refused));
        }
        if let (false, Js::Obj(report)) = (self.used.is_empty(), &mut report) {
            let used = self.used.iter().map(|u| Js::Obj(obj! { "declared" => Js::str(u.declared), "says" => Js::str(&u.says) })).collect();
            report.insert("used".into(), Js::Arr(used));
        }
        if let (RestsOn::NoVendor, Js::Obj(report)) = (&self.rests_on, &mut report) {
            let passes = TROUBLE_PASSES.iter().map(|pass| Js::str(pass.json_name())).collect();
            report.insert("notApplicable".into(), Js::Obj(obj! { "passes" => Js::Arr(passes), "why" => Js::str(NO_VENDOR) }));
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(coverage_failures: Vec<String>, program_failures: Vec<String>) -> Report {
        Report {
            module: "@lf/kit-fixture".into(),
            written_to: "test-modules/kit-fixture/kit-report.json".into(),
            rests_on: RestsOn::Description { url: "https://kit-fixture.invalid/openapi.yaml".into(), file_name: "openapi.yaml".into(), sha256: "6150b9751ebd3c4eb49cb9b416673edcac01bfa66f53afdeaf1e844831b72d2f".into(), shapes: None },
            messages: Some(Messages {
                checked: 4,
                failures: vec![],
                could_not_check: vec![Unchecked { what: "pattern".into(), at: "#/components/schemas/A".into() }, Unchecked { what: "pattern".into(), at: "#/components/schemas/B".into() }],
                error: None,
            }),
            coverage: Covered::Adapter(Coverage { collections: Count { done: 2, of: 2 }, links: Count { done: 1, of: 1 }, writes: Count { done: 1, of: 1 }, second_page: SecondPage::NotSeen, failures: coverage_failures }),
            delivered: vec![],
            refused: vec![],
            used: vec![],
            passes: vec![PassReport {
                pass: Pass::Clean,
                programs: vec![
                    ProgramReport { program: "kit_reads".into(), run_id: Some("r1".into()), skipped: false, failures: vec![], note: None, troubled_nothing: false },
                    ProgramReport { program: "create_thing".into(), run_id: Some("r2".into()), skipped: false, failures: program_failures, note: None, troubled_nothing: false },
                ],
            }],
        }
    }

    #[test]
    fn the_text_has_one_line_per_section_and_the_failure_count() {
        let text = report(vec!["no list needed a second page: seed more records than one page holds, or have the fake give small pages".into()], vec!["the run says it wrote, but no write reached the vendor".into()]).to_text();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[2..].to_vec(),
            vec![
                "the fake rests on           the vendor's description (openapi.yaml, sha256 6150b9751ebd)",
                "covered                     2 of 2 collections, 1 of 1 links, 1 of 1 creates",
                "  FAIL  no list needed a second page: seed more records than one page holds, or have the fake give small pages",
                "messages                    4 checked against the vendor's description",
                "  could not check pattern (2 places)",
                "clean run                   1 of 2 programs pass",
                "  FAIL  create_thing: the run says it wrote, but no write reached the vendor",
                "",
                "2 failures. Report written to test-modules/kit-fixture/kit-report.json",
            ]
        );
        let clean = report(vec![], vec![]).to_text();
        assert!(clean.contains("\nclean run                   pass\n"), "{clean}");
        assert!(clean.ends_with("\nno failures. Report written to test-modules/kit-fixture/kit-report.json\n"), "{clean}");
    }

    fn role_run(role: crate::core::Slot, judgments: Vec<RoleJudgment>) -> Report {
        Report {
            module: "models=@acme/models-echo".into(),
            written_to: "kit-report.json".into(),
            rests_on: RestsOn::NoVendor,
            coverage: Covered::Role(RoleJudged { role, judgments, left: None }),
            messages: None,
            passes: vec![],
            delivered: vec![],
            refused: vec![],
            used: vec![],
        }
    }

    #[test]
    fn a_role_run_that_left_a_required_case_unjudged_is_no_pass_and_exits_2() {
        use crate::core::Slot;
        let judged = |name: &'static str| RoleJudgment::of(name, Ok("said".into()));
        let all_but = |role: Slot, left: &[&str]| super::super::roles::required_cases(role).into_iter().filter(|name| !left.contains(name)).map(judged).collect::<Vec<_>>();
        let unjudged = role_run(Slot::Models, all_but(Slot::Models, &["one call, one answer", "slow down"]));
        assert!(!unjudged.ok());
        assert_eq!(unjudged.exit_code(), 2);
        let text = unjudged.to_text();
        assert!(text.contains("\nnot judged                  one call, one answer; slow down\n"), "{text}");
        assert!(!text.contains("\nnot applicable "), "{text}");
        assert!(
            text.ends_with("\nno failures in 13 judgments, but this is not a pass: 2 cases the models role requires were not judged (one call, one answer; slow down). Report written to kit-report.json\n"),
            "{text}"
        );
        let json = unjudged.to_json();
        assert_eq!(json.get("ok"), Some(&Js::Bool(false)));
        assert_eq!(json.get("coverage").and_then(|c| c.get("notJudged")), Some(&Js::Arr(vec![Js::str("one call, one answer"), Js::str("slow down")])));

        // The list is the role's, whatever the caller judged: a general judgment not made is not judged.
        let no_bad_request = role_run(Slot::Models, all_but(Slot::Models, &["a bad request"]));
        assert_eq!((no_bad_request.ok(), no_bad_request.exit_code()), (false, 2));
        let limiter = role_run(Slot::Limiter, all_but(Slot::Limiter, &[]));
        assert_eq!((limiter.ok(), limiter.exit_code()), (true, 0), "the limiter is not judged on a bad request of section 2.0");
        assert!(limiter.to_text().contains("\nnot applicable              a bad request: the limiter's bad requests are a required case of its own, the 35 refused requests\n"), "{}", limiter.to_text());

        let failed = role_run(Slot::Models, vec![RoleJudgment::of("manifest", Err(vec!["the manifest does not list models.call".into()]))]);
        assert_eq!((failed.ok(), failed.exit_code()), (false, 1), "a failure is a verdict, whatever was left unjudged");
        assert!(failed.to_text().ends_with("\n1 failure. Report written to kit-report.json\n"));

        let whole = role_run(Slot::Models, all_but(Slot::Models, &[]));
        assert_eq!((whole.ok(), whole.exit_code()), (true, 0), "every required case judged and passed");
        assert!(whole.to_text().ends_with("\nno failures. Report written to kit-report.json\n"));
    }

    #[test]
    fn a_declaration_the_run_used_is_one_line_in_the_text_and_named_in_the_json() {
        let mut used = report(vec![], vec![]);
        assert!(used.to_json().get("used").is_none(), "a run that used no declaration names none");
        used.used = vec![Used { declared: "credential.answers", label: "credential at the fake", says: "answers[0] is {baseUrl}/rpc, typed as http://127.0.0.1:9/v1/rpc: the kit's proxy in front of the fake".into() }];
        let text = used.to_text();
        assert!(text.contains("\ncredential at the fake      answers[0] is {baseUrl}/rpc, typed as http://127.0.0.1:9/v1/rpc: the kit's proxy in front of the fake\ncovered "), "{text}");
        let json = used.to_json();
        let named = json.get("used").and_then(Js::as_array).unwrap();
        assert_eq!(named[0].get("declared").and_then(Js::as_str), Some("credential.answers"));
        assert!(used.ok(), "a used declaration is no failure");
    }

    #[test]
    fn a_trouble_pass_shows_what_its_programs_noted_and_which_were_skipped() {
        let program = |name: &str, run_id: Option<&str>, failures: Vec<String>, note: Option<&str>| ProgramReport { program: name.into(), run_id: run_id.map(str::to_string), skipped: run_id.is_none() && failures.is_empty(), failures, note: note.map(str::to_string), troubled_nothing: false };
        let mut text = report(vec![], vec![]);
        text.passes = vec![
            PassReport { pass: Pass::SlowDown, programs: vec![program("kit_reads", Some("r1"), vec![], Some("waited 1.0 s, as asked")), program("create_thing", Some("r2"), vec![], Some("waited 1.0 s, as asked"))] },
            PassReport { pass: Pass::FailsEveryTimeWrites, programs: vec![program("create_thing", None, vec![], Some("skipped: its clean run failed"))] },
            PassReport { pass: Pass::NotSignedIn, programs: vec![program("kit_reads", None, vec!["listen-fire run kit_reads printed no JSON".into()], None), program("create_thing", Some("r3"), vec![], Some("1 try"))] },
        ];
        let text = text.to_text();
        assert!(
            text.contains(concat!(
                "slow down                   pass (waited 1.0 s, as asked)\n",
                "fails every time on writes  not run\n",
                "  FAIL  none of its programs ran\n",
                "  create_thing skipped: its clean run failed\n",
                "not signed in               1 of 2 programs pass\n",
                "  FAIL  kit_reads: listen-fire run kit_reads printed no JSON\n",
            )),
            "{text}"
        );
    }

    #[test]
    fn message_failures_count_and_a_description_that_did_not_load_fails() {
        let mut failing = report(vec![], vec![]);
        failing.messages = Some(Messages {
            checked: 2,
            failures: vec![MessageFailure { message: "GET /things answer".into(), says: "data.0.x is not in the vendor's description".into() }],
            could_not_check: vec![],
            error: None,
        });
        let text = failing.to_text();
        assert!(text.contains("\n  FAIL  GET /things answer: data.0.x is not in the vendor's description\n"), "{text}");
        assert_eq!(failing.failure_count(), 1);
        assert_eq!(
            failing.to_json().get("messages").map(Js::to_json).as_deref(),
            Some(r#"{"checked":2,"failures":[{"message":"GET /things answer","says":"data.0.x is not in the vendor's description"}],"couldNotCheck":[],"error":null}"#)
        );

        let mut unloaded = report(vec![], vec![]);
        unloaded.messages = Some(Messages { checked: 0, failures: vec![], could_not_check: vec![], error: Some("could not fetch the vendor's description from x: y".into()) });
        let text = unloaded.to_text();
        assert!(text.contains("\nmessages                    not checked\n  FAIL  could not fetch the vendor's description from x: y\n"), "{text}");
        assert!(!unloaded.ok());

        let mut documented = report(vec![], vec![]);
        documented.rests_on = RestsOn::Documentation;
        documented.messages = None;
        let text = documented.to_text();
        assert!(text.contains("the fake rests on           documentation only: nothing a program can check, so the review must check each field against the vendor's pages\n"), "{text}");
        assert!(documented.ok());
        assert_eq!(documented.to_json().get("restsOn").map(Js::to_json).as_deref(), Some(r#"{"source":"documentation"}"#));
        assert_eq!(documented.to_json().get("messages"), Some(&Js::Null));
    }

    #[test]
    fn a_fake_resting_on_recorded_shapes_says_so() {
        let mut shaped = report(vec![], vec![]);
        shaped.rests_on = RestsOn::Shapes(recorded());
        shaped.messages = Some(Messages { checked: 3, failures: vec![], could_not_check: vec![Unchecked { what: "an answer no recorded shape covers".into(), at: "GET /x".into() }], error: None });
        let text = shaped.to_text();
        assert!(text.contains("the fake rests on           shapes recorded from the real system (kit-shapes.json, recorded 2026-12-09)\n"), "{text}");
        assert!(text.contains("messages                    3 checked against the shapes recorded from the real system\n  could not check an answer no recorded shape covers (1 place)\n"), "{text}");
        assert_eq!(shaped.to_json().get("restsOn").map(Js::to_json).as_deref(), Some(r#"{"source":"shapes","file":"kit-shapes.json","recordedAt":"2026-12-09T10:00:00Z"}"#));
    }

    fn recorded() -> Recorded {
        Recorded { file: "kit-shapes.json".into(), recorded_at: "2026-12-09T10:00:00Z".into() }
    }

    #[test]
    fn a_fake_resting_on_a_description_and_recorded_shapes_names_the_description_first() {
        let mut both = report(vec![], vec![]);
        let RestsOn::Description { shapes, .. } = &mut both.rests_on else { panic!("a description") };
        *shapes = Some(recorded());
        let text = both.to_text();
        assert!(text.contains("the fake rests on           the vendor's description (openapi.yaml, sha256 6150b9751ebd), and shapes recorded from the real system (kit-shapes.json, recorded 2026-12-09)\n"), "{text}");
        assert!(text.contains("messages                    4 checked against the vendor's description and the shapes recorded from the real system\n"), "{text}");
        assert_eq!(
            both.to_json().get("restsOn").and_then(|r| r.get("shapes")).map(Js::to_json).as_deref(),
            Some(r#"{"file":"kit-shapes.json","recordedAt":"2026-12-09T10:00:00Z"}"#)
        );
    }

    #[test]
    fn shape_failures_show_beside_a_description_that_could_not_be_loaded() {
        let unloaded = Messages { checked: 0, failures: vec![], could_not_check: vec![], error: Some("the vendor's description changed".into()) };
        let shapes = Messages { checked: 2, failures: vec![MessageFailure { message: "GET /things answer".into(), says: "data.0.x is not in the answers recorded from the real system".into() }], could_not_check: vec![], error: None };
        let mut both = report(vec![], vec![]);
        both.messages = Some(unloaded.and(Some(shapes)));
        let text = both.to_text();
        assert!(text.contains("messages                    not checked\n  FAIL  the vendor's description changed\n  FAIL  GET /things answer: data.0.x is not in the answers recorded from the real system\n"), "{text}");
        assert_eq!(both.failure_count(), 2);
    }

    #[test]
    fn the_json_has_the_documented_members() {
        let json = report(vec!["x".into()], vec![]).to_json();
        let Js::Obj(members) = &json else { panic!("an object") };
        assert_eq!(members.keys().map(String::as_str).collect::<Vec<_>>(), vec!["module", "listenFire", "ok", "failureCount", "restsOn", "coverage", "messages", "passes"]);
        assert_eq!(json.get("listenFire").and_then(Js::as_str), Some(env!("CARGO_PKG_VERSION")));
        assert_eq!(json.get("ok"), Some(&Js::Bool(false)));
        assert_eq!(json.get("failureCount").map(Js::to_json).as_deref(), Some("1"));
        assert_eq!(json.get("restsOn").map(Js::to_json).as_deref(), Some(r#"{"source":"description","url":"https://kit-fixture.invalid/openapi.yaml","sha256":"6150b9751ebd3c4eb49cb9b416673edcac01bfa66f53afdeaf1e844831b72d2f","shapes":null}"#));
        let coverage = json.get("coverage").unwrap();
        assert_eq!(coverage.to_json(), r#"{"collections":{"done":2,"of":2},"links":{"done":1,"of":1},"writes":{"done":1,"of":1},"secondPage":false,"failures":["x"]}"#);
        let program = &json.get("passes").and_then(Js::as_array).unwrap()[0].get("programs").and_then(Js::as_array).unwrap()[1];
        assert_eq!(program.to_json(), r#"{"program":"create_thing","startedBy":"hand","runId":"r2","ok":true,"failures":[],"note":null}"#);
    }

    #[test]
    fn a_pass_none_of_whose_programs_ran_is_a_failure_and_a_pass_with_no_programs_is_not() {
        let skipped = ProgramReport { program: "create_thing".into(), run_id: None, skipped: true, failures: vec![], note: Some("skipped: its clean run failed".into()), troubled_nothing: false };
        let mut report = report(vec![], vec![]);
        report.passes.push(PassReport { pass: Pass::ServerErrorWrites, programs: vec![skipped] });
        report.passes.push(PassReport { pass: Pass::LostAnswerWrites, programs: vec![] });
        assert_eq!(report.failure_count(), 1);
        let text = report.to_text();
        assert!(text.contains("server error on writes      not run\n  FAIL  none of its programs ran\n  create_thing skipped: its clean run failed\n"), "{text}");
        assert!(text.contains("lost answer on writes       not run: it has no program to run\n"), "{text}");
        assert!(text.ends_with("1 failure. Report written to test-modules/kit-fixture/kit-report.json\n"), "{text}");
    }

    #[test]
    fn a_pass_none_of_whose_programs_ran_names_that_failure_in_the_json_too() {
        let skipped = ProgramReport { program: "create_thing".into(), run_id: None, skipped: true, failures: vec![], note: Some("skipped: its clean run failed".into()), troubled_nothing: false };
        let mut report = report(vec![], vec![]);
        report.passes.push(PassReport { pass: Pass::ServerErrorWrites, programs: vec![skipped] });
        let json = report.to_json();
        let passes = json.get("passes").and_then(Js::as_array).unwrap();
        assert_eq!(passes[0].get("failures"), Some(&Js::Arr(vec![])));
        assert_eq!(passes[1].get("failures"), Some(&Js::strings(&["none of its programs ran".to_string()])));
        assert_eq!(json.get("failureCount"), Some(&Js::Num(1.into())));
    }

    #[test]
    fn a_skipped_program_was_not_judged_so_its_ok_is_null_and_it_does_not_count_as_passing() {
        let program = |name: &str, run_id: Option<&str>, note: Option<&str>| ProgramReport { program: name.into(), run_id: run_id.map(str::to_string), skipped: run_id.is_none(), failures: vec![], note: note.map(str::to_string), troubled_nothing: false };
        let mut report = report(vec![], vec![]);
        report.passes = vec![PassReport { pass: Pass::SlowDown, programs: vec![program("kit_reads", Some("r1"), None), program("create_thing", None, Some("skipped: its clean run failed"))] }];
        let programs = report.to_json().get("passes").and_then(Js::as_array).unwrap()[0].get("programs").and_then(Js::as_array).unwrap().to_vec();
        assert_eq!(programs[0].get("ok"), Some(&Js::Bool(true)));
        assert_eq!(programs[1].get("ok"), Some(&Js::Null));
        let text = report.to_text();
        assert!(text.contains("slow down                   pass\n  create_thing skipped: its clean run failed\n"), "{text}");
        assert!(!text.contains("programs pass"), "{text}");
    }

    fn untroubled(name: &str) -> ProgramReport {
        ProgramReport { program: name.into(), run_id: Some("r9".into()), skipped: false, failures: vec![], note: None, troubled_nothing: true }
    }

    #[test]
    fn a_pass_that_troubled_nothing_says_not_applicable_in_words_and_is_neither_a_pass_nor_a_failure() {
        let mut report = report(vec![], vec![]);
        report.passes = vec![PassReport { pass: Pass::ServerErrorWrites, programs: vec![untroubled("count"), untroubled("define")] }];
        let text = report.to_text();
        assert!(text.contains("server error on writes      not applicable: no write was sent\n"), "{text}");
        assert!(!text.contains("server error on writes      pass"), "{text}");
        assert_eq!(report.failure_count(), 0);
        let json = report.to_json();
        let pass = &json.get("passes").and_then(Js::as_array).unwrap()[0];
        assert_eq!(pass.get("notApplicable"), Some(&Js::str("no write was sent")));
        assert_eq!(pass.get("programs").and_then(Js::as_array).unwrap()[0].get("ok"), Some(&Js::Null));
    }

    #[test]
    fn a_pass_is_claimed_when_one_program_was_troubled_even_if_another_sent_nothing() {
        let mut report = report(vec![], vec![]);
        let troubled = ProgramReport { program: "define".into(), run_id: Some("r1".into()), skipped: false, failures: vec![], note: Some("2 tries".into()), troubled_nothing: false };
        report.passes = vec![PassReport { pass: Pass::ServerErrorReads, programs: vec![untroubled("count"), troubled] }];
        let text = report.to_text();
        assert!(text.contains("server error on reads       pass (2 tries)\n"), "{text}");
        assert!(report.to_json().get("passes").and_then(Js::as_array).unwrap()[0].get("notApplicable").is_none());
    }

    #[test]
    fn a_module_that_calls_no_vendor_says_its_trouble_passes_are_not_applicable_and_counts_its_functions() {
        let mut report = report(vec![], vec![]);
        report.rests_on = RestsOn::NoVendor;
        report.messages = None;
        report.coverage = Covered::Functions(FunctionCoverage { functions: Count { done: 1, of: 2 }, failures: vec!["nothing called the function count: add a program that calls it to kit-calls".into()] });
        let text = report.to_text();
        assert!(text.contains("the fake rests on           nothing: the module calls no vendor, so it has no fake\n"), "{text}");
        assert!(text.contains("covered                     1 of 2 functions\n  FAIL  nothing called the function count: add a program that calls it to kit-calls\n"), "{text}");
        assert!(text.contains("messages                    not checked: the module calls no vendor\n"), "{text}");
        for pass in TROUBLE_PASSES {
            assert!(text.contains(&format!("{:<28}not applicable: the module calls no vendor\n", pass.label())), "{text}");
        }
        assert_eq!(report.failure_count(), 1);
        let json = report.to_json();
        assert_eq!(json.get("coverage").unwrap().to_json(), r#"{"functions":{"done":1,"of":2},"failures":["nothing called the function count: add a program that calls it to kit-calls"]}"#);
        assert_eq!(json.get("notApplicable").and_then(|n| n.get("passes")).and_then(Js::as_array).map(<[Js]>::len), Some(TROUBLE_PASSES.len()));
    }

    #[test]
    fn a_module_with_no_readable_collection_says_in_words_that_no_list_was_paged() {
        assert!(!report(vec![], vec![]).to_text().contains("second page"));
        let mut report = report(vec![], vec![]);
        report.coverage = Covered::Adapter(Coverage { collections: Count { done: 0, of: 0 }, links: Count { done: 0, of: 0 }, writes: Count { done: 1, of: 1 }, second_page: SecondPage::NoReadableCollection, failures: vec![] });
        let text = report.to_text();
        assert!(text.contains("covered                     0 of 0 collections, 0 of 0 links, 1 of 1 creates\nsecond page                 not applicable: the module has no collection a program can read, so it has no list to page\n"), "{text}");
        let coverage = report.to_json().get("coverage").unwrap().to_json();
        assert_eq!(coverage, r#"{"collections":{"done":0,"of":0},"links":{"done":0,"of":0},"writes":{"done":1,"of":1},"secondPage":null,"failures":[],"secondPageNotApplicable":"the module has no collection a program can read, so it has no list to page"}"#);
    }

    #[test]
    fn a_module_whose_every_list_never_pages_has_its_second_page_not_judged_and_says_so_in_the_json() {
        let mut report = report(vec![], vec![]);
        report.coverage = Covered::Adapter(Coverage { collections: Count { done: 1, of: 1 }, links: Count { done: 0, of: 0 }, writes: Count { done: 1, of: 1 }, second_page: SecondPage::DeclaredNeverPages, failures: vec![] });
        assert!(!report.to_text().contains("second page "), "the declaration's own line says it");
        let coverage = report.to_json().get("coverage").unwrap().to_json();
        assert_eq!(coverage, r#"{"collections":{"done":1,"of":1},"links":{"done":0,"of":0},"writes":{"done":1,"of":1},"secondPage":null,"failures":[],"secondPageNotJudged":"every list the kit reads is of a type lf.kit.neverPages declares never pages, so no second page is judged"}"#);
    }

    #[test]
    fn a_delivery_that_was_to_be_refused_is_counted_and_its_failure_named() {
        let mut report = report(vec![], vec![]);
        report.refused = vec![
            RefusalReport { name: "bad_signature".into(), failures: vec![], note: Some("refused (406)".into()) },
            RefusalReport { name: "stale".into(), failures: vec!["the module took the delivery".into()], note: None },
        ];
        let text = report.to_text();
        assert!(text.contains("\nrefused deliveries          1 of 2 refused as expected\n  FAIL  stale: the module took the delivery\n"), "{text}");
        assert_eq!(report.failure_count(), 1);
        let json = report.to_json();
        let refused = json.get("refusedDeliveries").and_then(Js::as_array).unwrap();
        assert_eq!((refused[0].get("ok"), refused[0].get("note")), (Some(&Js::Bool(true)), Some(&Js::str("refused (406)"))));
        assert_eq!(refused[1].get("ok"), Some(&Js::Bool(false)));
    }

    #[test]
    fn the_programs_a_delivery_started_are_named_in_the_table_and_in_the_json() {
        let mut report = report(vec![], vec![]);
        report.delivered = vec!["create_thing".into()];
        let text = report.to_text();
        assert!(text.contains("\nstarted by a delivery       create_thing\nclean run "), "{text}");
        let programs = report.to_json().get("passes").and_then(Js::as_array).unwrap()[0].get("programs").and_then(Js::as_array).unwrap().to_vec();
        assert_eq!(programs[1].get("startedBy"), Some(&Js::str("delivery")));
        assert_eq!(programs[0].get("startedBy"), Some(&Js::str("hand")));
        report.delivered = vec![];
        assert!(!report.to_text().contains("started by a delivery"));
    }

    #[test]
    fn an_adapter_s_json_report_has_no_word_about_passes_not_applicable() {
        assert!(report(vec![], vec![]).to_json().get("notApplicable").is_none());
    }
}
