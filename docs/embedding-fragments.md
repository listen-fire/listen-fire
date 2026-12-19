# Pieces of listen-fire inside another language

You are building a language of your own, a state machine file, say. Its authors write a rule like this:

```
when draft: count(invoice-[:Documents]->) > 0 -> ready
```

The condition is listen-fire. Your parser reads the rest of the line. You want an error in the condition to point at the right line and column of your file, you want to know whether the condition reads or writes before you let it run, and you want a Rust `bool` back when it does run.

`listen_fire::fragment` does that for a piece of listen-fire at a position in your file: an expression, a block of statements, a whole script, a `connect` line or a type. [`examples/rust-fragments`](../examples/rust-fragments) is a small state machine file built this way, and its tests are the worked version of this page. Depend on `listen-fire` without its `cli` feature, as [`examples/rust-embed`](../examples/rust-embed) does.

## Parse

Give the text of the piece and where its first character sits in your file. An error comes back at a line and column of your file.

```rust
let origin = loc_at_byte(file, byte_of_the_condition).unwrap();
let parsed = parse_expression_at("count(invoice-[:Documents]-> > 0", origin);
// Err: its `loc` is a line and column of `file`
```

The five entries are `parse_expression_at`, `parse_block_at`, `parse_script_at`, `parse_connect_at` and `parse_type_at`. `loc_at_byte` turns a byte offset in your file into a position. A `\r\n` counts as one line break, and columns count UTF-16 units, as everywhere in listen-fire.

An error's `code()` is the code the check reports for the same piece, so report it as it is.

## Check

A piece is checked in a scope you describe. Every part of the scope is listen-fire text that your own file already holds:

```rust
let scope = FragmentScope {
    language_version: LANGUAGE_VERSION.to_string(), // the pin of the file the piece sits in
    catalog,                                        // what your modules offer
    connections: vec![ScopeConnection::new("billing", "connect `@acme/billing` using acme_billing").at(connect_origin)],
    names: vec![ScopeName::new("invoice", "<billing-[:Invoice]->>").at(type_origin)],
    companion: None, // listen-fire source of functions a piece may call, if you have any
};
let piece = Piece { kind: PieceKind::Expression, text: condition, origin, expected: Some("<boolean>".into()) };
let checked = check_fragment(&piece, &scope)?;
```

An expected type is written the way the language writes types, as in `<boolean>`. A list of records is `<billing-[:Invoice]->[]>`, and one whose members may be absent is `<(billing-[:Invoice]-> | null)[]>`.

`checked.diagnostics` are the checker's own, with their usual codes. Each one has a `place`: in the piece, in one of the connections, in one of the names' types, in the expected type or in the companion source. A place in the piece is a line and column of your file. So is a place in any other text you gave a position with `.at(…)`. A place in a text without one counts from that text's first line. `checked.result_type` is the type of the expression, written the way a name's type is written, so you can give it back as a name's type: `[invoice]` returns `<billing-[:Invoice]->[]>`. It is `None` where no such text exists, as for `[[invoice]]`, a list of lists. `checked.effects` says what the piece does: the connections it reads and writes, whether it calls an AI model, reads the clock, waits or fires. A condition that must not write checks `effects.writes.is_empty()`.

`check_fragment` returns `Ok` even when the piece has errors. It returns `Err` when it cannot check at all: the version pin is one this release does not read, or a name in the scope is `lf_fragment`, which the check uses for itself. Every `FragmentRefusal` has a `code()` that starts with `FRAGMENT_` and a sentence you can show as it is. `effects` is `None` when the piece has errors, and when it does not, `None` means the check could not see into a call, so it says nothing about what the piece does.

A piece is checked as it would be inside a function, with three differences:

- The note that no `listen` starts a function is not given, since a piece has no listens.
- A `type` declaration is an error in a piece. Put declared types in the companion source.
- The version pin is yours. The checks that help an author upgrade are off.

## Run

Give the piece a value for every name in the scope.

```rust
let input = FragmentRunInput {
    piece,
    scope: &scope,
    values: vec![("invoice".into(), FragmentValue::Record(FragmentRecord {
        connection: "billing".into(), record_type: "Invoice".into(), id: "inv_1".into(),
        fields: vec![("Total".into(), Data::Number(120.0))],
    }))],
    now: "2026-12-15T12:00:00.000Z".into(), // what NOW() reads
    limits: FragmentLimits { module_calls: Some(50), deadline: Some(Instant::now() + Duration::from_secs(2)) },
};
let done = run_fragment(&mut hosts, &input).await.into_result()?;
// done.value.as_bool() == Some(true); done.writes are the writes it made
```

- A plain value is `FragmentValue::Data`. A record is `FragmentValue::Record`: its connection, its type, its id and the fields you hold. The fields travel with the record, and a piece that reads one asks the module, which answers from them. A piece that follows an edge (`invoice-[:Documents]->`) asks the module too.
- Several invoices are a `FragmentValue::List` of records, for a name typed `<billing-[:Invoice]->[]>`. `Number.sum(invoices.Total)` then reads each one's `Total`.
- `hosts` is the same `Hosts` the engine's embedding takes. Fill in only what the piece needs, usually the adapters of the connections.
- A piece that reads through a module waits for the module's answer, so drive the future with your executor.
- `into_result()` gives a `FragmentError` when the run did not finish. It has a sentence, a `code()` and the writes made before it stopped.
- A failure has no position. Point at the start of the piece.
- A refusal means nothing ran, or the run was stopped at a limit. Every refusal is made before any module is asked, except a limit, which stops the run when it is reached and reports the writes made until then.

### A piece that only uses its values

`run_fragment_now(&input)` runs a piece to its end straight away, with no hosts and no executor. It refuses a piece that reads, writes, calls an AI model, reads the clock, fires or waits, with the code `FRAGMENT_NEEDS_HOSTS`. It refuses one whose effects the check could not fully see too. Give those to `run_fragment`.

```rust
let done = run_fragment_now(&input).into_result()?;
```

### Limits

`module_calls` is the most calls to modules (and to AI models) the run may make. `deadline` is checked before each call. A call already in flight is the module's to bound, and the computation between two calls cannot be stopped by the deadline. A `fire` is not counted.

### A piece that fires

A piece can `fire` a function of the companion source. Your program starts that run, so give the hosts a `Runs`:

```rust
impl Runs for Queue {
    fn fire(&mut self, fire: FireRequest) -> HostFuture<FireAnswer> {
        self.started.push(fire);
        ready(Ok(FireAnswer::Started("run_1".into())))
    }
}
let hosts = Hosts::new().adapters(&mut billing).runs(&mut queue);
```

The `FireRequest` names the function and carries its arguments. Run it with `embed::run` on `scope.program_text()`, with `RunInput::function(..)` and the arguments. Without a `Runs`, a piece that fires is refused.

## What is not supported

- A piece that waits (`await`) is refused. The check says so in `effects.suspends`, and `run_fragment` refuses it with `FragmentRefusal::Suspends`. A saved run that resumes later needs the same text again, and a piece has no run to save.
- A closure cannot be a value. It can be named in the scope for checking.
- A failed run has no line and column.
- A deadline stops the run before its next call to a module. It cannot stop a call in flight or a long calculation between two calls.

## Stability

The signatures in `listen_fire::fragment` hold within a language compatibility key: the minor version while listen-fire is 0.x. A change to them is announced in the [CHANGELOG](../CHANGELOG.md) of the release that makes it.
