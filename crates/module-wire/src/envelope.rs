//! The envelope every protocol call travels in: `{ protocolVersion, method,
//! cacheScopeId, params, credential?, settings? }` in, `{ ok: true, result }`
//! or `{ ok: false, error: { code, message, retryable? } }` out, over HTTP 200.

use crate::json::Js;

pub const PROTOCOL_VERSION: &str = "2";
/// The highest minor of version 2 this kit knows (`PROTOCOL_MINOR`): a module
/// states the minor its manifest uses, from 0 to this.
pub const PROTOCOL_MINOR: u64 = 15;

/// The method that names a minor's feature (`ProtocolMinorUse`), by name or by
/// its ending.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MinorUse {
    Method(&'static str),
    MethodEndingWith(&'static str),
}

/// A minor of version 2 and the feature a manifest using it lists.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProtocolMinor {
    pub minor: u64,
    pub feature: &'static str,
    pub uses: MinorUse,
}

/// Each minor of version 2 whose hosts speak a method, and that method
/// (`PROTOCOL_MINORS`, test-held equal to it in crates/lf). Offering one
/// never raises the minor a module states: an older host never calls it. 2.3,
/// labelled poll events, 2.7, `pollAgainAt`, 2.8, `hostRelease` on a slot
/// request, 2.9, `proven` on an actor identity (gone from 2.10), 2.11, two
/// kinds of failed write, 2.12, `requests`, `more` and `ceiling`, 2.13, `exact` on a `resolveEntity` candidate, and 2.15, `warnings` on a write's answer, are host behaviours and name no method; 2.14, a `jwtBearer` credential, is a manifest declaration, which an older host refuses as it reads the manifest. 2.10's,
/// `plugins.invalidate`, is a method a module calls at its host: an older host
/// keeps no answers, so it has none to forget.
pub const PROTOCOL_MINORS: &[ProtocolMinor] = &[
    ProtocolMinor { minor: 1, feature: "a <slot>.watch method", uses: MinorUse::MethodEndingWith(".watch") },
    ProtocolMinor { minor: 2, feature: "work.enqueueIfAbsent", uses: MinorUse::Method("work.enqueueIfAbsent") },
    ProtocolMinor { minor: 4, feature: "refreshEventSubscription", uses: MinorUse::Method("refreshEventSubscription") },
    ProtocolMinor { minor: 5, feature: "awaitKeys", uses: MinorUse::Method("awaitKeys") },
    ProtocolMinor { minor: 5, feature: "waits.log", uses: MinorUse::Method("waits.log") },
    ProtocolMinor { minor: 10, feature: "plugins.invalidate", uses: MinorUse::Method("plugins.invalidate") },
];

/// The minor a manifest states (`protocolMinorOf`): what it needs its host to
/// speak, which is what its author declares (`protocolMinor`), else 0. The
/// methods it lists never raise it: a host calls only the methods it speaks.
pub fn protocol_minor_of(manifest: &Js) -> u64 {
    match manifest.get("protocolMinor") {
        Some(Js::Num(n)) => n.as_u64().unwrap_or(0),
        _ => 0,
    }
}

/// The minor whose hosts first speak `method` (`minorIntroducing`), for a
/// host's refusal of a module that lacks a method the host needs.
pub fn minor_introducing(method: &str) -> Option<u64> {
    PROTOCOL_MINORS
        .iter()
        .find(|entry| match entry.uses {
            MinorUse::Method(name) => name == method,
            MinorUse::MethodEndingWith(ending) => method.ends_with(ending),
        })
        .map(|entry| entry.minor)
}
/// The header naming the calling team (`ADAPTER_TEAM_HEADER`).
pub const ADAPTER_TEAM_HEADER: &str = "x-listen-fire-team";
/// The error code a module answers when the provider refused the request's
/// credential (`CREDENTIAL_REFUSED_CODE`): refreshed and retried once.
pub const CREDENTIAL_REFUSED_CODE: &str = "credential_refused";
/// A write the vendor refused or never received: nothing changed there, and
/// sending it again is safe.
pub const WRITE_NOT_APPLIED_CODE: &str = "write_not_applied";
/// The member of a `write_not_applied` error that names the kind of refusal a
/// program may handle: `refusal: { kind, fields? }`. A host passes it on whole.
pub const REFUSAL_MEMBER: &str = "refusal";
/// A write that may have reached the vendor (its answer was lost, or it failed
/// in a way that does not say): sending it again may apply it twice.
pub const WRITE_MAY_HAVE_APPLIED_CODE: &str = "write_may_have_applied";
/// An unknown method, or one the module does not implement.
pub const METHOD_NOT_IMPLEMENTED_CODE: &str = "method_not_implemented";
/// The module's own code failed.
pub const ADAPTER_ERROR_CODE: &str = "adapter_error";
/// `params` did not match the method's schema, or the module refused them.
pub const BAD_REQUEST_CODE: &str = "bad_request";
/// The request's `protocolVersion` is not [`PROTOCOL_VERSION`].
pub const PROTOCOL_VERSION_CODE: &str = "protocol_version";

/// The member of an answer envelope that states how many web requests the call sent, beside `cost`.
pub const REQUESTS_MEMBER: &str = "requests";

/// The requests an answer states (`REQUESTS_MEMBER`): a whole number of 0 or more. Anything else
/// (text, a fraction, a negative, a number above u64) reads as absent, as a cost line that cannot
/// be read is dropped; a host counts such a call as one.
pub fn answered_requests(envelope: &Js) -> Option<u64> {
    match envelope.get(REQUESTS_MEMBER)? {
        Js::Num(n) => n.as_u64(),
        _ => None,
    }
}

/// What came back, as `RemoteResponseShapeError` describes it.
pub fn received(value: &Js) -> String {
    match value {
        Js::Arr(items) => format!("received an array ({} item{})", items.len(), if items.len() == 1 { "" } else { "s" }),
        Js::Null => "received null".into(),
        Js::Obj(map) => format!("received an object with keys [{}]", map.keys().cloned().collect::<Vec<_>>().join(", ")),
        Js::Bool(_) => "received boolean".into(),
        Js::Num(_) => "received number".into(),
        Js::Str(_) => "received string".into(),
    }
}

/// `RemoteResponseShapeError`'s wording: what came back, and what was expected.
pub fn shape_error(method: &str, adapter: &str, received_value: &Js, expected: &str) -> String {
    format!("Remote adapter \"{adapter}\" returned an unexpected shape from \"{method}\": {}. {expected}", received(received_value))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(methods: &[&str]) -> Js {
        Js::Obj([("methods".to_string(), Js::strings(methods))].into_iter().collect())
    }

    #[test]
    fn a_manifest_states_what_its_author_declares_never_what_it_offers() {
        assert_eq!(protocol_minor_of(&listing(&["manifest", "describe"])), 0);
        assert_eq!(protocol_minor_of(&listing(&["manifest", "movements.list", "movements.watch"])), 0);
        assert_eq!(protocol_minor_of(&listing(&["store.watch", "work.enqueueIfAbsent"])), 0);
        assert_eq!(protocol_minor_of(&listing(&["ensureEventSubscription", "refreshEventSubscription"])), 0);
        let mut declared = listing(&["refreshEventSubscription"]);
        if let Js::Obj(map) = &mut declared {
            map.insert("protocolMinor".into(), Js::Num(3.into()));
        }
        assert_eq!(protocol_minor_of(&declared), 3);
        assert_eq!(protocol_minor_of(&Js::Null), 0);
        assert_eq!(minor_introducing("movements.watch"), Some(1));
        assert_eq!(minor_introducing("work.enqueueIfAbsent"), Some(2));
        assert_eq!(minor_introducing("refreshEventSubscription"), Some(4));
        assert_eq!(minor_introducing("awaitKeys"), Some(5));
        assert_eq!(minor_introducing("waits.log"), Some(5));
        assert_eq!(minor_introducing("plugins.invalidate"), Some(10));
        assert_eq!(minor_introducing("describe"), None);
        // 2.3 (labelled poll events) is a rule for sources and a host behaviour: no module states it.
        assert!(PROTOCOL_MINORS.iter().map(|e| e.minor).max() <= Some(PROTOCOL_MINOR));
    }

    #[test]
    fn an_answer_states_requests_as_a_whole_number_and_anything_else_is_absent() {
        let read = |text: &str| answered_requests(&Js::parse(text.as_bytes()).unwrap());
        assert_eq!(read(r#"{"ok":true,"requests":0}"#), Some(0));
        assert_eq!(read(r#"{"ok":true,"requests":7}"#), Some(7));
        assert_eq!(read(r#"{"ok":false,"requests":3}"#), Some(3));
        for unread in ["-1", "1.5", "\"7\"", "null", "true", "[]", "1e30", "18446744073709551616"] {
            assert_eq!(read(&format!(r#"{{"ok":true,"requests":{unread}}}"#)), None, "{unread}");
        }
        assert_eq!(read(r#"{"ok":true}"#), None);
    }
}
