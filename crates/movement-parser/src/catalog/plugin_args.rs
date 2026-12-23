//! A plugin's arguments by position (design §2.7): its
//! required inputs in the manifest's declared order, then one optional
//! settings record `{ name: value }` for the rest. Binding turns that call
//! into the named arguments of the canonical tree, so every check and the
//! wire to the plugin read one form. The TypeScript twin is `bindPluginArgs` in
//! lf-platform's packages/legacy-lang/checker/catalog.ts; both checkers and both engines
//! bind through these two and nothing else.

use crate::ast::{CallArg, ExprSlot, NamedArg, PluginCall, Span};
use crate::catalog::types::{FieldType, PluginFedArg, PluginSpec, Scalar};
use crate::tree::{MExpr, MapKey, MapMember};
use crate::util::utf16::Utf16;

/// Where a plugin is called: a plain call writes the arguments a stage is
/// fed, a `through [ … ]` stage never does. A call inside an expression (a
/// listen's filter, a wait's WHERE) takes the inputs a plain call takes by
/// position, and no settings record after them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginCallSite {
    Plain,
    Stage,
    Expression,
}

/// A positional call that does not fit the plugin's parameters.
#[derive(Debug, Clone, PartialEq)]
pub enum PluginArgMisfit {
    /// A settings key that names a parameter taken by position.
    SettingIsPositional { name: String, span: Span },
    /// A settings record member that is not `name: value`.
    SettingNotNamed { span: Span },
}

impl PluginArgMisfit {
    pub fn span(&self) -> Span {
        match self {
            PluginArgMisfit::SettingIsPositional { span, .. } | PluginArgMisfit::SettingNotNamed { span } => *span,
        }
    }

    /// What is wrong, in the words both checkers report (MOV_THROUGH_BAD_ARG).
    pub fn message(&self, callee: &str) -> String {
        match self {
            PluginArgMisfit::SettingIsPositional { name, .. } => {
                format!("'{name}' is an argument '{callee}' takes by position — write it in its place, not in the settings record")
            }
            PluginArgMisfit::SettingNotNamed { .. } => format!("'{callee}'s settings record holds only `name: value` entries"),
        }
    }
}

/// How a call's count of arguments is wrong.
#[derive(Debug, Clone, PartialEq)]
pub enum PluginCount {
    /// Inputs taken by position that no argument fills, by name.
    TooFew { missing: Vec<String> },
    /// An argument past the inputs taken by position and the one settings record.
    TooMany,
}

/// A call's wrong count of arguments: how it is wrong, how many were handed
/// (written by position or by name), and where the first extra one is written.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginCountProblem {
    pub count: PluginCount,
    pub got: usize,
    pub at: Option<Span>,
}

/// A call's arguments, bound to the plugin's parameters by name.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginArgBinding {
    pub args: Vec<CallArg>,
    pub misfits: Vec<PluginArgMisfit>,
    pub count: Option<PluginCountProblem>,
}

/// `EXTRACTED_RECORD_PARAM`: the parameter a plain call hands a plugin fed
/// only by an extraction — the record it runs on,
/// which a `through [ … ]` stage fed it implicitly.
pub const EXTRACTED_RECORD_PARAM: &str = "record";

impl PluginSpec {
    /// `pluginSpecUnder`: the plugin as a plain call sees it. A plugin is a
    /// function, so one fed only by an extraction is no longer a stage: the
    /// record the stage fed it becomes its one required input, written by
    /// position like any fed argument and taking structured data.
    pub fn as_called(&self) -> PluginSpec {
        if self.fed_by_extraction != Some(true) {
            return self.clone();
        }
        let mut callable = self.clone();
        callable.fed_by_extraction = None;
        let mut fed = vec![PluginFedArg { name: EXTRACTED_RECORD_PARAM.to_string(), required: Some(true) }];
        fed.extend(self.fed_args.iter().flatten().cloned());
        callable.fed_args = Some(fed);
        let mut arg_types = self.arg_types.clone().unwrap_or_else(|| std::iter::empty().collect());
        arg_types.insert(EXTRACTED_RECORD_PARAM.to_string(), FieldType::Scalar(Scalar::Json));
        callable.arg_types = Some(arg_types);
        callable
    }

    /// The parameters a call fills by position, in the manifest's declared
    /// order. The spec keeps the fed parameters apart from the author's, and
    /// every plugin declares its fed one first, so fed-then-author is that order.
    pub fn positional_params(&self, site: PluginCallSite) -> Vec<&str> {
        let required = self.required_args.as_deref().unwrap_or_default();
        self.fed_written(site).into_iter().chain(self.args.iter().filter(|a| required.contains(a)).map(String::as_str)).collect()
    }

    /// The fed inputs a call at `site` writes by position: a stage writes none.
    fn fed_written(&self, site: PluginCallSite) -> Vec<&str> {
        match site {
            PluginCallSite::Plain | PluginCallSite::Expression => {
                self.fed_args.iter().flatten().filter(|fed| fed.required == Some(true)).map(|fed| fed.name.as_str()).collect()
            }
            PluginCallSite::Stage => Vec::new(),
        }
    }

    /// The one judgement of how many arguments a call hands: `given` are
    /// written by position, `settings` says the one past the inputs taken by
    /// position is the settings record, and `named` are the inputs written by
    /// name. An input fed by an extraction is reported by that refusal, not here.
    pub fn count_problem(&self, site: PluginCallSite, (given, settings, named): (usize, bool, &[&str])) -> Option<PluginCountProblem> {
        let params = self.positional_params(site);
        let got = given + named.len();
        if given > params.len() + usize::from(settings) {
            return Some(PluginCountProblem { count: PluginCount::TooMany, got, at: None });
        }
        let fed = self.fed_written(site);
        let missing: Vec<String> = params.iter().skip(given).filter(|param| !named.contains(param) && !fed.contains(param)).map(|param| param.to_string()).collect();
        (!missing.is_empty()).then_some(PluginCountProblem { count: PluginCount::TooFew { missing }, got, at: None })
    }

    /// What is wrong with the count, as a function's arity is worded
    /// (`'f' takes 4 arguments, got 2`), then what only a plugin has: the
    /// inputs' names, that they go by position, the settings record, and
    /// which inputs are missing.
    pub fn count_message(&self, callee: &str, site: PluginCallSite, problem: &PluginCountProblem) -> String {
        let takes = format!("'{callee}' takes {}", self.spell_positions(site));
        let got = problem.got;
        match &problem.count {
            PluginCount::TooFew { missing } => format!("{}. It is missing {}", self.arity_message(callee, site, got), missing.iter().map(|m| format!("'{m}'")).collect::<Vec<_>>().join(", ")),
            PluginCount::TooMany if self.takes_settings(site) => format!("{takes}, then its settings as one record, got {got}"),
            PluginCount::TooMany => self.arity_message(callee, site, got),
        }
    }

    /// `'convert' takes 4 arguments by position (amount, base, target, date), got 2`.
    pub fn arity_message(&self, callee: &str, site: PluginCallSite, got: usize) -> String {
        format!("'{callee}' takes {}, got {got}", self.spell_positions(site))
    }

    /// `4 arguments by position (amount, base, target, date)`.
    pub fn spell_positions(&self, site: PluginCallSite) -> String {
        match self.positional_params(site).as_slice() {
            [] => "0 arguments by position".to_string(),
            [one] => format!("1 argument by position ({one})"),
            many => format!("{} arguments by position ({})", many.len(), many.join(", ")),
        }
    }

    /// Whether the plugin has inputs a call at `site` writes in its settings
    /// record: a call inside an expression writes no settings record.
    pub fn takes_settings(&self, site: PluginCallSite) -> bool {
        let fed = match site {
            PluginCallSite::Plain => self.fed_args.as_deref().unwrap_or_default(),
            PluginCallSite::Stage => &[],
            PluginCallSite::Expression => return false,
        };
        let positional = self.positional_params(site);
        self.args.iter().chain(fed.iter().map(|f| &f.name)).any(|arg| !positional.contains(&arg.as_str()))
    }

    /// `bindPluginArgs`: positional arguments named by `positional_params`;
    /// the argument after those, written as a record literal, is the
    /// settings, each entry a named argument whose value is its own slot;
    /// any further one is not bound, and the count says so
    /// (`count_problem`). A named argument stays as written.
    pub fn bind_args(&self, site: PluginCallSite, args: &[CallArg]) -> PluginArgBinding {
        self.bind(site, args, &[])
    }

    /// `bind_args`, for a call some of whose arguments are written by name
    /// elsewhere (`named_elsewhere`): a stage keeps those apart.
    fn bind(&self, site: PluginCallSite, args: &[CallArg], named_elsewhere: &[&str]) -> PluginArgBinding {
        let params = self.positional_params(site);
        let positional: Vec<&CallArg> = args.iter().filter(|a| a.name().is_none()).collect();
        let settings = positional.get(params.len()).and_then(|arg| record_literal(arg));
        let mut binding = PluginArgBinding { args: Vec::new(), misfits: Vec::new(), count: None };
        let mut at = 0;
        for arg in args {
            if arg.name().is_some() {
                binding.args.push(arg.clone());
                continue;
            }
            let index = at;
            at += 1;
            if let Some(param) = params.get(index) {
                binding.args.push(arg.clone().named(param));
                continue;
            }
            if let (Some(record), true) = (&settings, index == params.len()) {
                bind_settings(record, &params, &mut binding);
            }
        }
        let named: Vec<&str> = args.iter().filter_map(CallArg::name).chain(named_elsewhere.iter().copied()).collect();
        let first_extra = positional.get(params.len() + usize::from(settings.is_some())).map(|arg| arg.span());
        binding.count = self.count_problem(site, (positional.len(), settings.is_some(), &named)).map(|problem| PluginCountProblem { at: first_extra, ..problem });
        binding
    }
}

/// A `through [ … ]` stage's arguments, bound to the plugin's parameters by name.
#[derive(Debug, Clone, PartialEq)]
pub struct StageArgBinding {
    pub args: Vec<NamedArg>,
    pub misfits: Vec<PluginArgMisfit>,
    pub count: Option<PluginCountProblem>,
}

impl PluginSpec {
    /// `bindStageArgs`: a stage's positional arguments bound as a call's are,
    /// with the stage's positional parameters (never a fed one).
    pub fn bind_stage_args(&self, stage: &PluginCall) -> StageArgBinding {
        let args: Vec<CallArg> = stage.positional.iter().map(|slot| CallArg::Expr { name: None, expr: slot.clone() }).collect();
        let written: Vec<&str> = stage.args.iter().map(|arg| arg.name.as_str()).collect();
        let bound = self.bind(PluginCallSite::Stage, &args, &written);
        let named = bound.args.into_iter().filter_map(|arg| match arg {
            CallArg::Expr { name: Some(name), expr } => Some(NamedArg { name, value: expr, is_type: None }),
            // Binding names an expression and makes nothing else.
            _ => None,
        });
        StageArgBinding { args: stage.args.iter().cloned().chain(named).collect(), misfits: bound.misfits, count: bound.count }
    }
}

/// A record literal argument: its slot and its parse.
struct RecordLiteral<'a> {
    slot: &'a ExprSlot,
    tree: MExpr,
}

fn record_literal(arg: &CallArg) -> Option<RecordLiteral<'_>> {
    let CallArg::Expr { expr, .. } = arg else { return None };
    let tree = crate::expr::parse_expression_raw(&expr.raw).ok()?;
    matches!(tree, MExpr::Map { .. }).then_some(RecordLiteral { slot: expr, tree })
}

fn bind_settings(record: &RecordLiteral<'_>, params: &[&str], binding: &mut PluginArgBinding) {
    let src = Utf16::new(&record.slot.raw);
    let span_of = |start: usize, end: usize| Span {
        start: crate::surface::loc_in(&src, record.slot.span.start, start),
        end: crate::surface::loc_in(&src, record.slot.span.start, end),
    };
    let MExpr::Map { entries, .. } = &record.tree else { return };
    for member in entries {
        match member {
            MapMember::Entry { key: MapKey::Name(key), value } => {
                let at = value.at();
                let span = span_of(at.start, at.end);
                if params.contains(&key.text.as_str()) {
                    binding.misfits.push(PluginArgMisfit::SettingIsPositional { name: key.text.clone(), span: span_of(key.at.start, key.at.end) });
                    continue;
                }
                binding.args.push(CallArg::Expr { name: Some(key.text.clone()), expr: ExprSlot::plain(src.text(at.start, at.end), span) });
            }
            MapMember::Entry { key: MapKey::String(key), .. } => binding.misfits.push(PluginArgMisfit::SettingNotNamed { span: span_of(key.at.start, key.at.end) }),
            MapMember::Spread(spread) => binding.misfits.push(PluginArgMisfit::SettingNotNamed { span: span_of(spread.at.start, spread.at.end) }),
        }
    }
}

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
