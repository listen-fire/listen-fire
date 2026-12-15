//! The billing module the fragment tests check and run pieces against.

use crate::embed::{Catalog, LANGUAGE_VERSION};

use super::FragmentScope;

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
        connections: vec![("billing".into(), "connect `@acme/billing` using acme_billing".into())],
        names: Vec::new(),
        companion: None,
    }
}
