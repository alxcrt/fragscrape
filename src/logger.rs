//! The log: lines on the console, and JSON lines in two files that rotate by size
//! (`logs/combined.log` for everything, `logs/error.log` for errors).
//!
//! Writing never holds up the service: a line is handed to a thread of its own. Until
//! [`init`] is called nothing is written anywhere, which is how tests run; a test that
//! wants to see what was logged calls [`capture`].

use std::cell::RefCell;
use std::fs::{self, File, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Sender, SyncSender};

use serde::Serialize;

use crate::clock;

/// How much a line matters; a lower level matters more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

impl Level {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
        }
    }

    /// The level a setting names; `None` for anything else.
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "error" => Some(Self::Error),
            "warn" => Some(Self::Warn),
            "info" => Some(Self::Info),
            "debug" => Some(Self::Debug),
            _ => None,
        }
    }
}

/// Where the log goes and how much of it.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Lines up to this level are logged at all (`LOG_LEVEL`)
    pub level: Level,
    /// Lines up to this level are also printed (`LOG_CONSOLE_LEVEL` in production; everything otherwise)
    pub console_level: Level,
    /// Colours and a short time of day on the console: for development
    pub pretty: bool,
    /// Folder of the log files; `None` writes none
    pub directory: Option<PathBuf>,
    /// A file starts anew when it has grown to this many bytes
    pub file_max_bytes: u64,
    /// How many files of each kind are kept
    pub file_max_files: usize,
    /// The `environment` of every file line
    pub environment: String,
}

struct Line {
    level: Level,
    message: String,
    at: i64,
}

enum Message {
    Line(Line),
    /// Everything before this has been written: answer when done
    Flush(Sender<()>),
}

struct Writer {
    level: Level,
    lines: SyncSender<Message>,
}

/// Maximum queued log messages before dropping new lines instead of growing memory without bound.
const LOG_QUEUE_CAPACITY: usize = 4096;

static WRITER: OnceLock<Writer> = OnceLock::new();

thread_local! {
    static CAPTURED: RefCell<Option<Vec<(Level, String)>>> = const { RefCell::new(None) };
}

/// Start logging as `settings` say. Once per process; a second call changes nothing.
pub fn init(settings: Settings) {
    let (lines, incoming) = mpsc::sync_channel::<Message>(LOG_QUEUE_CAPACITY);
    let level = settings.level;
    if WRITER.set(Writer { level, lines }).is_err() {
        return;
    }
    let spawned = std::thread::Builder::new().name("log".into()).spawn(move || {
        let mut files = settings.directory.as_deref().and_then(|directory| match Files::open(directory) {
            Ok(files) => Some(files),
            Err(err) => {
                eprintln!("Log files in {} cannot be written ({err}); logging to the console only", directory.display());
                None
            }
        });
        for message in incoming {
            match message {
                Message::Line(line) => {
                    if line.level <= settings.console_level {
                        print(&line, settings.pretty);
                    }
                    if let Some(open) = files.as_mut()
                        && let Err(err) = open.write(&line, &settings)
                    {
                        eprintln!("Log files cannot be written ({err}); logging to the console only");
                        files = None;
                    }
                }
                Message::Flush(done) => {
                    drop(io::stderr().flush());
                    let _ = done.send(());
                }
            }
        }
    });
    if let Err(err) = spawned {
        eprintln!("The log thread could not be started: {err}");
    }
}

/// Wait until every line logged so far is written: before the process ends.
pub fn flush() {
    if let Some(writer) = WRITER.get() {
        let (done, written) = mpsc::channel();
        if writer.lines.send(Message::Flush(done)).is_ok() {
            let _ = written.recv_timeout(std::time::Duration::from_secs(2));
        }
    }
}

/// A message as one line of a terminal. What is logged may hold words from outside (a
/// page's title, what a tool said went wrong): a line end in it would start a line that
/// nobody logged, and other control characters steer the terminal that shows it. Each is
/// written as its escape ("\n", "\u{1b}"). The log files need none of this: there a
/// message is a JSON text.
fn one_line(message: &str) -> std::borrow::Cow<'_, str> {
    if !message.chars().any(char::is_control) {
        return message.into();
    }
    message
        .chars()
        .fold(String::with_capacity(message.len() + 8), |mut line, c| {
            if c.is_control() {
                line.extend(c.escape_default())
            } else {
                line.push(c)
            }
            line
        })
        .into()
}

fn print(line: &Line, pretty: bool) {
    let p = clock::parts(line.at);
    let message = one_line(&line.message);
    let text = if pretty {
        let colour = match line.level {
            Level::Error => "\x1b[31m",
            Level::Warn => "\x1b[33m",
            Level::Info => "\x1b[32m",
            Level::Debug => "\x1b[34m",
        };
        format!("{:02}:{:02}:{:02} [fragscrape] {colour}{}\x1b[39m: {message}\n", p.hour, p.minute, p.second, line.level.name())
    } else {
        format!("{} [fragscrape] {}: {message}\n", clock::sql_datetime(line.at), line.level.name())
    };
    // One write per line, so lines of the image worker's process and this one do not mix
    drop(io::stderr().write_all(text.as_bytes()));
}

/// The two log files, each with how much has been written to it.
struct Files {
    combined: Rotating,
    errors: Rotating,
    buffer: Vec<u8>,
}

#[derive(Serialize)]
struct FileLine<'a> {
    level: &'a str,
    message: &'a str,
    service: &'static str,
    environment: &'a str,
    timestamp: &'a str,
}

impl Files {
    fn open(directory: &Path) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        Ok(Self {
            combined: Rotating::open(directory.join("combined.log"))?,
            errors: Rotating::open(directory.join("error.log"))?,
            buffer: Vec::with_capacity(256),
        })
    }

    fn write(&mut self, line: &Line, settings: &Settings) -> io::Result<()> {
        let p = clock::parts(line.at);
        let timestamp = format!("{}.{:03}", clock::sql_datetime(line.at), p.millisecond);
        self.buffer.clear();
        let entry =
            FileLine { level: line.level.name(), message: &line.message, service: "fragscrape", environment: &settings.environment, timestamp: &timestamp };
        if serde_json::to_writer(&mut self.buffer, &entry).is_err() {
            return Ok(());
        }
        self.buffer.push(b'\n');
        self.combined.write(&self.buffer, settings)?;
        if line.level == Level::Error {
            self.errors.write(&self.buffer, settings)?;
        }
        Ok(())
    }
}

/// A log file that starts anew when it is full: `name.log` is the current one, `name.1.log`
/// the one before, and so on up to the number of files kept.
struct Rotating {
    path: PathBuf,
    file: File,
    size: u64,
}

impl Rotating {
    fn open(path: PathBuf) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let size = file.metadata()?.len();
        Ok(Self { path, file, size })
    }

    fn write(&mut self, text: &[u8], settings: &Settings) -> io::Result<()> {
        if self.size > 0 && self.size + text.len() as u64 > settings.file_max_bytes {
            self.rotate(settings.file_max_files.max(1))?;
        }
        self.file.write_all(text)?;
        self.size += text.len() as u64;
        Ok(())
    }

    fn numbered(&self, n: usize) -> PathBuf {
        if n == 0 {
            return self.path.clone();
        }
        let stem = self.path.file_stem().and_then(|s| s.to_str()).unwrap_or("log");
        self.path.with_file_name(format!("{stem}.{n}.log"))
    }

    fn rotate(&mut self, keep: usize) -> io::Result<()> {
        // The oldest goes; each of the others moves up by one
        for n in (0..keep.saturating_sub(1)).rev() {
            let from = self.numbered(n);
            if from.exists() {
                fs::rename(&from, self.numbered(n + 1))?;
            }
        }
        self.file = OpenOptions::new().create(true).append(true).truncate(false).open(&self.path)?;
        if keep == 1 {
            self.file.set_len(0)?;
        }
        self.size = self.file.metadata()?.len();
        Ok(())
    }
}

/// Whether the console is one a person looks at (colours are for them).
pub fn console_is_terminal() -> bool {
    io::stderr().is_terminal()
}

fn log(level: Level, message: impl Into<String>) {
    let mut message = Some(message);
    let captured = CAPTURED.with_borrow_mut(|captured| match captured {
        Some(lines) => {
            if let Some(msg) = message.take() {
                lines.push((level, msg.into()));
            }
            true
        }
        None => false,
    });
    if captured {
        return;
    }
    if let Some(writer) = WRITER.get()
        && level <= writer.level
        && let Some(msg) = message.take()
    {
        drop(writer.lines.try_send(Message::Line(Line { level, message: msg.into(), at: clock::now_ms() })));
    }
}

/// Whether a line at `level` would be kept at all: ask before building a costly message
/// (a debug line with a whole record in it) that nobody may read.
pub fn enabled(level: Level) -> bool {
    CAPTURED.with_borrow(Option::is_some) || WRITER.get().is_some_and(|writer| level <= writer.level)
}

pub fn error(message: impl Into<String>) {
    log(Level::Error, message);
}

pub fn warn(message: impl Into<String>) {
    log(Level::Warn, message);
}

pub fn info(message: impl Into<String>) {
    log(Level::Info, message);
}

pub fn debug(message: impl Into<String>) {
    log(Level::Debug, message);
}

/// A debug line whose message is only built when debug lines are kept.
pub fn debug_with<M: Into<String>>(message: impl FnOnce() -> M) {
    if enabled(Level::Debug) {
        log(Level::Debug, message());
    }
}

/// From now on, what this thread logs is kept for [`captured`] instead of written. For tests.
pub fn capture() {
    CAPTURED.set(Some(Vec::new()));
}

/// What this thread logged since [`capture`] or the last call, oldest first.
pub fn captured() -> Vec<(Level, String)> {
    CAPTURED.with_borrow_mut(|captured| captured.as_mut().map(std::mem::take).unwrap_or_default())
}

/// The captured lines of one level, as [`captured`] gives them.
pub fn captured_at(level: Level) -> Vec<String> {
    captured().into_iter().filter(|(at, _)| *at == level).map(|(_, message)| message).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_one_line_of_the_terminal_whatever_it_holds() {
        assert!(matches!(one_line("Page title: Dior Sauvage – “Eau” ✓"), std::borrow::Cow::Borrowed(_)));
        assert_eq!(one_line("a title\n2026-12-06 10:00:00 [fragscrape] error: made up"), "a title\\n2026-12-06 10:00:00 [fragscrape] error: made up");
        assert_eq!(one_line("\x1b[2J\x1b]0;title\x07 tab\there\r\u{9b}31m\u{7f}"), "\\u{1b}[2J\\u{1b}]0;title\\u{7} tab\\there\\r\\u{9b}31m\\u{7f}");
    }

    fn settings(directory: &Path, max_bytes: u64, max_files: usize) -> Settings {
        Settings {
            level: Level::Info,
            console_level: Level::Error,
            pretty: false,
            directory: Some(directory.to_owned()),
            file_max_bytes: max_bytes,
            file_max_files: max_files,
            environment: "test".into(),
        }
    }

    #[test]
    fn a_test_sees_what_was_logged_and_nothing_is_written() {
        capture();
        warn("the source refused");
        info(format!("{} perfumes", 3));
        assert_eq!(captured(), [(Level::Warn, "the source refused".to_owned()), (Level::Info, "3 perfumes".to_owned())]);
        assert!(captured().is_empty());
        error("once");
        debug("twice");
        assert_eq!(captured_at(Level::Error), ["once"]);
    }

    #[test]
    fn levels_are_named_as_the_settings_name_them() {
        for level in [Level::Error, Level::Warn, Level::Info, Level::Debug] {
            assert_eq!(Level::named(level.name()), Some(level));
        }
        assert_eq!(Level::named("verbose"), None);
        assert!(Level::Error < Level::Debug);
    }

    #[test]
    fn a_file_line_is_json_and_errors_go_to_both_files() {
        let dir = tempfile::tempdir().unwrap();
        let settings = settings(dir.path(), 1024 * 1024, 5);
        let mut files = Files::open(dir.path()).unwrap();
        files.write(&Line { level: Level::Info, message: "started".into(), at: 1_796_509_694_494 }, &settings).unwrap();
        files.write(&Line { level: Level::Error, message: "it \"broke\"".into(), at: 1_796_509_694_495 }, &settings).unwrap();
        let combined = fs::read_to_string(dir.path().join("combined.log")).unwrap();
        let lines: Vec<serde_json::Value> = combined.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["message"], "started");
        assert_eq!(lines[0]["level"], "info");
        assert_eq!(lines[0]["service"], "fragscrape");
        assert_eq!(lines[0]["environment"], "test");
        assert_eq!(lines[0]["timestamp"], "2026-12-05 22:28:14.494");
        let errors = fs::read_to_string(dir.path().join("error.log")).unwrap();
        assert_eq!(errors.lines().count(), 1);
        assert!(errors.contains("it \\\"broke\\\""));
    }

    #[test]
    fn a_full_file_starts_anew_and_only_so_many_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let settings = settings(dir.path(), 300, 3);
        let mut files = Files::open(dir.path()).unwrap();
        for n in 0..40 {
            files.write(&Line { level: Level::Info, message: format!("line {n}"), at: 0 }, &settings).unwrap();
        }
        let mut names: Vec<String> = fs::read_dir(dir.path()).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["combined.1.log", "combined.2.log", "combined.log", "error.log"]);
        for name in ["combined.log", "combined.1.log", "combined.2.log"] {
            assert!(fs::metadata(dir.path().join(name)).unwrap().len() <= 300, "{name}");
        }
        // The newest line is in the current file, the oldest lines are gone
        assert!(fs::read_to_string(dir.path().join("combined.log")).unwrap().contains("line 39"));
        let all: String = names.iter().map(|name| fs::read_to_string(dir.path().join(name)).unwrap()).collect();
        assert!(!all.contains("\"line 0\""));
    }
}
