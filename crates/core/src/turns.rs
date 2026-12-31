//! Lets a few of the same kind of work go at the same time.
//!
//! For each solver the engine reads a plan's whole HDF in a process of its own, and the map reads
//! whole meshes. A click on every plan of a list would start dozens of them, which slows them all and
//! whatever else runs.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError, Weak};

/// Engine processes that look at plans.
pub static LOOKS: Line = Line::new(4);

/// Files that are read for the map. The second one is there so that a plan does not have to wait for
/// the one the user has just gone past.
pub static MAPS: Line = Line::new(2);

/// Files that are read for a geometry table. Only what was asked for last is waited for.
pub static TABLES: Line = Line::new(1);

struct State {
    going: usize,
    /// How many wait that go before the others.
    first: usize,
}

pub struct Line {
    pub at_once: usize,
    state: Mutex<State>,
    moved: Condvar,
}

/// One of those that may go. The next one goes when this is dropped.
pub struct Turn(&'static Line);

impl Line {
    const fn new(at_once: usize) -> Self {
        Self {
            at_once,
            state: Mutex::new(State { going: 0, first: 0 }),
            moved: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for a turn, `first` before the others. `wanted` belongs to whoever asked: once that is
    /// gone, there is no turn.
    pub fn turn(&'static self, first: bool, wanted: &Weak<()>) -> Option<Turn> {
        let mut state = self.state();
        state.first += usize::from(first);
        let turn = loop {
            if wanted.strong_count() == 0 {
                break None;
            }
            if state.going < self.at_once && (first || state.first == 0) {
                state.going += 1;
                break Some(Turn(self));
            }
            let moved = self.moved.wait(state);
            state = moved.unwrap_or_else(PoisonError::into_inner);
        };
        state.first -= usize::from(first);
        // One that went before the others, or gave up, lets them look again.
        self.moved.notify_all();
        turn
    }

    /// Sends those home at once that wait for nobody any more.
    pub fn look_again(&self) {
        // One that has just looked waits as soon as this can be had.
        drop(self.state());
        self.moved.notify_all();
    }

    /// How many wait for a turn before the others.
    pub fn first(&self) -> usize {
        self.state().first
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.state().going -= 1;
        self.0.moved.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn a_few_go_at_once_the_first_ones_first_and_those_given_up_never() {
        static LINE: Line = Line::new(3);
        let count = Arc::new(());
        let mut held: Vec<Turn> = (0..LINE.at_once)
            .map(|_| LINE.turn(false, &Arc::downgrade(&count)).unwrap())
            .collect();

        let (send, went) = channel();
        let ask = |name: &'static str, first: bool| {
            let wanted = Arc::new(());
            let (waiting, send) = (Arc::downgrade(&wanted), send.clone());
            std::thread::spawn(move || {
                let turn = LINE.turn(first, &waiting);
                send.send((name, turn.is_some())).unwrap();
                // Kept until the test has seen it.
                std::thread::sleep(Duration::from_millis(50));
            });
            wanted
        };
        let _later = ask("later", false);
        let given_up = ask("given up", false);
        std::thread::sleep(Duration::from_millis(50));
        let _first = ask("first", true);
        while LINE.first() == 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(went.try_recv().is_err(), "more go than may");
        drop(given_up);
        held.pop();
        let mut order: Vec<_> = (0..3).map(|_| went.recv().unwrap()).collect();
        order.retain(|(name, gone)| *gone || *name != "given up");
        assert_eq!(order, [("first", true), ("later", true)]);
    }

    #[test]
    fn those_given_up_go_home_while_another_one_is_still_going() {
        static LINE: Line = Line::new(1);
        let count = Arc::new(());
        let _held = LINE.turn(false, &Arc::downgrade(&count)).unwrap();
        let (send, went) = channel();
        for _ in 0..20 {
            let (wanted, send) = (Arc::new(()), send.clone());
            let waiting = Arc::downgrade(&wanted);
            std::thread::spawn(move || send.send(LINE.turn(false, &waiting).is_some()));
            std::thread::sleep(Duration::from_millis(5));
            drop(wanted);
            LINE.look_again();
            assert_eq!(went.recv_timeout(Duration::from_secs(10)), Ok(false));
        }
    }
}
