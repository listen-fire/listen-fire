//! The retired `Text.from(<an owned value>)`: its rewrite to the value
//! itself waits for `--all`, because the value keeps its owner's type and is
//! then refused where another owner's type is taken.

#[path = "support/places.rs"]
mod places;
use movement_parser::catalog::types::CatalogSnapshot;
use places::*;

const OWNED: &str = r#"{"adapters":{
  "shop":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Order":{"properties":{"Zone":{"kind":"owned","name":"Zone","owner":"shop","format":"timeZone"}},"edges":{}}},
    "collections":{"Orders":{"target":"Order"}},"writableRoots":{}}}},
  "mail":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Draft":{"properties":{"Body":"text","SendIn":{"kind":"owned","name":"Zone","owner":"mail","format":"timeZone"}},"edges":{}}},
    "collections":{"Drafts":{"target":"Draft"}},
    "writableRoots":{"Draft":{"fields":{"Body":"text","SendIn":{"kind":"owned","name":"Zone","owner":"mail","format":"timeZone"}},"resultShape":{"externalId":"text"}}}}}}
},"credentials":{},"plugins":{}}"#;

fn told_here(source: &str) -> Vec<(String, String)> {
    let catalog = CatalogSnapshot::load(OWNED).unwrap();
    check_source(source, &catalog, options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.code != "MOV_LISTEN_MISSING").map(|d| (d.code, d.message)).collect()
}

const MESSAGE: &str = "the retired spelling `Text.from` of an owned value is written `o.Zone`; the value keeps its type, so it is then refused where another owner's type is taken (a function's parameter, a declared write target), and warned about as a plugin's argument, and `\"${o.Zone}\"` writes it as plain text (an absent value as empty text); `listen-fire upgrade --all` applies it";

/// Where another owner's type is taken as an error: a function's parameter
/// (MOV_NODE_ARG_SHAPE) and a write into a declared node
/// (MOV_WRITE_FIELD_TYPE). Before the rewrite only the retirement is said;
/// the value itself is refused there; the interpolation checks clean.
#[test]
fn an_owned_value_is_refused_where_another_owners_type_is_taken() {
    let program = |body: &str| format!("import {{ shop, mail }} from adapters\nco = connect shop\nma = connect mail\nnode Zoned {{\n  Zone: <ma-[:Draft]->.`SendIn`>\n}}\n{body}");
    for (what, call_site, refused) in [
        ("a function's parameter", "function take(d: <Zoned>) {\n  return d\n}\nfunction go(o: <co-[:Orders]->>) {\n  r = take(node { Zone: VALUE })\n  return r\n}\n", "MOV_NODE_ARG_SHAPE"),
        ("a declared write target", "function go(o: <co-[:Orders]->>) {\n  held = node { zoned: <Zoned> order by arrival }\n  w = write held-[:zoned]-> { Zone: VALUE }\n  return w\n}\n", "MOV_WRITE_FIELD_TYPE"),
    ] {
        let source = program(&call_site.replace("VALUE", "Text.from(o.Zone)"));
        let found = told_here(&source);
        assert_eq!(found, [("MOV_V5_SPELLING".to_string(), MESSAGE.to_string())], "{what}");
        let after = program(&call_site.replace("VALUE", "o.Zone"));
        assert_eq!(told_here(&after).into_iter().map(|(code, _)| code).collect::<Vec<_>>(), [refused], "{what}: the value itself");
        let printed = program(&call_site.replace("VALUE", "\"${o.Zone}\""));
        assert_eq!(told_here(&printed), vec![], "{what}: written as text");
    }
}
