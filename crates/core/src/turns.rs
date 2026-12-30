//! Lets a few looks at plans go at the same time.
//!
//! For each solver the engine reads a plan's whole HDF in a process of its own. A click on every
//! plan of a list would start dozens of them, which slows them all and whatever else runs.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, PoisonError, Weak};

/// Engine processes that look at plans at the same time.
pub const AT_ONCE: usize = 4;

struct Line {
    going: usize,
    /// How many wait that go before the others.
    first: usize,
}

static LINE: Mutex<Line> = Mutex::new(Line { going: 0, first: 0 });
static MOVED: Condvar = Condvar::new();

/// One of those that may go. The next one goes when this is dropped.
#[derive(Debug)]
pub struct Turn(());

/// Waits for a turn, `first` before the others. `waiting` belongs to whoever asked and counts what it
/// still has to wait for: this takes one off, or gives `None` once that count is gone.
pub fn turn(first: bool, waiting: &Weak<AtomicUsize>) -> Option<Turn> {
    let mut line = LINE.lock().unwrap_or_else(PoisonError::into_inner);
    line.first += usize::from(first);
    let turn = loop {
        let Some(waiting) = waiting.upgrade() else {
            break None;
        };
        if line.going < AT_ONCE && (first || line.first == 0) {
            line.going += 1;
            waiting.fetch_sub(1, Ordering::Relaxed);
            break Some(Turn(()));
        }
        drop(waiting);
        line = MOVED.wait(line).unwrap_or_else(PoisonError::into_inner);
    };
    line.first -= usize::from(first);
    // One that went before the others, or gave up, lets them look again.
    MOVED.notify_all();
    turn
}

/// How many wait for a turn before the others.
pub fn first_in_line() -> usize {
    LINE.lock().unwrap_or_else(PoisonError::into_inner).first
}

impl Drop for Turn {
    fn drop(&mut self) {
        LINE.lock().unwrap_or_else(PoisonError::into_inner).going -= 1;
        MOVED.notify_all();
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
        let count = Arc::new(AtomicUsize::new(AT_ONCE));
        let mut held: Vec<Turn> = (0..AT_ONCE)
            .map(|_| turn(false, &Arc::downgrade(&count)).unwrap())
            .collect();
        assert_eq!(count.load(Ordering::Relaxed), 0);

        let (send, went) = channel();
        let ask = |name: &'static str, first: bool| {
            let wanted = Arc::new(AtomicUsize::new(1));
            let (waiting, send) = (Arc::downgrade(&wanted), send.clone());
            std::thread::spawn(move || {
                let turn = turn(first, &waiting);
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
        while first_in_line() == 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(went.try_recv().is_err(), "more go than may");
        drop(given_up);
        held.pop();
        let mut order: Vec<_> = (0..3).map(|_| went.recv().unwrap()).collect();
        order.retain(|(name, gone)| *gone || *name != "given up");
        assert_eq!(order, [("first", true), ("later", true)]);
    }
}
