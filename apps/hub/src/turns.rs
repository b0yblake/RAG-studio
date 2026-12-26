//! Whose search runs next (L13-T02). A search costs the Hub real work, so
//! only a few run at a time, the others wait in one short line, and nobody
//! gets more than their share of either: a client that sends questions
//! without waiting for the answers fills its own places, not the Hub.
//!
//! A search takes a turn before it embeds its question. While it waits for
//! the reranker it does no work of its own, so it steps aside and the next
//! one starts; it still counts for its person until it is answered.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::oneshot;

/// Searches of one person that run at the same time: two windows, or two
/// helpers of one AI.
pub const RUNNING_EACH: usize = 2;
/// Searches of one person that wait for their turn.
pub const WAITING_EACH: usize = 6;
/// Searches that wait, of everyone.
pub const WAITING: usize = 32;
/// The longest wait. A search that waited so long would answer someone who
/// has given up.
pub const LONGEST_WAIT: Duration = Duration::from_secs(3);

/// How long a search may wait and work.
#[derive(Debug, Clone, Copy)]
pub struct SearchLimits {
    /// For its turn.
    pub wait: Duration,
    /// Once it has its turn, the reranker included.
    pub work: Duration,
}

impl Default for SearchLimits {
    fn default() -> Self {
        Self {
            wait: LONGEST_WAIT,
            work: crate::stop::LONGEST_SEARCH,
        }
    }
}

/// Searches that run at the same time: half the logical cores, so that the
/// models, the publish worker and small reads get theirs.
fn places() -> usize {
    std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(2, 8))
}

/// Why a search did not get a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The person has too many searches open already.
    TooMany,
    /// The line is full, or did not move in time.
    Busy,
}

#[derive(Debug, Default, Clone, Copy)]
struct Person {
    running: usize,
    waiting: usize,
}

struct Waiter {
    id: u64,
    who: String,
    go: oneshot::Sender<Turn>,
}

struct Line {
    free: usize,
    next_id: u64,
    people: HashMap<String, Person>,
    waiters: VecDeque<Waiter>,
}

impl Line {
    fn person(&mut self, who: &str) -> &mut Person {
        self.people.entry(who.to_owned()).or_default()
    }

    fn forget(&mut self, who: &str) {
        if self
            .people
            .get(who)
            .is_some_and(|p| p.running + p.waiting == 0)
        {
            self.people.remove(who);
        }
    }
}

pub struct Turns {
    line: Mutex<Line>,
}

impl Default for Turns {
    fn default() -> Self {
        Self::new(places())
    }
}

impl Turns {
    pub fn new(places: usize) -> Self {
        Self {
            line: Mutex::new(Line {
                free: places,
                next_id: 0,
                people: HashMap::new(),
                waiters: VecDeque::new(),
            }),
        }
    }

    fn line(&self) -> MutexGuard<'_, Line> {
        self.line.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Blocks while searches run or wait, for `longest` at most.
    pub fn stand_back(&self, longest: Duration) {
        let until = Instant::now() + longest;
        while !self.line().people.is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Searches running or waiting now.
    #[cfg(debug_assertions)]
    pub fn open(&self) -> usize {
        let line = self.line();
        line.people.values().map(|p| p.running + p.waiting).sum()
    }

    /// Searches waiting now.
    #[cfg(test)]
    fn waiting(&self) -> usize {
        self.line().waiters.len()
    }

    /// A turn for a search of `who`, at once or after waiting at most
    /// `longest`. Giving up the wait (the client left) leaves the line.
    pub async fn take(self: &Arc<Self>, who: &str, longest: Duration) -> Result<Turn, Refused> {
        let (id, mut called) = {
            let mut line = self.line();
            let person = *line.person(who);
            if line.free > 0 && person.running < RUNNING_EACH {
                line.free -= 1;
                line.person(who).running += 1;
                return Ok(self.turn(who));
            }
            let refused = if person.waiting >= WAITING_EACH {
                Some(Refused::TooMany)
            } else if line.waiters.len() >= WAITING {
                Some(Refused::Busy)
            } else {
                None
            };
            if let Some(refused) = refused {
                line.forget(who);
                return Err(refused);
            }
            let (go, called) = oneshot::channel();
            let id = line.next_id;
            line.next_id += 1;
            line.person(who).waiting += 1;
            line.waiters.push_back(Waiter {
                id,
                who: who.to_owned(),
                go,
            });
            (id, called)
        };
        let _place = InLine { turns: self, id };
        match tokio::time::timeout(longest, &mut called).await {
            Ok(Ok(turn)) => Ok(turn),
            _ => Err(Refused::Busy),
        }
    }

    fn turn(self: &Arc<Self>, who: &str) -> Turn {
        Turn {
            turns: Arc::clone(self),
            who: who.to_owned(),
            place: Mutex::new(true),
        }
    }

    /// Calls the first in line who may run, while there is a place. People
    /// with [`RUNNING_EACH`] running are passed over, not sent away.
    fn call_next(self: &Arc<Self>) {
        loop {
            let (go, turn) = {
                let mut line = self.line();
                if line.free == 0 {
                    return;
                }
                let next = line.waiters.iter().position(|w| {
                    line.people
                        .get(&w.who)
                        .is_none_or(|p| p.running < RUNNING_EACH)
                });
                let Some(waiter) = next.and_then(|at| line.waiters.remove(at)) else {
                    return;
                };
                line.free -= 1;
                let person = line.person(&waiter.who);
                person.waiting -= 1;
                person.running += 1;
                (waiter.go, self.turn(&waiter.who))
            };
            // Outside the lock: a turn nobody waits for any more is dropped
            // here, and gives its place back.
            let _ = go.send(turn);
        }
    }
}

/// Takes a waiter that gave up out of the line.
struct InLine<'a> {
    turns: &'a Turns,
    id: u64,
}

impl Drop for InLine<'_> {
    fn drop(&mut self) {
        let mut line = self.turns.line();
        let at = line.waiters.iter().position(|w| w.id == self.id);
        if let Some(waiter) = at.and_then(|at| line.waiters.remove(at)) {
            line.person(&waiter.who).waiting -= 1;
            line.forget(&waiter.who);
        }
    }
}

/// The right to run one search; ends when dropped.
pub struct Turn {
    turns: Arc<Turns>,
    who: String,
    /// Whether it still holds one of the places.
    place: Mutex<bool>,
}

impl Turn {
    /// Lets the next search start while this one only waits.
    pub fn step_aside(&self) {
        let held = std::mem::take(&mut *self.place.lock().unwrap_or_else(PoisonError::into_inner));
        if held {
            self.turns.line().free += 1;
            self.turns.call_next();
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let held = std::mem::take(&mut *self.place.lock().unwrap_or_else(PoisonError::into_inner));
        {
            let mut line = self.turns.line();
            line.free += usize::from(held);
            line.person(&self.who).running -= 1;
            line.forget(&self.who);
        }
        self.turns.call_next();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(20);

    /// Starts a wait and lets it reach the line.
    async fn queue(
        turns: &Arc<Turns>,
        who: &'static str,
    ) -> tokio::task::JoinHandle<Result<Turn, Refused>> {
        let mine = Arc::clone(turns);
        let before = turns.waiting();
        let task = tokio::spawn(async move { mine.take(who, LONG).await });
        while turns.waiting() == before && !task.is_finished() {
            tokio::task::yield_now().await;
        }
        task
    }

    fn empty(turns: &Turns, places: usize) -> bool {
        let line = turns.line();
        line.free == places && line.people.is_empty() && line.waiters.is_empty()
    }

    #[tokio::test]
    async fn one_person_never_takes_every_place() {
        let turns = Arc::new(Turns::new(3));
        let a1 = turns.take("a", LONG).await.expect("first");
        let _a2 = turns.take("a", LONG).await.expect("second");
        // A third of the same person waits although a place is free, and a
        // question of someone else goes past it.
        let a3 = queue(&turns, "a").await;
        assert_eq!(turns.waiting(), 1);
        let b = turns.take("b", LONG).await.expect("another person");
        drop(b);
        assert_eq!(turns.waiting(), 1, "a place alone does not help a");
        drop(a1);
        let a3 = a3.await.expect("task").expect("their turn");
        drop((a3, _a2));
        assert!(empty(&turns, 3));
    }

    #[tokio::test]
    async fn the_line_is_first_come_and_bounded_for_each_and_for_all() {
        let turns = Arc::new(Turns::new(1));
        let running = turns.take("a", LONG).await.expect("first");
        let mut waiting = Vec::new();
        for _ in 0..WAITING_EACH {
            waiting.push(queue(&turns, "a").await);
        }
        assert_eq!(
            turns.take("a", LONG).await.err(),
            Some(Refused::TooMany),
            "their own line is full"
        );
        let people = [
            "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n",
        ];
        for n in 0..WAITING - WAITING_EACH {
            waiting.push(queue(&turns, people[n % people.len()]).await);
        }
        assert_eq!(turns.waiting(), WAITING);
        assert_eq!(turns.take("z", LONG).await.err(), Some(Refused::Busy));
        // Whoever came first is called first.
        drop(running);
        for task in waiting {
            drop(task.await.expect("task").expect("turn"));
        }
        assert!(empty(&turns, 1));
    }

    #[tokio::test]
    async fn waiting_ends_in_time_and_leaving_the_line_leaves_nothing_behind() {
        let turns = Arc::new(Turns::new(1));
        let running = turns.take("a", LONG).await.expect("first");
        let late = turns.take("b", Duration::from_millis(20)).await;
        assert_eq!(late.err(), Some(Refused::Busy));
        assert_eq!(turns.waiting(), 0);
        // A client that leaves is not called.
        let gone = queue(&turns, "b").await;
        gone.abort();
        let _ = gone.await;
        let next = queue(&turns, "c").await;
        drop(running);
        drop(next.await.expect("task").expect("turn"));
        assert!(empty(&turns, 1));
    }

    #[tokio::test]
    async fn stepping_aside_lets_the_next_start_but_still_counts() {
        let turns = Arc::new(Turns::new(1));
        let a1 = turns.take("a", LONG).await.expect("first");
        let a2 = queue(&turns, "a").await;
        let a3 = queue(&turns, "a").await;
        let b = queue(&turns, "b").await;
        a1.step_aside();
        a1.step_aside();
        let a2 = a2.await.expect("task").expect("turn");
        a2.step_aside();
        // Two of a are not answered yet: b goes before the third.
        let b = b.await.expect("task").expect("turn");
        assert!(!a3.is_finished());
        drop((b, a1));
        drop((a3.await.expect("task").expect("turn"), a2));
        assert!(empty(&turns, 1));
    }
}
