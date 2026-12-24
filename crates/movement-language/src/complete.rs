//! Completion: what the text just before the cursor is decides what is
//! offered (docs/contracts/language-service.md, "What a position answers").

use movement_checker::description::{Showing, describe_landing};
use movement_checker::scope::SymbolKind;
use movement_checker::types::Position;
use movement_parser::stmt::AWAIT_ARRIVALS_WORD;
use movement_parser::surface::table::plugin_name;
use movement_parser::version::RUN_HOST_UNITS;

use crate::recover::open_brackets_at;
use crate::text::{Pos, Range, Text, inside_backticks, loc_of, trailing_word, utf16_len, written_name};
use crate::{Service, builtins, walk};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Variable,
    Function,
    Field,
    Edge,
    Module,
    Keyword,
    Property,
    Credential,
    Type,
    Namespace,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub label: String,
    pub kind: ItemKind,
    pub detail: Option<String>,
    /// The text written, when it is not the label.
    pub insert: Option<String>,
    /// The text it replaces, when that is not the word before the cursor
    /// (a backticked name's partial text).
    pub replace: Option<Range>,
    /// Set on an entry that writes nothing: choosing it hands the action to
    /// the editor, which runs the adapter's connect flow.
    pub connect_action: Option<ConnectAction>,
}

/// One of the `connectActions` an adapter's catalog entry declares, on the
/// instance a completion was asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectAction {
    /// The editor's handler for it.
    pub kind: String,
    /// The adapter the instance constructs.
    pub adapter: String,
    /// The credential the construction names, when it names one.
    pub credential: Option<String>,
}

impl Item {
    fn new(label: impl Into<String>, kind: ItemKind, detail: Option<String>) -> Self {
        Item { label: label.into(), kind, detail, insert: None, replace: None, connect_action: None }
    }
}

/// What the cursor is in.
enum Context {
    /// `x.`, ``x.` ``: a field of the record `receiver` (the text before the dot) holds.
    Field { receiver: String, backtick: bool },
    /// `Text.`: a namespace's functions.
    Member { namespace: String },
    /// `-[`, `-[a:`: an edge off the record `receiver` holds; `listen` when
    /// the hop is a listen's.
    Edge { receiver: String, backtick: bool, listen: bool },
    /// `<x-[:`: a record type of instance `x`.
    TypeOf { instance: String },
    /// `connect `: an adapter, by its package name, else `#` and its key (no import needed).
    Adapter,
    /// `connect x using `: a credential for module `x`.
    Credential { module: String },
    /// `import { ` … `} from <source>`.
    ImportName { source: Option<String> },
    Name,
}

const KEYWORDS: &[&str] = &[
    "function", "listen", "to", "fire", "import", "from", "export", "connect", "using", "return", "if", "else", "await", "node", "type", "true", "false", "null",
];

fn context_of(text: &Text<'_>, pos: Pos) -> (Context, Option<Range>) {
    let line = text.line_before(pos);
    let above = text.before(Pos { line: pos.line, character: 0 });
    let everything_before = text.before(pos);
    if inside_backticks(line) {
        let open = line.rfind('`').unwrap_or(0);
        let start = Pos { line: pos.line, character: utf16_len(&line[..open + 1]) as u32 };
        let replace = Some(Range { start, end: pos });
        let pre = &line[..open];
        if let Some(receiver) = field_receiver(pre) {
            return (Context::Field { receiver: format!("{above}{receiver}"), backtick: true }, replace);
        }
        if let Some(receiver) = hop_receiver(pre) {
            return (Context::Edge { receiver: format!("{above}{receiver}"), backtick: true, listen: in_listen(line) }, replace);
        }
        return (brace_context(&everything_before, &text.after(pos)).unwrap_or(Context::Name), replace);
    }
    let partial = trailing_word(line);
    let pre = &line[..line.len() - partial.len()];
    // A namespace's member follows a plain dot: `?.` never precedes a call.
    if let Some(name) = pre.strip_suffix('.').and_then(walk::trailing_name)
        && builtins::namespaces().contains(&name.as_str())
    {
        return (Context::Member { namespace: name }, None);
    }
    if let Some(receiver) = field_receiver(pre) {
        return (Context::Field { receiver: format!("{above}{receiver}"), backtick: false }, None);
    }
    if let Some(receiver) = hop_receiver(pre) {
        if let Some(instance) = receiver.trim_end().strip_suffix(trailing_word(receiver.trim_end())).filter(|r| r.ends_with('<')).map(|_| trailing_word(receiver.trim_end()).to_string()) {
            return (Context::TypeOf { instance }, None);
        }
        return (Context::Edge { receiver: format!("{above}{receiver}"), backtick: false, listen: in_listen(line) }, None);
    }
    let words: Vec<&str> = pre.split_whitespace().collect();
    if words.last() == Some(&"connect") && pre.ends_with(char::is_whitespace) {
        return (Context::Adapter, None);
    }
    if let [.., connect, module, using] = words.as_slice()
        && *connect == "connect"
        && *using == "using"
    {
        return (Context::Credential { module: module.to_string() }, None);
    }
    (brace_context(&everything_before, &text.after(pos)).unwrap_or(Context::Name), None)
}

/// `pre` ends a field read's dot, `x.` or `x?.`: the receiver is the text
/// before it. `x?.F` reads the fields `x.F` does.
fn field_receiver(pre: &str) -> Option<&str> {
    let receiver = pre.strip_suffix('.')?;
    Some(receiver.strip_suffix('?').unwrap_or(receiver))
}

/// The line is a listen's: `listen to x-[…` or `listen as "…" to x-[…`.
fn in_listen(line: &str) -> bool {
    line.trim_start().strip_prefix("listen").is_some_and(|rest| rest.starts_with(char::is_whitespace) && rest.contains(" to "))
}

/// `pre` ends a hop's opening: `-[` or `-[a:` — the receiver is the text before it.
fn hop_receiver(pre: &str) -> Option<&str> {
    if let Some(receiver) = pre.strip_suffix("-[") {
        return Some(receiver);
    }
    let head = pre.strip_suffix(':')?;
    head.strip_suffix(trailing_word(head))?.strip_suffix("-[")
}

/// Inside an unclosed `{ … }`: an import's names.
fn brace_context(before: &str, after: &str) -> Option<Context> {
    let (brace, _) = open_brackets_at(before).into_iter().rev().find(|(_, c)| *c == '{')?;
    let head = &before[..brace];
    let statement = head.rsplit('\n').next().unwrap_or(head).trim();
    if statement == "import" || statement.ends_with(" import") {
        let rest = &after[after.find('}')? + 1..];
        let source = rest.trim_start().strip_prefix("from").map(|r| r.split_whitespace().next().unwrap_or("").trim_matches('"').to_string());
        return Some(Context::ImportName { source });
    }
    None
}

pub fn complete(service: &Service, source: &str, pos: Pos) -> Vec<Item> {
    let text = Text::new(source);
    let (context, replace) = context_of(&text, pos);
    let mut items = items_for(service, source, pos, context);
    if replace.is_some() {
        for item in &mut items {
            item.replace = replace;
        }
    }
    items
}

fn items_for(service: &Service, source: &str, pos: Pos, context: Context) -> Vec<Item> {
    let at = loc_of(pos);
    let catalog = &service.catalog;
    match context {
        Context::Member { namespace } => {
            let prefix = format!("{namespace}.");
            builtins::current_builtins()
                .into_iter()
                .filter_map(|b| b.name.strip_prefix(&prefix).map(|member| Item::new(member, ItemKind::Function, Some(b.signature()))))
                .collect()
        }
        Context::Field { receiver, backtick } => {
            let Some(analyzed) = service.analyze(source, Some(pos.line)) else { return Vec::new() };
            let analysis = &analyzed.analysis;
            let mut items: Vec<Item> = match walk::receiver(&analyzed, &receiver, at) {
                // A field only a write gives is not one a read can name.
                Some(position) => describe_landing(&position, Showing::default())
                    .fields
                    .shown
                    .into_iter()
                    .filter(|field| !field.write_only)
                    .map(|field| {
                        let insert = if backtick { None } else { Some(written_name(&field.name)).filter(|w| *w != field.name) };
                        Item { insert, ..Item::new(&field.name, ItemKind::Field, Some(field.written())) }
                    })
                    .collect(),
                None => {
                    // A package's members, bound as `web.fetchUrl`.
                    let prefix = format!("{}.", walk::trailing_name(receiver.trim_end()).unwrap_or_default());
                    analysis
                        .visible(at)
                        .into_iter()
                        .filter_map(|v| v.symbol.name.strip_prefix(&prefix).map(|member| Item::new(member, ItemKind::Function, Some(v.symbol.kind.describe().to_string()))))
                        .collect()
                }
            };
            items.extend(connect_items(service, analysis, &receiver, at));
            items
        }
        Context::Edge { receiver, backtick, listen } => {
            let Some(analyzed) = service.analyze(source, Some(pos.line)) else { return Vec::new() };
            let Some(position) = walk::receiver(&analyzed, &receiver, at) else { return Vec::new() };
            edge_items(&position, backtick, listen)
        }
        Context::TypeOf { instance } => {
            let Some(analyzed) = service.analyze(source, Some(pos.line)) else { return Vec::new() };
            let analysis = &analyzed.analysis;
            let Some(id) = analysis.resolve(at, &instance) else { return Vec::new() };
            let symbol = analysis.symbol(id);
            let schema = match (&symbol.types.pos, &symbol.instance) {
                (Some(movement_checker::types::Position::Meta { instance }), _) => Some((*instance.schema).clone()),
                (_, Some(built)) => built.schema.clone(),
                _ => None,
            };
            let Some(schema) = schema else { return Vec::new() };
            let mut items: Vec<Item> = schema
                .positions
                .iter()
                .filter(|(_, p)| p.named_by_programs())
                .map(|(name, p)| Item { insert: Some(written_name(name)).filter(|w| w != name), ..Item::new(name, ItemKind::Type, p.display_name.clone()) })
                .collect();
            if let Some(unions) = &schema.unions {
                items.extend(unions.iter().map(|(name, variants)| Item::new(name, ItemKind::Type, Some(format!("one of {}", variants.join(", "))))));
            }
            items
        }
        Context::Adapter => catalog
            .adapters
            .iter()
            .filter(|(key, _)| !RUN_HOST_UNITS.contains(&key.as_str()))
            .map(|(key, adapter)| {
                let spelled = match &adapter.spec.package {
                    Some(package) => package.clone(),
                    None => format!("#{}", written_name(key)),
                };
                let insert = if adapter.spec.package.is_some() { written_name(&spelled) } else { spelled.clone() };
                Item { insert: Some(insert).filter(|w| *w != spelled), ..Item::new(spelled, ItemKind::Module, adapter.spec.description.clone()) }
            })
            .collect(),
        Context::Credential { module } => {
            let key = service
                .analyze(source, Some(pos.line))
                .and_then(|a| {
                    let id = a.analysis.resolve(at, &module)?;
                    let symbol = a.analysis.symbol(id);
                    Some(symbol.imported_name.clone().or_else(|| symbol.adapter.clone()).unwrap_or_else(|| symbol.name.clone()))
                })
                .unwrap_or(module);
            // The editor reads the line's words, not a parse: `#` marks the project's own module.
            let own = key.starts_with('#');
            let written = key.trim_start_matches('#').trim_matches('`');
            let bare = catalog.adapter_connected(written, own).unwrap_or(written).to_string();
            let mut names: Vec<Item> = catalog
                .credential_names()
                .into_iter()
                .filter_map(|name| {
                    let spec = catalog.credential(name)?;
                    spec.adapters.iter().any(|a| a == &bare || a == &key).then(|| Item {
                        insert: Some(written_name(name)).filter(|w| w != name),
                        ..Item::new(name, ItemKind::Credential, Some(format!("a credential for {bare}")))
                    })
                })
                .collect();
            if names.is_empty() {
                names = catalog.credential_names().into_iter().map(|name| Item::new(name, ItemKind::Credential, None)).collect();
            }
            names
        }
        Context::ImportName { source: from } => import_items(service, from.as_deref()),
        Context::Name => {
            let mut items: Vec<Item> = Vec::new();
            if let Some(analyzed) = service.analyze(source, Some(pos.line)) {
                let analysis = &analyzed.analysis;
                for v in analysis.visible(at) {
                    // A listen's block is fired by its listen alone: nothing may call it.
                    // A call inside a bigger expression is bound to a name of
                    // the engine's, which no author wrote or can type.
                    if v.symbol.name.contains('.') || v.symbol.listen_handler || movement_checker::families::calls::is_nested_call_name(&v.symbol.name) {
                        continue;
                    }
                    let kind = match v.symbol.kind {
                        SymbolKind::Movement | SymbolKind::Plugin | SymbolKind::FileImport => ItemKind::Function,
                        SymbolKind::Shape | SymbolKind::Type => ItemKind::Type,
                        SymbolKind::Adapter | SymbolKind::Instance => ItemKind::Module,
                        SymbolKind::Credential => ItemKind::Credential,
                        _ if v.symbol.is_closure => ItemKind::Function,
                        _ => ItemKind::Variable,
                    };
                    let detail = analysis.type_text(v.id).or_else(|| Some(v.symbol.kind.describe().to_string()));
                    items.push(Item { insert: Some(written_name(&v.symbol.name)).filter(|w| *w != v.symbol.name), ..Item::new(v.symbol.name.clone(), kind, detail) });
                }
            }
            for b in builtins::current_builtins().into_iter().filter(|b| !b.name.contains('.')) {
                items.push(Item::new(b.name, ItemKind::Function, Some(b.signature())));
            }
            items.extend(builtins::grammar_words().map(|w| Item::new(w, ItemKind::Keyword, None)));
            items.extend(builtins::namespaces().iter().map(|n| Item::new(*n, ItemKind::Namespace, Some("standard namespace".into()))));
            items.extend(KEYWORDS.iter().map(|k| Item::new(*k, ItemKind::Keyword, None)));
            items.push(Item::new(
                format!("await {AWAIT_ARRIVALS_WORD}"),
                ItemKind::Keyword,
                Some("wait for the first record to arrive on an edge after its record entered the run".into()),
            ));
            let mut seen = std::collections::HashSet::new();
            items.retain(|item| seen.insert(item.label.clone()));
            items
        }
    }
}

/// The edges a hop off `position` can take, each with its hop as the one
/// notation writes it. A listen's (`listen`) are those it can pass through (a
/// walk reads them) or end on (they fire), those it can end on first.
fn edge_items(position: &Position, backtick: bool, listen: bool) -> Vec<Item> {
    let mut edges: Vec<_> = describe_landing(position, Showing::default()).edges.into_iter().filter(|edge| !listen || edge.can.read || edge.can.fires).collect();
    if listen {
        edges.sort_by_key(|edge| !edge.can.fires);
    }
    edges
        .into_iter()
        .map(|edge| {
            let insert = if backtick { None } else { Some(written_name(&edge.name)).filter(|w| *w != edge.name) };
            Item { insert, ..Item::new(&edge.name, ItemKind::Edge, Some(edge.hop())) }
        })
        .collect()
}

/// The connect actions of the instance `receiver` names, when it is one
/// whose adapter declares any.
fn connect_items(service: &Service, analysis: &movement_checker::query::Analysis, receiver: &str, at: movement_parser::ast::Loc) -> Vec<Item> {
    let trimmed = receiver.trim_end();
    let Some(name) = walk::trailing_name(trimmed) else { return Vec::new() };
    // `x.chat.` is a field of `x`, not the instance `chat`.
    let head = trimmed.strip_suffix(trailing_word(trimmed)).unwrap_or(trimmed);
    if head.ends_with('.') || head.ends_with("]->") {
        return Vec::new();
    }
    let Some(id) = analysis.resolve(at, &name) else { return Vec::new() };
    let symbol = analysis.symbol(id);
    if symbol.kind != SymbolKind::Instance {
        return Vec::new();
    }
    let built = symbol.instance.as_deref();
    let Some(adapter) = symbol.adapter.clone().or_else(|| built.and_then(|i| i.adapter.clone())) else { return Vec::new() };
    let actions = service.catalog.adapter(&adapter).and_then(|spec| spec.connect_actions.clone()).unwrap_or_default();
    let credential = built.and_then(|i| i.credential.clone());
    actions
        .into_iter()
        .map(|action| Item {
            connect_action: Some(ConnectAction { kind: action.kind, adapter: adapter.clone(), credential: credential.clone() }),
            ..Item::new(format!("+ {}", action.label), ItemKind::Module, Some(adapter.clone()))
        })
        .collect()
}

/// What an import's braces may name, by where it imports from.
fn import_items(service: &Service, from: Option<&str>) -> Vec<Item> {
    let catalog = &service.catalog;
    let units = RUN_HOST_UNITS;
    let adapters = || {
        catalog
            .adapters
            .keys()
            .filter(|key| !units.contains(&key.as_str()))
            .map(|key| {
                let tag = if key.contains('/') { key.clone() } else { format!("@lf/{key}") };
                Item { insert: Some(format!("`{tag}` as {}", local_of(key))), ..Item::new(format!("`{tag}`"), ItemKind::Module, Some("module".into())) }
            })
            .collect::<Vec<_>>()
    };
    let plugins = || {
        let mut items: Vec<Item> = Vec::new();
        for (key, spec) in catalog.plugins.iter() {
            match &spec.package {
                Some(tag) => {
                    if !items.iter().any(|i| i.label == format!("`{tag}`")) {
                        items.push(Item { insert: Some(format!("`{tag}` as {}", local_of(tag))), ..Item::new(format!("`{tag}`"), ItemKind::Module, Some("plugin package".into())) });
                    }
                }
                None => items.push(Item::new(plugin_name(key), ItemKind::Function, Some("plugin".into()))),
            }
        }
        items
    };
    match from {
        Some("adapters") => adapters(),
        Some("plugins") => plugins(),
        Some(path) if !path.is_empty() => library_exports(service, path),
        _ => adapters().into_iter().chain(plugins()).collect(),
    }
}

/// `@lf/web-tools` → `webTools`.
fn local_of(tag: &str) -> String {
    let last = tag.rsplit('/').next().unwrap_or(tag);
    let mut out = String::new();
    let mut upper = false;
    for c in last.chars() {
        if c == '-' || c == '_' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// The movements and nodes a library exports.
fn library_exports(service: &Service, path: &str) -> Vec<Item> {
    use movement_parser::ast::Statement;
    let Some(file) = service.catalog.files.as_ref().and_then(|files| files.get(path)) else { return Vec::new() };
    let Ok(program) = crate::recover::parse(&file.source) else { return Vec::new() };
    program
        .statements
        .iter()
        .filter_map(|s| match s {
            Statement::Movement(m) if m.exported == Some(true) => Some(Item::new(&m.name, ItemKind::Function, Some(format!("exported from \"{path}\"")))),
            Statement::Shape(n) if n.exported == Some(true) => Some(Item::new(&n.name, ItemKind::Type, Some(format!("exported from \"{path}\"")))),
            _ => None,
        })
        .collect()
}
