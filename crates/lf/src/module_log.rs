//! The one writer of modules' log lines: a thread of its own writes them to
//! the error output, so a module that logs faster than stderr is read never
//! holds up its calls, and a full pipe never fails one.

use std::io::{ErrorKind, Write};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::time::Duration;

/// The lines waiting for the writer; past this many a module's lines are
/// dropped, counted, and the count written when the writer catches up.
const WAITING_LINES: usize = 4096;
/// How long the writer waits before writing again to a pipe that is full.
const FULL_PIPE_WAIT: Duration = Duration::from_millis(10);

/// What the writer is handed: a line, or word that a call's lines were all handed over.
enum Item {
    Line(String),
    CallTaken,
}

struct Writer {
    lines: SyncSender<Item>,
    dropped: &'static AtomicU64,
}

static WRITER: OnceLock<Writer> = OnceLock::new();
static DROPPED: AtomicU64 = AtomicU64::new(0);

/// Hands the line to the writer and returns at once.
pub fn write(line: String) {
    let writer = WRITER.get_or_init(start);
    send(writer, Item::Line(line));
}

/// A call's lines were all handed over: the writer then says how many it dropped, if any, without
/// waiting for a later line that may never come.
pub fn call_taken() {
    send(WRITER.get_or_init(start), Item::CallTaken);
}

fn send(writer: &Writer, item: Item) {
    match writer.lines.try_send(item) {
        Ok(()) => {}
        Err(TrySendError::Full(item) | TrySendError::Disconnected(item)) => match item {
            Item::Line(_) => {
                writer.dropped.fetch_add(1, Ordering::Relaxed);
            }
            // Only word that a call's lines were taken: no line of a module's was lost.
            Item::CallTaken => {}
        },
    }
}

fn start() -> Writer {
    let (lines, waiting) = sync_channel::<Item>(WAITING_LINES);
    std::thread::Builder::new()
        .name("module log".to_owned())
        .spawn(move || {
            let mut stderr = std::io::stderr();
            for item in waiting {
                write_item(&mut stderr, item);
            }
        })
        .map_or_else(
            // No thread to write: every line is counted as dropped.
            |_| Writer { lines: sync_channel(0).0, dropped: &DROPPED },
            |_| Writer { lines, dropped: &DROPPED },
        )
}

/// Says how many lines were dropped since the last item, then writes the item if it is a line.
fn write_item(out: &mut impl Write, item: Item) {
    let dropped = DROPPED.swap(0, Ordering::Relaxed);
    if dropped > 0 {
        write_whole(out, &dropped_line(dropped));
    }
    if let Item::Line(line) = item {
        write_whole(out, &line);
    }
}

fn dropped_line(dropped: u64) -> String {
    serde_json::json!({ "level": "warn", "module": "listen-fire", "message": format!("{dropped} module log lines were dropped: the error output was not read fast enough") }).to_string()
}

/// Writes `line` and a newline, waiting on a full pipe and giving up only on an output that is gone.
fn write_whole(out: &mut impl Write, line: &str) {
    let mut bytes = Vec::with_capacity(line.len() + 1);
    bytes.extend_from_slice(line.as_bytes());
    bytes.push(b'\n');
    let mut rest = &bytes[..];
    while !rest.is_empty() {
        match out.write(rest) {
            Ok(0) => return,
            Ok(written) => rest = &rest[written..],
            Err(error) if error.kind() == ErrorKind::WouldBlock => std::thread::sleep(FULL_PIPE_WAIT),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pipe that is full twice, then takes three bytes at a time.
    struct Slow {
        full: u32,
        taken: Vec<u8>,
    }

    impl Write for Slow {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.full > 0 {
                self.full -= 1;
                return Err(ErrorKind::WouldBlock.into());
            }
            let taken = bytes.len().min(3);
            self.taken.extend_from_slice(&bytes[..taken]);
            Ok(taken)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_full_pipe_is_waited_for_and_the_whole_line_written_and_a_gone_one_is_left() {
        let mut slow = Slow { full: 2, taken: Vec::new() };
        write_whole(&mut slow, r#"{"level":"info"}"#);
        assert_eq!(String::from_utf8(slow.taken).unwrap(), "{\"level\":\"info\"}\n");
        struct Gone;
        impl Write for Gone {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        write_whole(&mut Gone, "a line no one reads");
    }

    #[test]
    fn the_count_of_dropped_lines_is_written_when_a_calls_lines_are_taken_though_no_line_follows() {
        let mut out = Vec::new();
        DROPPED.store(7, Ordering::Relaxed);
        write_item(&mut out, Item::CallTaken);
        assert_eq!(String::from_utf8(out).unwrap(), format!("{}\n", dropped_line(7)));
        assert_eq!(DROPPED.load(Ordering::Relaxed), 0);
    }

    /// The word that a call's lines were taken is no line: when the queue is full it is let go uncounted.
    #[test]
    fn a_full_queue_counts_only_the_lines_it_drops() {
        static COUNTED: AtomicU64 = AtomicU64::new(0);
        let (lines, _waiting) = sync_channel::<Item>(1);
        let writer = Writer { lines, dropped: &COUNTED };
        send(&writer, Item::Line("fills the queue".to_owned()));
        send(&writer, Item::CallTaken);
        assert_eq!(COUNTED.load(Ordering::Relaxed), 0, "no line was dropped");
        send(&writer, Item::Line("dropped".to_owned()));
        assert_eq!(COUNTED.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn the_dropped_line_says_how_many() {
        assert_eq!(dropped_line(3), r#"{"level":"warn","message":"3 module log lines were dropped: the error output was not read fast enough","module":"listen-fire"}"#);
    }
}
