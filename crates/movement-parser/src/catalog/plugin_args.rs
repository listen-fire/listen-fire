//! A plugin's declaration read as a function's signature: its required
//! inputs by position, then one optional record `options?: { name: value }`
//! of the rest. The checker types a call against it and the engines and the
//! tool name a call's values by it, so every check and the wire to the
//! plugin read one form.

use crate::catalog::types::{FieldType, PluginSpec, Scalar};
use crate::tree::{MExpr, MapKey, MapMember};
use crate::util::utf16::Utf16;

/// `EXTRACTED_RECORD_PARAM`: the parameter a call hands a plugin fed only by
/// an extraction: the record it runs on.
pub const EXTRACTED_RECORD_PARAM: &str = "record";

/// One required parameter of a plugin read as a function: written by position.
#[derive(Debug, Clone, PartialEq)]
pub struct SignatureParam {
    pub name: String,
    /// What the declaration says it takes; `None` where it declares no type.
    pub type_: Option<FieldType>,
}

/// The one optional last parameter: a record whose keys are every input the
/// declaration does not require, each key optional.
#[derive(Debug, Clone, PartialEq)]
pub struct SignatureOptions {
    pub name: String,
    pub members: Vec<(String, Option<FieldType>)>,
}

/// A plugin's declaration read as a function's signature (design §2): its
/// required inputs by position, then one optional record of the rest.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginSignature {
    pub params: Vec<SignatureParam>,
    pub options: Option<SignatureOptions>,
    /// The first parameter is the record an extraction feeds (`fedByExtraction`).
    pub extracted_record: bool,
}

/// A call's values named by the signature: what the module's handler is
/// given by name.
#[derive(Debug, Clone, PartialEq)]
pub struct NamedInputs<V> {
    pub named: Vec<(String, V)>,
    /// The record an extraction feeds, kept out of `named`: a host sends it apart.
    pub extracted_record: Option<V>,
}

/// A call handed a number of values the signature does not take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArityMisfit {
    pub required: usize,
    pub total: usize,
    pub got: usize,
}

/// A required input called `options` leaves the name to the input; the record
/// of the others is called this instead.
const OPTIONS_PARAM: &str = "options";
const OPTIONS_PARAM_TAKEN: &str = "settings";

impl PluginSpec {
    /// The declaration as a function signature, from what modules publish today.
    /// Required fed inputs come first, then the required author inputs, each in
    /// declared order (the order a plain call has always taken them); every
    /// other input, fed or not, is a key of the options record.
    pub fn signature(&self) -> PluginSignature {
        let required = self.required_args.as_deref().unwrap_or_default();
        let fed = self.fed_args.as_deref().unwrap_or_default();
        let extracted_record = self.fed_by_extraction == Some(true);
        let type_of = |name: &str| self.arg_types.as_ref().and_then(|types| types.get(name)).cloned();
        let param = |name: &str| SignatureParam { name: name.to_string(), type_: type_of(name) };

        let mut params: Vec<SignatureParam> = Vec::new();
        if extracted_record {
            params.push(SignatureParam { name: EXTRACTED_RECORD_PARAM.to_string(), type_: Some(FieldType::Scalar(Scalar::Json)) });
        }
        params.extend(fed.iter().filter(|f| f.required == Some(true)).map(|f| param(&f.name)));
        params.extend(self.args.iter().filter(|a| required.contains(a)).map(|a| param(a)));

        let mut members: Vec<(String, Option<FieldType>)> = Vec::new();
        let others = self.args.iter().map(String::as_str).chain(fed.iter().filter(|f| f.required != Some(true)).map(|f| f.name.as_str()));
        for name in others {
            let taken = params.iter().any(|p| p.name == name) || members.iter().any(|(m, _)| m == name);
            if !taken {
                members.push((name.to_string(), type_of(name)));
            }
        }
        let options = (!members.is_empty()).then(|| {
            let name = if params.iter().any(|p| p.name == OPTIONS_PARAM) { OPTIONS_PARAM_TAKEN } else { OPTIONS_PARAM };
            SignatureOptions { name: name.to_string(), members }
        });
        PluginSignature { params, options, extracted_record }
    }
}

impl PluginSignature {
    /// The call as the tool prints it: `render(text, options?: { pageSize?, margin? })`.
    pub fn describe(&self, callee: &str) -> String {
        let mut written: Vec<String> = self.params.iter().map(|p| p.name.clone()).collect();
        if let Some(options) = &self.options {
            let keys: Vec<String> = options.members.iter().map(|(name, _)| format!("{name}?")).collect();
            written.push(format!("{}?: {{ {} }}", options.name, keys.join(", ")));
        }
        format!("{callee}({})", written.join(", "))
    }

    /// Names a call's values by position: each required one by its parameter,
    /// then a trailing options value by the keys it holds that the signature
    /// declares (`members_of` reads a value's members; `None` is no options).
    /// A key set to null is kept, a key left out is not sent, a key the
    /// signature does not declare is dropped.
    pub fn named<V>(&self, values: Vec<V>, members_of: impl Fn(&V) -> Option<Vec<(String, V)>>) -> Result<NamedInputs<V>, ArityMisfit> {
        let required = self.params.len();
        let total = required + usize::from(self.options.is_some());
        let got = values.len();
        if got < required || got > total {
            return Err(ArityMisfit { required, total, got });
        }
        let mut values = values.into_iter();
        let mut inputs = NamedInputs { named: Vec::new(), extracted_record: None };
        for (index, param) in self.params.iter().enumerate() {
            let value = values.next().expect("the count was checked");
            if index == 0 && self.extracted_record {
                inputs.extracted_record = Some(value);
            } else {
                inputs.named.push((param.name.clone(), value));
            }
        }
        if let (Some(options), Some(value)) = (&self.options, values.next()) {
            let given = members_of(&value).unwrap_or_default();
            inputs.named.extend(given.into_iter().filter(|(key, _)| options.members.iter().any(|(declared, _)| declared == key)));
        }
        Ok(inputs)
    }
}

/// A record literal's members as written: each key (a key written as a
/// string is the same key written bare) and its value's text, in the order
/// written. `None` where a member is a spread.
pub type MemberTexts = Vec<(String, String)>;

/// What the record literal `raw` holds (`MemberTexts`); `None` where `raw`
/// is not a record literal or a member is a spread.
pub fn record_member_texts(raw: &str) -> Option<MemberTexts> {
    let tree = crate::expr::parse_expression_raw(raw).ok()?;
    member_texts(&tree, &Utf16::new(raw))
}

/// The members of every record literal written in `raw` as the only
/// argument of a call (`f({ … })`), in the order written: what a plugin
/// called inside an expression was handed, read back as written.
pub fn lone_record_arguments(raw: &str) -> Vec<MemberTexts> {
    if !raw.contains('{') {
        return Vec::new();
    }
    let Ok(tree) = crate::expr::parse_expression_raw(raw) else { return Vec::new() };
    let src = Utf16::new(raw);
    let mut found = Vec::new();
    let mut pending = vec![&tree];
    while let Some(expr) = pending.pop() {
        if let MExpr::Call { args, .. } = expr
            && let [only] = args.as_slice()
            && only.name.is_none()
            && let Some(members) = member_texts(&only.value, &src)
        {
            found.push((expr.at().start, members));
        }
        crate::tree::shared::expr(expr, &mut |inner| pending.push(inner));
    }
    found.sort_by_key(|(start, _)| *start);
    found.into_iter().map(|(_, members)| members).collect()
}

fn member_texts(tree: &MExpr, src: &Utf16) -> Option<MemberTexts> {
    let MExpr::Map { entries, .. } = tree else { return None };
    entries
        .iter()
        .map(|member| match member {
            MapMember::Entry { key, value } => {
                let key = match key {
                    MapKey::Name(name) => name.text.clone(),
                    MapKey::String(string) => string.text.clone(),
                };
                let at = value.at();
                Some((key, src.text(at.start, at.end)))
            }
            MapMember::Spread(_) => None,
        })
        .collect()
}
