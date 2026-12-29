//! Calls of the movements a program declares: run.ts's `executeCall` →
//! `runCall`, for `persist(n: node { … })`, `x = summarise(d)` and the
//! construction spelling `x = persist(n: d)` of the same; a closure bound
//! to a name is called the same way (`executeClosureCall`), its body run in
//! the scope it captured.
//!
//! A call is one of its statement's steps (`… .c k`, address.ts): what runs
//! inside the k-th call a statement makes is addressed under that step. The
//! callee runs in a scope of its own whose parent is the file's (lexical
//! scoping: the caller's locals are invisible), its parameters bound in
//! declaration order from arguments evaluated in the caller's source order —
//! a value parameter takes what its argument evaluates to, a position
//! parameter the record its argument is bound to (the event, a write's
//! handle, a node, a walked or extracted record). Its statements are the
//! run's own: the cancel gate, the trace handed over a statement at a time,
//! the writes on the one firing record. Its value is what it returned.
//!
//! Recursion is bounded by the call depth (`call_depth.ts`), the limit the
//! shim reads from the deployment. Admission refuses a park or a suspension
//! inside a callee (`call_park`, `cost_cap_inside_call`), so a call never
//! has to be resumed into: no call frame is ever written.

use std::rc::Rc;

use movement_parser::ast::{CallArg, CallStatement, MovementDeclaration, MovementParam, ParamTypeRef, Statement};

use crate::bindings::{Binding, MovementRef, Scope};
use crate::flow::Boundary;
use crate::prepared::PreparedFunction;
use crate::program;
use crate::js::Js;
use crate::run::{Address, Failure, Flow, Run, Stop};
use crate::trace::TraceEntry;

type Called<'s> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<Binding>, Stop>> + 's>>;

/// The k-th call of the statement running now, as `beginCall` opened it
/// (`CallEvent`).
pub(crate) struct CallEvent {
    pub site: Option<Rc<crate::flow::Site>>,
    pub index: usize,
    /// Set when the call had already finished before a park: what it
    /// handed back.
    pub replayed: Option<crate::flow::CallRecord>,
}
type Bound<'s> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Binding, Stop>> + 's>>;

/// An argument's AST path, `{call}/args/{position}`: written out only
/// where something reads it, which a value argument never does.
struct ArgPath<'p> {
    call: &'p str,
    position: usize,
}

impl std::fmt::Display for ArgPath<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/args/{}", self.call, self.position)
    }
}

impl Run<'_> {
    /// Whether `written` names a plugin (`runCall`'s `callee.kind ===
    /// 'plugin'`).
    pub(crate) fn calls_plugin(&self, written: &str, scope: &Scope) -> bool {
        matches!(scope.resolve(written), Some(Binding::Plugin(_)))
    }

    /// Whether `written` names a function this run calls: a movement or a
    /// closure bound to a name.
    pub(crate) fn calls_function(&self, written: &str, scope: &Scope) -> bool {
        matches!(scope.resolve(written), Some(Binding::Movement(_) | Binding::Closure(_)))
    }

    /// `executeCall`: the statement's next call opened, then the callee run.
    /// `path` is the call's AST path (its arguments' stamps are under it).
    pub(crate) fn call<'s>(&'s self, call: &'s CallStatement, scope: &'s Rc<Scope>, at: &'s Address, path: &'s str) -> crate::deep::Deep<'s, Result<Option<Binding>, Stop>> {
        crate::deep::deep(async move {
            let event = self.begin_call_event().await?;
            if let Some(replayed) = &event.replayed {
                return Ok(replayed.value.clone());
            }
            let value = self.run_call(call, scope, at, path, &event).await?;
            self.finish_call(&event, value.as_ref());
            Ok(value)
        })
    }

    /// `runCall`: the callee's arguments evaluated in the caller's source
    /// order, its body run inside the call's boundary.
    fn run_call<'s>(&'s self, call: &'s CallStatement, scope: &'s Rc<Scope>, at: &'s Address, path: &'s str, event: &'s CallEvent) -> Called<'s> {
        Box::pin(async move {
            let name: &str = &call.callee;
            let declared_file;
            let callee = scope.resolve(name);
            let declaration = match callee {
                Some(Binding::Movement(declared)) => {
                    declared_file = declared.file.clone();
                    self.declared_function(&declared)?
                }
                // A closure bound to a name is a function too.
                Some(Binding::Closure(closure)) => return self.closure_call(call, &closure, scope, at, path, event).await,
                // One function sort: a plugin's call, its value what the
                // plugin declared it hands back (`executePluginCall`). Its
                // work is boxed: inline, a function's every call would hold it.
                Some(Binding::Plugin(_)) => return Ok(Some(Box::pin(self.invoke_plugin(&call.callee, &call.args, scope, at, path)).await?)),
                Some(Binding::Opaque { .. }) => {
                    return Err(Stop::Thrown(Failure::unsupported(
                        &format!("calling the import '{}'", call.callee),
                        "this run has no file resolver — its catalog snapshot carries no files (or declare the movement in this file)",
                    )));
                }
                other => {
                    let what = other.as_ref().map_or_else(|| "not in scope".to_string(), crate::write::describe_binding);
                    return Err(Stop::Thrown(Failure::engine(
                        "MOVENG_RUNTIME",
                        format!("'{}' is {what}, not a callable movement — the checker should have caught this", call.callee),
                    )));
                }
            };
            let (declaration, function) = declaration;
            let body_path: &str = &function.body_path;
            self.enter_call(&declaration.name)?;
            if !arity_fits(&declaration.params, call.args.len()) {
                return Err(Stop::Thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    format!(
                        "'{}' takes {} argument(s), got {} — the checker should have caught this",
                        declaration.name,
                        takes(&declaration.params),
                        call.args.len()
                    ),
                )));
            }
            let entries = self.function_parameter_entries(&function, declaration.params.len()).await?;
            let file = self.scope_of_file(&declared_file).ok_or_else(|| Stop::Thrown(Failure::engine("MOVENG_RUNTIME", "no file scope for a movement call".into())))?;
            let callee = file.child();
            let evaluated = self.argument_bindings(call, declaration, &declared_file, scope, at, path).await?;
            for ((name, binding), param) in in_declared_order(declaration, &evaluated)?.into_iter().zip(&declaration.params) {
                callee.declare_at(name, binding, Some(crate::bindings::Declared::at(callee.written_in(), param.span.start)));
            }
            self.enter_parameters(entries, &declaration.params, &callee).await?;
            self.call_stack.borrow_mut().push(Rc::clone(&function.name));
            let address = self.call_address(event, at);
            let ran = self.within_call(event, name, &evaluated, self.body(&declaration.body, &callee, &address, body_path, 0)).await;
            self.call_stack.borrow_mut().pop();
            let returned = match ran {
                Ok(Flow::Returned) => callee.resolve_own(crate::run::RETURN_SLOT),
                Ok(Flow::FellThrough) => fell_through(&declaration.body),
                // Find-on-missing inside a callee ends the callee's scope;
                // the caller goes on after the call.
                Err(Stop::EndedQuietly) => None,
                Err(other) => return Err(other),
            };
            self.trace_return(name, &address, returned.as_ref());
            Ok(returned)
        })
    }

    /// `argumentBindings`: a named argument the parameter it names, a
    /// positional one the parameter declared at its index; evaluated in the
    /// caller's source order, a later one for the same parameter replacing
    /// an earlier. `path` is the call's AST path.
    /// The parameters' names are the declaration's own, not copies.
    pub(crate) async fn argument_bindings<'d>(
        &self,
        call: &CallStatement,
        declaration: &'d MovementDeclaration,
        declared_file: &program::DeclaringFile,
        scope: &Rc<Scope>,
        at: &Address,
        path: &str,
    ) -> Result<Vec<(&'d str, Binding)>, Stop> {
        let mut evaluated: Vec<(&'d str, Binding)> = Vec::new();
        for (position, arg) in call.args.iter().enumerate() {
            let param = arg.name().or_else(|| declaration.params.get(position).map(|p| p.name.as_str()));
            let Some(declared) = param.and_then(|p| declaration.params.iter().find(|d| d.name == p)) else {
                let which = arg.name().map_or_else(|| "for this argument".to_string(), |n| format!("'{n}'"));
                return Err(Stop::Thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    format!("'{}' has no parameter {which} — the checker should have caught this", declaration.name),
                )));
            };
            // A parameter typed by a refinement names one the callee's file declares.
            let takes_value = self.takes_value(declared, declared_file);
            let bound = self.argument(arg, scope, at, &ArgPath { call: path, position }, takes_value).await?;
            match evaluated.iter_mut().find(|(p, _)| *p == declared.name) {
                Some(slot) => slot.1 = bound,
                None => evaluated.push((&declared.name, bound)),
            }
        }
        Ok(evaluated)
    }

    /// `executeClosureCall`: `f(3)` where `f` names a closure — called as a
    /// movement is (arguments bound by name or by order, evaluated in the
    /// caller's source order), its body run in the closure's captured scope
    /// under this call's step, its value what it returned.
    fn closure_call<'s>(
        &'s self,
        call: &'s CallStatement,
        closure: &'s Rc<crate::bindings::Closure>,
        scope: &'s Rc<Scope>,
        at: &'s Address,
        path: &'s str,
        event: &'s CallEvent,
    ) -> Called<'s> {
        Box::pin(async move {
            let params = &closure.code.ast.params;
            // A closure stands where a closure type is
            // expected when it takes FEWER parameters than the type supplies
            // (TypeScript's rule), so a call through the type may hand it
            // more arguments than it declares: they are evaluated, in order,
            // and dropped, as JavaScript drops them.
            let positional = call.args.first().is_some_and(|arg| arg.name().is_none());
            let kept = if positional && call.args.len() > params.len() { params.len() } else { call.args.len() };
            let (args, extra) = call.args.split_at(kept);
            if !arity_fits(params, args.len()) {
                return Err(Stop::Thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    format!("'{}' takes {} argument(s), got {} — the checker should have caught this", call.callee, takes(params), call.args.len()),
                )));
            }
            let entries = self.parameter_entries(&closure.code.path, params.len()).await?;
            let mut bound: Vec<(String, Binding)> = Vec::new();
            for (position, arg) in args.iter().enumerate() {
                let param = arg.name().map(String::from).or_else(|| params.get(position).map(|p| p.name.clone()));
                let Some(declared) = param.as_deref().and_then(|p| params.iter().find(|d| d.name == p)) else {
                    let which = arg.name().map_or_else(|| "for this argument".to_string(), |n| format!("'{n}'"));
                    return Err(Stop::Thrown(Failure::engine(
                        "MOVENG_RUNTIME",
                        format!("'{}' has no parameter {which} — the checker should have caught this", call.callee),
                    )));
                };
                // A parameter with no written type is
                // typed by where the closure is handed — a closure type's
                // parameter — and takes whatever the argument evaluates to,
                // a record included.
                let untyped = declared.type_.is_none();
                let takes_value = untyped || self.takes_value(declared, &scope.file_env());
                let binding = self.argument(arg, scope, at, &ArgPath { call: path, position }, takes_value).await?;
                match bound.iter_mut().find(|(p, _)| *p == declared.name) {
                    Some(slot) => slot.1 = binding,
                    None => bound.push((declared.name.clone(), binding)),
                }
            }
            for (position, arg) in extra.iter().enumerate() {
                self.argument(arg, scope, at, &ArgPath { call: path, position: kept + position }, true).await?;
            }
            let name: &str = &call.callee;
            let address = self.call_address(event, at);
            let args = bound.clone();
            let ran = self.within_call(event, name, &args, self.within_named_call(Some(name),self.invoke_closure_bound(closure, bound, entries, &address))).await;
            let returned = match ran {
                Ok((Flow::Returned, child)) => child.resolve_own(crate::run::RETURN_SLOT),
                Ok((Flow::FellThrough, _)) => fell_through(&closure.code.ast.body),
                // Find-on-missing inside the closure ends the closure's
                // scope, as it ends a called movement's.
                Err(Stop::EndedQuietly) => None,
                Err(other) => return Err(other),
            };
            self.trace_return(name, &address, returned.as_ref());
            Ok(returned)
        })
    }

    /// `readCall` in an argument: a callee the program does not bind is a built-in, read as the expression the call is.
    pub(crate) fn builtin_reading<'c>(&self, call: &'c CallStatement, scope: &Scope) -> Option<&'c movement_parser::ast::ExprSlot> {
        let name = call.callee.clone();
        scope.resolve(&name).is_none().then_some(call.expression.as_ref()).flatten()
    }

    /// `callAddress`: what runs inside a call is under its statement's
    /// `call k` step.
    pub(crate) fn call_address(&self, event: &CallEvent, at: &Address) -> Address {
        event.site.as_ref().map_or(at, |site| &site.address).call(event.index)
    }

    /// `requireCallValue`: a call whose value is bound or passed on.
    pub(crate) fn call_value(&self, callee: &str, value: Option<Binding>) -> Result<Binding, Stop> {
        value.ok_or_else(|| {
            Stop::Thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!("'{callee}' returned nothing, so there is no value to bind — the checker should have caught this"),
            ))
        })
    }

    /// `beginCall`: the running statement's next call — on a re-run, what it
    /// had already handed back before a park, which it hands back instead of
    /// running; a `suspendAt` before it suspends the flow there.
    pub(crate) async fn begin_call_event(&self) -> Result<CallEvent, Stop> {
        let site = self.call_sites.borrow().last().cloned();
        let Some(site) = site else { return Ok(CallEvent { site: None, index: 0, replayed: None }) };
        let index = site.calls.borrow().next;
        let replayed = site.calls.borrow().replay.iter().find(|(i, r)| *i == index && r.key.is_none()).map(|(_, r)| r.clone());
        if let Some(replayed) = replayed {
            let mut calls = site.calls.borrow_mut();
            calls.next = replayed.next;
            calls.complete(index, replayed.clone());
            drop(calls);
            return Ok(CallEvent { site: Some(site), index, replayed: Some(replayed) });
        }
        self.open_call_event(site, index).await
    }

    /// The running statement's next call, which an earlier run's answer is
    /// handed back to only by its key (`take_keyed`), once its arguments
    /// are known.
    async fn begin_keyed_call_event(&self) -> Result<CallEvent, Stop> {
        let site = self.call_sites.borrow().last().cloned();
        let Some(site) = site else { return Ok(CallEvent { site: None, index: 0, replayed: None }) };
        let index = site.calls.borrow().next;
        self.open_call_event(site, index).await
    }

    async fn open_call_event(&self, site: Rc<crate::flow::Site>, index: usize) -> Result<CallEvent, Stop> {
        self.suspend_before_call(&site.address.call(index), &site).await?;
        site.calls.borrow_mut().next += 1;
        Ok(CallEvent { site: Some(site), index, replayed: None })
    }

    /// `finishCall`: what a call handed back, kept on its statement.
    pub(crate) fn finish_call(&self, event: &CallEvent, value: Option<&Binding>) {
        self.finish_call_keyed(event, value, None);
    }

    fn finish_call_keyed(&self, event: &CallEvent, value: Option<&Binding>, key: Option<String>) {
        if let Some(site) = &event.site {
            let mut calls = site.calls.borrow_mut();
            let next = calls.next;
            calls.complete(event.index, crate::flow::CallRecord { value: value.cloned(), next, key });
        }
    }

    /// The key a call a walk's WHERE or ORDER BY makes is kept under: its
    /// callee and what each argument names (a stored record by its
    /// address, a value or a record the run built by its content), counted
    /// among the statement's calls of that key. None for an argument it
    /// cannot name: such a call is made again on a re-run.
    pub(crate) fn call_key<'a>(&self, event: &CallEvent, written: &str, args: impl Iterator<Item = &'a Binding>) -> Option<String> {
        use serde_json::Value as Json;
        let site = event.site.as_ref()?;
        let mut named = vec![Json::String(written.to_string())];
        for arg in args {
            named.push(match arg {
                Binding::Value(value) => crate::env::json_of_js(&value.value),
                record => match crate::record::address(record) {
                    Some(address) => Json::String(address),
                    None => crate::env::json_of_js(&crate::record::data_object(record)?),
                },
            });
        }
        Some(site.calls.borrow_mut().key(Json::Array(named).to_string()))
    }

    /// What an earlier run of the statement's call under `key` handed back.
    fn replayed_by_key(&self, event: &CallEvent, key: Option<&str>) -> Option<crate::flow::CallRecord> {
        let (site, key) = (event.site.as_ref()?, key?);
        let replayed = site.calls.borrow_mut().take_keyed(key)?;
        let mut calls = site.calls.borrow_mut();
        let next = calls.next;
        calls.complete(event.index, crate::flow::CallRecord { next, ..replayed.clone() });
        Some(replayed)
    }

    /// `enterCallee`: `future` run inside the call's body boundary, so a park
    /// below it records how to get back, the call's entry on the trace
    /// before it. A call made outside any statement has no statement to be
    /// re-run by, and runs as it always did.
    pub(crate) async fn within_call<T, N: AsRef<str>>(&self, event: &CallEvent, callee: &str, args: &[(N, Binding)], future: impl std::future::Future<Output = T>) -> T {
        let Some(site) = &event.site else { return future.await };
        self.record_with(|recorder| TraceEntry::Call {
            callee: callee.to_string(),
            frame: site.address.call(event.index).encode(),
            args: recorder.args(args),
        });
        let next = site.calls.borrow().next;
        self.within_boundary(Boundary::Call { site: site.clone(), index: event.index, next, callee: callee.to_string() }, future).await
    }

    /// A call's return to its caller on the trace: the body under `frame`
    /// handed back `value`.
    pub(crate) fn trace_return(&self, callee: &str, frame: &Address, value: Option<&Binding>) {
        self.record_with(|recorder| TraceEntry::Return { callee: callee.to_string(), frame: frame.encode(), value: recorder.admitted(value.and_then(|value| recorder.value(value))) });
    }

    /// `withinBoundary`: `future` run one body boundary deeper.
    pub(crate) async fn within_boundary<T>(&self, boundary: Boundary, future: impl std::future::Future<Output = T>) -> T {
        self.boundaries.borrow_mut().push(boundary);
        let outcome = future.await;
        self.boundaries.borrow_mut().pop();
        outcome
    }

    /// The depth is bounded (`assertCallDepth`: the run's own movement is
    /// not a call).
    fn enter_call(&self, callee: &str) -> Result<(), Stop> {
        self.room_on_the_stack()?;
        let stack = self.call_stack.borrow();
        let chain = || stack.iter().map(|name| name.to_string()).chain(std::iter::once(callee.to_string())).collect::<Vec<_>>();
        let limit = self.input.max_call_depth;
        if stack.len().saturating_sub(1) < limit {
            return Ok(());
        }
        Err(Stop::Thrown(Failure::CallDepth { limit, chain: chain() }))
    }

    /// The declaration a movement binding names, and its body's AST path.
    /// The run's own program holds the one copy every call reads: a call
    /// keeps what it changes (its scope, its address, its journal) on
    /// itself, never on the declaration, so calls that overlap (a function
    /// calling itself, two arms calling it at once, a call parked half way)
    /// can share it.
    pub(crate) fn declaration(&self, movement: &MovementRef) -> Result<(&MovementDeclaration, String), Stop> {
        self.declared_function(movement).map(|(declaration, function)| (declaration, function.body_path.to_string()))
    }

    /// `declaration`, with what its place fixes (its body's path, its
    /// parameters' stamps) found once per run.
    pub(crate) fn declared_function(&self, movement: &MovementRef) -> Result<(&MovementDeclaration, Rc<PreparedFunction>), Stop> {
        let statements = self.checked.file(&movement.file).map(|file| &file.program.statements);
        let declared = |index: usize| match statements.and_then(|statements| statements.get(index)) {
            Some(Statement::Movement(m)) if m.name == movement.name => Some(m),
            _ => None,
        };
        self.prepared
            .function(&movement.file, &movement.name, || statements?.iter().position(|s| matches!(s, Statement::Movement(m) if m.name == movement.name)))
            .and_then(|function| Some((declared(function.index)?, function)))
            // A parked state can name a movement a later edit removed.
            .ok_or_else(|| Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("'{}' is not a movement this program declares", movement.name))))
    }

    /// `isValueParam`: a parameter the check typed as a value takes what its
    /// argument evaluates to. A check that hands no type for it (a host's
    /// own check of an earlier release) leaves the written type to say: a
    /// value (`<number[]>`), a field type (`<text>`) or a `type` the file
    /// declares takes a value; any other takes a position.
    fn takes_value(&self, param: &MovementParam, file: &program::DeclaringFile) -> bool {
        if self.checked.resolved_type(file, param.span).is_some() {
            return true;
        }
        match param.type_.as_ref() {
            None => false,
            Some(ParamTypeRef::Value(_)) => true,
            Some(ParamTypeRef::Union(_)) => false,
            Some(ParamTypeRef::Name(type_)) if type_.hops_raw.is_some() => false,
            Some(ParamTypeRef::Name(type_)) => {
                movement_parser::catalog::helpers::parse_field_type_name(Some(&type_.graph)).is_some()
                    || self.checked.declarations.of_file(file).is_some_and(|d| d.types.contains_key(&type_.graph))
            }
        }
    }

    /// A plugin's call or node argument (`pluginArgValue`): bound as a
    /// value parameter's argument is.
    pub(crate) async fn plugin_bound_arg(&self, arg: &CallArg, scope: &Rc<Scope>, at: &Address, path: &str) -> Result<Binding, Stop> {
        self.call_arg(arg, scope, at, &path, true).await
    }

    /// `evaluateCallArg` of a function's argument at `path`: a value
    /// argument is evaluated in this call's own future, without the box a
    /// call, a write or a node in an argument needs.
    async fn argument(&self, arg: &CallArg, scope: &Rc<Scope>, at: &Address, path: &ArgPath<'_>, takes_value: bool) -> Result<Binding, Stop> {
        match arg {
            CallArg::Expr { expr, .. } if takes_value => self.value_argument(expr, scope).await,
            _ => self.call_arg(arg, scope, at, path, takes_value).await,
        }
    }

    /// `bindValue`: a record a value parameter is handed binds as the
    /// record it is.
    async fn value_argument(&self, expr: &movement_parser::ast::ExprSlot, scope: &Rc<Scope>) -> Result<Binding, Stop> {
        let evaluated = self.evaluate_slot(expr, scope).await?;
        let trail = self.trail_or_none(&evaluated.prov, scope);
        Ok(crate::record::bind_value(evaluated.value, Some(trail), false))
    }

    /// `evaluateCallArg`.
    fn call_arg<'s>(&'s self, arg: &'s CallArg, scope: &'s Rc<Scope>, at: &'s Address, path: &'s dyn std::fmt::Display, takes_value: bool) -> Bound<'s> {
        Box::pin(async move {
            match arg {
                CallArg::Expr { expr, .. } if takes_value => self.value_argument(expr, scope).await,
                CallArg::Write { write, .. } => self.write(write, None, scope, &format!("{path}/write")).await,
                CallArg::Node { node, .. } => Ok(Binding::Node(self.synthesise_node(node, scope, &format!("{path}/node")).await?)),
                // A built-in called here is the value it computes; any other
                // call runs, and its value is what this argument passes on.
                CallArg::Call { call, name } => match self.builtin_reading(call, scope) {
                    Some(expr) => {
                        let as_value = CallArg::Expr { name: name.clone(), expr: expr.clone() };
                        self.call_arg(&as_value, scope, at, path, takes_value).await
                    }
                    None => {
                        let value = self.call(call, scope, at, &format!("{path}/call")).await?;
                        self.call_value(&call.callee, value)
                    }
                },
                // A closure is a value: written in
                // place as an argument it is (AST, scope), holding the scope
                // it is written in by reference, as a closure bound to a
                // name does.
                CallArg::Closure { closure, .. } if takes_value => Ok(Binding::Closure(Rc::new(crate::bindings::Closure {
                    code: crate::flow::Code { ast: Rc::new(closure.clone()), path: format!("{path}/closure") },
                    captured: scope.clone(),
                    self_name: None,
                    file_name: None,
                    by_reference: true,
                }))),
                CallArg::Closure { .. } => Err(Stop::Thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    "a function handed to a function's parameter — the checker should have caught this".into(),
                ))),
                CallArg::Type { .. } => Err(Stop::Thrown(Failure::engine(
                    "MOVENG_RUNTIME",
                    "a type handed to a function's parameter — the checker should have caught this".into(),
                ))),
                // A position parameter takes the record its argument is bound to.
                CallArg::Expr { expr, .. } => match self.bind_slot_binding(expr, scope).await? {
                    binding @ (Binding::Event
                    | Binding::Handle(_)
                    | Binding::Landed(_)
                    | Binding::Node(_)
                    | Binding::Extracted { .. }
                    | Binding::ShapePosition(_)
                    | Binding::Resource(_)) => Ok(binding),
                    other => Err(Stop::Thrown(Failure::unsupported(
                        &format!("passing {} ('{}') as a movement argument", crate::write::describe_binding(&other), crate::js::trim(&expr.raw)),
                        "arguments are positions — pass the event, a write handle, or adapt with an inline shape-write",
                    ))),
                },
            }
        })
    }
}

/// What the evaluation that calls a function inside a walk's WHERE or
/// ORDER BY is scoped at: the record the hop landed on, and where its
/// literals are written.
pub(crate) struct Scoping<'s> {
    pub subject: Option<&'s crate::run::Scoped>,
    pub span: Option<&'s Js>,
}

impl Run<'_> {
    /// A function the program declares, called in a walk's WHERE or ORDER
    /// BY: the k-th call of the walk's statement, its body run once for
    /// this record as any call's is (its parameters bound, its statements
    /// traced, counted against the step and call depth limits and the
    /// cancel gate), its answer the value the walk reads.
    ///
    /// Nothing parks inside it: the check takes there no function that
    /// waits, a cost cap met inside it is carried out to the walk's
    /// statement, which suspends and runs again, and a cancel ends the run
    /// as it would at the statement.
    pub(crate) async fn function_in_expression(&self, written: &str, args: &[movement_parser::lowering::expression::Expression], scope: &Rc<Scope>, at: Scoping<'_>) -> Result<Js, Failure> {
        let entered = InExpressionCall::enter(self);
        let answered = self.run_function_in_expression(written, args, scope, &at).await;
        drop(entered);
        in_expression_answer(answered)
    }

    /// A plugin a walk's WHERE or ORDER BY calls, called as a function the
    /// program declares is there: one record at a time, its answer kept on
    /// the walk's statement under its key, so a comeback after the cost cap
    /// hands a finished call's answer back instead of paying for it again.
    pub(crate) async fn plugin_in_expression(&self, written: &str, args: Vec<Js>, scope: &Rc<Scope>) -> Result<Js, Failure> {
        let entered = InExpressionCall::enter(self);
        let answered = self.run_plugin_in_expression(written, args, scope).await;
        drop(entered);
        in_expression_answer(answered)
    }

    async fn run_plugin_in_expression(&self, written: &str, args: Vec<Js>, scope: &Rc<Scope>) -> Result<Js, Stop> {
        let event = self.begin_keyed_call_event().await?;
        let bound: Vec<Binding> = args.iter().map(|arg| crate::record::bind_value(arg.clone(), None, false)).collect();
        let key = self.call_key(&event, written, bound.iter());
        if let Some(replayed) = self.replayed_by_key(&event, key.as_deref()) {
            return self.answer_of(written, replayed.value);
        }
        let value = self.expression_call(written, args, scope).await.map_err(Stop::Thrown)?;
        if key.is_some() {
            self.finish_call_keyed(&event, Some(&crate::record::bind_value(value.clone(), None, false)), key);
        }
        Ok(value)
    }

    async fn run_function_in_expression(&self, written: &str, args: &[movement_parser::lowering::expression::Expression], scope: &Rc<Scope>, at: &Scoping<'_>) -> Result<Js, Stop> {
        let Some(Binding::Movement(declared)) = scope.resolve(written) else {
            return Err(Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("'{written}' is not a function this program declares — the checker should have caught this"))));
        };
        let event = self.begin_keyed_call_event().await?;
        let (declaration, function) = self.declared_function(&declared)?;
        let body_path: &str = &function.body_path;
        if !arity_fits(&declaration.params, args.len()) {
            return Err(Stop::Thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!("'{}' takes {} argument(s), got {} — the checker should have caught this", declaration.name, takes(&declaration.params), args.len()),
            )));
        }
        let entries = self.function_parameter_entries(&function, declaration.params.len()).await?;
        let file = self.scope_of_file(&declared.file).ok_or_else(|| Stop::Thrown(Failure::engine("MOVENG_RUNTIME", "no file scope for a movement call".into())))?;
        let callee = file.child();
        let mut evaluated: Vec<(&str, Binding)> = Vec::new();
        for (arg, param) in args.iter().zip(&declaration.params) {
            let bound = self.expression_argument(arg, param, &declared.file, scope, at).await?;
            evaluated.push((&param.name, bound));
        }
        let key = self.call_key(&event, written, evaluated.iter().map(|(_, bound)| bound));
        if let Some(replayed) = self.replayed_by_key(&event, key.as_deref()) {
            return self.answer_of(written, replayed.value);
        }
        self.enter_call(&declaration.name)?;
        for ((name, binding), param) in evaluated.iter().cloned().zip(&declaration.params) {
            callee.declare_at(name, binding, Some(crate::bindings::Declared::at(callee.written_in(), param.span.start)));
        }
        declare_left_out(&declaration.params, args.len(), &callee);
        self.enter_parameters(entries, &declaration.params, &callee).await?;
        self.call_stack.borrow_mut().push(Rc::clone(&function.name));
        let address = self.call_address(&event, &Address::default());
        let ran = self.within_call(&event, written, &evaluated, self.body(&declaration.body, &callee, &address, body_path, 0)).await;
        self.call_stack.borrow_mut().pop();
        let returned = match ran {
            Ok(Flow::Returned) => callee.resolve_own(crate::run::RETURN_SLOT),
            Ok(Flow::FellThrough) => fell_through(&declaration.body),
            Err(Stop::EndedQuietly) => None,
            Err(other) => return Err(other),
        };
        self.trace_return(written, &address, returned.as_ref());
        // A call with no key is kept for no re-run: by its index alone it
        // could be handed to another record.
        if key.is_some() {
            self.finish_call_keyed(&event, returned.as_ref(), key);
        }
        self.answer_of(written, returned)
    }

    /// One argument of a function a walk's WHERE or ORDER BY calls: a value
    /// parameter takes what it evaluates to, scoped at the hop's record; a
    /// record parameter the record its argument names (the hop's alias, or
    /// any record in scope).
    async fn expression_argument(
        &self,
        arg: &movement_parser::lowering::expression::Expression,
        param: &MovementParam,
        file: &program::DeclaringFile,
        scope: &Rc<Scope>,
        at: &Scoping<'_>,
    ) -> Result<Binding, Stop> {
        use movement_parser::lowering::expression::Expression;
        if !self.takes_value(param, file)
            && let Expression::AliasRef { name } | Expression::Property { property_type_id: name, field_only: false } | Expression::EdgeProperty { property_type_id: name, field_only: false } = arg
            && let Some(binding) = scope.resolve(name)
            && crate::record::is_position(&binding)
        {
            return Ok(binding);
        }
        let evaluated = self.evaluate_scoped(arg, scope, at.span.cloned(), at.subject.cloned()).await?;
        if !self.takes_value(param, file) {
            return crate::record::binding_of(&evaluated.value).ok_or_else(|| {
                Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("'{}' takes a record, and its argument holds none — the checker should have caught this", param.name)))
            });
        }
        let trail = self.trail_or_none(&evaluated.prov, scope);
        Ok(crate::record::bind_value(evaluated.value, Some(trail), false))
    }

    /// What a function's call answers an expression: nothing is null.
    fn answer_of(&self, written: &str, returned: Option<Binding>) -> Result<Js, Stop> {
        match returned {
            None => Ok(Js::Null),
            Some(Binding::Value(value)) => Ok(value.value),
            Some(other) => self.bare(written, other, true).map(|read| read.value).map_err(Stop::Thrown),
        }
    }
}

/// What a call hands back when its function reached the end of its body:
/// absent where a `return` elsewhere in the body hands a value back, as the
/// checker types that end; nothing where none does (its call's value is
/// refused, `MOV_CALL_RETURNS_NOTHING`), or where the one `return` is a
/// concise body's call that returned nothing.
fn fell_through(body: &[Statement]) -> Option<Binding> {
    movement_checker::families::closures::ends_past_a_return(body).then(|| crate::record::bind_value(Js::Null, None, false))
}

/// What a call a walk's WHERE or ORDER BY made hands the walk.
fn in_expression_answer(answered: Result<Js, Stop>) -> Result<Js, Failure> {
    match answered {
        Ok(value) => Ok(value),
        Err(Stop::Thrown(failure) | Stop::Failed(failure, _)) => Err(failure),
        // The statement the walk is in reads the cancel the gate found
        // and ends the run as cancelled (run.rs `body_from`).
        Err(Stop::Cancelled) => Err(Failure::engine("MOVENG_RUNTIME", "the run was cancelled inside a function a walk's WHERE or ORDER BY calls".into())),
        Err(Stop::Parked(address)) => Err(Failure::engine("MOVENG_RUNTIME", format!("the run parked at '{address}' inside a function a walk's WHERE or ORDER BY calls, where no statement holds the place to come back to"))),
        Err(Stop::Declined(reason)) => Err(Failure::engine("MOVENG_RUNTIME", reason)),
        Err(Stop::EndedQuietly) => Ok(Js::Null),
    }
}

/// While a function a walk's WHERE or ORDER BY calls runs.
struct InExpressionCall<'r, 'h>(&'r Run<'h>);

impl<'r, 'h> InExpressionCall<'r, 'h> {
    fn enter(run: &'r Run<'h>) -> Self {
        run.in_expression_call.set(run.in_expression_call.get() + 1);
        InExpressionCall(run)
    }
}

impl Drop for InExpressionCall<'_, '_> {
    fn drop(&mut self) {
        self.0.in_expression_call.set(self.0.in_expression_call.get() - 1);
    }
}

/// Whether evaluating `expr` in `scope` calls a function the program
/// declares or a plugin, which a walk's head calls alike: one record at a
/// time, in the walk's order, each call kept on the walk's statement.
pub(crate) fn calls_a_function_in(expr: &movement_parser::lowering::expression::Expression, scope: &Scope) -> bool {
    calls_a_function(expr, &|id| matches!(called(scope, id), Some(Binding::Movement(_) | Binding::Plugin(_))))
}

/// What a call written inside an expression names in `scope`: a flat
/// built-in names only a binding of its own name; any other name is found
/// as it folds (`Scope::call_name`).
pub(crate) fn called(scope: &Scope, id: &str) -> Option<Binding> {
    if crate::stdlib::FLAT.contains(&id) {
        return scope.resolve(id);
    }
    scope.resolve_call(id)
}

/// The name in `scope` a call written inside an expression as `id` runs by.
pub(crate) fn called_name(scope: &Scope, id: &str) -> String {
    match crate::stdlib::FLAT.contains(&id) {
        true => id.to_string(),
        false => scope.call_name(id).unwrap_or_else(|| id.to_string()),
    }
}

/// Whether evaluating `expr` may run a function `declares` says the
/// program declares: such reads are made one record at a time, in the
/// walk's order, as each body runs on the run's one call stack.
pub(crate) fn calls_a_function(expr: &movement_parser::lowering::expression::Expression, declares: &dyn Fn(&str) -> bool) -> bool {
    use movement_parser::lowering::expression::{Expression, ListElement, ObjectMember, TraversalStep};
    let any = |items: &[Expression]| items.iter().any(|e| calls_a_function(e, declares));
    let steps = |steps: &[TraversalStep]| {
        steps.iter().any(|step| match step {
            TraversalStep::Edge(edge) => {
                edge.expression_filter.as_deref().is_some_and(|e| calls_a_function(e, declares))
                    || edge.cardinality.as_ref().and_then(|c| c.order_by.as_deref()).is_some_and(|e| calls_a_function(e, declares))
            }
            _ => false,
        })
    };
    match expr {
        Expression::Function { fn_, args } => declares(fn_) || any(args),
        Expression::Llm { prompt_expression, .. } => prompt_expression.as_deref().is_some_and(|e| calls_a_function(e, declares)),
        Expression::List { elements } => elements.iter().any(|e| match e {
            ListElement::Expression(e) => calls_a_function(e, declares),
            ListElement::Spread(spread) => calls_a_function(&spread.expression, declares),
        }),
        Expression::Object { entries } => entries.iter().any(|e| match e {
            ObjectMember::Entry { value, .. } => calls_a_function(value, declares),
            ObjectMember::Spread(spread) => calls_a_function(&spread.expression, declares),
        }),
        Expression::Traverse { steps: hops, expression, .. } => steps(hops) || calls_a_function(expression, declares),
        Expression::ResourceTraverse { expression_filter, expression, .. } => {
            expression_filter.as_deref().is_some_and(|e| calls_a_function(e, declares)) || calls_a_function(expression, declares)
        }
        Expression::Exists { steps: hops, where_ } => steps(hops) || where_.as_deref().is_some_and(|e| calls_a_function(e, declares)),
        Expression::Arithmetic { left, right, .. } | Expression::Compare { left, right, .. } => calls_a_function(left, declares) || calls_a_function(right, declares),
        Expression::Logical { operands, .. } => any(operands),
        Expression::Concat { parts } => any(parts),
        Expression::Not { expression } | Expression::Negate { expression } | Expression::Field { expression, .. } => calls_a_function(expression, declares),
        Expression::Conditional { condition, then, else_ } => [condition, then, else_].iter().any(|e| calls_a_function(e, declares)),
        Expression::At { expression, index } => calls_a_function(expression, declares) || calls_a_function(index, declares),
        Expression::Aggregate { expression, order_by, .. } => calls_a_function(expression, declares) || order_by.as_deref().is_some_and(|e| calls_a_function(e, declares)),
        Expression::KgExists { params, .. } | Expression::KgValue { params, .. } => any(params),
        Expression::Property { .. }
        | Expression::EdgeProperty { .. }
        | Expression::Static { .. }
        | Expression::Meta { .. }
        | Expression::ParentResult { .. }
        | Expression::ActionResult { .. }
        | Expression::Resource { .. }
        | Expression::LinkedObject { .. }
        | Expression::ExtractValue { .. }
        | Expression::AliasRef { .. } => false,
    }
}

/// A parameter written `name?` and left out is absent, as a null the
/// program reads with `== null` or `??`.
pub(crate) fn absent_binding() -> Binding {
    crate::record::bind_value(Js::Null, Some(crate::env::Trail::default()), false)
}

/// The optional last parameter a start handed `given` values left out,
/// declared in `scope` absent.
pub(crate) fn declare_left_out(params: &[MovementParam], given: usize, scope: &Rc<Scope>) {
    if let Some(left_out) = params.get(given) {
        let declared = crate::bindings::Declared::at(scope.written_in(), left_out.span.start);
        scope.declare_at(left_out.name.clone(), absent_binding(), Some(declared));
    }
}

/// How many arguments a call must give: all the parameters, but an optional
/// last one.
pub(crate) fn required_count(params: &[MovementParam]) -> usize {
    params.len() - usize::from(params.last().is_some_and(|last| last.optional))
}

/// Whether `given` arguments fill the parameters: every required one, no
/// more than are declared.
pub(crate) fn arity_fits(params: &[MovementParam], given: usize) -> bool {
    (required_count(params)..=params.len()).contains(&given)
}

/// The count a call is told it needs, as "2" or "1 to 2".
pub(crate) fn takes(params: &[MovementParam]) -> String {
    match required_count(params) {
        required if required == params.len() => required.to_string(),
        required => format!("{required} to {}", params.len()),
    }
}

/// What `argument_bindings` evaluated, one per parameter in the order the
/// function declares them; an optional last parameter nothing was given
/// for is bound absent. Every caller that binds a function's parameters
/// from the arguments it was given reads them through this.
pub(crate) fn in_declared_order<'d>(declaration: &'d MovementDeclaration, evaluated: &[(&str, Binding)]) -> Result<Vec<(&'d str, Binding)>, Stop> {
    declaration
        .params
        .iter()
        .map(|param| match evaluated.iter().find(|(p, _)| *p == param.name) {
            Some((_, binding)) => Ok((param.name.as_str(), binding.clone())),
            None if param.optional => Ok((param.name.as_str(), absent_binding())),
            None => Err(Stop::Thrown(Failure::engine(
                "MOVENG_RUNTIME",
                format!("'{}' call supplies no argument '{}' — the checker should have caught this", declaration.name, param.name),
            ))),
        })
        .collect()
}
