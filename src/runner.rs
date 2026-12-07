//! Runs queries in the background, one slot per thing the screen shows.
//!
//! Each slot (the selected relation's details, its row count, the data page,
//! the summary, the SQL view's query) holds at most one running query. A new
//! query in a slot cancels the one before it, and a result that arrives for a
//! query no longer current is dropped, so the screen only ever shows the
//! answer to the latest question.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use crate::duckdb_cli::{CancelHandle, DuckdbCli, QueryError};
use crate::query_output::QueryOutput;

/// What a query is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    Details,
    Count,
    Page,
    Summary,
    Query,
}

/// A finished query.
#[derive(Debug)]
pub struct Completion {
    pub slot: Slot,
    pub elapsed: Duration,
    pub result: Result<QueryOutput, QueryError>,
}

struct Ticketed {
    ticket: u64,
    completion: Completion,
}

struct Running {
    ticket: u64,
    cancel: Option<CancelHandle>,
    started: Instant,
}

pub struct Runner {
    cli: Arc<DuckdbCli>,
    sender: Sender<Ticketed>,
    receiver: Receiver<Ticketed>,
    running: HashMap<Slot, Running>,
    next_ticket: u64,
}

impl Runner {
    pub fn new(cli: DuckdbCli) -> Runner {
        let (sender, receiver) = mpsc::channel();
        Runner {
            cli: Arc::new(cli),
            sender,
            receiver,
            running: HashMap::new(),
            next_ticket: 0,
        }
    }

    pub fn cli(&self) -> &DuckdbCli {
        &self.cli
    }

    /// Starts `sql` in `slot`, cancelling what ran there.
    pub fn submit(&mut self, slot: Slot, sql: String, row_limit: usize) {
        self.cancel(slot);
        self.next_ticket += 1;
        let ticket = self.next_ticket;
        let started = Instant::now();
        let sender = self.sender.clone();
        match self.cli.start(&sql, row_limit) {
            Ok(query) => {
                let cancel = query.cancel_handle();
                thread::spawn(move || {
                    let result = query.finish();
                    let completion = Completion {
                        slot,
                        elapsed: started.elapsed(),
                        result,
                    };
                    let _ = sender.send(Ticketed { ticket, completion });
                });
                self.running.insert(
                    slot,
                    Running {
                        ticket,
                        cancel: Some(cancel),
                        started,
                    },
                );
            }
            Err(error) => {
                let completion = Completion {
                    slot,
                    elapsed: started.elapsed(),
                    result: Err(error),
                };
                let _ = sender.send(Ticketed { ticket, completion });
                self.running.insert(
                    slot,
                    Running {
                        ticket,
                        cancel: None,
                        started,
                    },
                );
            }
        }
    }

    /// Stops the query running in `slot`, if any; its result never arrives.
    pub fn cancel(&mut self, slot: Slot) {
        if let Some(running) = self.running.remove(&slot)
            && let Some(cancel) = running.cancel
        {
            cancel.cancel();
        }
    }

    pub fn cancel_all(&mut self) {
        let slots: Vec<Slot> = self.running.keys().copied().collect();
        for slot in slots {
            self.cancel(slot);
        }
    }

    pub fn is_running(&self, slot: Slot) -> bool {
        self.running.contains_key(&slot)
    }

    pub fn any_running(&self) -> bool {
        !self.running.is_empty()
    }

    /// How long the query in `slot` has been running.
    pub fn running_for(&self, slot: Slot) -> Option<Duration> {
        self.running
            .get(&slot)
            .map(|running| running.started.elapsed())
    }

    /// The queries finished since the last call, current ones only.
    pub fn poll(&mut self) -> Vec<Completion> {
        let mut completions = Vec::new();
        while let Ok(ticketed) = self.receiver.try_recv() {
            let slot = ticketed.completion.slot;
            let current = self
                .running
                .get(&slot)
                .is_some_and(|running| running.ticket == ticketed.ticket);
            if current {
                self.running.remove(&slot);
                completions.push(ticketed.completion);
            }
        }
        completions
    }
}
