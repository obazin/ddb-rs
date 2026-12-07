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
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use crate::query_output::{Flow, OutputParser, QueryOutput};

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
        // the rows are being read. Read as bytes: a byte that is not UTF-8
        // costs one character of the message, not the whole of it.
        let stderr_reader = thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        });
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

/// The query's process, even when a thread panicked while holding it: the
/// panic leaves nothing half done in a `Child`, and the process must still be
/// killed and waited for.
fn lock(child: &Mutex<Child>) -> MutexGuard<'_, Child> {
    child.lock().unwrap_or_else(PoisonError::into_inner)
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
        let mut output_error = None;
        let mut reached_limit = false;
        for line in BufReader::new(self.stdout).lines() {
            let line = match line {
                Ok(line) => line,
                Err(error) => {
                    output_error = Some(format!("cannot read the duckdb CLI's output: {error}"));
                    break;
                }
            };
            match parser.feed_line(&line) {
                Ok(Flow::Continue) => {}
                Ok(Flow::LimitReached) => {
                    reached_limit = true;
                    break;
                }
                Err(error) => {
                    output_error = Some(error);
                    break;
                }
            }
        }
        if reached_limit || output_error.is_some() {
            let _ = lock(&self.child).kill();
        }
        let status = lock(&self.child).wait();
        let stderr = self.stderr_reader.join().unwrap_or_default();
        if self.cancelled.load(Ordering::SeqCst) {
            return Err(QueryError::Cancelled);
        }
        // Before the exit status: reading stopped here and killed the process,
        // so its status says nothing about the query. The kill writes nothing
        // to stderr: a message there is the CLI's own, and explains the output.
        if let Some(error) = output_error {
            let message = stderr.trim();
            return Err(if message.is_empty() {
                QueryError::Output(error)
            } else {
                QueryError::Database(message.to_string())
            });
        }
        if reached_limit {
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
