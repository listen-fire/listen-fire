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
    /// The host cancels the run once it has read this many distinct fields.
    pub cancel_after: Option<usize>,
    /// A recorded segment input (the bench's), whose points are capped harder.
    pub recorded: bool,
    /// Why a function of this source was left out, when the rules cannot fill what it takes.
    pub left_out: Vec<String>,
    /// A handbook claim its own tests hold to run (status `runs`, not exempt).
    pub held_to_run: bool,
}

impl Program {
    fn new(name: String, input: Json) -> Program {
        Program { name, input, cancel_after: None, recorded: false, left_out: Vec::new(), held_to_run: false }
    }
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
        // A connection's credential reaches the host by name, as a host that has stored it would name it.
        "credentialIds": catalog["credentials"].as_object().map(|c| c.keys().map(|k| (k.clone(), json!(k))).collect::<serde_json::Map<_, _>>()).unwrap_or_default(),
    })
}

/// `template`, started as `entry` says: its function, its arguments or its event.
pub fn started(source: &str, catalog: &Json, entry: &crate::fit::Entry) -> Json {
    let mut input = template(source, catalog, &entry.movement);
    input["args"] = Json::Array(entry.args.clone());
    input["event"] = entry.event.clone();
    if !entry.event.is_null() {
        input.as_object_mut().expect("a segment input is an object").remove("args");
    }
    input
}

pub fn own(name: &str, body: &str) -> Program {
    let source = format!("{HEADER}function Go() {{\n{body}}}\n");
    Program::new(format!("own|{name}"), template(&source, &serde_json::from_str(CRM_CATALOG).unwrap(), "Go"))
}

/// A whole source of its own over the fake `crm`, run from `Go`.
fn whole(name: &str, source: &str) -> Program {
    Program::new(format!("own|{name}"), template(source, &serde_json::from_str(CRM_CATALOG).unwrap(), "Go"))
}

const CONNECTED: &str = "import { crm } from adapters\nimport { north } from credentials\nsrc = connect crm using north\n";

/// The smallest program found for each finding, cut down from the
/// program it was first seen on. Each shows its finding only with the
/// finding's entry left out (`PAUSE_EVERYWHERE_WITHOUT`).
pub fn smallest_programs() -> Vec<Program> {
    vec![
        whole("F1 smallest", "function one() {\n  return 1\n}\n\nfunction Go() {\n  return one()\n}\n"),
        whole("F4 smallest", "function Go() {\n  rs = [{ Name: \"a\" }, { Name: \"b\" }]\n  return Text.sort(rs, (r) => r.Name, { order: \"desc\" })\n}\n"),
        own("F6 smallest", "  amounts = [1200, 400, 900]\n  average = Number.average(amounts)\n  lowest = Number.smallest(amounts)\n  highest = Number.largest(amounts)\n  w = write src-[:Deals]-> { Name: \"${average}/${Number.toText(lowest) ?? \"\"}/${Number.toText(highest) ?? \"\"}\", Amount: 1 }\n  return 1\n"),
        whole("F5 smallest", "function Go() {\n  await until(() => {\n    return true\n  }, { every: 1h })\n  return 1\n}\n"),
        whole("F2 smallest", "function Go() {\n  return map([1, 2], (x) => x)\n}\n"),        whole("F3 smallest", &format!("{CONNECTED}\nfunction Go() {{\n  found = src-[d:Deals]-> {{\n    return d.Name\n  }}\n  return found\n}}\n")),
    ]
}

/// The list speed work's harness's own 97 programs (its `own_cases`), body
/// for body, under this tool's header and catalog (which add `twice` and a
/// writable `Deals`; no body uses either). They hold most of the corpus's
/// own waits. Two are cancelled by the host after nine field reads, two
/// run under a cost cap of four priced calls.
pub fn harness_programs() -> Vec<Program> {
    let xs = "  xs = [5, 3, 8, 1, 9, 2, 7]\n";
    let rs = "  rs = [{ Name: \"a\", Amount: 30 }, { Name: \"b\", Amount: 10 }, { Name: \"c\", Amount: 20 }]\n";
    let mut cases: Vec<(String, String)> = Vec::new();
    let flat = [
        ("map", "map(xs, (x) => x + 1)"),
        ("filter", "filter(xs, (x) => x % 2 == 0)"),
        ("reduce", "reduce(xs, (c, x) => c + x, 0)"),
        ("reduce no start", "reduce(xs, (c, x) => c + x)"),
        ("indexMap", "List.indexMap(xs, (x, i) => x * i)"),
        ("indexFold", "List.indexFold(xs, (c, x, i) => c + x * i, 0)"),
        ("map2", "List.map2(xs, List.reverse(xs), (a, b) => a - b)"),
        ("mapFold", "List.mapFold(xs, (c, x) => [c + x, x * 2], 0)"),
        ("reduceRight", "List.reduceRight(xs, (c, x) => c - x, 100)"),
        ("foldUntil", "List.foldUntil(xs, (c, x) => { return { value: c + x, done: c > 10 } }, 0)"),
        ("scan", "List.scan(xs, (c, x) => c + x, 0)"),
        ("takeWhile", "List.takeWhile(xs, (x) => x > 2)"),
        ("dropWhile", "List.dropWhile(xs, (x) => x > 2)"),
        ("splitWhile", "List.splitWhile(xs, (x) => x > 2)"),
        ("chunk", "List.chunk(xs, (x) => x % 2)"),
        ("flatMap", "List.flatMap(xs, (x) => [x, x * 10])"),
        ("range", "Number.range(0, 6, (c, i) => c + i * i, 0)"),
        ("sort by key", "Number.sort(rs, (r) => r.Amount)"),
        ("text sort by key", "Text.sort(rs, (r) => r.Name)"),
        ("groupBy", "List.groupBy(xs, (x) => \"${x % 3}\")"),
        ("keyBy", "List.keyBy(rs, (r) => r.Name)"),
        ("first of filter", "first(filter(xs, (x) => x > 7))"),
    ];
    for (name, expr) in flat {
        cases.push((format!("flat {name}"), format!("{xs}{rs}  return {expr}\n")));
        let inner = expr.replace("xs", "ys");
        cases.push((format!("nested {name}"), format!("{xs}{rs}  return map([xs, List.reverse(xs)], (ys) => {inner})\n")));
    }
    let folds = [
        ("reduce", "reduce(xs, (acc, x) => {B}, {S})"),
        ("indexFold", "List.indexFold(xs, (acc, x, i) => {B}, {S})"),
        ("reduceRight", "List.reduceRight(xs, (acc, x) => {B}, {S})"),
        ("foldUntil", "List.foldUntil(xs, (acc, x) => { return { value: {B}, done: x == 9 } }, {S})"),
        ("range", "Number.range(0, 6, (acc, x) => {B}, {S})"),
        ("scan", "List.scan(xs, (acc, x) => {B}, {S})"),
        ("mapFold", "List.mapFold(xs, (acc, x) => [{B}, x], {S})"),
    ];
    for (name, shape) in folds {
        for (kind, body, start) in [("number", "acc + x", "0"), ("list", "List.compact(acc, x)", "[]"), ("text", "\"${acc}-${x}\"", "\"\"")] {
            cases.push((format!("fold {name} builds a {kind}"), format!("{xs}  return {}\n", shape.replace("{B}", body).replace("{S}", start))));
        }
    }
    let walks = [
        ("where", "src-[d:Deals WHERE d.Amount > 40]->"),
        ("order by", "src-[d:Deals ORDER BY d.Amount DESC]->"),
        ("order by limit", "src-[d:Deals ORDER BY d.Amount DESC LIMIT 3]->"),
        ("all three", "src-[d:Deals WHERE d.Stage != \"Lost\" ORDER BY d.Amount LIMIT 4]->"),
        ("where call", "src-[d:Deals WHERE big(d)]->"),
        ("order by call", "src-[d:Deals ORDER BY score(d) DESC]->"),
        ("order by call limit", "src-[d:Deals ORDER BY score(d) DESC LIMIT 3]->"),
        ("all three calls", "src-[d:Deals WHERE big(d) ORDER BY score(d) LIMIT 4]->"),
    ];
    for (name, walk) in walks {
        cases.push((format!("walk {name}"), format!("  found = {walk} {{\n    return d.Name\n  }}\n  return found\n")));
        cases.push((format!("walk {name} counted"), format!("  return count({walk})\n")));
    }
    let mut programs: Vec<Program> = cases.into_iter().map(|(name, body)| harness(&name, &body, None, None)).collect();
    let reads_map = "  return map(src-[d:Deals ORDER BY d.Name]->, (d) => d.Amount * d.Value)\n";
    let reads_fold = "  return reduce(src-[d:Deals ORDER BY d.Name]->, (c, d) => c + d.Amount * d.Value, 0)\n";
    let priced_map = "  return map(src-[d:Deals ORDER BY d.Name]->, (d) => { page = fetchUrl(d.Name)\n    return d.Amount })\n";
    let priced_fold = "  return reduce(src-[d:Deals ORDER BY d.Name]->, (c, d) => { page = fetchUrl(d.Name)\n    return c + d.Amount }, 0)\n";
    let fails_map = "  xs = [1, 2, 3, 4, 5]\n  return map(xs, (x) => only(List.repeat(x, x == 3 ? 2 : 1)))\n";
    let fails_fold = "  xs = [1, 2, 3, 4, 5]\n  return reduce(xs, (c, x) => c + (only(List.repeat(x, x == 3 ? 2 : 1)) ?? 0), 0)\n";
    let parks_map = "  xs = [1, 2, 3, 4, 5]\n  return map(xs, (x) => {\n    if (x == 3) {\n      await sleep(1h)\n    }\n    return x * 2\n  })\n";
    let parks_fold = "  xs = [1, 2, 3, 4, 5]\n  return reduce(xs, (c, x) => {\n    if (x == 3) {\n      await sleep(1h)\n    }\n    return List.compact(c, x)\n  }, [0])\n";
    let parks_fold_twice = "  xs = [1, 2, 3, 4, 5]\n  return reduce(xs, (c, x) => {\n    if (x == 2 || x == 4) {\n      await sleep(1h)\n    }\n    return \"${c}${x}\"\n  }, \"\")\n";
    let parks_indexfold = "  xs = [1, 2, 3, 4, 5]\n  return List.indexFold(xs, (c, x, i) => {\n    if (i == 2) {\n      await sleep(1h)\n    }\n    return c + x * i\n  }, 0)\n";
    let parks_folduntil = "  xs = [1, 2, 3, 4, 5]\n  return List.foldUntil(xs, (c, x) => {\n    if (x == 2) {\n      await sleep(1h)\n    }\n    return { value: c + x, done: x == 4 }\n  }, 0)\n";
    let parks_range = "  return Number.range(0, 5, (c, i) => {\n    if (i == 3) {\n      await sleep(1h)\n    }\n    return c + i\n  }, 10)\n";
    let parks_reduce_right = "  xs = [1, 2, 3, 4, 5]\n  return List.reduceRight(xs, (c, x) => {\n    if (x == 2) {\n      await sleep(1h)\n    }\n    return c - x\n  }, 100)\n";
    let parks_reduce_nostart = "  xs = [1, 2, 3, 4, 5]\n  return reduce(xs, (c, x) => {\n    if (x == 4) {\n      await sleep(1h)\n    }\n    return c + x\n  })\n";
    for (name, body, cancel, cap) in [
        ("map reads", reads_map, None, None),
        ("fold reads", reads_fold, None, None),
        ("map reads, cancelled", reads_map, Some(9), None),
        ("fold reads, cancelled", reads_fold, Some(9), None),
        ("map pays, cost cap", priced_map, None, Some(4_000_000.0)),
        ("fold pays, cost cap", priced_fold, None, Some(4_000_000.0)),
        ("map fails in the middle", fails_map, None, None),
        ("fold fails in the middle", fails_fold, None, None),
        ("map parks", parks_map, None, None),
        ("fold parks", parks_fold, None, None),
        ("fold parks twice", parks_fold_twice, None, None),
        ("indexFold parks", parks_indexfold, None, None),
        ("foldUntil parks", parks_folduntil, None, None),
        ("range parks", parks_range, None, None),
        ("reduceRight parks", parks_reduce_right, None, None),
        ("reduce no start parks", parks_reduce_nostart, None, None),
    ] {
        programs.push(harness(name, body, cancel, cap));
    }
    programs
}

fn harness(name: &str, body: &str, cancel_after: Option<usize>, cap: Option<f64>) -> Program {
    let mut program = own(name, body);
    program.name = format!("harness|{name}");
    if cancel_after.is_some() {
        program.input["cancelCheckEvery"] = json!(1);
    }
    if let Some(cap) = cap {
        program.input["spend"] = json!({ "priorMicrodollars": 0.0, "capBaselineMicrodollars": 0.0, "capMicrodollars": cap });
    }
    program.cancel_after = cancel_after;
    program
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
    .chain(gap_programs())
    .chain(boundary_programs())
    .chain(names_programs())
    .chain(smallest_programs())
    .collect()
}

/// One program for each shape of how a run finds and declares its names that
/// no program above pauses inside, each paused at every statement and woken:
/// the shapes a change to how a member, a call and a name read are set up
/// must keep. Two `parallel` arms declaring one name are the own `parallel
/// arms`. A name bound again, a parameter hiding a surrounding name and a
/// name read after the one arm that declares it are refused by the check
/// (`MOV_REBOUND_NAME`, `MOV_SHADOWED_NAME`, `MOV_NAME_UNRESOLVED`), so no
/// program runs them.
///
/// The tool pauses alone at every n-th point it counts across all programs,
/// own ones first: these hold 70 points together, a whole number of tens,
/// so the corpus's programs are paused alone where the baselines paused them.
fn names_programs() -> Vec<Program> {
    let named = [
        ("a function in a body reads a surrounding name after a wake", "  n = 1\n  f = (x: <number>) => x + n\n  a = twice(1)\n  b = f(a)\n  return [a, b]\n"),
        ("a member parks before it reads a surrounding name", "  base = 7\n  return map([1, 2, 3], (x) => {\n    y = twice(x)\n    return y + base\n  })\n"),
        ("a fold reads its carried name after a pause", "  return reduce([1, 2, 3], (c, x) => {\n    d = twice(x)\n    return c + d\n  }, 0)\n"),
    ];
    let recursion = "function down(n: <number>): <number> {\n  k = n * 10\n  if (n == 0) {\n    return k\n  }\n  return down(n - 1) + k\n}\n\nfunction Go() {\n  return down(5)\n}\n";
    named
        .into_iter()
        .map(|(name, body)| own(&format!("names: {name}"), body))
        .chain([whole("names: a function calls itself", recursion)])
        .collect()
}

/// One program for each shape the next engine change touches (how the engine
/// finds an expression's parsed form) that no program above pauses inside;
/// an index, a unary operator and a `match` had no running program in the
/// corpus either.
/// Already covered, by a program that pauses inside the shape and wakes: a
/// walk's WHERE and ORDER BY that call a function (the corpus's `harness|walk
/// where call`, `harness|walk order by call`, `harness|walk all three calls`
/// and the own `walk order by a function`; the engine refuses a pause there,
/// so each runs straight through), and a write's fields that call a function
/// (the own `write`).
fn gap_programs() -> Vec<Program> {
    [
        ("an if condition calls", "  if (twice(2) > 3) {\n    return 1\n  } else {\n    return 0\n  }\n"),
        ("a call in a larger expression", "  a = 10 + twice(3) * 2 - twice(1)\n  return a\n"),
        ("a call inside a call", "  a = twice(twice(2))\n  return a\n"),
        ("the same function twice in one statement", "  a = twice(3) + twice(3)\n  return a\n"),
        ("and, the right side skipped", "  a = twice(1) > 5 && twice(2) > 0\n  return a\n"),
        ("and, the right side evaluated", "  a = twice(1) > 1 && twice(2) > 3\n  return a\n"),
        ("or, the right side skipped", "  a = twice(1) > 1 || twice(2) > 0\n  return a\n"),
        ("or, the right side evaluated", "  a = twice(1) > 5 || twice(2) > 3\n  return a\n"),
        ("coalesce, the right side evaluated", "  a = (twice(1) > 5 ? twice(2) : null) ?? twice(3)\n  return a\n"),
        ("coalesce, the right side skipped", "  a = (twice(1) > 1 ? twice(2) : null) ?? twice(3)\n  return a\n"),
        ("a conditional, the first arm", "  a = twice(1) > 1 ? twice(2) : twice(3)\n  return a\n"),
        ("a conditional, the second arm", "  a = twice(1) > 5 ? twice(2) : twice(3)\n  return a\n"),
        ("a race of two waits", "  r = race(() => {\n    await sleep(1h)\n    return 1\n  }, () => { await sleep(2d) })\n  return r\n"),
        ("a literal written to a system","  w = write src-[:Deals]-> { Name: \"n\", Amount: 5 }\n  b = twice(1)\n  return b\n"),
        ("a call inside an index", "  xs = [5, 3, 8]\n  a = (xs[twice(1) - 1] ?? 0) + 1\n  return a\n"),
        ("a call under a minus", "  a = -twice(2) + 1\n  return a\n"),
        ("a call under a not", "  a = !(twice(1) > 5) && twice(2) > 3\n  return a\n"),
        ("a match whose field calls", "  m = match src-[:Deals]-> { unique by (Name), Name: \"n\", Amount: twice(2) }\n  b = twice(1)\n  return b\n"),
    ]
    .into_iter()
    .map(|(name, body)| own(name, body))
    .collect()
}

/// One expression holding parts that can never wait beside parts that ask
/// the host (a record's field, a list member that is a record), in a walk's
/// block and in a member over walked records, each pausing before a call in
/// every iteration: the shape an evaluation that skips the wrap for what
/// cannot wait (crate::eval) splits at. No program above runs one with a
/// pause beside it.
fn boundary_programs() -> Vec<Program> {
    [
        (
            "parts that cannot wait beside a host read, in a block",
            "  found = src-[d:Deals]-> {\n    a = 1 + d.Amount * 2\n    b = \"Deal ${d.Name}: ${a + 1}\"\n    c = d.Amount > 40 && a > 3 ? [a, -a, d.Amount] : [0, 1]\n    held = [d]\n    return [twice(a) + (c[0] ?? 0), b, b == null, held[0] == null]\n  }\n  return found\n",
        ),
        (
            "parts that cannot wait beside a host read, in a member",
            "  return map(src-[d:Deals]->, (d) => {\n    v = [d.Amount + 1, \"${d.Name}!\", 2 * 3 > 5, d.Stage ?? \"none\"]\n    return [twice(1), v, d.Amount > 2 || 1 > 2]\n  })\n",
        ),
    ]
    .into_iter()
    .map(|(name, body)| own(name, body))
    .collect()
}


/// Every program of the corpus file at `path`: a source under each catalog
/// it names, once per function the scripted host can start (`fit`); a source
/// with none is run as its own body, so how it fails is compared; and each
/// recorded segment input.
pub fn corpus_programs(path: &str) -> Vec<Program> {
    let cases: Json = serde_json::from_str(&std::fs::read_to_string(path).expect("the corpus file reads")).expect("the corpus file is JSON");
    let mut programs = Vec::new();
    // The handbook's claims, beside the corpus file: which the handbook's own
    // tests hold to run, and the claims the corpus file does not hold.
    let claims_path = std::path::Path::new(path).with_file_name("handbook-claims.json");
    let claims: Vec<Json> = std::fs::read_to_string(&claims_path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    let held: std::collections::BTreeSet<&str> = claims.iter().filter(|c| c["status"] == "runs" && c["exempt"] == false).filter_map(|c| c["name"].as_str()).collect();
    let listed: std::collections::BTreeSet<&str> = cases["sources"].as_array().into_iter().flatten().filter_map(|c| c["name"].as_str()).collect();
    let extra = claims.iter().filter(|c| c["name"].as_str().is_some_and(|name| !listed.contains(name))).map(|c| {
        let mut case = json!({ "name": c["name"], "source": c["source"], "catalogs": ["handbook"] });
        if let Some(files) = c.get("files") {
            case["files"] = files.clone();
        }
        case
    });
    let all: Vec<Json> = cases["sources"].as_array().expect("the corpus lists sources").iter().cloned().chain(extra).collect();
    for case in &all {
        let source = case["source"].as_str().expect("a source's text");
        for key in case["catalogs"].as_array().expect("a source's catalogs") {
            let key = key.as_str().expect("a catalog's name");
            let mut catalog = cases["catalogs"][key].clone();
            if let Some(files) = case.get("files").and_then(Json::as_object) {
                catalog["files"] = files.iter().map(|(p, t)| (p.clone(), json!({ "source": t }))).collect();
            }
            let case_name = case["name"].as_str().expect("a source's name");
            let fitted = crate::fit::entries(source, &catalog);
            let left_out: Vec<String> = fitted.left_out.iter().map(|(function, why)| format!("{function}: {why}")).collect();
            let meant = held.contains(case_name);
            if fitted.entries.is_empty() {
                let mut program = Program::new(format!("{case_name}|{key}|"), template(source, &catalog, ""));
                program.left_out = left_out.clone();
                program.held_to_run = meant;
                programs.push(program);
            }
            for entry in &fitted.entries {
                let mut program = Program::new(format!("{case_name}|{key}|{}", entry.movement), crate::corpus::started(source, &catalog, entry));
                program.left_out = left_out.clone();
                program.held_to_run = meant;
                programs.push(program);
            }
        }
    }
    for case in cases["inputs"].as_array().expect("the corpus lists inputs") {
        let mut input = case["input"].clone();
        if let Some(input) = input.as_object_mut() {
            input.remove("checkCache");
        }
        let mut program = Program::new(format!("input|{}", case["name"].as_str().expect("an input's name")), input);
        program.recorded = true;
        programs.push(program);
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
