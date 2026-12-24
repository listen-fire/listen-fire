//! What 0.18.1 kept for a listen under the name it gave the listen, carried
//! once to the name the listen has now, as a set's listens are opened
//! (crate::resolve::open, which every session and every reload of a set
//! goes through before anything reads a listen's state).
//!
//! A listen is named by a digest of its plan (`Listen::pipeline`), and the
//! plan names each type a hop leaves and lands on by its key. 0.18.1 keyed a
//! type by the name it shows, so a listen through a type whose id is not its
//! name (the schedule's `tick`, shown `Tick`) had another name there, and
//! without the carry an event 0.18.1 ran would run again after an upgrade.
//! Deprecated in 0.18.2, and retired under the next compatibility key with
//! the engine's rule that reads a stamp as a type's name.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use indexmap::IndexMap;
use movement_checker::types::position::shown_name;
use movement_parser::catalog::helpers::union_key;
use movement_parser::catalog::types::InstanceSchema;
use movement_parser::listen_plan::PlanHop;
use movement_parser::util::js::cmp_utf16;

use crate::backend::RunHostStore;
use crate::json::Js;
use crate::routing::Listen;

/// The name 0.18.1 gave `listen`: its plan with each type written as 0.18.1
/// keyed it, by the name it shows (a narrowed member by its type's name and
/// the member's label, a union by the names its members show), and its
/// members in the order those names sort in, as 0.18.1 listed a union's.
pub fn name_0_18_1(listen: &Listen) -> String {
    let Some(schema) = listen.schema.as_ref() else { return listen.pipeline() };
    let mut plan = listen.plan.clone();
    for hop in plan.hops.iter_mut().chain(plan.members.iter_mut().flat_map(|member| member.hops.iter_mut())) {
        keyed_as_0_18_1(schema, hop);
    }
    plan.members.sort_by(|a, b| a.hops.iter().zip(&b.hops).map(|(x, y)| cmp_utf16(&x.to, &y.to)).find(|order| order.is_ne()).unwrap_or(Ordering::Equal));
    listen.named_by(&plan)
}

fn keyed_as_0_18_1(schema: &InstanceSchema, hop: &mut PlanHop) {
    hop.from = type_as_0_18_1(schema, &hop.from);
    hop.to = type_as_0_18_1(schema, &hop.to);
    hop.member_of = hop.member_of.as_deref().map(|union| type_as_0_18_1(schema, union));
}

fn type_as_0_18_1(schema: &InstanceSchema, key: &str) -> String {
    match schema.unions.as_ref().and_then(|unions| unions.get(key)) {
        Some(members) => union_key(&members.iter().map(|member| shown_name(schema, member).to_string()).collect::<Vec<_>>()),
        None => shown_name(schema, key).to_string(),
    }
}

/// Carry to each listen of the set what 0.18.1 kept under the name it gave
/// the listen (`RunHostStore::carry_listen`), where the two names differ and
/// no listen of the set has the old one now. The lines to say: one for each
/// old name two listens of the set took a copy of.
pub fn carry<S: RunHostStore + ?Sized>(store: &S, listens: &[Listen]) -> Result<Vec<String>, String> {
    let now: BTreeSet<String> = listens.iter().map(Listen::pipeline).collect();
    let mut claimants: IndexMap<String, Vec<&Listen>> = IndexMap::new();
    for listen in listens {
        let old = name_0_18_1(listen);
        if !now.contains(&old) {
            claimants.entry(old).or_default().push(listen);
        }
    }
    let mut lines = Vec::new();
    for (old, listens) in claimants {
        let names: Vec<String> = listens.iter().map(|listen| listen.pipeline()).collect();
        let took = store.carry_listen(&old, &names).map_err(|e| format!("carrying what listen-fire 0.18.1 kept for {old}: {e}"))?;
        if took.len() > 1 {
            let named: Vec<String> = listens.iter().filter(|listen| took.contains(&listen.pipeline())).map(|listen| format!("{}:{} ({})", listen.file, listen.movement_name, crate::listens_cmd::path_of(listen))).collect();
            lines.push(format!(
                "{} were one listen on listen-fire 0.18.1, whose types were known by the names they show: each now has its own copy of what that listen kept, so none runs again an event it already ran",
                named.join(" and ")
            ));
        }
    }
    Ok(lines)
}

/// A poll's checkpoint with `from` replaced by `takers` among the listens it
/// armed (`armedFor`), or None when it names no `from` there.
pub fn armed_for_carried(checkpoint: &Js, from: &str, takers: &[String]) -> Option<Js> {
    let Js::Obj(fields) = checkpoint else { return None };
    let armed = fields.get("armedFor").and_then(Js::as_array)?;
    if !armed.iter().any(|name| name.as_str() == Some(from)) {
        return None;
    }
    let mut kept: Vec<String> = armed.iter().filter_map(Js::as_str).filter(|name| *name != from).map(str::to_string).collect();
    kept.extend(takers.iter().filter(|taker| !armed.iter().any(|name| name.as_str() == Some(taker.as_str()))).cloned());
    let mut fields = fields.clone();
    fields.insert("armedFor".into(), Js::strings(kept));
    Some(Js::Obj(fields))
}

impl crate::store::Store {
    /// crate::backend::RunHostStore::carry_listen.
    pub fn carry_listen(&self, from: &str, to: &[String]) -> crate::store::Result<Vec<String>> {
        use rusqlite::params;
        self.transaction(|db| {
            let keeps = |name: &str| -> rusqlite::Result<bool> {
                db.query_row(
                    "select exists(select 1 from listen_state where pipeline = ?1) or exists(select 1 from event_receipt where listen = ?1) or exists(select 1 from arrival_unjudged where pipeline = ?1)",
                    [name],
                    |row| row.get(0),
                )
            };
            let mut takers = Vec::new();
            for name in to {
                if !keeps(name)? {
                    takers.push(name.clone());
                }
            }
            if takers.is_empty() {
                return Ok(takers);
            }
            let mut armed = Vec::new();
            let mut read = db.prepare("select subscription_id, checkpoint from inbound_checkpoint where instr(checkpoint, ?1) > 0")?;
            for row in read.query_map([from], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))? {
                let (id, text) = row?;
                if let Some(carried) = Js::parse(text.as_bytes()).ok().and_then(|checkpoint| armed_for_carried(&checkpoint, from, &takers)) {
                    armed.push((id, carried));
                }
            }
            // With nothing to carry, each name keeps the state it starts
            // with, so the next open finds state of its own and reads no
            // old name again.
            if !keeps(from)? && armed.is_empty() {
                for taker in &takers {
                    db.execute("insert into listen_state (pipeline, state) values (?1, ?2) on conflict do nothing", params![taker, crate::resolve::ListenState::default().to_js().to_json()])?;
                }
                return Ok(Vec::new());
            }
            for taker in &takers {
                db.execute("insert into listen_state (pipeline, state) select ?2, state from listen_state where pipeline = ?1", params![from, taker])?;
                db.execute("insert into event_receipt (team_id, listen, key, received_at) select team_id, ?2, key, received_at from event_receipt where listen = ?1 on conflict do nothing", params![from, taker])?;
                db.execute(
                    "insert into arrival_unjudged (pipeline, arrival, file, movement, delivery_id, edge, adapter, record_id, landing, reason, cause, noted_at, attempt, waiting, kept_order)
                     select ?2, arrival, file, movement, delivery_id, edge, adapter, record_id, landing, reason, cause, noted_at, attempt, waiting, kept_order from arrival_unjudged where pipeline = ?1 on conflict do nothing",
                    params![from, taker],
                )?;
            }
            db.execute("delete from listen_state where pipeline = ?", [from])?;
            db.execute("delete from event_receipt where listen = ?", [from])?;
            db.execute("delete from arrival_unjudged where pipeline = ?", [from])?;
            for (id, checkpoint) in &armed {
                db.execute("update inbound_checkpoint set checkpoint = ? where subscription_id = ?", params![checkpoint.to_json(), id])?;
            }
            Ok(takers)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::tests::deals_listen;
    use crate::store::Store;

    struct StateFile(std::path::PathBuf, Store);

    impl StateFile {
        fn new() -> StateFile {
            let dir = std::env::temp_dir().join(format!("lf-carried-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let store = Store::open(&dir.join("state.db")).unwrap();
            StateFile(dir, store)
        }

        /// A receipt and a paused state, as 0.18.1 kept them under `name`.
        fn kept_under(&self, name: &str) {
            self.1.db.execute("insert into event_receipt (team_id, listen, key, received_at) values ('local', ?1, 'Deals:d1', '2026-12-24T11:00:01.000Z')", [name]).unwrap();
            self.1.db.execute(r#"insert into listen_state (pipeline, state) values (?1, '{"heads":[],"resolvedAt":null,"failure":null,"paused":"LISTEN_LOOP: a loop","held":2}')"#, [name]).unwrap();
        }

        fn names(&self, sql: &str) -> Vec<String> {
            self.1.db.prepare(sql).unwrap().query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect()
        }

        fn receipts(&self) -> Vec<String> {
            self.names("select listen from event_receipt order by listen")
        }

        fn states(&self) -> Vec<String> {
            self.names("select pipeline from listen_state order by pipeline")
        }
    }

    impl Drop for StateFile {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn landing_on(listen: &Listen, key: &str) -> Listen {
        let mut listen = listen.clone();
        listen.plan.hops[0].to = key.into();
        listen
    }

    fn sorted(mut names: Vec<String>) -> Vec<String> {
        names.sort();
        names
    }

    #[test]
    fn the_name_0_18_1_gave_writes_each_type_by_the_name_it_shows() {
        let listen = deals_listen("Stages");
        let shown = landing_on(&listen, "Deals");
        assert_eq!(name_0_18_1(&listen), listen.named_by(&shown.plan));
        assert_ne!(name_0_18_1(&listen), listen.pipeline());
    }

    #[test]
    fn a_listen_whose_name_did_not_change_is_left_as_it_is() {
        let listen = landing_on(&deals_listen("tblB"), "tblB");
        assert_eq!(name_0_18_1(&listen), listen.pipeline());
        let file = StateFile::new();
        file.kept_under(&listen.pipeline());
        assert_eq!(carry(&file.1, &[listen.clone()]).unwrap(), Vec::<String>::new());
        assert_eq!((file.receipts(), file.states()), (vec![listen.pipeline()], vec![listen.pipeline()]));
    }

    #[test]
    fn two_listens_that_were_one_on_0_18_1_each_take_a_copy_and_the_author_is_told_once() {
        let first = deals_listen("Deals");
        let second = landing_on(&first, "tblB");
        let old = name_0_18_1(&first);
        assert_eq!(name_0_18_1(&second), old, "two tables that show one name were one type, and one listen");
        let file = StateFile::new();
        file.kept_under(&old);
        let lines = carry(&file.1, &[first.clone(), second.clone()]).unwrap();
        let both = sorted(vec![first.pipeline(), second.pipeline()]);
        assert_eq!((file.receipts(), file.states()), (both.clone(), both));
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("crm:welcome (crm-[c:Deals WHERE") && lines[0].contains(" and crm:welcome (") && lines[0].contains("runs again an event it already ran"), "{}", lines[0]);
        assert_eq!(carry(&file.1, &[first, second]).unwrap(), Vec::<String>::new(), "said once");
    }

    #[test]
    fn a_narrowed_member_was_named_by_its_types_name_and_the_members_label() {
        let mut listen = deals_listen("Stages");
        let schema = listen.schema.as_mut().unwrap();
        let mut narrowed = schema.positions["tblA"].clone();
        narrowed.display_name = Some(r#"Deals "Pipeline""#.into());
        schema.positions.insert(r#"tblA "lstPipeline""#.into(), narrowed);
        let listen = landing_on(&listen, r#"tblA "lstPipeline""#);
        assert_eq!(name_0_18_1(&listen), listen.named_by(&landing_on(&listen, r#"Deals "Pipeline""#).plan));
    }

    #[test]
    fn rows_under_an_old_name_a_listen_with_state_of_its_own_does_not_claim_are_left_alone() {
        let listen = deals_listen("Stages");
        let file = StateFile::new();
        file.kept_under(&listen.pipeline());
        file.kept_under(&name_0_18_1(&listen));
        assert_eq!(carry(&file.1, &[listen.clone()]).unwrap(), Vec::<String>::new());
        assert_eq!(file.receipts(), sorted(vec![listen.pipeline(), name_0_18_1(&listen)]));
    }

    /// A listen 0.18.1 kept nothing for, opened twice: the first open
    /// settles that the listen has one name, so the second reads no old one
    /// (a row put under the old name between the two stays where it is).
    #[test]
    fn a_listen_with_nothing_under_either_name_reads_its_old_name_at_the_first_open_only() {
        let listen = deals_listen("Stages");
        let file = StateFile::new();
        assert_eq!(carry(&file.1, &[listen.clone()]).unwrap(), Vec::<String>::new());
        file.kept_under(&name_0_18_1(&listen));
        assert_eq!(carry(&file.1, &[listen.clone()]).unwrap(), Vec::<String>::new());
        assert_eq!(file.receipts(), vec![name_0_18_1(&listen)], "the second open read no old name");
    }

    /// What 0.18.1 kept, written through the store as 0.18.1 wrote it, is
    /// carried once; a listen 0.18.1 kept nothing for gets a state of its
    /// own at the first carry, and a row put under its old name after that
    /// is never read.
    fn carried_by(store: &dyn RunHostStore) {
        use crate::store::EventReceipt;
        let kept = deals_listen("Stages");
        let old = name_0_18_1(&kept);
        store.set_listen_paused(&old, Some("LISTEN_LOOP: a loop 0.18.1 saw")).unwrap();
        assert!(store.claim_event(&EventReceipt::own(&old, "Deals:d1")).unwrap());
        assert_eq!(carry(store, &[kept.clone()]).unwrap(), Vec::<String>::new());
        assert_eq!(store.listen_state(&kept.pipeline()).unwrap().and_then(|state| state.paused).as_deref(), Some("LISTEN_LOOP: a loop 0.18.1 saw"));
        assert_eq!(store.listen_state(&old).unwrap(), None, "nothing is left under the old name");
        assert!(!store.claim_event(&EventReceipt::own(&kept.pipeline(), "Deals:d1")).unwrap(), "the event 0.18.1 ran is not run again");

        let fresh = landing_on(&kept, "tblB");
        let fresh_old = name_0_18_1(&fresh);
        assert_ne!(fresh_old, fresh.pipeline());
        assert_eq!(carry(store, &[fresh.clone()]).unwrap(), Vec::<String>::new());
        assert_eq!(store.listen_state(&fresh.pipeline()).unwrap(), Some(crate::resolve::ListenState::default()), "a state of its own");
        store.set_listen_paused(&fresh_old, Some("LISTEN_LOOP: a stale one")).unwrap();
        assert_eq!(carry(store, &[fresh.clone()]).unwrap(), Vec::<String>::new());
        assert_eq!(store.listen_state(&fresh.pipeline()).unwrap(), Some(crate::resolve::ListenState::default()), "the old name is not read again");
        assert!(store.listen_state(&fresh_old).unwrap().is_some(), "and its row is left where it is");
    }

    #[test]
    fn what_0_18_1_kept_is_carried_in_the_state_file() {
        carried_by(&StateFile::new().1);
    }

    #[cfg(feature = "postgres")]
    #[test]
    #[ignore = "needs a Postgres database: set LF_TEST_POSTGRES_URL"]
    fn what_0_18_1_kept_is_carried_in_postgres() {
        let url = std::env::var("LF_TEST_POSTGRES_URL").unwrap_or_else(|_| panic!("set LF_TEST_POSTGRES_URL"));
        crate::pg_store::PgStore::migrate(&url).unwrap();
        carried_by(&crate::pg_store::PgStore::connect(&url, &uuid::Uuid::new_v4().to_string()).unwrap());
    }

    #[test]
    fn a_poll_that_armed_the_old_name_names_the_new_one() {
        let listen = deals_listen("Stages");
        let file = StateFile::new();
        let armed = Js::parse(format!(r#"{{"armed":true,"armedFor":["{}","listen:other:x:0"],"listed":[]}}"#, name_0_18_1(&listen)).as_bytes()).unwrap();
        file.1.save_inbound_checkpoint("edge-poll:one", &armed).unwrap();
        assert_eq!(carry(&file.1, &[listen.clone()]).unwrap(), Vec::<String>::new());
        let kept = file.1.inbound_checkpoint("edge-poll:one").unwrap().unwrap();
        assert_eq!(kept.get("armedFor"), Some(&Js::strings(vec!["listen:other:x:0".to_string(), listen.pipeline()])));
    }
}
