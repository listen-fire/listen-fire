//! Which models a run may name, the hosted engine's registry (engine-contracts `model_names.ts`),
//! which a test keeps equal; and the prices a models module publishes (`models.prices`).

use std::collections::BTreeMap;

use crate::json::Js;

/// The chat models, in the registry's order (every one is served by
/// Anthropic: `home: 'anthropic'`).
pub const CHAT_MODELS: &[&str] = &[
    "claude-fable-5-1",
    "claude-opus-5",
    "claude-opus-4-8",
    "claude-opus-4-7",
    "claude-opus-4-6",
    "claude-sonnet-5",
    "claude-haiku-4-5",
    "claude-haiku-4-5-20251001",
];

/// The models a run's programs may name (`runChatModels`): the catalog's own
/// list where it has one, else every chat model; names that are no chat
/// model are dropped.
pub fn run_chat_models(catalog: &Js) -> Vec<String> {
    match catalog.get("models") {
        Some(Js::Arr(names)) => names.iter().filter_map(Js::as_str).filter(|n| CHAT_MODELS.contains(n)).map(str::to_string).collect(),
        _ => CHAT_MODELS.iter().map(|n| n.to_string()).collect(),
    }
}

/// What a call's `model` names on the provider's wire (`claudeModelId`): the
/// built-in tier aliases, or a chat model by its own name. `None` for a name
/// no call can make.
pub fn wire_model(model: &str) -> Option<&'static str> {
    match model {
        "opus" => Some("claude-opus-4-7"),
        "opus5" => Some("claude-opus-5"),
        "haiku" => Some("claude-haiku-4-5-20251001"),
        "sonnet" => Some("claude-sonnet-5"),
        other => CHAT_MODELS.iter().find(|name| **name == other).copied(),
    }
}

// ── Prices ──────────────────────────────────────────────────────────────────

/// Dollars per million tokens. A missing cache rate bills at the input rate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
    pub cache_creation: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TokenCounts {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_creation: u64,
}

impl Price {
    /// Free for every kind of token: an answer at this price may cost nothing.
    pub fn is_free(&self) -> bool {
        self.input == 0.0 && self.output == 0.0 && self.cache_read.unwrap_or(0.0) == 0.0 && self.cache_creation.unwrap_or(0.0) == 0.0
    }

    /// A row of a published table (engine-contracts `ModelPrice`); `None` for one that
    /// is not a price (a missing or negative rate).
    pub fn of_js(row: &Js) -> Option<Price> {
        let rate = |field: &str| match row.get(field) {
            Some(Js::Num(n)) => n.as_f64().filter(|n| n.is_finite() && *n >= 0.0),
            _ => None,
        };
        let optional = |field: &str| match row.get(field) {
            None | Some(Js::Null) => Some(None),
            Some(_) => rate(field).map(Some),
        };
        Some(Price { input: rate("input")?, output: rate("output")?, cache_read: optional("cacheRead")?, cache_creation: optional("cacheCreation")? })
    }
}

/// What a models module publishes (`models.prices`): the price of each model
/// name a call writes.
pub type PriceTable = BTreeMap<String, Price>;

/// A `models.prices` answer read: `{ prices: { <name>: <price> } }`, rows that
/// are no price left out.
pub fn price_table_of(answer: &Js) -> PriceTable {
    match answer.get("prices") {
        Some(Js::Obj(rows)) => rows.iter().filter_map(|(name, row)| Some((name.clone(), Price::of_js(row)?))).collect(),
        _ => PriceTable::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names the TypeScript registry holds as chat models, in its order.
    fn registry_chat_models() -> Vec<String> {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../packages/engine-contracts/model_names.ts")).unwrap();
        text.lines()
            .filter_map(|line| {
                let line = line.trim();
                let name = line.strip_prefix('\'')?.split('\'').next()?;
                (line.contains("capability: 'chat'") && line.contains("home: 'anthropic'")).then(|| name.to_string())
            })
            .collect()
    }

    #[test]
    fn the_chat_models_are_the_registrys() {
        assert_eq!(registry_chat_models(), CHAT_MODELS);
    }

    #[test]
    fn a_published_table_is_read_and_drops_what_is_no_price() {
        let odd = Js::parse(br#"{"prices":{"free":{"input":0,"output":0},"sonnet":{"input":2,"output":10,"cacheRead":0.2},"bad":{"input":-1,"output":2},"half":{"input":1}}}"#).unwrap();
        let read = price_table_of(&odd);
        assert_eq!(read.keys().collect::<Vec<_>>(), vec!["free", "sonnet"]);
        assert_eq!(read["sonnet"], Price { input: 2.0, output: 10.0, cache_read: Some(0.2), cache_creation: None });
        assert!(read["free"].is_free());
    }

    #[test]
    fn aliases_name_the_models_the_typescript_names() {
        assert_eq!(wire_model("sonnet"), Some("claude-sonnet-5"));
        assert_eq!(wire_model("opus"), Some("claude-opus-4-7"));
        assert_eq!(wire_model("claude-haiku-4-5"), Some("claude-haiku-4-5"));
        assert_eq!(wire_model("gpt-4"), None);
    }

    #[test]
    fn a_catalogs_own_model_list_wins_and_loses_what_is_no_chat_model() {
        let catalog = Js::parse(br#"{"models":["claude-sonnet-5","whisper-1","nope"]}"#).unwrap();
        assert_eq!(run_chat_models(&catalog), vec!["claude-sonnet-5"]);
        assert_eq!(run_chat_models(&Js::parse(b"{}").unwrap()).len(), CHAT_MODELS.len());
    }
}
