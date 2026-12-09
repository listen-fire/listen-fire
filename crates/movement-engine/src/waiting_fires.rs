//! The `fire` statements a waiting run can still reach, held to the
//! project's current text.
//!
//! A run that waits for weeks keeps its saved text (its root text and the
//! library texts it is pinned to); the `fire` it reaches then starts a run of
//! a function as the CURRENT text declares it, which may be gone or changed.
//! This answers ahead of time, for a host that supplies each waiting run:
//!
//! 1. which fires the run can still reach (crate::still_runs, which errs
//!    toward "can still run": a state it cannot follow reaches every fire);
//! 2. the types the run's held values really have, as a resume would hand
//!    its check (`run::resume_check`'s pieces, so the two cannot differ);
//! 3. the checker's comparison (`movement_checker::fires_fit`), asked once
//!    per distinct question.
//!
//! A run it cannot read (a root text that does not parse, a state that does
//! not decode or that a resume would refuse, a library the host did not
//! supply) adds one to `unjudged` and
//! to `skipped`; it never fails the call. Nothing here writes anything.

use std::collections::BTreeMap;

use movement_parser::catalog::types::{CatalogSnapshot, SnapshotFile};
use movement_parser::util::form::form_of_text;
use serde::Deserialize;
use serde_json::{Value as Json, json};

use crate::run::ResumeCheck;
use crate::still_runs::{Parked, Place};

/// One waiting run at one place it waits: the host's to supply.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Waiting {
    id: Json,
    /// The root text the run was started on.
    source: String,
    /// The function the run was asked to run.
    #[serde(default)]
    movement_name: Option<String>,
    /// Each library text the run is pinned to, by path.
    #[serde(default)]
    libraries: BTreeMap<String, String>,
    /// One parked state, as the host stores it.
    state: Json,
    /// The current text of the run's own file (`null`: no longer there).
    #[serde(default)]
    own: Option<String>,
}

/// `{ catalog, runs: [Waiting] }` answered `{ findings, compared, unjudged,
/// skipped }`, or `{ error: { message } }` for a request or a catalog that
/// does not read. Each finding is the checker's with `runs`, the ids of the
/// waiting runs it holds for.
pub fn waiting_fires(request: &Json) -> Json {
    answer(request, &mut |text| movement_checker::fires_fit::fires_fit_json(text))
}

/// `waiting_fires` with the checker's question asked by `ask` (its request
/// text in, its answer out).
fn answer(request: &Json, ask: &mut dyn FnMut(&str) -> Json) -> Json {
    let (Some(catalog_json), Some(runs)) = (request.get("catalog"), request.get("runs").and_then(Json::as_array)) else {
        return json!({ "error": { "message": "waiting_fires: the request is not { catalog, runs: [ … ] }" } });
    };
    let mut catalog = match CatalogSnapshot::load(&catalog_json.to_string()) {
        Ok(catalog) => catalog,
        Err(e) => return json!({ "error": { "message": format!("waiting_fires: the catalog does not load: {e}") } }),
    };
    let catalog_text = catalog_json.to_string();

    let mut sums = Sums::default();
    // Identical questions (everything but the catalog) are asked once.
    let mut asked: BTreeMap<String, Json> = BTreeMap::new();
    for run in runs {
        let Ok(run) = serde_json::from_value::<Waiting>(run.clone()) else {
            sums.unreadable();
            continue;
        };
        let Some(question) = question_of(&run, &mut catalog) else {
            sums.unreadable();
            continue;
        };
        let Question { key, fires } = question;
        if fires == 0 {
            continue;
        }
        let answered = asked.entry(key.clone()).or_insert_with(|| ask(&format!("{{\"catalog\":{catalog_text},{}", &key[1..]))).clone();
        sums.take(&run.id, &answered, fires);
    }
    sums.to_json()
}

/// What one run asks the checker.
struct Question {
    /// The request without its catalog, as JSON text.
    key: String,
    /// How many fires it asks about.
    fires: usize,
}

/// `None`: the run cannot be read, so cannot be judged.
fn question_of(run: &Waiting, catalog: &mut CatalogSnapshot) -> Option<Question> {
    // A state a resume refuses before anything runs never reaches a fire.
    if crate::park::version_refusal(&run.state).is_some() || crate::park::resume_refusal(&run.state).is_some() {
        return None;
    }
    let decoded = crate::env::decode(&run.state).ok()?;
    let root = movement_parser::stmt::parse_program(&form_of_text(&run.source), false).ok()?;
    // The run's libraries are the texts it is pinned to, whatever the project
    // holds now: the catalog a resume reads them from.
    let mut files = movement_parser::catalog::types::JsMap::default();
    for (path, source) in &run.libraries {
        files.0.insert(path.clone(), SnapshotFile { source: source.clone() });
    }
    // A library the state names that the host did not supply: its code is
    // unreadable, and so the run is.
    for path in crate::park::items(crate::park::at(&decoded, "libraries")).iter().filter_map(|library| crate::park::text(crate::park::at(library, "path"))) {
        if !files.0.contains_key(path) {
            return None;
        }
    }
    let pinned = std::mem::replace(&mut catalog.files, Some(files));
    let libraries = crate::run::pinned_libraries(&decoded, catalog);
    let still = crate::still_runs::still_runs(&root, &libraries, &Parked { function: run.movement_name.as_deref(), state: &run.state });
    let check = if crate::run::types_saved(&decoded) { crate::run::resume_view(&still, &run.state) } else { ResumeCheck::Whole { unsaved: Vec::new() } };
    let waiting_files = catalog.files.take();
    catalog.files = pinned;
    if still.fires.is_empty() {
        return Some(Question { key: String::new(), fires: 0 });
    }
    let mut waiting = json!({
        "source": run.source,
        "files": waiting_files.map(|files| files.0).unwrap_or_default(),
        "fires": still.fires.iter().map(place_json).collect::<Vec<_>>(),
    });
    if let ResumeCheck::Relaxed(view) = &check {
        waiting["resume"] = serde_json::to_value(view).expect("a resume view is always JSON");
    }
    let key = json!({ "own": run.own, "waiting": waiting }).to_string();
    Some(Question { key, fires: still.fires.len() })
}

fn place_json(place: &Place) -> Json {
    let mut json = json!({ "at": [place.at.0, place.at.1] });
    if let Some(file) = &place.file {
        json["file"] = json!(file);
    }
    json
}

/// The answer being added up.
#[derive(Default)]
struct Sums {
    /// Each distinct finding (as the checker wrote it) and the runs it holds
    /// for, in the order first seen.
    findings: Vec<(Json, Vec<Json>)>,
    compared: u64,
    unjudged: u64,
    skipped: u64,
}

impl Sums {
    fn unreadable(&mut self) {
        self.unjudged += 1;
        self.skipped += 1;
    }

    /// The checker's `answered` for the run `id`, which asked about `fires`.
    fn take(&mut self, id: &Json, answered: &Json, fires: usize) {
        let counts = (answered.get("compared").and_then(Json::as_u64), answered.get("unjudged").and_then(Json::as_u64), answered.get("findings").and_then(Json::as_array));
        let (Some(compared), Some(unjudged), Some(findings)) = counts else {
            // An answer that does not read judged nothing.
            self.unjudged += fires as u64;
            self.skipped += 1;
            return;
        };
        self.compared += compared;
        self.unjudged += unjudged;
        for finding in findings {
            match self.findings.iter_mut().find(|(known, _)| known == finding) {
                Some((_, runs)) => {
                    if !runs.contains(id) {
                        runs.push(id.clone());
                    }
                }
                None => self.findings.push((finding.clone(), vec![id.clone()])),
            }
        }
    }

    fn to_json(self) -> Json {
        let findings: Vec<Json> = self
            .findings
            .into_iter()
            .map(|(mut finding, runs)| {
                finding["runs"] = Json::Array(runs);
                finding
            })
            .collect();
        json!({ "findings": findings, "compared": self.compared, "unjudged": self.unjudged, "skipped": self.skipped })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value as Json;

    use super::*;

    const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

    /// A state written by hand: the run is at the first statement of `m`.
    fn state() -> Json {
        wire(json!({ "version": 4, "address": "s0", "bindingName": null, "scopeChain": [] }))
    }

    fn wire(value: Json) -> Json {
        match value {
            Json::Array(items) => json!(["l", items.into_iter().map(wire).collect::<Vec<_>>()]),
            Json::Object(map) => json!(["o", map.into_iter().map(|(k, v)| json!([k, wire(v)])).collect::<Vec<_>>()]),
            scalar => scalar,
        }
    }

    const FIRING: &str = "function m() {\n  fire Decide(1)\n}\n";

    fn run(id: &str, source: &str) -> Json {
        json!({ "id": id, "source": source, "movementName": "m", "libraries": {}, "state": state(), "own": null })
    }

    /// The call, with each question the checker is asked recorded and
    /// answered `answered`.
    fn asking(runs: Vec<Json>, answered: &Json) -> (Json, Vec<String>) {
        let mut questions = Vec::new();
        let request = json!({ "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(), "runs": runs });
        let answer = answer(&request, &mut |text| {
            questions.push(text.to_string());
            answered.clone()
        });
        (answer, questions)
    }

    const ONE_FINDING: &str = r#"{"compared":1,"unjudged":0,"findings":[{"at":[2,3],"function":"Decide","fails":"MOVENG_FIRE_MISSING","target":{},"message":"gone"}]}"#;

    fn finding_answer() -> Json {
        serde_json::from_str(ONE_FINDING).unwrap()
    }

    #[test]
    fn identical_questions_are_asked_once() {
        let (answer, questions) = asking(vec![run("r1", FIRING), run("r2", FIRING), run("r3", "function m() {\n  x = 1\n  fire Decide(2)\n}\n")], &finding_answer());
        assert_eq!(questions.len(), 2, "{questions:?}");
        // Each run is counted in the sums, asked or not.
        assert_eq!((&answer["compared"], &answer["unjudged"]), (&json!(3), &json!(0)));
        assert_eq!(answer["findings"][0]["runs"], json!(["r1", "r2", "r3"]));
    }

    #[test]
    fn a_differing_current_text_is_a_new_question() {
        let mut other = run("r2", FIRING);
        other["own"] = json!("function Decide() {\n}\n");
        let (_, questions) = asking(vec![run("r1", FIRING), other], &finding_answer());
        assert_eq!(questions.len(), 2);
    }

    #[test]
    fn the_question_leads_with_the_catalog_and_reads_as_the_checker_does() {
        let (_, questions) = asking(vec![run("r1", FIRING)], &finding_answer());
        let asked: Json = serde_json::from_str(&questions[0]).unwrap();
        assert_eq!(asked["catalog"], serde_json::from_str::<Json>(CATALOG).unwrap());
        assert_eq!(asked["own"], Json::Null);
        assert_eq!(asked["waiting"]["source"], json!(FIRING));
        assert_eq!(asked["waiting"]["fires"], json!([{ "at": [2, 3] }]));
        assert_eq!(asked["waiting"]["files"], json!({}));
    }

    #[test]
    fn a_run_with_no_fire_asks_nothing() {
        let (answer, questions) = asking(vec![run("r1", "function m() {\n  x = 1\n}\n")], &finding_answer());
        assert_eq!(questions, Vec::<String>::new());
        assert_eq!(answer, json!({ "findings": [], "compared": 0, "unjudged": 0, "skipped": 0 }));
    }

    #[test]
    fn a_run_that_cannot_be_read_adds_one_unjudged_and_never_fails_the_call() {
        let mut bad_state = run("r2", FIRING);
        bad_state["state"] = json!(["o", 5]);
        let mut missing_library = run("r3", FIRING);
        missing_library["state"] = wire(json!({ "version": 4, "address": "s0", "bindingName": null, "scopeChain": [], "libraries": [{ "path": "lib/x", "source": "export function f() {\n}\n" }] }));
        let runs = vec![run("r1", "function m( {"), bad_state, missing_library, json!({ "id": "r4" }), run("r5", FIRING)];
        let (answer, questions) = asking(runs, &finding_answer());
        assert_eq!(questions.len(), 1, "only the readable run asks: {questions:?}");
        assert_eq!((&answer["compared"], &answer["unjudged"], &answer["skipped"]), (&json!(1), &json!(4), &json!(4)), "{answer}");
        assert_eq!(answer["findings"][0]["runs"], json!(["r5"]));
    }

    #[test]
    fn a_state_a_resume_would_refuse_is_not_compared() {
        let mut old_version = run("r1", FIRING);
        old_version["state"] = wire(json!({ "version": 1, "address": "s0", "bindingName": null, "scopeChain": [] }));
        let mut not_suspended = run("r2", FIRING);
        not_suspended["state"] = wire(json!({ "version": 4, "address": "s0", "bindingName": null, "scopeChain": [], "suspended": false }));
        let (answer, questions) = asking(vec![old_version, not_suspended], &finding_answer());
        assert_eq!(questions, Vec::<String>::new());
        assert_eq!(answer, json!({ "findings": [], "compared": 0, "unjudged": 2, "skipped": 2 }));
    }

    /// The wire form of a resume view, as the checker's request reads it.
    #[test]
    fn a_resume_view_is_sent_as_the_checker_reads_it() {
        use movement_checker::resume_view::{HeldDeclaration, ResumeView, TextPlace};
        let view = ResumeView {
            held: vec![
                HeldDeclaration { file: None, at: [4, 3], name: "b".into(), types: vec![json!({ "field": "text" })] },
                HeldDeclaration { file: Some("lib/x".into()), at: [2, 5], name: "c".into(), types: vec![json!({ "live": true })] },
            ],
            past: vec![TextPlace { file: None, at: [3, 3] }, TextPlace { file: Some("lib/x".into()), at: [1, 1] }],
            live: vec![],
        };
        let expected = json!({
            "held": [{ "at": [4, 3], "name": "b", "types": [{ "field": "text" }] }, { "file": "lib/x", "at": [2, 5], "name": "c", "types": [{ "live": true }] }],
            "past": [{ "at": [3, 3] }, { "file": "lib/x", "at": [1, 1] }],
            "live": [],
        });
        assert_eq!(serde_json::to_value(&view).unwrap(), expected);
        let read: ResumeView = serde_json::from_value(expected).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), serde_json::to_value(&view).unwrap());
    }

    #[test]
    fn a_supplied_library_is_part_of_the_question_and_resolves_the_state() {
        let mut with_library = run("r1", FIRING);
        with_library["state"] = wire(json!({ "version": 4, "address": "s0", "bindingName": null, "scopeChain": [], "libraries": [{ "path": "lib/x", "hash": "abc" }] }));
        with_library["libraries"] = json!({ "lib/x": "export function f() {\n}\n" });
        let (_, questions) = asking(vec![with_library], &finding_answer());
        let asked: Json = serde_json::from_str(&questions[0]).unwrap();
        assert_eq!(asked["waiting"]["files"], json!({ "lib/x": { "source": "export function f() {\n}\n" } }));
    }

    #[test]
    fn the_same_run_at_two_places_is_named_once() {
        let (answer, _) = asking(vec![run("r1", FIRING), run("r1", "function m() {\n  x = 1\n  fire Decide(2)\n}\n")], &finding_answer());
        assert_eq!(answer["findings"][0]["runs"], json!(["r1"]));
    }

    #[test]
    fn a_request_that_does_not_read_is_refused_by_name() {
        let refused = waiting_fires(&json!({ "runs": [] }));
        assert!(refused["error"]["message"].as_str().unwrap().contains("{ catalog, runs"), "{refused}");
        let refused = waiting_fires(&json!({ "catalog": 3, "runs": [] }));
        assert!(refused["error"]["message"].as_str().unwrap().contains("catalog does not load"), "{refused}");
    }

    // ── the report and the fire agree ──

    use crate::bindings::Binding;
    use crate::env::{self, ValueBinding};
    use crate::fire::{FireRefusal, FireTarget, fire_fits};

    /// The type declarations both texts share.
    const TYPES: &str = "type A2 = <\"a\" | \"b\">\ntype A2r = <\"b\" | \"a\">\ntype A3 = <\"a\" | \"b\" | \"c\">\nnode Deal {\n  Name: <text>\n}\n";

    #[derive(Debug, PartialEq, Clone, Copy)]
    enum Verdict {
        Fits,
        Misfit,
        /// The comparison cannot say: nothing is asserted of the engine.
        Unjudged,
    }
    use Verdict::*;

    /// One row: a run holding a value of `argument`'s written type fires
    /// `Decide`, which the current text declares as taking `parameter` (as
    /// written, `d: <…>`), with `also` declared after it; `verdict` is the
    /// comparison's, `samples` values a run may hold (`{"$file": …}` a file),
    /// and `unchanged` whether the comparison finds `Decide` as the run's own
    /// text declared it (then it judges nothing, and the samples show the
    /// engine takes them all the same).
    struct Row {
        argument: &'static str,
        parameter: &'static str,
        also: &'static str,
        verdict: Verdict,
        samples: &'static str,
        unchanged: bool,
    }

    const fn row(argument: &'static str, parameter: &'static str, verdict: Verdict, samples: &'static str) -> Row {
        Row { argument, parameter, also: "", verdict, samples, unchanged: false }
    }

    impl Row {
        const fn also(self, also: &'static str) -> Row {
            Row { also, ..self }
        }

        const fn unchanged(self) -> Row {
            Row { unchanged: true, ..self }
        }
    }

    const ROWS: &[Row] = &[
        row("text", "d: <text>", Fits, r#"["x"]"#).unchanged(),
        row("text", "d: <date>", Fits, r#"["x"]"#).unchanged(),
        row("date", "d: <text>", Fits, r#"["2020-01-01"]"#).unchanged(),
        row("datetime", "d: <date>", Fits, r#"["2020-01-01T00:00:00Z"]"#).unchanged(),
        row("number", "d: <number>", Fits, "[1, 2.5]").unchanged(),
        row("boolean", "d: <boolean>", Fits, "[true, false]").unchanged(),
        row("number", "d: <text>", Misfit, "[1]"),
        row("text", "d: <number>", Misfit, r#"["x"]"#),
        row("boolean", "d: <number>", Misfit, "[true]"),
        row("json", "d: <json>", Fits, r#"[null, 1, "x", [1], {"k": 1}]"#).unchanged(),
        row("text", "d: <json>", Fits, r#"["x"]"#),
        row("json", "d: <text>", Misfit, r#"[1, "x"]"#),
        row("A2", "d: <A3>", Fits, r#"["a", "b"]"#),
        row("A3", "d: <A2>", Misfit, r#"["a", "b", "c"]"#),
        row("A2", "d: <A2r>", Fits, r#"["a", "b"]"#),
        row("A2", "d: <text>", Fits, r#"["a", "b"]"#),
        row("text", "d: <A2>", Misfit, r#"["a", "zzz"]"#),
        row("A2[]", "d: <A3[]>", Fits, r#"[["a"], [], ["a", "b"]]"#),
        row("A3[]", "d: <A2[]>", Misfit, r#"[["a"], ["c"]]"#),
        row("number[]", "d: <text[]>", Misfit, "[[1]]"),
        row("text", "d: <text & Brand<\"claim:email/address\">>", Fits, r#"["x"]"#).unchanged(),
        row("text", "d: <Deal>", Misfit, r#"["x"]"#),
        row("number", "d: <Deal>", Misfit, "[1]"),
        row("text", "d", Misfit, r#"["x"]"#),
        row("text", "d: <Nosuch>", Unjudged, r#"["x"]"#),
        // Data against a declared node, by kind. The row form types the
        // argument by a parameter, so the data is an object, judged as a
        // node the run built is.
        row("{Name: text}", "d: <Deal>", Fits, r#"[{"Name": "x"}]"#),
        row("{Name: text}", "d: <Deal2>", Fits, r#"[{"Name": "x"}]"#).also("node Deal2 {\n  Name: <text>\n  Amount: <number | null>\n}\n"),
        row("{Name: text}", "d: <Deal2>", Fits, r#"[{"Name": "x"}]"#).also("node Deal2 {\n  Name: <date>\n}\n"),
        row("{Name: text}", "d: <Deal2>", Misfit, r#"[{"Name": "x"}]"#).also("node Deal2 {\n  Name: <text>\n  Amount: <number>\n}\n"),
        row("{Name: text}", "d: <Deal2>", Misfit, r#"[{"Name": "x"}]"#).also("node Deal2 {\n  Name: <number>\n}\n"),
        // An object holding a file is saved as a held map, which meets a
        // node in no arm.
        row("{Name: text, f: file}", "d: <Deal>", Misfit, r#"[{"Name": "x", "f": {"$file": "h1"}}]"#),
        // An object with an optional key.
        row("{a: text}", "d: <{a: text, b?: number}>", Fits, r#"[{"a": "x"}]"#),
        row("{a: text, b?: number}", "d: <{a: text, b?: number}>", Fits, r#"[{"a": "x"}, {"a": "x", "b": null}, {"a": "x", "b": 1}]"#).unchanged(),
        row("{a: text, b?: number}", "d: <{a: text, b: number}>", Misfit, r#"[{"a": "x"}, {"a": "x", "b": 1}]"#),
    ];

    /// Rows where the engine and the comparison are known to disagree, with
    /// why: none today.
    const DISAGREEING: &[(&str, &str)] = &[];

    /// A sample as the value a run holds: JSON, with `{"$file": handle}` a
    /// file.
    fn held(sample: &Json) -> crate::js::Js {
        use crate::js::{Js, JsObject};
        match sample {
            Json::Object(map) if map.len() == 1 && map.contains_key("$file") => {
                let handle = map["$file"].as_str().map(str::to_string);
                Js::File(std::rc::Rc::new(crate::file::FileHandle { id: 0, handle, display: JsObject::new() }))
            }
            Json::Array(items) => Js::array(items.iter().map(held).collect()),
            Json::Object(map) => {
                let mut object = JsObject::new();
                for (k, v) in map {
                    object.set(k.clone(), held(v));
                }
                Js::object(object)
            }
            scalar => env::js_of_json(scalar),
        }
    }

    /// A value as a run saves it, as a park's own serialiser writes it.
    fn saved(value: &Json) -> Json {
        let value = held(value);
        crate::run::with_bare_run("", |run| env::encode_plain(&crate::park::serialize_alone(run, &Binding::Value(ValueBinding { value, trail: None, many: false })).unwrap()))
    }

    #[test]
    fn the_report_and_the_fire_agree() {
        let catalog = CatalogSnapshot::load(CATALOG).unwrap();
        let mut disagreements = Vec::new();
        for &Row { argument, parameter, also, verdict: expected, samples, unchanged } in ROWS {
            let samples: Vec<Json> = serde_json::from_str(samples).unwrap();
            let waiting = format!("{TYPES}function Decide(d: <{argument}>) {{\n  x = 1\n}}\nfunction Go(v: <{argument}>) {{\n  fire Decide(v)\n}}\n");
            let current = format!("{TYPES}function Decide({parameter}) {{\n  x = 1\n}}\n{also}");
            let line = TYPES.matches('\n').count() + 5;
            let request = json!({ "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(), "own": current, "waiting": { "source": waiting, "files": {}, "fires": [{ "at": [line, 3] }] } });
            let report = movement_checker::fires_fit::fires_fit_json(&request.to_string());
            let label = format!("{argument} -> {parameter}{}", if also.is_empty() { String::new() } else { format!(" ({})", also.lines().next().unwrap_or_default()) });
            assert!(report.get("error").is_none(), "{label}: {report}");
            let found = report["findings"].as_array().unwrap();
            let verdict = match (found.len(), report["unjudged"].as_u64().unwrap()) {
                (0, 0) => Fits,
                (0, _) => Unjudged,
                (_, _) => Misfit,
            };
            assert_eq!(verdict, expected, "{label}: the comparison's own verdict changed: {report}");
            assert_eq!(report["unchanged"], json!(u64::from(unchanged)), "{label}: whether `Decide` is unchanged: {report}");
            if found.iter().any(|f| f["fails"] != json!("MOVENG_FIRE_MISFIT")) {
                panic!("{label}: a function that is there is reported missing: {report}");
            }
            if verdict == Unjudged {
                continue;
            }
            let refused: Vec<&Json> = samples
                .iter()
                .filter(|value| matches!(fire_fits(&FireTarget { source: &current, function: "Decide", exported: false }, &catalog, &[saved(value)]), Err(FireRefusal::Misfit(_) | FireRefusal::Missing(_))))
                .collect();
            let agrees = match verdict {
                Fits => refused.is_empty(),
                Misfit => !refused.is_empty(),
                Unjudged => true,
            };
            if !agrees {
                disagreements.push(format!("{label}: the comparison says {verdict:?}; the engine refuses {refused:?} of {samples:?}"));
            }
        }
        let (known, unknown): (Vec<_>, Vec<_>) = disagreements.iter().partition(|d| DISAGREEING.iter().any(|(label, _)| d.starts_with(label)));
        assert!(unknown.is_empty(), "the comparison and the engine's judgement disagree:\n{}", unknown.iter().map(|d| d.as_str()).collect::<Vec<_>>().join("\n"));
        assert!(known.len() == DISAGREEING.len(), "a known disagreement no longer disagrees: remove it from DISAGREEING");
    }
}
