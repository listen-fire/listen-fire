//! The kit's stand-in for the models role, which a judge asks (the design's section 2.4): a judge reaches no vendor, so
//! the kit's project names this tool, in a hidden mode (`listen-fire --kit-models-stand-in --dir <project>`), under
//! `core.models` as a module process of the project. It answers each `models.call` with the next answer of its script,
//! then the last again, and writes each call it was sent to the project's file of asks before it answers, so the kit
//! counts an ask the stand-in refused too. The kit changes the script between its cases; a script that changes starts
//! from its first answer again.

use crate::json::Js;
use crate::obj;

use super::facts::StandInAnswer;

/// The project module's name, under `core.models` and in its `lf-external.yaml`.
pub const NAME: &str = "kit_models_stand_in";
/// What the stand-in answers, in the kit's project: written by the kit before each case, read by the stand-in at each call.
pub const SCRIPT: &str = ".lf/kit-models.json";
/// One line for each call the stand-in was sent, in the kit's project.
pub const ASKS: &str = ".lf/kit-models-calls.jsonl";
/// What each answer reports it spent: the design's numbers.
pub const INPUT_TOKENS: u64 = 1000;
pub const OUTPUT_TOKENS: u64 = 500;
pub const MICRODOLLARS: i64 = 7000;
/// The label of the cost line each answer carries.
pub const COST_LABEL: &str = "the kit's stand-in models role";

/// What the stand-in answers in one of the kit's cases.
#[derive(Debug, Clone, PartialEq)]
pub enum Script {
    /// Each call the next answer, then the last again.
    Answers(Vec<StandInAnswer>),
    /// Every call refused, as a models role whose vendor fails every request.
    RefusesEveryCall,
}

/// The code and text of a refusal under `Script::RefusesEveryCall`.
pub const REFUSED_CODE: &str = "vendor_failed";
pub const REFUSED: &str = "the kit's stand-in models role refuses every call in this case, as a models role whose vendor fails every request";

impl Script {
    pub fn to_json(&self) -> String {
        let written = match self {
            Script::RefusesEveryCall => obj! { "refusesEveryCall" => Js::Bool(true) },
            Script::Answers(answers) => obj! { "answers" => Js::Arr(answers.iter().map(entry_of).collect()) },
        };
        Js::Obj(written).to_json()
    }

    pub fn parse(bytes: &[u8]) -> Result<Script, String> {
        let written = Js::parse(bytes).map_err(|e| format!("{SCRIPT}: {e}"))?;
        if Js::is_true(written.get("refusesEveryCall")) {
            return Ok(Script::RefusesEveryCall);
        }
        let answers = written.get("answers").and_then(Js::as_array).ok_or_else(|| format!("{SCRIPT}: no answers"))?;
        answers
            .iter()
            .map(|entry| match (entry.get("text").and_then(Js::as_str), entry.get("data")) {
                (Some(text), None) => Ok(StandInAnswer::Text(text.to_string())),
                (None, Some(data)) => serde_json::from_str(&data.to_json()).map(StandInAnswer::Data).map_err(|e| format!("{SCRIPT}: {e}")),
                _ => Err(format!("{SCRIPT}: an answer is {{ text }} or {{ data }}")),
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Script::Answers)
    }
}

fn entry_of(answer: &StandInAnswer) -> Js {
    match answer {
        StandInAnswer::Text(text) => Js::Obj(obj! { "text" => Js::str(text) }),
        StandInAnswer::Data(data) => Js::Obj(obj! { "data" => data_of(data) }),
    }
}

fn data_of(data: &serde_json::Value) -> Js {
    Js::parse(data.to_string().as_bytes()).unwrap_or(Js::Null)
}

/// The answer for the call numbered `n` (from 0) under `answers`: the `n`th, then the last again. None when none is declared.
pub fn nth(answers: &[StandInAnswer], n: usize) -> Option<&StandInAnswer> {
    answers.get(n).or(answers.last())
}

/// A models answer as the models slot carries it. An answer of data carries it in `data`, and its text is the data
/// written out, so a judge that reads only the text reads the same.
pub fn answer_of(answer: &StandInAnswer) -> Js {
    let mut answered = match answer {
        StandInAnswer::Text(text) => obj! { "text" => Js::str(text) },
        StandInAnswer::Data(data) => obj! { "text" => Js::str(data.to_string()), "data" => data_of(data) },
    };
    answered.insert("usage".into(), Js::Obj(obj! { "inputTokens" => Js::Num(INPUT_TOKENS.into()), "outputTokens" => Js::Num(OUTPUT_TOKENS.into()) }));
    answered.insert("cost".into(), Js::Arr(vec![Js::Obj(obj! { "label" => Js::str(COST_LABEL), "microdollars" => Js::Num(MICRODOLLARS.into()) })]));
    Js::Obj(answered)
}

/// Which answer of its script the stand-in gives next: a script that changed starts from its first answer.
#[derive(Default)]
pub struct Answering {
    script: Vec<u8>,
    answered: usize,
}

impl Answering {
    /// What a `models.call` is answered under the script whose file holds `script`.
    pub fn next(&mut self, script: &[u8]) -> Result<Js, Refused> {
        if self.script != script {
            self.script = script.to_vec();
            self.answered = 0;
        }
        let n = self.answered;
        self.answered += 1;
        match Script::parse(script).map_err(|why| Refused { code: "module_error", message: why })? {
            Script::RefusesEveryCall => Err(Refused { code: REFUSED_CODE, message: REFUSED.to_string() }),
            Script::Answers(answers) => nth(&answers, n).map(answer_of).ok_or(Refused { code: "module_error", message: "lf.kit.models declares no answer for the kit's stand-in models role".to_string() }),
        }
    }
}

/// A call the stand-in refuses: its code and text.
#[derive(Debug, PartialEq)]
pub struct Refused {
    pub code: &'static str,
    pub message: String,
}

/// The stand-in, served until the bridge that started it ends it. It reads its script and writes each call to the
/// project in `dir`.
#[cfg(feature = "serve")]
pub async fn serve(dir: &std::path::Path, listen: crate::slot_server::Listen) -> Result<(), String> {
    use std::io::Write;
    let manifest = crate::slot_server::manifest(NAME, "models", &["models.call"]);
    let dir = dir.to_path_buf();
    let answering = std::rc::Rc::new(std::cell::RefCell::new(Answering::default()));
    crate::slot_server::serve_async(listen, manifest, move |method: String, params: Js, _settings: Js| {
        let (dir, answering) = (dir.clone(), answering.clone());
        async move {
            if method != "models.call" {
                return Err(crate::slot_server::Refusal::unknown(&method));
            }
            let label = params.get("label").and_then(Js::as_str).unwrap_or_default().to_string();
            let asked = Js::Obj(obj! { "label" => Js::str(label) }).to_json();
            let asks = dir.join(ASKS);
            std::fs::OpenOptions::new()
                .append(true)
                .open(&asks)
                .and_then(|mut file| writeln!(file, "{asked}"))
                .map_err(|e| crate::slot_server::Refusal::failed(format!("the kit's stand-in models role cannot write {}: {e}", asks.display())))?;
            let script = std::fs::read(dir.join(SCRIPT)).map_err(|e| crate::slot_server::Refusal::failed(format!("the kit's stand-in models role cannot read {}: {e}", dir.join(SCRIPT).display())))?;
            answering.borrow_mut().next(&script).map_err(|Refused { code, message }| crate::slot_server::Refusal::new(code, message))
        }
    })
    .await
}

/// The kit's side: the stand-in made a module of the kit's project in `dir`, started by this tool, with `script` first.
pub fn install(dir: &std::path::Path, script: &Script) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find this listen-fire: {e}"))?;
    let folder = dir.join("externals").join(NAME);
    std::fs::create_dir_all(&folder).map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
    // JSON strings are YAML strings: a path with any character in it is written as it is.
    let quoted = |text: &str| Js::str(text).to_json();
    let command = [exe.display().to_string(), "--kit-models-stand-in".into(), "--dir".into(), dir.display().to_string()].iter().map(|word| quoted(word)).collect::<Vec<_>>().join(", ");
    let manifest = format!("name: {NAME}\nkind: core\nslot: models\ncommand: [{command}]\n");
    let file = folder.join("lf-external.yaml");
    std::fs::write(&file, manifest).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    let asks = dir.join(ASKS);
    std::fs::write(&asks, "").map_err(|e| format!("cannot write {}: {e}", asks.display()))?;
    set_script(dir, script)
}

/// What the stand-in answers from its next call on.
pub fn set_script(dir: &std::path::Path, script: &Script) -> Result<(), String> {
    let file = dir.join(SCRIPT);
    std::fs::write(&file, script.to_json()).map_err(|e| format!("cannot write {}: {e}", file.display()))
}

/// How many calls the stand-in was sent so far.
pub fn asks(dir: &std::path::Path) -> Result<usize, String> {
    let file = dir.join(ASKS);
    let text = std::fs::read_to_string(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    Ok(text.lines().filter(|line| !line.trim().is_empty()).count())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(answer: &Js) -> &str {
        answer.get("text").and_then(Js::as_str).unwrap()
    }

    #[test]
    fn the_stand_in_answers_the_declared_entries_in_order_then_the_last() {
        let script = Script::Answers(vec![StandInAnswer::Text("first".into()), StandInAnswer::Data(serde_json::json!({ "match_index": 1 }))]);
        let written = script.to_json();
        assert_eq!(Script::parse(written.as_bytes()).unwrap(), script);
        let mut answering = Answering::default();
        assert_eq!(text(&answering.next(written.as_bytes()).unwrap()), "first");
        let second = answering.next(written.as_bytes()).unwrap();
        assert_eq!((text(&second), second.get("data").map(Js::to_json)), (r#"{"match_index":1}"#, Some(r#"{"match_index":1}"#.to_string())));
        assert_eq!(answering.next(written.as_bytes()).unwrap(), second, "past the last, the last again");
        // What each answer spent: the design's numbers, in the models slot's shape.
        assert_eq!(second.get("usage").map(Js::to_json).as_deref(), Some(r#"{"inputTokens":1000,"outputTokens":500}"#));
        assert_eq!(second.get("cost").map(Js::to_json).as_deref(), Some(r#"[{"label":"the kit's stand-in models role","microdollars":7000}]"#));
        // A script that changed starts from its first answer.
        let other = Script::Answers(vec![StandInAnswer::Text("not an answer".into())]).to_json();
        assert_eq!(text(&answering.next(other.as_bytes()).unwrap()), "not an answer");
        assert_eq!(text(&answering.next(written.as_bytes()).unwrap()), "first");
        assert_eq!(answering.next(Script::RefusesEveryCall.to_json().as_bytes()), Err(Refused { code: REFUSED_CODE, message: REFUSED.to_string() }));
        assert_eq!(answering.next(Script::Answers(Vec::new()).to_json().as_bytes()).unwrap_err().code, "module_error");
    }
}
