//! `listen-fire --contract-secrets-slot`: the project's secrets slot served as a
//! secrets module, its methods (docs/contracts/secrets-slot.md) as adapter
//! protocol 2 calls over HTTP (crate::slot_server), each passed on through
//! listen-fire's own client of the module (crate::secrets_slot), or its in-process
//! default, `secrets=@builtin/file`. The conformance cases (module-runtime
//! `module_wire/conformance.ts` `secretsSlotCases`, and the family's
//! `secretsContractCases` through `SecretsSlotBackend`) then hold listen-fire's side of
//! the wire to the same meaning they hold the module to. The settings a
//! request carries are not used: the module's own come from the environment
//! and the secrets file, as they do for every listen-fire command.
//!
//! The lease is the one wrinkle. A store's `lock` waits for a lease another
//! holds; the wire's answers null instead. This runner answers null when it
//! has granted the credential and the lease has not lapsed, and when the store
//! does not grant it within `TRY_LOCK`. It keeps what it granted until
//! `secrets.unlock` or the ttl, since a file store's lock is held by this
//! runner's open handle until dropped.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::json::Js;
use crate::obj;
use crate::secret_stores::Entry;
use crate::secrets_slot::{EntryError, SECRETS_METHODS, SecretsStore, binding_of, fields_of, listed_js, record_js, write_back_js};
use crate::secrets_family::Lease;
use crate::slot_server::{Listen, Refusal, serve_async};

/// How long a lock waits on the store before it answers that another holds it.
const TRY_LOCK: Duration = Duration::from_millis(60);

struct Granted {
    token: String,
    until: Instant,
    lease: Lease,
}

pub async fn serve(store: std::sync::Arc<dyn SecretsStore>, name: &str, listen: Listen) -> Result<(), String> {
    let manifest = crate::slot_server::manifest(name, "secrets", SECRETS_METHODS);
    let granted: Rc<RefCell<HashMap<String, Granted>>> = Rc::default();
    serve_async(listen, manifest, move |method, params, _settings| {
        let (store, granted) = (store.clone(), granted.clone());
        async move { answer(&store, &granted, &method, &params).await }
    })
    .await
}

fn text<'p>(method: &str, params: &'p Js, key: &str) -> Result<&'p str, Refusal> {
    params.get(key).and_then(Js::as_str).filter(|v| !v.is_empty()).ok_or_else(|| Refusal::bad_request(format!("{method}: {key}: expected a string")))
}

fn entry_of(method: &str, params: &Js) -> Result<Entry, Refusal> {
    let external = text(method, params, "external")?;
    let binding = params.get("binding").and_then(binding_of).ok_or_else(|| Refusal::bad_request(format!("{method}: binding: expected install, legacy or {{ credential }}")))?;
    let fields = params.get("fields").and_then(fields_of).ok_or_else(|| Refusal::bad_request(format!("{method}: fields: expected an object of strings")))?;
    Ok(crate::connect::entry_content(external, &binding, &fields.into_iter().collect::<Vec<_>>()))
}

/// An entry method's answer: null when changed, `read_only` with its reason
/// when the module keeps its credentials where listen-fire cannot change them.
fn changed(done: Result<(), EntryError>) -> Result<Js, Refusal> {
    match done {
        Ok(()) => Ok(Js::Null),
        Err(EntryError::ReadOnly { reason, .. }) => Ok(Js::from(obj! { "kind" => Js::str("read_only"), "reason" => Js::str(reason) })),
        Err(EntryError::Failed(message)) => Err(Refusal::failed(message)),
    }
}

async fn answer(store: &std::sync::Arc<dyn SecretsStore>, granted: &Rc<RefCell<HashMap<String, Granted>>>, method: &str, params: &Js) -> Result<Js, Refusal> {
    if !SECRETS_METHODS.contains(&method) {
        return Err(Refusal::unknown(method));
    }
    let reference = text(method, params, "ref");
    match method {
        "secrets.list" => store.list().map(|all| Js::Arr(all.iter().map(listed_js).collect())).map_err(Refusal::failed),
        "secrets.resolve" => Ok(store.resolve(reference?).map_err(Refusal::failed)?.as_ref().map_or(Js::Null, record_js)),
        "secrets.writeBack" => {
            let fields = params.get("fields").and_then(fields_of).ok_or_else(|| Refusal::bad_request(format!("{method}: fields: expected an object of strings")))?;
            let expected = params.get("expectedVersion").and_then(Js::as_str).ok_or_else(|| Refusal::bad_request(format!("{method}: expectedVersion: expected a string")))?;
            let reference = reference?;
            // A client's lock is its own entry's; the write rewrites the whole file.
            let _whole = store.lock_whole().await.map_err(Refusal::failed)?;
            store.write_back(reference, &fields, expected).map(|outcome| write_back_js(&outcome)).map_err(Refusal::failed)
        }
        "secrets.lock" => {
            let reference = reference?;
            let ttl_ms = match params.get("ttlMs") {
                Some(Js::Num(n)) => n.as_u64(),
                _ => None,
            }.ok_or_else(|| Refusal::bad_request(format!("{method}: ttlMs: expected a whole number of milliseconds")))?;
            lock(store, granted, reference, ttl_ms).await
        }
        "secrets.unlock" => {
            let (reference, token) = (reference?, text(method, params, "token")?);
            // A token that is not the lease's unlocks nothing, and the lease stays.
            let mut all = granted.borrow_mut();
            let held = if all.get(reference).is_some_and(|held| held.token == token) { all.remove(reference) } else { None };
            drop(all);
            if let Some(held) = held {
                store.unlock(reference, held.lease);
            }
            Ok(Js::Null)
        }
        "secrets.assertWritable" => changed(store.entries_writable(reference?)),
        "secrets.create" => {
            let reference = reference?;
            changed(store.create(reference, entry_of(method, params)?).await)
        }
        "secrets.replace" => {
            let reference = reference?;
            let entry = entry_of(method, params)?;
            changed(store.replace(reference, &|_| Ok(entry.clone())).await)
        }
        "secrets.delete" => changed(store.delete(reference?).await),
        other => Err(Refusal::unknown(other)),
    }
}

async fn lock(store: &std::sync::Arc<dyn SecretsStore>, granted: &Rc<RefCell<HashMap<String, Granted>>>, reference: &str, ttl_ms: u64) -> Result<Js, Refusal> {
    // A lease past its ttl is released, as the module's own would lapse.
    let lapsed = {
        let mut all = granted.borrow_mut();
        match all.get(reference) {
            Some(held) if held.until <= Instant::now() => all.remove(reference),
            Some(_) => return Ok(Js::Null),
            None => None,
        }
    };
    if let Some(held) = lapsed {
        store.unlock(reference, held.lease);
    }
    // A host's number, which a time past what this clock holds would panic on.
    let lasts = Duration::from_millis(ttl_ms);
    let held_until = Instant::now().checked_add(lasts).ok_or_else(|| Refusal::bad_request(format!("secrets.lock: ttlMs: {ttl_ms} ms is past what this host's clock holds")))?;
    let Ok(lease) = tokio::time::timeout(TRY_LOCK, store.lock(reference, ttl_ms)).await else { return Ok(Js::Null) };
    let lease = lease.map_err(Refusal::failed)?;
    // A token of this runner's own: a file store's lease is named by its lock file, the same for every holder.
    let token = uuid::Uuid::new_v4().to_string();
    // Two locks of one credential can both pass the check above while the store is waited on; the second finds the first.
    let mut all = granted.borrow_mut();
    if all.contains_key(reference) {
        drop(all);
        store.unlock(reference, lease);
        return Ok(Js::Null);
    }
    all.insert(reference.to_string(), Granted { token: token.clone(), until: Instant::now().checked_add(lasts).unwrap_or(held_until), lease });
    drop(all);
    // A file store's lock is held for the client by this runner's open handle, so a client that never unlocks
    // would hold it until the runner stops: it is let go when the lease runs out, as the module's own lapses.
    let (store, granted, reference, granted_token) = (store.clone(), granted.clone(), reference.to_string(), token.clone());
    tokio::task::spawn_local(async move {
        tokio::time::sleep(lasts).await;
        let mut all = granted.borrow_mut();
        let lapsed = if all.get(&reference).is_some_and(|held| held.token == granted_token) { all.remove(&reference) } else { None };
        drop(all);
        if let Some(held) = lapsed {
            store.unlock(&reference, held.lease);
        }
    });
    Ok(Js::from(obj! { "token" => Js::str(token) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets_family::SecretsBackend;
    use crate::secrets_slot::FileSecretsModule;

    /// A wire client that takes a credential's lock and never unlocks it holds the lock for its lease, then lets
    /// it go: before then another holder of the file waits and is refused by name; after it, takes it.
    #[test]
    fn a_wire_clients_lock_it_never_unlocks_is_let_go_when_its_lease_runs_out() {
        let dir = std::env::temp_dir().join(format!("lf-contract-secrets-slot-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secrets.yaml");
        crate::secret_stores::write_staged(&path, "secrets", "acme:\n  external: acme_crm\n  token: t\n").unwrap();
        let served: std::sync::Arc<dyn SecretsStore> = std::sync::Arc::new(FileSecretsModule::at(&path).unwrap());
        let other = FileSecretsModule::at(&path).unwrap();
        let granted: Rc<RefCell<HashMap<String, Granted>>> = Rc::default();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let params = Js::from(obj! { "ref" => Js::str("acme"), "ttlMs" => Js::Num(600.into()) });
            let lease = answer(&served, &granted, "secrets.lock", &params).await.unwrap();
            assert!(lease.get("token").is_some(), "{lease:?}");
            let refused = crate::secrets_family::FileLock::entry(&path, "acme", Duration::from_millis(200)).await.err().expect("held for the wire client");
            assert!(refused.starts_with(&format!("credential \"acme\" in {} stayed locked by another listen-fire for 0s (", path.display())), "{refused}");
            tokio::time::sleep(Duration::from_millis(600)).await;
            let taken = tokio::time::timeout(Duration::from_secs(2), other.lock("acme", 60_000)).await.expect("let go when the lease ran out").unwrap();
            other.unlock("acme", taken);
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A write back rewrites the whole file, so it waits while another holds the whole file's lock.
    #[test]
    fn a_write_back_waits_for_the_whole_files_lock() {
        let dir = std::env::temp_dir().join(format!("lf-contract-secrets-slot-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secrets.yaml");
        crate::secret_stores::write_staged(&path, "secrets", "acme:\n  external: acme_crm\n  token: t\n").unwrap();
        let served: std::sync::Arc<dyn SecretsStore> = std::sync::Arc::new(FileSecretsModule::at(&path).unwrap());
        let granted: Rc<RefCell<HashMap<String, Granted>>> = Rc::default();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let version = served.resolve("acme").unwrap().unwrap().version;
            let whole = crate::secrets_family::FileLock::whole(&path).await.unwrap();
            let params = Js::from(obj! { "ref" => Js::str("acme"), "fields" => Js::from(obj! { "token" => Js::str("t2") }), "expectedVersion" => Js::str(version) });
            let written = tokio::time::timeout(Duration::from_millis(300), answer(&served, &granted, "secrets.writeBack", &params)).await;
            assert!(written.is_err(), "the write back waits");
            drop(whole);
            assert!(answer(&served, &granted, "secrets.writeBack", &params).await.is_ok());
        });
        assert!(std::fs::read_to_string(&path).unwrap().contains("token: t2"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
