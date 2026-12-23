//! The token each process listen-fire starts holds in `LF_HOST_TOKEN`, and who holds it. A process
//! has a token of its own, so a door knows which module is asking and can answer the models door
//! only a module that declares `models`.

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::core::Slot;

/// A module that holds a token, and what it declared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asker {
    pub name: String,
    pub declares_models: bool,
    /// The slot a role module fills; None for an adapter or plugin.
    pub role: Option<Slot>,
}

struct Held {
    token: String,
    holders: Vec<Asker>,
}

static HELD: Mutex<BTreeMap<String, Held>> = Mutex::new(BTreeMap::new());

fn held() -> std::sync::MutexGuard<'static, BTreeMap<String, Held>> {
    HELD.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The token of the process `key` names, made on first ask; `asker` is added to its holders once.
pub fn token_for(key: &str, asker: Asker) -> Result<String, String> {
    let mut all = held();
    if !all.contains_key(key) {
        let token = crate::http_out::hex(&crate::http_out::random_bytes(24)?);
        all.insert(key.to_string(), Held { token, holders: Vec::new() });
    }
    let entry = all.get_mut(key).expect("the entry was just made");
    match entry.holders.iter_mut().find(|holder| holder.name == asker.name) {
        Some(holder) => *holder = asker,
        None => entry.holders.push(asker),
    }
    Ok(entry.token.clone())
}

/// Who holds `bearer` (the whole `Authorization` value), compared in constant time; None for a token this process never made.
pub fn holders_of(bearer: &str) -> Option<Vec<Asker>> {
    let all = held();
    all.values().fold(None, |found, entry| {
        let same = crate::inbound::same_secret(bearer, &format!("Bearer {}", entry.token));
        found.or_else(|| same.then(|| entry.holders.clone()))
    })
}

/// The door's verdict for a holder asking under the module name in its path (`segment`).
pub fn may_ask_models(holders: &[Asker], segment: &str) -> Result<(), String> {
    let asker = match holders {
        [only] => only,
        _ => match holders.iter().find(|holder| holder.name == segment) {
            Some(holder) => holder,
            None => return Err(refusal(segment)),
        },
    };
    if !asker.declares_models {
        return Err(refusal(&asker.name));
    }
    if asker.role == Some(Slot::Models) {
        return Err(format!("{} fills the models role, which does not ask itself for a model.", asker.name));
    }
    Ok(())
}

fn refusal(name: &str) -> String {
    format!("{name} asked for a model but does not declare models in lf.capabilities. (MODULE_CAPABILITY_NOT_LENT)")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asker(name: &str, declares_models: bool) -> Asker {
        Asker { name: name.into(), declares_models, role: None }
    }

    #[test]
    fn a_process_keeps_one_token() {
        let first = token_for("own:ht_a", asker("a", false)).unwrap();
        assert_eq!(token_for("own:ht_a", asker("a", false)).unwrap(), first);
        assert_ne!(token_for("own:ht_b", asker("b", false)).unwrap(), first);
    }

    #[test]
    fn an_unknown_token_is_held_by_nobody() {
        let token = token_for("own:ht_known", asker("known", true)).unwrap();
        assert_eq!(holders_of("Bearer nope"), None);
        assert_eq!(holders_of(&format!("Bearer {token}")), Some(vec![asker("known", true)]));
        assert_eq!(holders_of(&token), None, "the whole Authorization value is compared");
    }

    #[test]
    fn only_a_declaring_holder_may_ask() {
        assert_eq!(may_ask_models(&[asker("a", false)], "a"), Err("a asked for a model but does not declare models in lf.capabilities. (MODULE_CAPABILITY_NOT_LENT)".into()));
        assert_eq!(may_ask_models(&[asker("a", true)], "a"), Ok(()));
    }

    #[test]
    fn a_shared_host_answers_only_the_mount_that_declares_models() {
        let holders = [asker("a", true), asker("b", false)];
        assert_eq!(may_ask_models(&holders, "a"), Ok(()));
        assert_eq!(may_ask_models(&holders, "b"), Err(refusal("b")));
        assert_eq!(may_ask_models(&holders, "c"), Err(refusal("c")));
    }

    #[test]
    fn the_models_role_never_asks_itself() {
        let own = Asker { name: "m".into(), declares_models: true, role: Some(Slot::Models) };
        assert!(may_ask_models(&[own], "m").is_err());
    }
}
