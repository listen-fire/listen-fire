//! Whether the clean run touched everything: each collection read, each link
//! followed, each writable type created, and one list long enough to page.

use std::collections::BTreeSet;

use super::compare::{NoRun, RunResult};
use super::facts::{kind_by_body, BodyMatch, RequestKind, RequestPattern};
use super::programs::{NestedRead, ReadPlan, RecordRead};
use super::proxy::Exchange;
use crate::json::Js;

/// One program's run, with every message it sent through the proxy.
pub struct ProgramRun {
    pub program: String,
    pub result: Result<RunResult, NoRun>,
    pub exchanges: Vec<Exchange>,
}

/// The second read program, run only because the first left links landing nothing, and what it read.
pub struct NestedRun {
    pub read: NestedRead,
    pub run: ProgramRun,
}

pub struct CleanRun {
    pub reads: ProgramRun,
    pub nested: Option<NestedRun>,
    pub writes: Vec<ProgramRun>,
    /// Where the author keeps write programs, as a failure names it.
    pub writes_folder: String,
    /// The module's requests that only read though they are not GET (`lf.kit.onlyReads`): such a query may carry its page in its body.
    pub only_reads: Vec<RequestPattern>,
    /// `lf.kit.kindByBody`: a request one of them tells is a read pages by its body too.
    pub by_body: Vec<BodyMatch>,
    /// `lf.kit.neverPages`: the record types of collections whose list the vendor never pages.
    pub never_pages: Vec<String>,
}

pub struct Coverage {
    pub collections: Count,
    pub links: Count,
    pub writes: Count,
    pub second_page: SecondPage,
    pub failures: Vec<String>,
}

/// Whether some list needed a second page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SecondPage {
    Seen,
    NotSeen,
    /// The module has no collection a program can read, so it has no list to page.
    NoReadableCollection,
    /// Every collection the kit reads is of a type `lf.kit.neverPages` declares, so no second page is judged.
    DeclaredNeverPages,
}

impl SecondPage {
    pub const NO_READABLE_COLLECTION: &'static str = "the module has no collection a program can read, so it has no list to page";
    pub const DECLARED_NEVER_PAGES: &'static str = "every list the kit reads is of a type lf.kit.neverPages declares never pages, so no second page is judged";
}

/// Each type `lf.kit.neverPages` names must be the record type of a collection the read program reads whole: a list is what pages.
pub fn never_paging_checked(plan: &ReadPlan, declared: &[String]) -> Result<(), String> {
    let listed: BTreeSet<&str> = plan.collections.iter().map(|collection| collection.record.type_name.as_str()).collect();
    match declared.iter().find(|type_name| !listed.contains(type_name.as_str())) {
        Some(unlisted) => Err(format!(
            "lf.kit.neverPages names {unlisted}, which is the record type of no collection the kit's read program reads whole (it reads: {}): name the record type of a collection",
            listed.into_iter().collect::<Vec<_>>().join(", ")
        )),
        None => Ok(()),
    }
}

/// The one line the run says of `lf.kit.neverPages`, when the module declares it.
pub fn never_paging_said(plan: &ReadPlan, declared: &[String]) -> Option<String> {
    if declared.is_empty() {
        return None;
    }
    let every_list = every_list_never_pages(plan, declared);
    let named = declared.join(", ");
    Some(if every_list {
        format!("{named}: declared never to page, and that is every list the kit reads, so no second page is judged")
    } else {
        format!("{named}: declared never to page; the kit's other lists are still judged for a second page")
    })
}

fn every_list_never_pages(plan: &ReadPlan, declared: &[String]) -> bool {
    !plan.collections.is_empty() && plan.collections.iter().all(|collection| declared.contains(&collection.record.type_name))
}

pub struct Count {
    pub done: usize,
    pub of: usize,
}

impl Coverage {
    pub fn of(plan: &ReadPlan, clean: &CleanRun) -> Coverage {
        let mut failures = Vec::new();
        let mut collections_done = 0;
        let mut links = Links::default();
        match &clean.reads.result {
            Ok(run) if run.status == "completed" => {
                for collection in &plan.collections {
                    let read = run.returned.get(&collection.name);
                    if matches!(read.and_then(|read| read.get("records")), Some(Js::Num(records)) if records.as_f64().is_some_and(|n| n > 0.0)) {
                        collections_done += 1;
                    } else {
                        failures.push(format!("collection {} read nothing: seed the fake with some", collection.name));
                    }
                    links.walk(&collection.record, first_of(run, &collection.name));
                }
            }
            // Advice to seed the fake would send the author the wrong way: the run says what went wrong.
            Ok(run) => failures.push(read_program_failed(run.error.as_deref().unwrap_or("no error was given"))),
            Err(no_run) => failures.push(read_program_failed(no_run.why())),
        }
        if let Some(nested) = &clean.nested {
            match &nested.run.result {
                Ok(run) if run.status == "completed" => nested.read.collections.iter().for_each(|collection| links.walk(&collection.record, first_of(run, &collection.name))),
                Ok(run) => failures.push(second_read_failed(run.error.as_deref().unwrap_or("no error was given"))),
                Err(no_run) => failures.push(second_read_failed(no_run.why())),
            }
        }
        for (type_name, link) in &links.followed {
            if !links.landed.contains(&(type_name.clone(), link.clone())) {
                failures.push(format!("link {link} of {type_name} landed nothing: seed the fake so it does"));
            }
        }
        for unfollowed in &plan.unfollowed {
            failures.push(format!("link {} of {} was never followed: {}", unfollowed.link, unfollowed.type_name, unfollowed.why));
        }

        let created: BTreeSet<String> = clean
            .writes
            .iter()
            .filter_map(|run| run.result.as_ref().ok())
            .flat_map(|result| &result.write_records)
            .filter(|record| Js::is_true(record.get("committed")) && record.get("action").and_then(Js::as_str) == Some("create"))
            .filter_map(|record| record.get("recordType").and_then(Js::as_str))
            .flat_map(|stamp| plan.refusals.spellings_of_stamp(stamp))
            .collect();
        let mut writes_done = 0;
        for writable in &plan.writable {
            if created.contains(writable) {
                writes_done += 1;
            } else {
                failures.push(format!("nothing created a {writable}: add a program to {}", clean.writes_folder));
            }
        }

        let second_page = if plan.collections.is_empty() {
            SecondPage::NoReadableCollection
        } else if every_list_never_pages(plan, &clean.never_pages) {
            SecondPage::DeclaredNeverPages
        } else if std::iter::once(&clean.reads).chain(&clean.writes).any(|run| paged(&run.exchanges, &clean.only_reads, &clean.by_body)) {
            SecondPage::Seen
        } else {
            SecondPage::NotSeen
        };
        if second_page == SecondPage::NotSeen {
            failures.push("no list needed a second page: seed more records than one page holds, or have the fake give small pages".into());
        }

        Coverage {
            collections: Count { done: collections_done, of: plan.collections.len() },
            links: Count { done: links.landed.len(), of: links.followed.len() + plan.unfollowed.len() },
            writes: Count { done: writes_done, of: plan.writable.len() },
            second_page,
            failures,
        }
    }
}

/// One function a module declares, as the catalog keys it (`@acme/dictionary/define`) and as a program spells it (`define`).
pub struct Function {
    pub key: String,
    pub name: String,
}

/// Whether the clean runs of a module's own programs called each function it declares.
pub struct FunctionCoverage {
    pub functions: Count,
    pub failures: Vec<String>,
}

impl FunctionCoverage {
    /// `folder` is where the author keeps the programs, as a failure names it.
    pub fn of(declared: &[Function], runs: &[ProgramRun], folder: &str) -> FunctionCoverage {
        let called: BTreeSet<&str> = runs.iter().filter_map(|run| run.result.as_ref().ok()).flat_map(|result| &result.functions_called).map(String::as_str).collect();
        let failures: Vec<String> = declared
            .iter()
            .filter(|function| !called.contains(function.key.as_str()))
            .map(|function| format!("nothing called the function {}: add a program that calls it to {folder}", function.name))
            .collect();
        FunctionCoverage { functions: Count { done: declared.len() - failures.len(), of: declared.len() }, failures }
    }
}

fn read_program_failed(why: &str) -> String {
    format!("the read program failed, so nothing it would have read is counted: {why}")
}

fn second_read_failed(why: &str) -> String {
    format!("the second read program failed, so the links it would have read are not counted: {why}")
}

fn first_of<'a>(run: &'a RunResult, collection: &str) -> &'a [Js] {
    run.returned.get(collection).and_then(|read| read.get("first")).and_then(Js::as_array).unwrap_or_default()
}

/// The links the first read followed and found no value for, as (record type, link name): what the second read is for.
pub fn unlanded(plan: &ReadPlan, reads: &ProgramRun) -> BTreeSet<(String, String)> {
    let mut links = Links::default();
    if let Ok(run) = &reads.result {
        if run.status == "completed" {
            plan.collections.iter().for_each(|collection| links.walk(&collection.record, first_of(run, &collection.name)));
        }
    }
    links.followed.difference(&links.landed).cloned().collect()
}

/// Each link as (record type, link name).
#[derive(Default)]
struct Links {
    followed: BTreeSet<(String, String)>,
    landed: BTreeSet<(String, String)>,
}

impl Links {
    fn walk(&mut self, record: &RecordRead, values: &[Js]) {
        for link in &record.links {
            let key = (record.type_name.clone(), link.name.clone());
            self.followed.insert(key.clone());
            let landed: Vec<Js> = values.iter().filter_map(|value| value.get(&link.name).and_then(Js::as_array)).flatten().cloned().collect();
            if !landed.is_empty() {
                self.landed.insert(key);
            }
            if let Some(expanded) = &link.expanded {
                self.walk(expanded, &landed);
            }
        }
    }
}

/// Two requests to one method and path with different queries, or, for a declared query that only reads, different bodies: the module asked for a next page.
/// A query is declared to read by `onlyReads`, or by a `kindByBody` entry that tells it is a read.
fn paged(exchanges: &[Exchange], only_reads: &[RequestPattern], by_body: &[BodyMatch]) -> bool {
    let mut seen: BTreeSet<(&str, &str, &str, Vec<u8>)> = BTreeSet::new();
    for exchange in exchanges {
        let told = kind_by_body(by_body, &exchange.body);
        // Every request told by body goes to one path, so a handshake or a write there would differ from any read and pass for its next page.
        if matches!(told, Some(RequestKind::Write | RequestKind::Neither)) {
            continue;
        }
        let declared_read = only_reads.iter().any(|pattern| pattern.matches(&exchange.method, &exchange.path)) || told == Some(RequestKind::Read);
        let body = if !declared_read {
            Vec::new()
        } else if by_body.is_empty() {
            exchange.body.clone()
        } else {
            without_request_number(&exchange.body)
        };
        seen.insert((&exchange.method, &exchange.path, &exchange.query, body));
    }
    seen.iter().zip(seen.iter().skip(1)).any(|(a, b)| a.0 == b.0 && a.1 == b.1)
}

/// A JSON body without its top level `id`: JSON-RPC numbers every request, so the same read sent again would otherwise look like a further page.
fn without_request_number(body: &[u8]) -> Vec<u8> {
    match serde_json::from_slice(body) {
        Ok(serde_json::Value::Object(mut members)) => {
            members.remove("id");
            serde_json::Value::Object(members).to_string().into_bytes()
        }
        _ => body.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::compare::tests::run_returning;
    use crate::kit::compare::NoRun;
    use crate::kit::passes::tests::{exchange, passed};
    use crate::kit::programs::{read_plan_of_module, CollectionRead, LinkRead, NestedRead, Refusals};

    const THINGS: &str = r#"{"schema":{"source":"module"},
        "collections":[{"name":"Things","target":"Thing","readable":true},{"name":"People","target":"Person","readable":true}],
        "records":[
          {"name":"Thing","fields":[{"name":"Name","type":"text"}],"edges":[{"name":"Owner","target":"Person","readable":true}]},
          {"name":"Person","fields":[{"name":"Name","type":"text"}],"edges":[]},
          {"name":"Tag","fields":[],"edges":[{"name":"Things","target":"Thing","readable":true}]}],
        "writes":[{"along":"the connection's Things","target":"Thing","fields":[]}]}"#;

    const ALL_READ: &str = r#"{"Things":{"records":2,"first":[{"Name":"Anvil","Owner":[true]},{"Name":"Drill","Owner":[]}]},"People":{"records":1,"first":[{"Name":"Ada"}]}}"#;

    fn plan() -> ReadPlan {
        read_plan_of_module(&Js::parse(THINGS.as_bytes()).unwrap()).unwrap()
    }

    fn program(name: &str, result: RunResult, exchanges: Vec<Exchange>) -> ProgramRun {
        ProgramRun { program: name.into(), result: Ok(result), exchanges }
    }

    fn paging() -> Vec<Exchange> {
        vec![exchange("GET", "/v1/things", "", passed(200)), exchange("GET", "/v1/things", "cursor=2", passed(200))]
    }

    fn created_thing() -> ProgramRun {
        let result = RunResult { write_records: vec![Js::parse(br#"{"recordType":"Thing","action":"create","committed":true}"#).unwrap()], ..run_returning("null") };
        program("create_thing", result, vec![exchange("POST", "/v1/things", "", passed(201))])
    }

    fn clean(returned: &str, reads: Vec<Exchange>, writes: Vec<ProgramRun>) -> CleanRun {
        CleanRun { nested: None, reads: program("kit_reads", run_returning(returned), reads), writes, writes_folder: "kit-writes".into(), only_reads: vec![], by_body: vec![], never_pages: vec![] }
    }

    fn failures(clean: &CleanRun) -> Vec<String> {
        Coverage::of(&plan(), clean).failures
    }

    const UNREACHED_TAG: &str = "link Things of Tag was never followed: no collection reaches Tag";

    #[test]
    fn a_full_clean_run_misses_only_what_no_collection_reaches() {
        let coverage = Coverage::of(&plan(), &clean(ALL_READ, paging(), vec![created_thing()]));
        assert_eq!(coverage.failures, vec![UNREACHED_TAG.to_string()]);
        assert_eq!((coverage.collections.done, coverage.collections.of), (2, 2));
        assert_eq!((coverage.links.done, coverage.links.of), (1, 2));
        assert_eq!((coverage.writes.done, coverage.writes.of), (1, 1));
        assert_eq!(coverage.second_page, SecondPage::Seen);
    }

    const ONLY_DELIVERED: &str = r#"{"schema":{"source":"module"},
        "collections":[{"name":"Notes","target":"Note","readable":false,"listenable":true}],
        "records":[
          {"name":"Note","fields":[{"name":"Text","type":"text"}],"edges":[{"name":"Replies","target":"Reply","readable":false}]},
          {"name":"Reply","fields":[{"name":"Text","type":"text"}],"edges":[]}],
        "writes":[{"along":"a Note's Replies","target":"Reply","fields":[]}]}"#;

    #[test]
    fn a_module_with_no_readable_collection_has_no_list_to_page_and_is_not_failed_for_it() {
        let plan = read_plan_of_module(&Js::parse(ONLY_DELIVERED.as_bytes()).unwrap()).unwrap();
        let reply = RunResult { write_records: vec![Js::parse(br#"{"recordType":"Reply","action":"create","committed":true}"#).unwrap()], ..run_returning("null") };
        let run = CleanRun { nested: None, reads: program("kit_reads", run_returning("{}"), vec![]), writes: vec![program("reply", reply, vec![exchange("POST", "/v1/replies", "", passed(201))])], writes_folder: "kit-writes".into(), only_reads: vec![], by_body: vec![], never_pages: vec![] };
        let coverage = Coverage::of(&plan, &run);
        assert_eq!(coverage.failures, Vec::<String>::new());
        assert_eq!(coverage.second_page, SecondPage::NoReadableCollection);
        assert_eq!((coverage.writes.done, coverage.writes.of), (1, 1));
    }

    const OWNER_EMPTY: &str = r#"{"Things":{"records":1,"first":[{"Name":"Drill","Owner":[]}]},"People":{"records":1,"first":[{"Name":"Ada"}]}}"#;

    fn second_read(returned: &str) -> NestedRun {
        let record = RecordRead { type_name: "Thing".into(), fields: vec![], links: vec![LinkRead { name: "Owner".into(), target: "Person".into(), expanded: None }] };
        NestedRun { read: NestedRead { collections: vec![CollectionRead { name: "Things".into(), record }], filters: vec![], reads: vec![("Thing".into(), "Owner".into())] }, run: program("kit_reads_nested", run_returning(returned), vec![]) }
    }

    #[test]
    fn the_links_the_first_read_found_no_value_for_are_named() {
        let first = program("kit_reads", run_returning(OWNER_EMPTY), vec![]);
        assert_eq!(unlanded(&plan(), &first).into_iter().collect::<Vec<_>>(), vec![("Thing".to_string(), "Owner".to_string())]);
        assert!(unlanded(&plan(), &program("kit_reads", run_returning(ALL_READ), vec![])).is_empty());
    }

    #[test]
    fn a_link_the_second_read_found_a_value_for_has_landed() {
        let mut run = clean(OWNER_EMPTY, paging(), vec![created_thing()]);
        run.nested = Some(second_read(r#"{"Things":{"records":1,"first":[{"Owner":[true]}]}}"#));
        let coverage = Coverage::of(&plan(), &run);
        assert_eq!(coverage.failures, vec![UNREACHED_TAG.to_string()]);
        assert_eq!(coverage.links.done, 1);
    }

    #[test]
    fn a_link_neither_read_found_a_value_for_still_fails_and_a_failed_second_read_says_so() {
        let mut run = clean(OWNER_EMPTY, paging(), vec![created_thing()]);
        run.nested = Some(second_read(r#"{"Things":{"records":1,"first":[{"Owner":[]}]}}"#));
        assert!(Coverage::of(&plan(), &run).failures.contains(&"link Owner of Thing landed nothing: seed the fake so it does".to_string()));
        let stopped = RunResult { status: "failed".into(), error: Some("Remote adapter call ceiling reached".into()), ..run_returning("null") };
        run.nested.as_mut().unwrap().run.result = Ok(stopped);
        assert!(Coverage::of(&plan(), &run).failures.contains(&"the second read program failed, so the links it would have read are not counted: Remote adapter call ceiling reached".to_string()));
    }

    #[test]
    fn a_collection_that_read_nothing_fails_by_name() {
        let failures = failures(&clean(r#"{"Things":{"records":1,"first":[{"Name":"Anvil","Owner":[true]}]},"People":{"records":0,"first":[]}}"#, paging(), vec![created_thing()]));
        assert!(failures.contains(&"collection People read nothing: seed the fake with some".to_string()), "{failures:?}");
    }

    #[test]
    fn a_link_that_landed_nothing_fails_by_name() {
        let failures = failures(&clean(r#"{"Things":{"records":1,"first":[{"Name":"Drill","Owner":[]}]},"People":{"records":1,"first":[{"Name":"Ada"}]}}"#, paging(), vec![created_thing()]));
        assert!(failures.contains(&"link Owner of Thing landed nothing: seed the fake so it does".to_string()), "{failures:?}");
    }

    #[test]
    fn a_collection_counts_every_record_it_read_however_few_the_program_followed_links_from() {
        let many = r#"{"Things":{"records":501,"first":[{"Name":"Anvil","Owner":[true]}]},"People":{"records":1,"first":[{"Name":"Ada"}]}}"#;
        let coverage = Coverage::of(&plan(), &clean(many, paging(), vec![created_thing()]));
        assert_eq!((coverage.collections.done, coverage.links.done), (2, 1));
    }

    #[test]
    fn a_read_program_that_failed_is_reported_as_that_and_not_as_collections_that_read_nothing() {
        let stopped = RunResult { status: "failed".into(), error: Some("Remote adapter call ceiling reached".into()), ..run_returning("null") };
        let failures = Coverage::of(&plan(), &CleanRun { nested: None, reads: program("kit_reads", stopped, paging()), writes: vec![created_thing()], writes_folder: "kit-writes".into(), only_reads: vec![], by_body: vec![], never_pages: vec![] }).failures;
        assert_eq!(failures, vec!["the read program failed, so nothing it would have read is counted: Remote adapter call ceiling reached".to_string(), UNREACHED_TAG.to_string()]);
        let unread = CleanRun { nested: None, reads: ProgramRun { program: "kit_reads".into(), result: Err(NoRun::Unreadable("listen-fire run kit_reads printed no JSON".into())), exchanges: vec![] }, writes: vec![created_thing()], writes_folder: "kit-writes".into(), only_reads: vec![], by_body: vec![], never_pages: vec![] };
        assert_eq!(Coverage::of(&plan(), &unread).failures[0], "the read program failed, so nothing it would have read is counted: listen-fire run kit_reads printed no JSON");
    }

    #[test]
    fn a_link_no_collection_reaches_fails_by_name() {
        let failures = failures(&clean(ALL_READ, paging(), vec![created_thing()]));
        assert!(failures.contains(&UNREACHED_TAG.to_string()), "{failures:?}");
    }

    #[test]
    fn a_writable_type_nothing_created_fails_by_name() {
        let failures = failures(&clean(ALL_READ, paging(), vec![]));
        assert!(failures.contains(&"nothing created a Thing: add a program to kit-writes".to_string()), "{failures:?}");
    }

    /// `modules show` names a writable type by the name it shows; the engine stamps a created record with the type's key, or, from a module not yet released for ids, with the name.
    #[test]
    fn a_create_stamped_with_the_types_key_or_its_name_covers_the_writable_type_shown_by_that_name() {
        let schema = r#"{"positions":{"kit_fixture:thing":{"displayName":"Thing","properties":{},"edges":{}}},"collections":{},"writableRoots":{},"refusals":{}}"#;
        let keyed = ReadPlan { refusals: Refusals::of_schema(movement_parser::catalog::types::read_catalog(schema).unwrap()), ..plan() };
        for stamp in ["kit_fixture:thing", "Thing"] {
            let result = RunResult { write_records: vec![Js::parse(format!(r#"{{"recordType":"{stamp}","action":"create","committed":true}}"#).as_bytes()).unwrap()], ..run_returning("null") };
            let coverage = Coverage::of(&keyed, &clean(ALL_READ, paging(), vec![program("create_thing", result, vec![])]));
            assert_eq!((coverage.writes.done, coverage.writes.of), (1, 1), "stamped {stamp}: {:?}", coverage.failures);
        }
    }

    #[test]
    fn no_second_page_fails_by_name() {
        let failures = failures(&clean(ALL_READ, vec![exchange("GET", "/v1/things", "", passed(200))], vec![created_thing()]));
        assert!(failures.contains(&"no list needed a second page: seed more records than one page holds, or have the fake give small pages".to_string()), "{failures:?}");
    }

    #[test]
    fn a_list_declared_never_to_page_is_not_judged_and_the_others_still_are() {
        let unpaged = vec![exchange("GET", "/v1/things", "", passed(200))];
        let mut run = clean(ALL_READ, unpaged, vec![created_thing()]);
        run.never_pages = vec!["Thing".into(), "Person".into()];
        let coverage = Coverage::of(&plan(), &run);
        assert_eq!(coverage.second_page, SecondPage::DeclaredNeverPages);
        assert_eq!(coverage.failures, vec![UNREACHED_TAG.to_string()]);
        assert_eq!(never_paging_said(&plan(), &run.never_pages).unwrap(), "Thing, Person: declared never to page, and that is every list the kit reads, so no second page is judged");
        run.never_pages = vec!["Thing".into()];
        let coverage = Coverage::of(&plan(), &run);
        assert_eq!(coverage.second_page, SecondPage::NotSeen);
        assert!(coverage.failures.contains(&"no list needed a second page: seed more records than one page holds, or have the fake give small pages".to_string()));
        assert_eq!(never_paging_said(&plan(), &run.never_pages).unwrap(), "Thing: declared never to page; the kit's other lists are still judged for a second page");
        assert_eq!(never_paging_said(&plan(), &[]), None);
    }

    #[test]
    fn a_never_paging_type_that_no_collection_lists_is_refused_by_name() {
        assert_eq!(never_paging_checked(&plan(), &["Thing".into()]), Ok(()));
        assert_eq!(
            never_paging_checked(&plan(), &["Thing".into(), "Tag".into()]).unwrap_err(),
            "lf.kit.neverPages names Tag, which is the record type of no collection the kit's read program reads whole (it reads: Person, Thing): name the record type of a collection"
        );
    }

    #[test]
    fn two_requests_to_one_path_with_different_queries_are_a_second_page() {
        assert!(paged(&paging(), &[], &[]));
        assert!(!paged(&[exchange("GET", "/v1/things", "a=1", passed(200)), exchange("GET", "/v1/people", "a=2", passed(200))], &[], &[]));
        assert!(!paged(&[exchange("GET", "/v1/things", "a=1", passed(200)), exchange("GET", "/v1/things", "a=1", passed(200))], &[], &[]));
    }

    #[test]
    fn requests_of_two_runs_are_not_one_runs_pages() {
        let reads = vec![exchange("GET", "/v1/things", "", passed(200))];
        let write = program("create_thing", created_thing().result.unwrap(), vec![exchange("GET", "/v1/things", "cursor=2", passed(200))]);
        assert_eq!(Coverage::of(&plan(), &clean(ALL_READ, reads, vec![write])).second_page, SecondPage::NotSeen);
    }

    #[test]
    fn a_query_sent_as_post_pages_by_its_body_when_the_module_declares_it_only_reads() {
        let query = |offset: &str| Exchange { body: format!(r#"{{"limit":2,"offset":{offset}}}"#).into_bytes(), ..exchange("POST", "/v2/objects/people/records/query", "", passed(200)) };
        let declared = [RequestPattern { method: "POST".into(), path: "/v2/objects/{object}/records/query".into() }];
        assert!(paged(&[query("0"), query("2")], &declared, &[]));
        assert!(!paged(&[query("0"), query("0")], &declared, &[]));
        assert!(!paged(&[query("0"), query("2")], &[], &[]), "a write with two bodies is two writes, not two pages");
    }

    #[test]
    fn a_query_a_body_match_tells_is_a_read_pages_by_its_body_and_one_it_tells_is_neither_does_not() {
        let call = |method: &str, cursor: &str| Exchange { body: format!(r#"{{"method":"{method}","params":{{"cursor":"{cursor}"}}}}"#).into_bytes(), ..exchange("POST", "/rpc", "", passed(200)) };
        let told = |kind| vec![BodyMatch { fields: vec![("method".into(), serde_json::json!("tools/call"))], kind }];
        assert!(paged(&[call("tools/call", "0"), call("tools/call", "2")], &[], &told(RequestKind::Read)));
        assert!(!paged(&[call("tools/call", "0"), call("tools/call", "0")], &[], &told(RequestKind::Read)));
        assert!(!paged(&[call("tools/call", "0"), call("tools/call", "2")], &[], &told(RequestKind::Neither)));
        assert!(!paged(&[call("tools/call", "0"), call("tools/call", "2")], &[], &told(RequestKind::Write)));
        assert!(!paged(&[call("tools/list", "0"), call("tools/list", "2")], &[], &told(RequestKind::Read)), "a body no entry takes is told as before");
    }

    #[test]
    fn reads_told_by_body_are_compared_without_the_request_number() {
        let call = |id: &str, cursor: &str| Exchange {
            body: format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"list_issues","arguments":{{"cursor":"{cursor}"}}}}}}"#).into_bytes(),
            ..exchange("POST", "/mcp", "", passed(200))
        };
        let told = [BodyMatch { fields: vec![("method".into(), serde_json::json!("tools/call"))], kind: RequestKind::Read }];
        assert!(!paged(&[call("1", "0"), call("2", "0")], &[], &told), "the same read again, numbered anew, is not a further page");
        assert!(!paged(&[call("\"a\"", "0"), call("\"b\"", "0")], &[], &told), "a request number may be text");
        assert!(paged(&[call("1", "0"), call("2", "2")], &[], &told), "params that differ by a cursor are a further page");
        let nested = |id: &str| Exchange { body: format!(r#"{{"id":1,"method":"tools/call","params":{{"id":{id}}}}}"#).into_bytes(), ..exchange("POST", "/mcp", "", passed(200)) };
        assert!(paged(&[nested("1"), nested("2")], &[], &told), "only the envelope's id is left out: params are compared whole");
        let query = |id: &str| Exchange { body: format!(r#"{{"id":{id},"limit":2}}"#).into_bytes(), ..exchange("POST", "/v2/records/query", "", passed(200)) };
        let declared = [RequestPattern { method: "POST".into(), path: "/v2/records/query".into() }];
        assert!(paged(&[query("1"), query("2")], &declared, &[]), "a module that declares no kindByBody is compared as before, its body whole");
    }

    #[test]
    fn a_handshake_or_a_write_told_by_body_is_no_page_of_the_read_beside_it() {
        let sent = |body: &str| Exchange { body: body.as_bytes().to_vec(), ..exchange("POST", "/mcp", "", passed(200)) };
        let told = [
            BodyMatch { fields: vec![("method".into(), serde_json::json!("initialize"))], kind: RequestKind::Neither },
            BodyMatch { fields: vec![("method".into(), serde_json::json!("tools/call")), ("params.name".into(), serde_json::json!("create_issue"))], kind: RequestKind::Write },
            BodyMatch { fields: vec![("method".into(), serde_json::json!("tools/call"))], kind: RequestKind::Read },
        ];
        let handshake = sent(r#"{"id":1,"method":"initialize"}"#);
        let read = sent(r#"{"id":2,"method":"tools/call","params":{"name":"list_issues"}}"#);
        let write = sent(r#"{"id":3,"method":"tools/call","params":{"name":"create_issue"}}"#);
        assert!(!paged(&[handshake, read, write], &[], &told));
    }

    #[test]
    fn each_declared_function_must_be_called_by_a_program() {
        let declared = [Function { key: "@acme/words/define".into(), name: "define".into() }, Function { key: "@acme/words/count".into(), name: "count".into() }];
        let calling = |functions: &[&str]| ProgramRun { program: "p".into(), result: Ok(RunResult { functions_called: functions.iter().map(|f| f.to_string()).collect(), ..run_returning("null") }), exchanges: vec![] };
        let both = FunctionCoverage::of(&declared, &[calling(&["@acme/words/define"]), calling(&["@acme/words/count"])], "kit-calls");
        assert_eq!((both.functions.done, both.functions.of), (2, 2));
        assert!(both.failures.is_empty());
        let one = FunctionCoverage::of(&declared, &[calling(&["@acme/words/define", "@acme/words/define"])], "kit-calls");
        assert_eq!((one.functions.done, one.functions.of), (1, 2));
        assert_eq!(one.failures, vec!["nothing called the function count: add a program that calls it to kit-calls".to_string()]);
    }
}
