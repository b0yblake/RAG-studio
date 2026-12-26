//! Ending a search nobody waits for any more (L13-T02): the client left, or
//! it ran longer than any answer is worth. What runs off the async workers
//! does not end by itself when the request does, so it is told to.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rag_store::rusqlite::{Connection, InterruptHandle};

/// The longest a search may take, waiting included. A search takes a
/// fraction of it; one that reaches it is stuck behind something else.
pub const LONGEST_SEARCH: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Told {
    stopped: bool,
    query: Option<InterruptHandle>,
}

/// Tells the work of one search to stop.
#[derive(Clone, Default)]
pub struct Stop(Arc<Mutex<Told>>);

impl Stop {
    fn told(&self) -> MutexGuard<'_, Told> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn stopped(&self) -> bool {
        self.told().stopped
    }

    /// From now on a stop also ends the query running on `conn`. False when
    /// it was told to stop already: do not begin.
    pub fn also_ends(&self, conn: &Connection) -> bool {
        let mut told = self.told();
        told.query = Some(conn.get_interrupt_handle());
        !told.stopped
    }

    fn stop(&self) {
        let mut told = self.told();
        told.stopped = true;
        if let Some(query) = &told.query {
            query.interrupt();
        }
    }
}

/// Stops the search when it goes: with the request it belongs to. After a
/// finished search there is nothing left to stop.
pub struct Waiting(pub Stop);

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    const ENDLESS: &str = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n)
                           SELECT count(*) FROM n";

    #[test]
    fn a_query_ends_when_nobody_waits_for_it() {
        let stop = Stop::default();
        let waiting = Waiting(stop.clone());
        let query = std::thread::spawn({
            let stop = stop.clone();
            move || {
                let conn = Connection::open_in_memory().expect("open");
                assert!(stop.also_ends(&conn));
                conn.query_row(ENDLESS, [], |r| r.get::<_, i64>(0))
            }
        });
        let since = Instant::now();
        while stop.told().query.is_none() {
            std::thread::yield_now();
        }
        std::thread::sleep(Duration::from_millis(50));
        assert!(!query.is_finished());
        drop(waiting);
        assert!(query.join().expect("thread").is_err());
        assert!(since.elapsed() < Duration::from_secs(10));
        // One that has not begun does not begin.
        let conn = Connection::open_in_memory().expect("open");
        assert!(!stop.also_ends(&conn));
        assert!(stop.stopped());
    }
}
