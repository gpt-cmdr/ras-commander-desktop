//! Counting the differences of a row.

use super::{Differences, Largest, Moment, Numbers, Place};

/// What is found at a place, at one time or at its highest.
pub(super) enum Seen {
    DryInBoth,
    TooShallow,
    Values([f64; 2]),
}

/// The water surfaces of a cell. Where only one is dry, its ground counts.
pub(super) fn levels(levels: [f64; 2], ground: f64) -> Seen {
    if levels.iter().any(|l| !l.is_finite()) {
        Seen::Values(levels)
    } else if levels.iter().all(|l| *l <= ground) {
        Seen::DryInBoth
    } else {
        Seen::Values(levels.map(|l| l.max(ground)))
    }
}

/// Counts the differences of a row.
pub(super) struct Tally {
    row: Differences,
    sum: f64,
    places: Vec<bool>,
    /// The largest sizes, enough of them to find the one at 99 %. All would fill the memory.
    sizes: Vec<f64>,
    enough: usize,
    /// No size up to this one is needed any more.
    passed: f64,
}

impl Tally {
    pub(super) fn new(places: usize, times: usize) -> Self {
        Self {
            row: Differences::default(),
            sum: 0.0,
            places: vec![false; places],
            sizes: Vec::new(),
            enough: places * times / 100 + 1,
            passed: -1.0,
        }
    }

    pub(super) fn see(&mut self, place: usize, seen: Seen, ms: [Option<i64>; 2], tolerance: f64) {
        let values = match seen {
            Seen::DryInBoth => return self.row.dry_in_both += 1,
            Seen::TooShallow => return self.row.too_shallow += 1,
            Seen::Values(values) => values,
        };
        match values.map(f64::is_finite) {
            [true, true] => {}
            [false, false] => return self.row.missing_in_both += 1,
            [first, _] => return self.row.missing[usize::from(first)] += 1,
        }
        let difference = values[1] - values[0];
        let size = difference.abs();
        self.row.values += 1;
        self.row.equal += u64::from(size == 0.0);
        if size <= tolerance {
            self.row.inside += 1;
        } else {
            self.row.outside += 1;
        }
        self.sum += difference;
        self.places[place] = true;
        // The first of several equally large ones, so that the order of the files doesn't matter.
        let largest = self.row.largest.as_ref();
        if largest.is_none_or(|l| size > l.difference.abs()) {
            self.row.largest = Some(Largest {
                place: Place::Number(place),
                times: ms.map(|ms| ms.map(Moment)),
                values,
                difference,
                tolerance,
            });
        }
        if size > self.passed {
            self.sizes.push(size);
            if self.sizes.len() > 2 * self.enough + 1000 {
                let last = self.enough - 1;
                let sizes = &mut self.sizes;
                self.passed = *sizes.select_nth_unstable_by(last, |a, b| b.total_cmp(a)).1;
                sizes.truncate(self.enough);
            }
        }
    }

    pub(super) fn done(mut self, place: impl Fn(usize) -> Place) -> Numbers {
        let n = self.row.values;
        if n > 0 {
            self.row.mean = Some(self.sum / n as f64);
            let larger = (n - (99 * n).div_ceil(100)) as usize;
            let sizes = &mut self.sizes;
            let at = sizes.select_nth_unstable_by(larger, |a, b| b.total_cmp(a));
            self.row.size_99 = Some(*at.1);
        }
        self.row.places = self.places.iter().filter(|seen| **seen).count() as u64;
        if let Some(largest) = &mut self.row.largest
            && let Place::Number(number) = largest.place
        {
            largest.place = place(number);
        }
        Numbers::Differences(self.row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the largest sizes are kept, so this is held against all of them in order.
    #[test]
    fn the_size_at_99_percent_is_exact_for_many_values() {
        for count in [1, 99, 100, 101, 50_000] {
            // Some sizes come several times, and there are values for only half of the places.
            let size = |i: usize| ((i * 7919) % count / 3) as f64;
            let mut tally = Tally::new(2 * count, 1);
            for i in 0..count {
                let to = if i % 2 == 0 { size(i) } else { -size(i) };
                tally.see(i, Seen::Values([0.0, to]), [None; 2], 1.0);
                assert!(tally.sizes.len() <= 2 * tally.enough + 1001);
            }
            let Numbers::Differences(row) = tally.done(Place::Number) else {
                panic!()
            };
            let mut all: Vec<_> = (0..count).map(size).collect();
            all.sort_by(f64::total_cmp);
            let rank = (99 * count).div_ceil(100);
            assert_eq!(row.size_99, Some(all[rank - 1]), "of {count}");
        }
    }
}
