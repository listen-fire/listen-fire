//! A plugin called plainly (run.ts `executePluginCall`): `page =
//! fetch_url(url: c.website)`, `x = p()`, or `p(…)` as a statement. Its named
//! arguments are evaluated in the order written and handed to the plugin as
//! its config; the invocation is timed (`clock.now` either side), refused
//! before the host is asked when the plugin is priced and the cap is spent,
//! and traced; what comes back is bound as the plugin's DECLARED output
//! (`PluginSpec.output`): a `value` output its value, in the type it
//! declares (a text spelling a declared number or boolean read as one; any
//! other misfit bound as before and noted on the run), a
//! `record` output a node of the fields it attached (its text under `text`),
//! a `records` output one such node per record it found.

use std::cell::RefCell;
use std::rc::Rc;

use movement_parser::catalog::plugin_signature::{EXTRACTED_RECORD_PARAM, SignatureOptions};
use movement_parser::catalog::types::{Composite, FieldType, JsMap, PluginOutput, PluginSpec, Scalar, SchemaFieldType};

use crate::bindings::{Binding, Node, Scope, WrittenType};
use crate::env::{Trail, ValueBinding};
use crate::js::{Js, JsObject};
use movement_parser::ast::{CallArg, CallStatement, ClosureExpression, ExprSlot, MovementParam, RValue, ReturnStatement, Span, Statement};
use serde_json::Value as Json;

use crate::host;
use crate::run::{Address, Failure, Run, Stop};
use crate::trace::{Members, TraceEntry};

/// The field a `record` output hands its fetched text back under.
const FETCHED_TEXT_FIELD: &str = "text";

/// `pluginSpecNamed`: a plugin by either spelling — a program writes
/// `vc_url_retrieval` for a plugin registered as `vc-url-retrieval`, and the
/// snapshot keys the underscore one.
pub fn spec_named<'p>(plugins: &'p JsMap<PluginSpec>, plugin: &str) -> Option<&'p PluginSpec> {
    use movement_parser::catalog::packages::{FoundPlugin, find_plugin};
    // A package member's key is matched as written (a package tag may carry dashes).
    match find_plugin(plugins, plugin) {
        FoundPlugin::One { spec, .. } => Some(spec),
        FoundPlugin::Ambiguous(_) => None,
        FoundPlugin::None => match find_plugin(plugins, &plugin.replace('-', "_")) {
            FoundPlugin::One { spec, .. } => Some(spec),
            _ => None,
        },
    }
}

impl Run<'_> {
    /// `executeCall` for a plugin: the statement's next call opened (so it is
    /// numbered, a `suspendAt` before it suspends, and a statement re-run
    /// hands back what it bound rather than invoking it again), then
    /// `executePluginCall`.
    pub(crate) async fn plugin_call(&self, written: &str, args: &[CallArg], scope: &Rc<Scope>, at: &Address, path: &str) -> Result<Binding, Stop> {
        let event = self.begin_call_event().await?;
        if let Some(replayed) = &event.replayed {
            return Ok(replayed.value.clone().unwrap_or_else(|| Binding::Value(ValueBinding { value: Js::Undefined, trail: None, many: false })));
        }
        let bound = self.invoke_plugin(written, args, scope, at, path).await?;
        self.finish_call(&event, Some(&bound));
        Ok(bound)
    }

    /// `executePluginCall`: evaluates the call's arguments in the order
    /// written, then invokes through the one path every plugin call takes.
    pub(crate) async fn invoke_plugin(&self, written: &str, args: &[CallArg], scope: &Rc<Scope>, at: &Address, path: &str) -> Result<Binding, Stop> {
        let registered = self.registered_plugin(written, scope);
        let mut values: Vec<(Option<String>, Binding)> = Vec::with_capacity(args.len());
        for (position, arg) in args.iter().enumerate() {
            let binding = match arg {
                // A plugin's parameters are values: a write is an effect, and
                // a function or a type is no value yet.
                CallArg::Write { .. } | CallArg::Closure { .. } | CallArg::Type { .. } => {
                    let kind = match arg {
                        CallArg::Write { .. } => "write",
                        CallArg::Closure { .. } => "closure",
                        _ => "type",
                    };
                    return Err(Stop::Thrown(Failure::unsupported(
                        &format!("a {kind} argument to the plugin '{written}'"),
                        "a plugin takes values — pass a field or an expression",
                    )));
                }
                CallArg::Expr { expr, .. } => {
                    let evaluated = self.evaluate_slot(expr, scope).await?;
                    let trail = self.trail_of(&evaluated.prov, scope).unwrap_or_default();
                    Binding::Value(ValueBinding { value: evaluated.value, trail: Some(trail), many: false })
                }
                // `pluginArgValue` over `evaluateCallArg`: a value with its
                // trail; a record as the binding it is.
                CallArg::Call { .. } | CallArg::Node { .. } => self.plugin_bound_arg(arg, scope, at, &format!("{path}/args/{position}")).await?,
            };
            values.push((arg.name().map(str::to_string), binding));
        }
        // A call written by name (a construction's spelling) names its own
        // inputs; every other call hands them by position.
        match values.iter().all(|(name, _)| name.is_some()) && !values.is_empty() {
            true => {
                let mut named = Vec::with_capacity(values.len());
                for (name, binding) in values {
                    let Some(name) = name else { continue };
                    named.push((name, wire_value(&binding).map_err(Stop::Thrown)?));
                }
                self.invoke_plugin_named(&registered, written, named).await
            }
            false if values.iter().any(|(name, _)| name.is_some()) => Err(Stop::Thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!("'{written}' is called with some arguments by position and some by name — the checker should have caught this"),
            ))),
            false => self.invoke_plugin_with(&registered, written, values.into_iter().map(|(_, binding)| binding).collect()).await,
        }
    }

    /// A plugin handed where a function runs (a list operation's member, a
    /// combinator's arm) is the function a program would write for it,
    /// `(p0, p1?) => words.upto(p0, p1)`: the callee as the program wrote it,
    /// and the parameters of its signature, its options record the optional
    /// last one, named by the engine. The operation binds them as it binds any
    /// function's: a value for each it hands, the optional one absent where it
    /// hands none. A module's argument names stay data: a name such as `end`
    /// or `user-id` would not read back as a name. So it runs, parks and
    /// resumes as a function written in place does: a member stopped inside
    /// it parks at its one call, and its operation keeps its source and the
    /// members already answered.
    pub(crate) fn plugin_as_closure(&self, written: &str, registered: &str, span: Span) -> PluginFunction {
        // No text declares these parameters, so the check types none of
        // them. Each holds what the check found fits the plugin's input it is
        // handed on to, so a park saves it as that input's declared type, and
        // a resume's check reads it as it reads a written parameter's. A
        // plugin the catalog does not describe has no parameters: its call
        // fails, naming it.
        let signature = self.plugin_spec(registered).map(PluginSpec::signature);
        let mut declared: Vec<(Json, bool)> = Vec::new();
        if let Some(signature) = &signature {
            declared.extend(signature.params.iter().map(|param| (serde_json::json!({ "field": param.type_ }), false)));
            if let Some(options) = &signature.options {
                declared.push((serde_json::json!({ "field": options_type(options) }), true));
            }
        }
        let names = parameter_names(written, declared.len());
        let call = CallStatement {
            callee: written.to_string(),
            args: names.iter().map(|name| CallArg::Expr { name: None, expr: ExprSlot::plain(name.clone(), span) }).collect(),
            expression: None,
            span,
        };
        let held = declared.iter().map(|(type_, _)| WrittenType::Saved(Some(type_.clone()))).collect();
        let closure = ClosureExpression {
            params: names.into_iter().zip(&declared).map(|(name, (_, optional))| MovementParam { name, type_: None, optional: *optional, span }).collect(),
            return_type: None,
            body: vec![Statement::Return(ReturnStatement { value: RValue::Call { call }, span, concise: false })],
            span,
        };
        PluginFunction { closure, held }
    }

    /// A plugin called with `values` by position (options last): named by its
    /// declaration read as a function's signature, then invoked. The one path
    /// a statement call, an expression call and a value call share.
    pub(crate) async fn invoke_plugin_with(&self, registered: &str, written: &str, mut values: Vec<Binding>) -> Result<Binding, Stop> {
        let Some(spec) = self.plugin_spec(registered) else {
            return self.invoke_plugin_named(registered, written, Vec::new()).await;
        };
        let signature = spec.signature();
        // A function stands where a function of more parameters is expected
        // (TypeScript's rule, as `reduce` hands two values to a function of
        // one): the values past its parameters are dropped, as a closure drops them.
        values.truncate(signature.params.len() + usize::from(signature.options.is_some()));
        let mut wired = Vec::with_capacity(values.len());
        for binding in &values {
            let (value, trail) = wire_value(binding).map_err(Stop::Thrown)?;
            wired.push((Ok(value), trail));
        }
        let inputs = signature.named(wired, options_members).map_err(|misfit| {
            Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("'{written}' takes {} — the checker should have caught this", takes_text(&misfit))))
        })?;
        let mut named = Vec::with_capacity(inputs.named.len() + 1);
        for (name, (value, trail)) in inputs.named {
            named.push((name, (value.map_err(Stop::Thrown)?, trail)));
        }
        if let Some((value, trail)) = inputs.extracted_record {
            named.push((EXTRACTED_RECORD_PARAM.to_string(), (value.map_err(Stop::Thrown)?, trail)));
        }
        self.invoke_plugin_named(registered, written, named).await
    }

    /// The invocation itself: `named` are the plugin's inputs by name, in the
    /// order they are sent, each as it crosses to the module.
    async fn invoke_plugin_named(&self, registered: &str, written: &str, named: Vec<(String, (Js, Trail))>) -> Result<Binding, Stop> {
        let registered = registered.to_string();
        let declared = self.plugin_spec(&registered).and_then(|spec| spec.output.clone());
        // A plugin that declares no output runs as a statement,
        // for its effects, and binds nothing; the checker refuses its value.
        let for_effects = declared.is_none() && self.plugin_spec(&registered).is_some();
        if declared.is_none() && !for_effects {
            return Err(Stop::Thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!("'{written}' declares no output, so there is nothing a call to it can hand back — the checker should have caught this"),
            )));
        }
        let mut config = JsObject::new();
        // A plugin fed only by an extraction runs on a record's fields, which a
        // stage handed it as the extracted context; a call hands it the record as its argument, on the same wire.
        let fed_record = self.plugin_spec(&registered).is_some_and(|spec| spec.fed_by_extraction == Some(true));
        let mut extracted_context = JsObject::new();
        let mut origins: Vec<u32> = Vec::new();
        for (name, (value, trail)) in named {
            if fed_record && name == EXTRACTED_RECORD_PARAM {
                if let Js::Object(record) = &value {
                    extracted_context = JsObject::clone_of(record);
                }
            } else {
                config.set(name, value);
            }
            for origin in trail.origins {
                if !origins.contains(&origin) {
                    origins.push(origin);
                }
            }
        }
        // What the plugin brought back is no longer justified by the quote
        // that pointed at it: the origins survive, the direct citation not.
        let trail = Trail { origins, direct: None };
        let started = self.clock_now().await.map_err(Stop::Thrown)?;
        let result = self.invoke(&registered, &config, &extracted_context).await.map_err(Stop::Thrown)?;
        let duration = self.clock_now().await.map_err(Stop::Thrown)? - started;
        let mut misfit_note: Option<String> = None;
        let (binding, handed_back) = match declared {
            None => (Binding::Value(ValueBinding { value: Js::Undefined, trail: None, many: false }), false),
            Some(PluginOutput::Value { type_ }) => {
                let answered = declared_value(&result, &type_);
                let value = if matches!(answered, Js::Null) || fits(&answered, &type_) {
                    answered
                } else if let Some(converted) = text_as(&answered, &type_) {
                    converted
                } else {
                    // The 0.12 releases bound a misfit as they always had (a
                    // file's `data.value`, else the text), so a saved movement
                    // runs as written; the run notes it. Failing the call is
                    // a tightened rule, for the next compatibility key.
                    misfit_note = Some(misfit(written, &type_, &answered));
                    if matches!(type_, FieldType::Scalar(Scalar::File)) { answered } else { result.text().map_or(Js::Null, Js::str) }
                };
                let handed_back = !matches!(value, Js::Null);
                (Binding::Value(ValueBinding { value, trail: Some(trail), many: false }), handed_back)
            }
            // A record that may be none, and none was answered: absent, as
            // the checker typed it.
            Some(PluginOutput::Record { fields, maybe_absent: true }) => match maybe_absent_record(&result, &fields, &registered).map_err(Stop::Thrown)? {
                None => (Binding::Value(ValueBinding { value: Js::Null, trail: Some(trail), many: false }), false),
                Some(fields) => {
                    let handed_back = !fields.entries().is_empty();
                    (Binding::Node(Rc::new(RefCell::new(record_node(fields, &trail)))), handed_back)
                }
            },
            Some(PluginOutput::Record { .. }) => {
                let fields = record_fields(&result);
                let handed_back = !fields.entries().is_empty();
                (Binding::Node(Rc::new(RefCell::new(record_node(fields, &trail)))), handed_back)
            }
            // One record per thing the plugin found, in its order: the
            // landings a hop would give, so FIRST, MAP and a field read work
            // across them (`pluginCallBinding`). None found is the empty list.
            Some(PluginOutput::Records { .. }) => {
                let mut landings: Vec<Binding> = Vec::new();
                for record in &result.records {
                    // `{ ...record }`: every record is an object (`PluginResult::of`).
                    let Js::Object(object) = record else { unreachable!("PluginResult::of holds records to objects") };
                    let fields = JsObject::clone_of(object);
                    let field_order: Vec<String> = fields.entries().iter().map(|(k, _)| k.clone()).collect();
                    let field_provenance = field_order.iter().map(|name| (name.clone(), trail.clone())).collect();
                    landings.push(Binding::Node(Rc::new(RefCell::new(Node { fields, field_order, field_provenance, landed_on: None, edges: Vec::new(), resources: Vec::new() }))));
                }
                let handed_back = !landings.is_empty();
                (Binding::Positions(landings), handed_back)
            }
        };
        let mut entry = Members::default();
        entry.set("plugin", Js::str(registered.clone()));
        if let Some(Js::String(url)) = config.get("url") {
            entry.set("url", Js::str(crate::extract::emission::cut(url.as_str(), crate::extract::run::TRACE_URL_CHARS)));
        }
        entry.set("durationMs", Js::Number(duration));
        result.trace_into(&mut entry);
        entry.set("returned", Js::str(if handed_back { "value" } else { "absent" }));
        if let Some(recorder) = self.values_here() {
            record_values(recorder, &mut entry, recorded_args(recorder, config.entries()), recorder.value(&binding));
        }
        self.trace(TraceEntry::Plugin(entry));
        if let Some(message) = misfit_note {
            self.trace(TraceEntry::Warning { code: "MOVENG_PLUGIN_WARNING".into(), message: Some(message) });
        }
        for message in &result.warnings {
            self.trace(TraceEntry::Warning { code: "MOVENG_PLUGIN_WARNING".into(), message: Some(message.clone()) });
        }
        Ok(binding)
    }
}

/// The function the engine writes for a plugin handed where a function runs,
/// with what a park saves as each of its parameters' types, in order.
pub(crate) struct PluginFunction {
    pub(crate) closure: ClosureExpression,
    pub(crate) held: Vec<WrittenType>,
}

/// The type of a plugin's options record as a parameter holds it: absent,
/// or a record each of whose keys may be absent (a key with no declared type
/// is not judged).
fn options_type(options: &SignatureOptions) -> FieldType {
    let maybe_absent = |of: FieldType| FieldType::Composite(Composite::MaybeAbsent { of: Box::new(of) });
    let shape = options.members.iter().map(|(key, type_)| (key.clone(), type_.clone().map(maybe_absent))).collect();
    maybe_absent(FieldType::Composite(Composite::Dict { of: Box::new(FieldType::Scalar(Scalar::Json)), shape: Some(shape) }))
}

/// `count` parameter names by position, `p0`, `p1`, …: ordinary names, so
/// the function reads back as written. The stem grows until no name is the
/// head of the name the call is made by (`p0 = words.upto; map(xs, p0)`),
/// which a parameter would hide.
fn parameter_names(written: &str, count: usize) -> Vec<String> {
    let head = written.split('.').next().unwrap_or(written);
    let mut stem = "p".to_string();
    loop {
        let names: Vec<String> = (0..count).map(|position| format!("{stem}{position}")).collect();
        if !names.iter().any(|name| name == head) {
            return names;
        }
        stem.push('p');
    }
}

/// A value as it crosses to a module, the one conversion every value sent
/// takes (an argument by position, and each member of the options value): a
/// record reaches only an input that takes structured data, and what that
/// takes is the record's fields (`recordFields`). A record whose fields
/// cannot be read fails the call.
fn crossed(value: Js) -> Result<Js, Failure> {
    match crate::record::binding_of(&value) {
        Some(record) => Ok(Js::object(crate::record::fields_of(&record).map_err(|e| Failure::of_eval(e, ""))?)),
        None => Ok(value),
    }
}

/// A bound value with its trail, crossed.
fn wire_value(binding: &Binding) -> Result<(Js, Trail), Failure> {
    let (value, trail) = match binding {
        Binding::Value(value) => (value.value.clone(), value.trail.clone().unwrap_or_default()),
        record => (Js::Record(Rc::new(record.clone())), Trail::default()),
    };
    Ok((crossed(value)?, trail))
}

/// A value the signature names, crossed or failing to: an options member's
/// failure waits until the signature has kept the member (it may be a key
/// the plugin does not declare, which is not sent).
type Crossing = (Result<Js, Failure>, Trail);

/// The members of an options value that the signature may declare: an object
/// is read key by key, each member crossing as a value does; anything else
/// holds none.
fn options_members((value, trail): &Crossing) -> Option<Vec<(String, Crossing)>> {
    let Ok(Js::Object(object)) = value else { return None };
    Some(object.entries().iter().map(|(key, member)| (key.clone(), (crossed(member.clone()), trail.clone()))).collect())
}

/// The values an expression call hands, record fields for a record, and
/// the inputs the signature names them (the record an extraction feeds is an
/// ordinary input here, first).
fn expression_inputs(spec: &PluginSpec, written: &str, args: Vec<Js>) -> Result<(Vec<Js>, Vec<(String, Js)>), Failure> {
    let mut values = Vec::with_capacity(args.len());
    for value in args {
        values.push(crossed(value)?);
    }
    let inputs = spec
        .signature()
        .named(values.iter().cloned().map(|value| (Ok(value), Trail::default())).collect(), options_members)
        .map_err(|misfit| Failure::engine("MOVENG_RUNTIME", format!("'{written}' takes {} — the checker should have caught this", takes_text(&misfit))))?;
    let mut named = Vec::with_capacity(inputs.named.len() + 1);
    if let Some((value, _)) = inputs.extracted_record {
        named.push((EXTRACTED_RECORD_PARAM.to_string(), value?));
    }
    for (name, (value, _)) in inputs.named {
        named.push((name, value?));
    }
    Ok((values, named))
}

fn takes_text(misfit: &movement_parser::catalog::plugin_signature::ArityMisfit) -> String {
    let counts = match misfit.required == misfit.total {
        true => misfit.total.to_string(),
        false => format!("{} to {}", misfit.required, misfit.total),
    };
    format!("{counts} argument(s), got {}", misfit.got)
}

impl Run<'_> {
    /// A plugin called inside an expression (a pure one, in a wait's WHERE,
    /// judged once per arrival): `args` by position, options last, named by
    /// the plugin's signature, and its value as it declares it. Timed
    /// and traced as a plain call is. A plugin whose output is a value or one
    /// record is called so; a list of records is read only off a bound name.
    ///
    /// A pure plugin on a host that keeps answers (`llm.transforms.answer`)
    /// is asked through it instead, as a listen's filter is: a host that
    /// could not ask it fails the evaluation `MOVENG_HOST_UNREACHABLE`,
    /// which a wait reads as an arrival it cannot judge yet.
    pub(crate) async fn expression_call(&self, written: &str, args: Vec<Js>, scope: &Scope) -> Result<Js, Failure> {
        let registered = self.registered_plugin(written, scope);
        let Some(spec) = self.plugin_spec(&registered) else {
            return Err(Failure::engine("MOVENG_RUNTIME", format!("'{written}' is no plugin the catalog holds — the checker should have caught this")));
        };
        let output = match spec.output.clone() {
            Some(output @ (PluginOutput::Value { .. } | PluginOutput::Record { .. })) => output,
            Some(PluginOutput::Records { .. }) | None => {
                return Err(Failure::unsupported(&format!("'{written}' inside an expression"), "a plugin called inside an expression hands back a value or one record; bind the records it answers first"));
            }
        };
        let (values, named) = expression_inputs(spec, written, args)?;
        let started = self.clock_now().await?;
        let (answered, result) = match spec.pure() && self.serves(KEPT_ANSWERS) {
            true => (self.kept_answer(&registered, &values).await?, None),
            false => {
                let mut config = JsObject::new();
                for (name, value) in &named {
                    config.set(name.clone(), value.clone());
                }
                let result = self.invoke(&registered, &config, &JsObject::new()).await?;
                (expression_value(&result, &output, &registered)?, Some(result))
            }
        };
        let duration = self.clock_now().await? - started;
        let value = match &output {
            PluginOutput::Value { type_ } if !matches!(answered, Js::Null) && !fits(&answered, type_) => text_as(&answered, type_).unwrap_or(Js::Null),
            _ => answered,
        };
        let mut entry = Members::default();
        entry.set("plugin", Js::str(registered.clone()));
        entry.set("durationMs", Js::Number(duration));
        if let Some(result) = &result {
            result.trace_into(&mut entry);
        }
        entry.set("returned", Js::str(if matches!(value, Js::Null) { "absent" } else { "value" }));
        if let Some(recorder) = self.values_here() {
            record_values(recorder, &mut entry, recorded_args(recorder, &named), recorder.plain(&value));
        }
        self.trace(TraceEntry::Plugin(entry));
        Ok(value)
    }

    /// A pure plugin's value for `args`, as its host keeps it.
    async fn kept_answer(&self, registered: &str, args: &[Js]) -> Result<Js, Failure> {
        let args = Json::Array(args.iter().map(crate::env::json_of_js).collect());
        let answer = self.ask(host::llm::transforms_answer(self.segment(), registered, args)).await?;
        match answer.as_ref().and_then(Json::as_object) {
            Some(answered) if answered.contains_key("value") => Ok(crate::env::js_of_json(&answered["value"])),
            Some(answered) if answered.get("unreachable").is_some_and(Json::is_string) => Err(Failure::engine(
                HOST_UNREACHABLE,
                format!("the host could not answer {registered} ({})", answered["unreachable"].as_str().unwrap_or_default()),
            )),
            _ => Err(Failure::host_answer("llm.transforms.answer", "{ value } or { unreachable }", &answer.as_ref().map_or(Js::Undefined, crate::env::js_of_json))),
        }
    }
}

/// The host method that keeps pure plugins' answers.
const KEPT_ANSWERS: &str = "llm.transforms.answer";

/// The code a plugin's answer the host could not get fails an evaluation
/// with: a wait leaves the arrival it was judging for later.
pub(crate) const HOST_UNREACHABLE: &str = "MOVENG_HOST_UNREACHABLE";

impl Run<'_> {
    /// Whether `failure` is a pure plugin's answer its host could not get.
    pub(crate) fn host_unreachable(failure: &Failure) -> bool {
        matches!(failure, Failure::Engine { class: crate::eval::ErrorClass::Engine(code), .. } if *code == HOST_UNREACHABLE)
    }
}

/// A `value` output's value: a plugin answers it as `data.value`, in its own
/// type; a text output may answer it as the text it fetched instead.
fn declared_value(result: &crate::extract::run::PluginResult, declared: &FieldType) -> Js {
    let data_value = match &result.data {
        Some(Js::Object(data)) => data.get("value").cloned().filter(|value| !value.is_nullish()),
        _ => None,
    };
    let text = result.text().map(Js::str);
    let first = if matches!(declared, FieldType::Scalar(Scalar::Text)) { text.or(data_value) } else { data_value.or(text) };
    first.unwrap_or(Js::Null)
}

/// A record a plugin answered: its text (under `text`), then `data`'s
/// entries. None answered is no field at all.
fn record_fields(result: &crate::extract::run::PluginResult) -> JsObject {
    let mut fields = JsObject::new();
    if let Some(text) = result.text() {
        fields.set(FETCHED_TEXT_FIELD.into(), Js::str(text));
    }
    if let Some(Js::Object(data)) = &result.data {
        for (key, value) in data.entries() {
            fields.set(key.clone(), value.clone());
        }
    }
    fields
}

fn record_node(fields: JsObject, trail: &Trail) -> Node {
    let field_order: Vec<String> = fields.entries().iter().map(|(k, _)| k.clone()).collect();
    let field_provenance = field_order.iter().map(|name| (name.clone(), trail.clone())).collect();
    Node { fields, field_order, field_provenance, landed_on: None, edges: Vec::new(), resources: Vec::new() }
}

/// A record that may be none, as the plugin answered it: none is an answer
/// with no `data` and no text (text alone is malformed); `data: {}` is a record whose fields are each absent,
/// which only a record whose fields may all be absent can be (otherwise the
/// answer is malformed, never silently none).
fn maybe_absent_record(result: &crate::extract::run::PluginResult, declared: &JsMap<SchemaFieldType>, plugin: &str) -> Result<Option<JsObject>, Failure> {
    let Some(Js::Object(data)) = &result.data else {
        if result.text().is_some() {
            return Err(Failure::engine(
                "MOVENG_RUNTIME",
                format!("{plugin} answered text without `data` for a record that may be none: the host answered something malformed (a record is its `data` object; none is an answer with neither `data` nor text)"),
            ));
        }
        return Ok(None);
    };
    if data.entries().is_empty() {
        if let Some((name, _)) = declared.iter().find(|(_, type_)| !type_.admits_absent()) {
            return Err(Failure::engine(
                "MOVENG_RUNTIME",
                format!("{plugin} answered an empty `data` for a record whose field {name} is required: the host answered something malformed (none is an answer with no `data`)"),
            ));
        }
    }
    Ok(Some(record_fields(result)))
}

/// What a plugin called inside an expression answers, as its output declares
/// it: a value, or a record's fields as a map (`null` where none was
/// answered), which a field read reads on.
fn expression_value(result: &crate::extract::run::PluginResult, output: &PluginOutput, registered: &str) -> Result<Js, Failure> {
    match output {
        PluginOutput::Value { type_ } => {
            let answered = declared_value(result, type_);
            Ok(if matches!(answered, Js::Null) || fits(&answered, type_) { answered } else { text_as(&answered, type_).unwrap_or(Js::Null) })
        }
        PluginOutput::Record { fields, maybe_absent: true } => maybe_absent_record(result, fields, registered).map(|record| record.map_or(Js::Null, Js::object)),
        PluginOutput::Record { .. } => Ok(Js::object(record_fields(result))),
        PluginOutput::Records { .. } => unreachable!("expression_call refuses a records output before it invokes"),
    }
}

/// Whether a plugin's value is of the type it declares, as the checker
/// typed the call's value.
fn fits(value: &Js, declared: &FieldType) -> bool {
    match declared {
        FieldType::Scalar(scalar) => match scalar {
            Scalar::Text | Scalar::Date | Scalar::Datetime => matches!(value, Js::String(_)),
            Scalar::Number => matches!(value, Js::Number(_)),
            Scalar::Boolean => matches!(value, Js::Bool(_)),
            Scalar::File => matches!(value, Js::File(_)),
            Scalar::Json => !matches!(value, Js::Undefined),
            Scalar::Absent => value.is_nullish(),
            Scalar::Never => false,
        },
        FieldType::Composite(composite) => match composite {
            Composite::List { of, .. } => matches!(value, Js::Array(list) if list.items().iter().all(|member| fits(member, of))),
            Composite::Tuple { of, rest } => match value {
                Js::Array(list) => {
                    let items = list.items();
                    let fixed = items.len() == of.len() || rest.is_some();
                    fixed && items.iter().zip(of).all(|(member, slot)| slot.as_ref().is_none_or(|slot| fits(member, slot)))
                }
                _ => false,
            },
            Composite::Dict { of, shape } => match value {
                Js::Object(object) => match shape {
                    Some(shape) => shape.iter().all(|(key, slot)| match (object.get(key), slot) {
                        (Some(member), Some(slot)) => fits(member, slot),
                        (None, Some(slot)) => fits(&Js::Null, slot),
                        (_, None) => true,
                    }),
                    None => object.entries().iter().all(|(_, member)| fits(member, of)),
                },
                _ => false,
            },
            Composite::Enum { options, open } => matches!(value, Js::String(text) if open.is_some() || options.iter().any(|o| o.as_str() == text.as_str())),
            Composite::MaybeAbsent { of } => value.is_nullish() || fits(value, of),
            Composite::Branded { of, .. } => fits(value, of),
            Composite::Union { of } => of.iter().any(|arm| fits(value, arm)),
            Composite::Record { .. } => matches!(value, Js::Object(_) | Js::Record(_)),
            Composite::Owned { .. } => matches!(value, Js::String(_)),
        },
    }
}

/// A text answered for a number or a boolean, read as one where it spells
/// one (`"0.8"`, `"true"`): what a plugin answering only text could say.
fn text_as(value: &Js, declared: &FieldType) -> Option<Js> {
    let Js::String(text) = value else { return None };
    let text = text.as_str();
    let text = text.trim();
    match declared {
        FieldType::Scalar(Scalar::Number) => text.parse::<f64>().ok().filter(|n| n.is_finite()).map(Js::Number),
        FieldType::Scalar(Scalar::Boolean) => match text {
            "true" => Some(Js::Bool(true)),
            "false" => Some(Js::Bool(false)),
            _ => None,
        },
        _ => None,
    }
}

/// What the run notes of a plugin whose value is not of the type it
/// declares, naming the plugin.
fn misfit(written: &str, declared: &FieldType, value: &Js) -> String {
    let declared = movement_parser::catalog::written_type::spell_field_type(declared);
    let printed: String = crate::js::json_stringify(value, 0).chars().take(80).collect();
    format!("'{written}' declares it hands back {declared}, and it handed back {} ({printed}); the value is bound as the 0.12 releases bind it", value.type_of())
}

#[cfg(test)]
mod keyed_by_module {
    use super::*;
    use movement_parser::catalog::packages::plugin_key;

    fn plugins() -> JsMap<PluginSpec> {
        let spec = |package: &str, name: &str| -> PluginSpec {
            serde_json::from_str(&format!(r#"{{"args":["text"],"priced":false,"package":"{package}","name":"{name}"}}"#)).unwrap()
        };
        [
            (plugin_key("@lf/pdf", "render"), spec("@lf/pdf", "render")),
            (plugin_key("@lf/web", "render"), spec("@lf/web", "render")),
            (plugin_key("@lf/web", "fetch_url"), spec("@lf/web", "fetch_url")),
        ]
        .into_iter()
        .collect()
    }

    #[test]
    fn two_modules_may_each_serve_a_render() {
        let plugins = plugins();
        assert_eq!(spec_named(&plugins, "@lf/pdf/render").and_then(|s| s.package.as_deref()), Some("@lf/pdf"));
        assert_eq!(spec_named(&plugins, "@lf/web/render").and_then(|s| s.package.as_deref()), Some("@lf/web"));
    }

    #[test]
    fn a_bare_name_reaches_the_one_plugin_that_has_it_and_not_one_two_have() {
        let plugins = plugins();
        assert_eq!(spec_named(&plugins, "fetch-url").and_then(|s| s.package.as_deref()), Some("@lf/web"));
        assert!(spec_named(&plugins, "render").is_none());
    }
}

/// A plugin's arguments by parameter, recorded.
fn recorded_args(recorder: &crate::recording::Recorder, args: &[(String, Js)]) -> Vec<(String, crate::recording::RecordedValue)> {
    args.iter().filter_map(|(name, value)| Some((name.clone(), recorder.plain(value)?))).collect()
}

/// A plugin entry's `args` and `result`, where the run's value budget
/// admits them together.
fn record_values(recorder: &crate::recording::Recorder, entry: &mut Members, args: Vec<(String, crate::recording::RecordedValue)>, result: Option<crate::recording::RecordedValue>) {
    let values: Vec<&crate::recording::RecordedValue> = args.iter().map(|(_, value)| value).chain(result.iter()).collect();
    if !recorder.admit(&values) {
        return;
    }
    entry.set("args", crate::trace::recorded_by_name(&args));
    if let Some(result) = result {
        entry.set("result", result.to_js());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(json: &str) -> PluginSpec {
        serde_json::from_str(json).unwrap()
    }

    fn options(pairs: &[(&str, Js)]) -> Js {
        Js::object({
            let mut object = JsObject::new();
            for (key, value) in pairs {
                object.set(key.to_string(), value.clone());
            }
            object
        })
    }

    fn named(spec: &PluginSpec, args: Vec<Js>) -> Vec<(String, Js)> {
        expression_inputs(spec, "p", args).ok().unwrap().1
    }

    #[test]
    fn an_expression_call_names_its_values_by_the_signature_and_sends_only_declared_option_keys() {
        let pure = spec(r#"{ "args": ["q", "rank", "tag"], "requiredArgs": ["q"], "priced": false, "pure": true }"#);
        let got = named(&pure, vec![Js::str("Ada"), options(&[("rank", Js::str("master")), ("undeclared", Js::Number(1.0)), ("tag", Js::Null)])]);
        let keys: Vec<&str> = got.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(keys, ["q", "rank", "tag"]);
        assert!(matches!(got[2].1, Js::Null), "a key present with null is kept");
        assert_eq!(named(&pure, vec![Js::str("Ada")]).len(), 1);
        assert_eq!(named(&pure, vec![Js::str("Ada"), Js::Null]).len(), 1);
    }

    #[test]
    fn an_expression_call_with_the_wrong_number_of_values_is_refused() {
        let pure = spec(r#"{ "args": ["q", "rank"], "requiredArgs": ["q"], "priced": false, "pure": true }"#);
        let refused = expression_inputs(&pure, "p", vec![]).err().unwrap();
        assert!(format!("{refused:?}").contains("takes 1 to 2 argument(s), got 0"), "{refused:?}");
    }
}
