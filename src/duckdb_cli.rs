//! Runs SQL through the duckdb CLI, one process per query.
//!
//! ddb-rs links no database library. Each query is a run of
//! `duckdb -readonly -safe -no-init -json <file> -c <sql>`:
//!
//! - `-readonly` opens the file read-only, so a statement that writes fails;
//! - `-safe` turns off file system access (`COPY … TO`, `ATTACH`, `read_csv`,
//!   installing extensions), the dot commands that reach outside (`.shell`,
//!   `.output`), and locks the configuration so no statement turns them back on;
//! - `-no-init` skips `~/.duckdbrc`, which could change the output format.
//!
//! A process starts in about ten milliseconds, even on a file of several
//! gigabytes, and runs apart from the others: a query that is no longer
//! wanted is cancelled by killing its process.

use std::fmt;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::query_output::{Flow, MAX_ROW_BYTES, OutputParser, QueryOutput, row_too_long};

/// Why a query gave no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryError {
    /// The CLI could not be started.
    Launch(String),
    /// The query was cancelled before it finished.
    Cancelled,
    /// DuckDB refused or failed the query: its message, as the CLI printed it.
    Database(String),
    /// The CLI printed something ddb-rs cannot read.
    Output(String),
}

impl fmt::Display for QueryError {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        match self {
            QueryError::Launch(message)
            | QueryError::Database(message)
            | QueryError::Output(message) => formatter.write_str(message),
            QueryError::Cancelled => formatter.write_str("cancelled"),
        }
    }
}

impl std::error::Error for QueryError {}

/// The duckdb CLI, bound to one database file.
#[derive(Debug, Clone)]
pub struct DuckdbCli {
    executable: PathBuf,
    database: PathBuf,
}

impl DuckdbCli {
    pub fn new(executable: impl Into<PathBuf>, database: impl Into<PathBuf>) -> DuckdbCli {
        DuckdbCli {
            executable: executable.into(),
            database: database.into(),
        }
    }

    pub fn database(&self) -> &Path {
        &self.database
    }

    /// The arguments every query runs with; see the module documentation.
    fn command(&self, sql: &str) -> Command {
        #[expect(
            clippy::disallowed_methods,
            reason = "the one place a query's process is built, with its read-only flags"
        )]
        let mut command = Command::new(&self.executable);
        command
            .args(["-readonly", "-safe", "-no-init", "-json"])
            .arg(&self.database)
            .arg("-c")
            .arg(sql)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    /// Starts `sql`; the rows past `row_limit` in a result set stop the run.
    pub fn start(&self, sql: &str, row_limit: usize) -> Result<RunningQuery, QueryError> {
        let mut child = self.command(sql).spawn().map_err(|error| {
            let executable = self.executable.display();
            if error.kind() == io::ErrorKind::NotFound {
                QueryError::Launch(format!(
                    "the duckdb CLI was not found ({executable}): install it, or name it with --duckdb"
                ))
            } else {
                QueryError::Launch(format!("cannot start the duckdb CLI ({executable}): {error}"))
            }
        })?;
        let (Some(stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
            // `command` pipes both, so this is a launch that went wrong: the
            // process is stopped and reaped rather than left running unread.
            let _ = child.kill();
            let _ = child.wait();
            return Err(QueryError::Launch(
                "the duckdb CLI started without its output pipes".to_string(),
            ));
        };
        // Read on its own thread, so a long error never fills the pipe while
        // the rows are being read.
        let stderr_reader = thread::spawn(move || read_message(&mut stderr));
        Ok(RunningQuery {
            child: Arc::new(Mutex::new(child)),
            cancelled: Arc::new(AtomicBool::new(false)),
            stdout,
            stderr_reader,
            row_limit,
        })
    }

    /// Runs `sql` to the end on this thread.
    pub fn run(&self, sql: &str, row_limit: usize) -> Result<QueryOutput, QueryError> {
        self.start(sql, row_limit)?.finish()
    }

    /// The CLI's version, as `duckdb -version` prints it: `v1.5.3 (…) hash`.
    pub fn version(&self) -> Result<String, QueryError> {
        #[expect(
            clippy::disallowed_methods,
            reason = "`-version` opens no database, so it needs none of the read-only flags"
        )]
        let output = Command::new(&self.executable)
            .arg("-version")
            .stdin(Stdio::null())
            .output()
            .map_err(|error| QueryError::Launch(format!("cannot start the duckdb CLI: {error}")))?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }
}

/// The most of the CLI's error message ddb-rs keeps.
const MAX_MESSAGE_BYTES: usize = 64 << 10;

/// The longest line of output ddb-rs reads: a row of [`MAX_ROW_BYTES`] and
/// what frames it on its line, a `[` before it, a `,` or `]` and a `\r`
/// after it, so that the parser's count of the row alone decides.
const MAX_LINE_BYTES: usize = MAX_ROW_BYTES + 3;

/// Reads the next line of the CLI's output into `buffer`, without its line
/// end; `None` at the end of the output. It reads no more than
/// [`MAX_LINE_BYTES`] of a line: past that, or on a byte that is not UTF-8,
/// the line is an error.
fn read_line<'buffer>(
    reader: &mut impl BufRead,
    buffer: &'buffer mut Vec<u8>,
) -> Result<Option<&'buffer str>, String> {
    buffer.clear();
    let read = reader
        .take(MAX_LINE_BYTES as u64 + 1)
        .read_until(b'\n', buffer)
        .map_err(|error| format!("cannot read the duckdb CLI's output: {error}"))?;
    if read == 0 {
        return Ok(None);
    }
    if buffer.last() == Some(&b'\n') {
        buffer.pop();
    } else if buffer.len() > MAX_LINE_BYTES {
        return Err(row_too_long());
    }
    std::str::from_utf8(buffer)
        .map(Some)
        .map_err(|error| format!("cannot read the duckdb CLI's output: {error}"))
}

/// How the reading of the CLI's output ended.
#[derive(Debug, PartialEq, Eq)]
enum Reading {
    /// At the end of the output, which held whole results.
    Ended,
    /// At the row limit, with rows still to come.
    LimitReached,
    /// On output that cannot be read: the message says why.
    Failed(String),
}

/// Reads the CLI's output into `parser` until it ends, the row limit stops
/// it, or a line cannot be read. Returning closes `stdout`, so a CLI still
/// writing learns that nothing reads it before it is killed.
fn read_output(stdout: ChildStdout, parser: &mut OutputParser) -> Reading {
    let mut reader = BufReader::new(stdout);
    let mut buffer = Vec::new();
    loop {
        let line = match read_line(&mut reader, &mut buffer) {
            Ok(Some(line)) => line,
            Ok(None) => {
                return parser
                    .end()
                    .map_or_else(Reading::Failed, |()| Reading::Ended);
            }
            Err(error) => return Reading::Failed(error),
        };
        match parser.feed_line(line) {
            Ok(Flow::Continue) => {}
            Ok(Flow::LimitReached) => return Reading::LimitReached,
            Err(error) => return Reading::Failed(error),
        }
    }
}

/// The CLI's error message: its first [`MAX_MESSAGE_BYTES`], ending in `…`
/// when there was more. The rest is read and dropped, so the CLI never waits
/// on a full pipe. Read as bytes: one that is not UTF-8 costs a character of
/// the message, not the whole of it.
fn read_message(stderr: &mut impl Read) -> String {
    let mut bytes = Vec::new();
    let _ = stderr
        .take(MAX_MESSAGE_BYTES as u64)
        .read_to_end(&mut bytes);
    let more = io::copy(stderr, &mut io::sink()).is_ok_and(|rest| rest > 0);
    if more {
        // The cut can fall inside a character: its first bytes go too.
        let incomplete = bytes
            .utf8_chunks()
            .last()
            .map_or(0, |chunk| chunk.invalid().len());
        bytes.truncate(bytes.len() - incomplete);
    }
    let mut message = String::from_utf8_lossy(&bytes).into_owned();
    if more {
        message.push('…');
    }
    message
}

/// The query's process, even when a thread panicked while holding it: the
/// panic leaves nothing half done in a `Child`, and the process must still be
/// killed and waited for.
fn lock(child: &Mutex<Child>) -> MutexGuard<'_, Child> {
    child.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits for the query's process to end, taking its lock only to look, so
/// that a cancel, which takes it to kill, never waits behind the process.
/// The pause between looks grows from 1 to 20 milliseconds: a CLI whose
/// output has ended is usually gone by the first or second look.
fn wait_for(child: &Mutex<Child>) -> io::Result<ExitStatus> {
    let mut pause = Duration::from_millis(1);
    loop {
        let status = lock(child).try_wait()?;
        if let Some(status) = status {
            return Ok(status);
        }
        thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(20));
    }
}

/// Stops a running query from another thread.
#[derive(Debug, Clone)]
pub struct CancelHandle {
    child: Arc<Mutex<Child>>,
    cancelled: Arc<AtomicBool>,
}

impl CancelHandle {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let _ = lock(&self.child).kill();
    }
}

/// A query whose process is running.
#[derive(Debug)]
pub struct RunningQuery {
    child: Arc<Mutex<Child>>,
    cancelled: Arc<AtomicBool>,
    stdout: ChildStdout,
    stderr_reader: JoinHandle<String>,
    row_limit: usize,
}

impl RunningQuery {
    pub fn cancel_handle(&self) -> CancelHandle {
        CancelHandle {
            child: Arc::clone(&self.child),
            cancelled: Arc::clone(&self.cancelled),
        }
    }

    /// Reads the output to its end, or to the row limit, and waits for the
    /// process.
    pub fn finish(self) -> Result<QueryOutput, QueryError> {
        let mut parser = OutputParser::new(self.row_limit);
        let reading = read_output(self.stdout, &mut parser);
        if reading != Reading::Ended {
            let _ = lock(&self.child).kill();
        }
        let status = wait_for(&self.child);
        let stderr = self.stderr_reader.join().unwrap_or_default();
        if self.cancelled.load(Ordering::SeqCst) {
            return Err(QueryError::Cancelled);
        }
        // Before the exit status: reading stopped here and killed the process,
        // so its status says nothing about the query. The kill writes nothing
        // to stderr: a message there is the CLI's own, and explains the output.
        if let Reading::Failed(error) = reading {
            let message = stderr.trim();
            return Err(if message.is_empty() {
                QueryError::Output(error)
            } else {
                QueryError::Database(message.to_string())
            });
        }
        if reading == Reading::LimitReached {
            return Ok(parser.finish());
        }
        let succeeded = status.map(|status| status.success()).unwrap_or(false);
        if !succeeded {
            let message = stderr.trim();
            return Err(QueryError::Database(if message.is_empty() {
                "the duckdb CLI stopped without a message".to_string()
            } else {
                message.to_string()
            }));
        }
        Ok(parser.finish())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    use super::*;

    /// Poisons the lock on the query's process, as a thread panicking while
    /// it holds the lock would.
    fn poison(child: &Arc<Mutex<Child>>) {
        let holder = Arc::clone(child);
        let _ = thread::spawn(move || {
            let _guard = holder.lock();
            panic!("a thread panics while it holds the lock");
        })
        .join();
        assert!(child.is_poisoned());
    }

    /// A program standing in for the CLI: a shell script that ignores its
    /// arguments, in a folder removed on drop.
    fn stand_in(script: &str) -> (tempfile::TempDir, DuckdbCli) {
        let folder = tempfile::tempdir().unwrap();
        let executable = folder.path().join("stand-in-duckdb");
        std::fs::write(&executable, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cli = DuckdbCli::new(executable, folder.path().join("unused.duckdb"));
        (folder, cli)
    }

    #[test]
    fn a_message_cut_inside_a_character_drops_the_half_character() {
        let mut text = vec![b'a'; MAX_MESSAGE_BYTES - 1];
        text.extend_from_slice("é and more".as_bytes());
        let message = read_message(&mut io::Cursor::new(text));
        assert!(
            message.ends_with("a…"),
            "ends with {:?}",
            &message[message.len() - 8..]
        );
        assert_eq!(message.len(), MAX_MESSAGE_BYTES - 1 + '…'.len_utf8());
    }

    #[test]
    fn a_line_of_exactly_the_longest_length_still_reads() {
        let mut text = vec![b'a'; MAX_LINE_BYTES];
        text.extend_from_slice(b"\nnext");
        let mut reader = io::Cursor::new(text);
        let mut buffer = Vec::new();
        let line = read_line(&mut reader, &mut buffer).unwrap().unwrap();
        assert_eq!(line.len(), MAX_LINE_BYTES);
        assert_eq!(read_line(&mut reader, &mut buffer), Ok(Some("next")));
        assert_eq!(read_line(&mut reader, &mut buffer), Ok(None));

        let mut reader = io::Cursor::new(vec![b'a'; MAX_LINE_BYTES + 1]);
        assert!(read_line(&mut reader, &mut buffer).is_err());
    }

    #[test]
    fn a_query_can_be_cancelled_while_its_process_is_waited_for() {
        let (_folder, cli) = stand_in("exec sleep 60");
        let running = cli.start("SELECT 1", usize::MAX).unwrap();
        let child = Arc::clone(&running.child);
        let waiter = {
            let child = Arc::clone(&child);
            thread::spawn(move || wait_for(&child))
        };
        // Let the waiter start: a lock held for the whole wait shows as held
        // at once, while one taken only to look shows free for the second.
        let deadline = Instant::now() + Duration::from_secs(1);
        while child.try_lock().is_ok() && Instant::now() < deadline {
            thread::yield_now();
        }
        // Cancelling, as the interface thread does, takes the lock to kill.
        let (sender, receiver) = std::sync::mpsc::channel();
        let handle = running.cancel_handle();
        thread::spawn(move || {
            handle.cancel();
            let _ = sender.send(());
        });
        assert!(
            receiver.recv_timeout(Duration::from_secs(5)).is_ok(),
            "cancelling waited for the process to end"
        );
        assert!(waiter.join().unwrap().is_ok());
    }

    #[test]
    fn a_poisoned_lock_still_waits_for_the_process() {
        // `true` ignores its arguments and exits at once, printing nothing.
        let running = DuckdbCli::new("true", "unused.duckdb")
            .start("SELECT 1", usize::MAX)
            .unwrap();
        poison(&running.child);
        assert_eq!(running.finish(), Ok(QueryOutput::default()));
    }

    #[test]
    fn a_poisoned_lock_still_lets_a_query_be_cancelled() {
        let (_folder, cli) = stand_in("exec sleep 60");
        let running = cli.start("SELECT 1", usize::MAX).unwrap();
        let child = Arc::clone(&running.child);
        poison(&child);
        running.cancel_handle().cancel();
        let deadline = Instant::now() + Duration::from_secs(10);
        let ended = loop {
            let ended = lock(&child).try_wait().unwrap().is_some();
            if ended || Instant::now() > deadline {
                break ended;
            }
            thread::yield_now();
        };
        assert!(ended, "the cancelled process still runs");
        assert_eq!(running.finish(), Err(QueryError::Cancelled));
    }

    #[test]
    fn a_poisoned_lock_still_stops_a_query_whose_output_cannot_be_read() {
        // A line that is not JSON, then the stand-in waits a minute: only the
        // kill that follows a refused line ends it sooner.
        let (_folder, cli) = stand_in("echo 'not json'\nexec sleep 60");
        let running = cli.start("SELECT 1", usize::MAX).unwrap();
        poison(&running.child);
        let started = Instant::now();
        let result = running.finish();
        assert!(
            matches!(&result, Err(QueryError::Output(message)) if message.contains("not json")),
            "result: {result:?}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the process was waited for, not killed"
        );
    }
}
