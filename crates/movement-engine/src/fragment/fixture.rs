//! The billing module the fragment tests check and run pieces against.

use std::collections::HashMap;

use crate::embed::{AdapterCall, AdapterInstance, AdapterReply, AdapterRequest, Adapters, Catalog, Data, HostFuture, LANGUAGE_VERSION, ready};

use super::{FragmentScope, ScopeConnection};

pub(crate) const BILLING: &str = r#"{
  "adapters": { "billing": { "package": "@acme/billing", "canFire": true,
    "constructionArgs": [{ "name": "credentials", "kind": "credential", "required": true }],
    "schemas": { "acme_billing": {
      "positions": {
        "Invoice": { "properties": { "Number": "text", "Total": "number", "Status": "text" }, "edges": { "Documents": { "target": "Document" } } },
        "Document": { "properties": { "Name": "text" }, "edges": {} }
      },
      "collections": { "Invoices": { "target": "Invoice" } },
      "supportsInPlaceUpdate": true,
      "writableRoots": { "Invoice": { "fields": { "Status": "text" }, "resultShape": { "externalId": "text" } } }
    } } } },
  "credentials": { "acme_billing": { "adapters": ["billing"] } },
  "plugins": {}
}"#;

pub(crate) fn scope() -> FragmentScope {
    FragmentScope {
        language_version: LANGUAGE_VERSION.to_string(),
        catalog: Catalog::from_json(BILLING).expect("the billing catalog reads"),
        connections: vec![ScopeConnection::new("billing", "connect `@acme/billing` using acme_billing")],
        names: Vec::new(),
        companion: None,
    }
}

/// The billing module in memory: a record's fields are the ones its
/// position carries, a walk from a record answers its documents, and every
/// call is noted by its method.
#[derive(Default)]
pub(crate) struct Billing {
    /// Document names by the id of the record they hang from.
    pub documents: HashMap<String, Vec<String>>,
    pub calls: Vec<String>,
}

fn record_id(args: &Data) -> Option<&str> {
    args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("recordId")).and_then(Data::as_text)
}

impl Adapters for Billing {
    fn resolve(&mut self, _request: AdapterRequest) -> HostFuture<AdapterInstance> {
        ready(Ok(AdapterInstance { id: "b".into(), methods: ["getFieldValue", "getRelated", "listEntryPoints", "describe"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        self.calls.push(call.method.clone());
        ready(Ok(match call.method.as_str() {
            "getFieldValue" => {
                let field = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default();
                let data = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data"));
                AdapterReply::ok(data.and_then(|d| d.get(field)).cloned().unwrap_or(Data::Null))
            }
            "getRelated" => {
                let names = record_id(&call.args).and_then(|id| self.documents.get(id)).cloned().unwrap_or_default();
                AdapterReply::ok(Data::List(
                    names
                        .iter()
                        .map(|name| {
                            Data::map([(
                                "position",
                                Data::map([
                                    ("recordType", Data::text("Document")),
                                    ("identity", Data::map([("kind", Data::text("stable")), ("recordId", Data::text(name)), ("data", Data::map([("Name", Data::text(name))]))])),
                                ]),
                            )])
                        })
                        .collect(),
                ))
            }
            "listEntryPoints" => AdapterReply::ok(Data::List(Vec::new())),
            _ => AdapterReply::ok(Data::Null),
        }))
    }
}
