//! Questions on the terminal for `listen-fire connect` and `listen-fire credential`. Answers are read a line
//! at a time, so a script (or a test) can pipe them in; on a terminal a
//! secret's answer is not echoed.

use std::io::{IsTerminal, Write};
use std::process::{Command, Stdio};

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader, Lines};

/// The most lines and bytes one answer is read over. A 4096 bit key's PEM is about 50 lines and 3.3 KB, and
/// Google's key file about 13 lines and 2.4 KB; whatever is still open past these is not a key, and the
/// command stops rather than read on.
const ANSWER_LINES_MOST: usize = 200;
const ANSWER_BYTES_MOST: usize = 64 * 1024;

/// The error a pasted value is refused with when the input ends, or the most lines or bytes are read, before it
/// is complete.
pub const PASTED_VALUE_INCOMPLETE: &str = "PASTED_VALUE_INCOMPLETE";

struct ReadAnswer {
    text: String,
    lines: usize,
}

/// What a pasted answer's first line opens, and so where it ends.
enum Opened {
    Pem,
    JsonObject,
}

impl Opened {
    /// A PEM block opened by any answer, since a key pasted at the wrong question must still be read whole to be
    /// refused without spilling; a JSON object only by a secret's, which is where a key file is typed.
    fn by(first: &str, secret: bool) -> Option<Opened> {
        if first.starts_with("-----BEGIN") {
            Some(Opened::Pem)
        } else if secret && opens_object(first) {
            Some(Opened::JsonObject)
        } else {
            None
        }
    }

    fn complete(&self, text: &str) -> bool {
        match self {
            Opened::Pem => text.find("-----END").is_some_and(|at| text[at + "-----END".len()..].contains("-----")),
            Opened::JsonObject => crate::json::Js::parse(text.as_bytes()).is_ok(),
        }
    }
}

/// A line that opens a JSON object (a brace alone, or before a quoted member), as opposed to a secret that merely
/// starts with one: `{abc}` and `{{token}}` are answers, not a file to read on for.
fn opens_object(first: &str) -> bool {
    first.strip_prefix('{').is_some_and(|rest| rest.trim_start().is_empty() || rest.trim_start().starts_with('"'))
}

#[derive(Default, Clone, Copy)]
pub struct Ask<'a> {
    /// Shown after the question when the answer may be left empty.
    pub default: Option<&'a str>,
    /// Not echoed on a terminal.
    pub secret: bool,
    /// An empty answer is accepted (as the default, else '').
    pub optional: bool,
    /// The command-line flag that gives this answer, named when the input ends before it is given.
    pub flag: Option<&'a str>,
}

pub struct Prompter {
    lines: Lines<BufReader<Box<dyn AsyncRead + Unpin + Send>>>,
    terminal: bool,
}


impl Prompter {
    pub fn terminal() -> Prompter {
        Prompter::reading(Box::new(tokio::io::stdin()), std::io::stdin().is_terminal())
    }

    fn reading(input: Box<dyn AsyncRead + Unpin + Send>, terminal: bool) -> Prompter {
        Prompter { lines: BufReader::new(input).lines(), terminal }
    }

    /// Piped lines, answered as a person at a terminal would be (or not): the test of a question's default.
    #[cfg(test)]
    pub(crate) fn from_lines(input: &str, terminal: bool) -> Prompter {
        Prompter::reading(Box::new(std::io::Cursor::new(input.as_bytes().to_vec())), terminal)
    }

    pub async fn ask(&mut self, question: &str, ask: Ask<'_>) -> Result<String, String> {
        loop {
            let hint = match (ask.default, ask.optional) {
                (Some(_), _) if ask.secret => " [enter keeps the current one]".to_string(),
                (Some(default), _) => format!(" [{default}]"),
                (None, true) => " [optional]".to_string(),
                (None, false) => String::new(),
            };
            write_out(&format!("{question}{hint}: "));
            let muted = self.terminal && ask.secret && echo(false);
            let read = self.read_answer(question, &ask).await;
            if muted {
                echo(true);
                write_out("\n");
            }
            let read = self.settle(read)?;
            if !self.terminal {
                write_out("\n");
            }
            if read.lines > 1 {
                write_out(&format!("  {} lines read\n", read.lines));
            }
            let answer = read.text;
            if !answer.is_empty() {
                return Ok(answer);
            }
            if let Some(default) = ask.default {
                return Ok(default.to_string());
            }
            if ask.optional {
                return Ok(String::new());
            }
            write_out("an answer is needed\n");
        }
    }

    /// One answer: a line, or, when that line opens a PEM block or (for a secret) a JSON object, every line up
    /// to the block's end line or until the object parses. A key pasted over many lines is then one answer,
    /// and none of its lines answers the next question or is left for the shell once the command ends. What
    /// was read is never repeated in a refusal.
    async fn read_answer(&mut self, question: &str, ask: &Ask<'_>) -> Result<ReadAnswer, String> {
        let first = self.lines.next_line().await.map_err(|e| e.to_string())?.ok_or_else(|| input_ended(question, ask.flag))?;
        let first = first.trim();
        let Some(opened) = Opened::by(first, ask.secret) else { return Ok(ReadAnswer { text: first.to_string(), lines: 1 }) };
        let mut text = first.to_string();
        let mut lines = 1;
        if matches!(opened, Opened::JsonObject) && !opened.complete(&text) {
            // Echo is off for a secret, so without this the command looks stopped.
            write_out("\n  reading until the JSON object closes; end the input (ctrl-D) to stop\n");
        }
        while !opened.complete(&text) {
            if lines >= ANSWER_LINES_MOST {
                return Err(format!("{PASTED_VALUE_INCOMPLETE}: the value typed for \"{question}\" was not complete after {lines} lines, the most one answer is read over; nothing was written"));
            }
            if text.len() > ANSWER_BYTES_MOST {
                return Err(format!("{PASTED_VALUE_INCOMPLETE}: the value typed for \"{question}\" was not complete after {lines} lines, longer than the most one answer is read over; nothing was written"));
            }
            let Some(line) = self.lines.next_line().await.map_err(|e| e.to_string())? else {
                return Err(format!("{PASTED_VALUE_INCOMPLETE}: the input ended before the value typed for \"{question}\" was complete ({lines} lines read); nothing was written"));
            };
            text.push('\n');
            text.push_str(line.trim_end());
            lines += 1;
        }
        Ok(ReadAnswer { text: text.trim().to_string(), lines })
    }

    /// A yes/no question whose enter is yes. Input that has ended is a no:
    /// whoever piped the answers did not mean to be asked this one.
    pub async fn confirm(&mut self, question: &str) -> Result<bool, String> {
        write_out(&format!("{question} [Y/n]: "));
        let line = self.lines.next_line().await.map_err(|e| e.to_string())?;
        if !self.terminal {
            write_out("\n");
        }
        Ok(line.is_some_and(|answer| !matches!(answer.trim().to_ascii_lowercase().as_str(), "n" | "no")))
    }

    /// A yes-or-no question whose answer is no unless it says yes.
    pub async fn confirm_no(&mut self, question: &str) -> Result<bool, String> {
        write_out(&format!("{question} [y/N]: "));
        let line = self.lines.next_line().await.map_err(|e| e.to_string())?;
        if !self.terminal {
            write_out("\n");
        }
        Ok(line.is_some_and(|answer| matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")))
    }

    /// `confirm_no` asked on the error stream, below a warning written there: ordinary output sent elsewhere still
    /// leaves the warning above its question.
    pub async fn confirm_no_below_a_warning(&mut self, question: &str) -> Result<bool, String> {
        eprint!("{question} [y/N]: ");
        let line = self.lines.next_line().await.map_err(|e| e.to_string())?;
        if !self.terminal {
            eprintln!();
        }
        Ok(line.is_some_and(|answer| matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")))
    }

    /// Whether a person at a terminal answers, rather than piped input.
    pub fn is_terminal(&self) -> bool {
        self.terminal
    }

    /// An outcome of a question or of what was typed at it: a refusal discards what the person pasted and the
    /// command did not read, so that it does not go to the shell once the command exits.
    pub fn settle<T>(&self, outcome: Result<T, String>) -> Result<T, String> {
        if discards_unread(self.terminal, outcome.is_err()) {
            discard_unread_input();
        }
        outcome
    }

    /// `why`, as the refusal of a question, after the terminal's unread input is discarded (`settle`).
    pub fn refused(&self, why: String) -> String {
        self.settle::<()>(Err(why)).err().unwrap_or_default()
    }

    /// A line of progress, between questions.
    pub fn print(&self, line: &str) {
        write_out(&format!("{line}\n"));
    }
}

/// Whether the input queued on the terminal is thrown away: a question was refused and the command is about to
/// end at a terminal. Piped input closes with the command, and a command that ends well has read what it was given.
fn discards_unread(terminal: bool, refused: bool) -> bool {
    terminal && refused
}

/// The input queued on the terminal, never read, is thrown away. A paste is delivered a line at a time, so what
/// follows a refused line would otherwise reach the shell, as commands, once this one has ended. A platform
/// without the call does nothing.
#[cfg(unix)]
fn discard_unread_input() {
    // SAFETY: tcflush takes a descriptor and a queue selector and reads or writes no memory of ours.
    unsafe {
        libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH);
    }
}

#[cfg(not(unix))]
fn discard_unread_input() {}

fn input_ended(question: &str, flag: Option<&str>) -> String {
    match flag {
        Some(flag) => format!("the input ended before \"{question}\" was answered; pass {flag} (or run listen-fire in a terminal to be asked)"),
        None => format!("the input ended before \"{question}\" was answered"),
    }
}

fn write_out(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
}

/// The terminal's echo on or off; false when it could not be changed.
fn echo(on: bool) -> bool {
    Command::new("stty").arg(if on { "echo" } else { "-echo" }).stdin(Stdio::inherit()).status().is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = include_str!("../testdata/jwt_bearer/pkcs8_2048.pem");

    fn pem() -> String {
        KEY.lines().filter(|line| !line.starts_with('#')).collect::<Vec<_>>().join("\n")
    }

    fn piped(input: String) -> Prompter {
        Prompter::reading(Box::new(std::io::Cursor::new(input.into_bytes())), false)
    }

    #[test]
    fn unread_input_is_discarded_only_when_a_terminal_command_is_refused() {
        assert!(discards_unread(true, true));
        assert!(!discards_unread(true, false), "a command that goes on has read what it was given");
        assert!(!discards_unread(false, true), "piped input closes with the command");
        assert!(!discards_unread(false, false));
    }

    const SECRET: Ask<'static> = Ask { default: None, secret: true, optional: false, flag: None };
    const PLAIN: Ask<'static> = Ask { default: None, secret: false, optional: false, flag: None };

    #[tokio::test]
    async fn a_pem_pasted_over_many_lines_is_one_answer_and_the_next_lines_answer_the_next_questions() {
        let mut prompter = piped(format!("{}\nwake@p.example\nceo@p.example\n", pem()));
        let key = prompter.ask("private_key", SECRET).await.unwrap();
        assert_eq!(key, pem());
        assert!(key.lines().count() > 20);
        assert_eq!(prompter.ask("client_email", PLAIN).await.unwrap(), "wake@p.example");
        assert_eq!(prompter.ask("subject", PLAIN).await.unwrap(), "ceo@p.example");
        // Pasted at a question that is not the key, the block is still read whole, for the command to refuse
        // it: no line of it is left to answer the next question or to reach the shell.
        let mut prompter = piped(format!("{}\nnext\n", pem()));
        assert_eq!(prompter.ask("client_email", PLAIN).await.unwrap(), pem());
        assert_eq!(prompter.ask("subject", PLAIN).await.unwrap(), "next");
    }

    #[tokio::test]
    async fn a_key_file_pasted_pretty_printed_is_read_until_it_parses() {
        let file = format!("{{\n  \"type\": \"service_account\",\n  \"private_key\": {},\n  \"client_email\": \"wake@p.example\"\n}}", serde_json::Value::from(pem()));
        let mut prompter = piped(format!("{file}\nnext\n"));
        assert_eq!(prompter.ask("private_key", SECRET).await.unwrap(), file);
        assert_eq!(prompter.ask("subject", PLAIN).await.unwrap(), "next");
        // A secret that only starts with a brace is one line: nothing waits for the object to close.
        let mut prompter = piped("{abc}\nnext\n".to_string());
        assert_eq!(prompter.ask("private_key", SECRET).await.unwrap(), "{abc}");
        assert_eq!(prompter.ask("subject", PLAIN).await.unwrap(), "next");
        let mut prompter = piped("{\"type\": \"service_account\"}\nnext\n".to_string());
        assert_eq!(prompter.ask("private_key", SECRET).await.unwrap(), "{\"type\": \"service_account\"}", "a first line that already parses is complete");
        assert_eq!(prompter.ask("subject", PLAIN).await.unwrap(), "next");
        // A field not secret takes one line, whatever it starts with.
        let mut prompter = piped("{ not json\nnext\n".to_string());
        assert_eq!(prompter.ask("filter", PLAIN).await.unwrap(), "{ not json");
    }

    #[tokio::test]
    async fn a_pasted_value_that_ends_or_runs_past_the_most_lines_is_refused_by_name() {
        let cut: String = pem().lines().take(5).collect::<Vec<_>>().join("\n");
        let refused = piped(format!("{cut}\n")).ask("private_key", SECRET).await.unwrap_err();
        assert_eq!(refused, "PASTED_VALUE_INCOMPLETE: the input ended before the value typed for \"private_key\" was complete (5 lines read); nothing was written");
        let endless = format!("-----BEGIN PRIVATE KEY-----\n{}", "MIIE\n".repeat(ANSWER_LINES_MOST + 10));
        let refused = piped(endless).ask("private_key", SECRET).await.unwrap_err();
        assert_eq!(refused, format!("PASTED_VALUE_INCOMPLETE: the value typed for \"private_key\" was not complete after {ANSWER_LINES_MOST} lines, the most one answer is read over; nothing was written"));
        let wide = format!("-----BEGIN PRIVATE KEY-----\n{}\n", "M".repeat(ANSWER_BYTES_MOST));
        let refused = piped(wide).ask("private_key", SECRET).await.unwrap_err();
        assert_eq!(refused, "PASTED_VALUE_INCOMPLETE: the value typed for \"private_key\" was not complete after 2 lines, longer than the most one answer is read over; nothing was written");
        assert!(!refused.contains("MIIE") && !refused.contains("MMM"), "nothing typed is repeated");
    }
}
