//! The programs: a fixed set of this tool's own, over the fake `crm`, and,
//! for the whole run, the equality corpus the list speed work compared two
//! builds on (handbook chapters and answers, module sections, every tracked
//! `.mvt`, the rules fixtures, every program literal of the checker's and
//! engine's tests, the language crate's corpora), a JSON file named by
//! `PAUSE_EVERYWHERE_CORPUS`: `{catalogs, sources, inputs}`.

use serde_json::{Value as Json, json};

use crate::host;

pub struct Program {
    pub name: String,
    /// The segment input that starts the run, with no `suspendAt`.
    pub input: Json,
}

const CRM_CATALOG: &str = r#"{"adapters":{"crm":{"constructionArgs":[{"name":"credentials","kind":"credential","required":true}],"schemas":{"north":{
    "positions":{
        "Deal":{"properties":{"Name":"text","Stage":"text","Amount":"number","Value":"number"},"edges":{"Values":{"target":"Value"}}},
        "Value":{"properties":{"Amount":"number"},"edges":{}}
    },
    "collections":{"Deals":{"target":"Deal"}},
    "writableRoots":{"Deal":{"fields":{"Name":"text","Amount":"number"},"resultShape":{"externalId":"text","Name":"text","Amount":"number"}}}}}}},"credentials":{"north":{"adapters":["crm"]}},
    "plugins":{"fetch_url":{"args":["url"],"requiredArgs":["url"],"priced":true,"output":{"kind":"value","type":"text"}}}}"#;

const HEADER: &str = "import { crm } from adapters\nimport { north } from credentials\nimport { fetchUrl } from plugins\nsrc = connect crm using north\n\n\
function score(d: <src-[:Deals]->>) {\n  return d.Amount * d.Value\n}\n\n\
function big(d: <src-[:Deals]->>) {\n  return d.Amount > 40\n}\n\n\
function twice(x: <number>) {\n  y = x * 2\n  return y\n}\n\n";

pub fn template(source: &str, catalog: &Json, movement: &str) -> Json {
    json!({
        "entry": "segment", "source": source, "nativeCheck": true, "languageVersion": movement_engine::embed::LANGUAGE_VERSION,
        "segmentId": "g1", "movementName": movement, "event": null, "now": host::NOW, "seed": 1,
        "recordsReturned": true, "args": [], "recording": { "level": "values" }, "catalog": catalog, "serves": host::SERVES,
    })
}

pub fn own(name: &str, body: &str) -> Program {
    let source = format!("{HEADER}function Go() {{\n{body}}}\n");
    Program { name: format!("own|{name}"), input: template(&source, &serde_json::from_str(CRM_CATALOG).unwrap(), "Go") }
}

/// This tool's own programs: each kind of place a run can pause, in a
/// program small enough to read. The committed test runs these.
pub fn own_programs() -> Vec<Program> {
    let xs = "  xs = [5, 3, 8, 1, 9, 2, 7]\n";
    [
        ("straight line", "  a = 1\n  b = a + 2\n  c = b * 3\n  return c\n".to_string()),
        ("function calls", "  a = twice(3)\n  b = twice(a) + twice(1)\n  return b\n".to_string()),
        ("if arms", "  a = twice(2)\n  if (a > 3) {\n    b = twice(a)\n    return b\n  } else {\n    return 0\n  }\n".to_string()),
        ("map over a function", format!("{xs}  ys = map(xs, (x) => twice(x))\n  return ys\n")),
        ("map with a body", format!("{xs}  ys = map(xs, (x) => {{\n    y = twice(x)\n    return y + 1\n  }})\n  return ys\n")),
        ("fold", format!("{xs}  return reduce(xs, (c, x) => c + twice(x), 0)\n")),
        ("walk block", "  found = src-[d:Deals WHERE d.Amount > 40]-> {\n    n = d.Name\n    return n\n  }\n  return found\n".to_string()),
        ("walk order by a function", "  return src-[d:Deals ORDER BY score(d) DESC LIMIT 3]-> {\n    return d.Name\n  }\n".to_string()),
        ("write", "  w = write src-[:Deals]-> { Name: \"n\", Amount: twice(4) }\n  return 1\n".to_string()),
        ("random", "  a = Number.random(100)\n  b = twice(1)\n  c = Number.random(100) + Number.random(100)\n  return [a, b, c]\n".to_string()),
        ("parallel arms", "  all(\n    () => {\n      a = twice(1)\n      w = write src-[:Deals]-> { Name: \"a\", Amount: a }\n    },\n    () => {\n      b = twice(2)\n      w = write src-[:Deals]-> { Name: \"b\", Amount: b }\n    },\n  )\n  return 1\n".to_string()),
        ("priced call", "  page = fetchUrl(\"x\")\n  b = twice(1)\n  return page\n".to_string()),
        ("a real wait", format!("{xs}  a = twice(1)\n  await sleep(1h)\n  b = twice(a)\n  return b\n")),
        ("a wait in a member", "  xs = [1, 2, 3, 4, 5]\n  return map(xs, (x) => {\n    if (x == 3) {\n      await sleep(1h)\n    }\n    return twice(x)\n  })\n".to_string()),
    ]
    .into_iter()
    .map(|(name, body)| own(name, &body))
    .collect()
}

/// The parameterless functions a file declares, each a run; a file with
/// none is run as its own body.
fn functions_of(source: &str) -> Vec<String> {
    let Ok(root) = movement_engine::program::parse(source) else { return vec![String::new()] };
    let found: Vec<String> = root
        .program
        .statements
        .iter()
        .filter_map(|s| match s {
            movement_parser::ast::Statement::Movement(m) if m.params.is_empty() => Some(m.name.clone()),
            _ => None,
        })
        .collect();
    if found.is_empty() { vec![String::new()] } else { found }
}

/// Every program of the corpus file at `path`, as the list speed work's
/// harness ran each: a source under each catalog it names, once per
/// parameterless function; and each recorded segment input.
pub fn corpus_programs(path: &str) -> Vec<Program> {
    let cases: Json = serde_json::from_str(&std::fs::read_to_string(path).expect("the corpus file reads")).expect("the corpus file is JSON");
    let mut programs = Vec::new();
    for case in cases["sources"].as_array().expect("the corpus lists sources") {
        let source = case["source"].as_str().expect("a source's text");
        for key in case["catalogs"].as_array().expect("a source's catalogs") {
            let key = key.as_str().expect("a catalog's name");
            let mut catalog = cases["catalogs"][key].clone();
            if let Some(files) = case.get("files").and_then(Json::as_object) {
                catalog["files"] = files.iter().map(|(p, t)| (p.clone(), json!({ "source": t }))).collect();
            }
            for function in functions_of(source) {
                let name = format!("{}|{key}|{function}", case["name"].as_str().expect("a source's name"));
                programs.push(Program { name, input: template(source, &catalog, &function) });
            }
        }
    }
    for case in cases["inputs"].as_array().expect("the corpus lists inputs") {
        let mut input = case["input"].clone();
        if let Some(input) = input.as_object_mut() {
            input.remove("checkCache");
        }
        programs.push(Program { name: format!("input|{}", case["name"].as_str().expect("an input's name")), input });
    }
    // A transcript keys a program by its name, so a repeated one is numbered.
    let mut seen = std::collections::BTreeMap::<String, usize>::new();
    for program in &mut programs {
        let n = seen.entry(program.name.clone()).or_default();
        *n += 1;
        if *n > 1 {
            program.name = format!("{}#{n}", program.name);
        }
    }
    programs
}
