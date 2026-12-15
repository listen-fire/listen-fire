//! The billing system the machine's pieces read and write, as one in-memory module.

use std::collections::HashMap;

use listen_fire::engine::embed::{AdapterCall, AdapterInstance, AdapterReply, AdapterRequest, Adapters, Catalog, Data, HostFuture, ready};

/// What the module offers: invoices with documents hanging from them, and a
/// status a piece may write.
pub const CATALOG: &str = r#"{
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

pub fn catalog() -> Catalog {
    Catalog::from_json(CATALOG).expect("the billing catalog reads")
}

/// Document names by the id of the invoice they hang from, and the methods
/// the engine called, in order.
#[derive(Default)]
pub struct Billing {
    pub documents: HashMap<String, Vec<String>>,
    pub calls: Vec<String>,
}

impl Adapters for Billing {
    fn resolve(&mut self, _request: AdapterRequest) -> HostFuture<AdapterInstance> {
        ready(Ok(AdapterInstance { id: "billing".into(), methods: ["getFieldValue", "getRelated", "listEntryPoints", "describe"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        self.calls.push(call.method.clone());
        let position = call.args.get("position");
        ready(Ok(match call.method.as_str() {
            // The invoice's own fields travelled with it, in its position's data.
            "getFieldValue" => {
                let field = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default();
                let data = position.and_then(|p| p.get("identity")).and_then(|i| i.get("data"));
                AdapterReply::ok(data.and_then(|d| d.get(field)).cloned().unwrap_or(Data::Null))
            }
            "getRelated" => {
                let id = position.and_then(|p| p.get("identity")).and_then(|i| i.get("recordId")).and_then(Data::as_text);
                let names = id.and_then(|id| self.documents.get(id)).cloned().unwrap_or_default();
                AdapterReply::ok(Data::List(names.iter().map(|name| document(name)).collect()))
            }
            "listEntryPoints" => AdapterReply::ok(Data::List(Vec::new())),
            _ => AdapterReply::ok(Data::Null),
        }))
    }
}

fn document(name: &str) -> Data {
    let identity = Data::map([("kind", Data::text("stable")), ("recordId", Data::text(name)), ("data", Data::map([("Name", Data::text(name))]))]);
    Data::map([("position", Data::map([("recordType", Data::text("Document")), ("identity", identity)]))])
}
