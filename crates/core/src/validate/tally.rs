//! Counting the differences of a row.

use super::State;
use super::job::{Not, lacking};
use super::{Differences, Kind, Largest, Moment, Numbers, Place, Quantity, SIZES};

/// What is found at a place, at one time or at its highest.
#[derive(Clone, Copy)]
pub(crate) enum Seen {
    DryInBoth,
    TooShallow,
    WetInOne,
    /// The numbers of both files, and which of them the file keeps in 32 bits.
    Values([f64; 2], [bool; 2]),
}

impl Seen {
    pub(super) fn sizes(values: [f64; 2], single: [bool; 2]) -> Self {
        Self::Values(values.map(f64::abs), single)
    }

    pub(crate) fn state(self, tolerance: f64) -> State {
        match self {
            Self::DryInBoth => State::DryInBoth,
            Self::TooShallow => State::TooShallow,
            Self::WetInOne => State::WetInOne,
            Self::Values(v, single) => State::missing(v).unwrap_or_else(|| {
                if (v[1] - v[0]).abs() <= tolerance || inside(v, single, tolerance) {
                    State::Inside
                } else if v[1] > v[0] {
                    State::Higher
                } else {
                    State::Lower
                }
            }),
        }
    }
}

/// The water surfaces of a cell. Where only one is dry, its ground counts, with its own type.
pub(super) fn levels(
    levels: [f64; 2],
    single: [bool; 2],
    ground: f64,
    ground_single: [bool; 2],
) -> Seen {
    if levels.iter().any(|l| !l.is_finite()) {
        return Seen::Values(levels, single);
    }
    let dry = levels.map(|l| l <= ground);
    if dry == [true; 2] {
        return Seen::DryInBoth;
    }
    let or = |f: usize| match dry[f] {
        true => (ground, ground_single[f]),
        false => (levels[f], single[f]),
    };
    let [a, b] = [or(0), or(1)];
    Seen::Values([a.0, b.0], [a.1, b.1])
}

/// Whether the difference of two numbers is inside a tolerance. A file rounds every number it
/// keeps by up to half its last digit, so a difference that is over by less than both of these
/// together can be one that was inside. Without any tolerance only equal numbers are inside.
pub(super) fn inside(values: [f64; 2], single: [bool; 2], tolerance: f64) -> bool {
    let over = (values[1] - values[0]).abs() - tolerance;
    let half = |f: usize| {
        // One that is read between two rows of a table isn't rounded yet.
        let size = match single[f] {
            true => f64::from(values[f].abs() as f32),
            false => values[f].abs(),
        };
        // The largest number there is has none after it.
        let next = match single[f] {
            true => f64::from((size as f32).next_up().min(f32::MAX)),
            false => size.next_up().min(f64::MAX),
        };
        (next - size) / 2.0
    };
    over <= 0.0 || tolerance > 0.0 && over < half(0) + half(1)
}

/// The largest difference so far. The earliest of several, and at the first place, whatever the
/// order in which they come.
struct Most {
    size: f64,
    difference: f64,
    time: usize,
    place: usize,
    values: [f64; 2],
    tolerance: f64,
}

/// Finds the size that 99 % do not exceed, without holding all of them.
enum Sizes {
    /// Holds the largest ones, as many as can be needed.
    Largest {
        held: Vec<f64>,
        enough: usize,
        /// No size up to this one is needed any more.
        passed: f64,
    },
    /// Holds none, because even those are too many. The sizes are gone through three times. The
    /// first time counts how many have the same first 21 bits, and so finds these bits of the one
    /// wanted, the second time the next 21, and then the rest. As bits, too, a larger number is
    /// larger.
    Counts {
        counts: Vec<u64>,
        /// The bits known so far, and how many are still to come.
        known: u64,
        left: u32,
        /// Which one it is among those that begin with the known bits, from the smallest on.
        rank: u64,
    },
}

const BITS: u32 = 21;

/// Counts the differences of a row.
pub(crate) struct Tally {
    row: Differences,
    sum: f64,
    /// What was found at each place at any time: 1 if only the first file has a number, 2 if only
    /// the second has one, 4 if both have.
    places: Vec<u8>,
    most: Option<Most>,
    sizes: Sizes,
    /// The numbers of the row are known after going through them once.
    again: bool,
    /// Nothing is left to find, also if another row is still gone through with this one.
    finished: bool,
}

impl Tally {
    pub fn new(places: usize, times: usize) -> Self {
        Self::with(places, times, SIZES)
    }

    /// With room for so many bytes of sizes.
    pub fn with(places: usize, times: usize, room: usize) -> Self {
        Self::of(places, places.saturating_mul(times), room)
    }

    /// For so many values at most. With any room they are gone through once.
    pub fn of(places: usize, values: usize, room: usize) -> Self {
        let enough = values / 100 + 1;
        // A quarter more, so that they needn't be sorted out each time.
        let sizes = match enough.saturating_mul(10) <= room {
            true => Sizes::Largest {
                held: Vec::with_capacity(enough + enough / 4 + 1001),
                enough,
                passed: -1.0,
            },
            false => Sizes::Counts {
                counts: vec![0; 1 << BITS],
                known: 0,
                left: 3 * BITS,
                rank: 0,
            },
        };
        Self {
            row: Differences::default(),
            sum: 0.0,
            places: vec![0; places],
            most: None,
            sizes,
            again: false,
            finished: false,
        }
    }

    pub fn see(&mut self, time: usize, place: usize, seen: Seen, tolerance: f64) {
        if self.finished {
            return;
        }
        if !self.again {
            match seen.state(tolerance) {
                State::DryInBoth => return self.row.dry_in_both += 1,
                State::TooShallow => return self.row.too_shallow += 1,
                State::WetInOne => return self.row.wet_in_one += 1,
                State::MissingBoth => return self.row.missing_in_both += 1,
                State::MissingFirst => {
                    self.places[place] |= 2;
                    return self.row.missing[0] += 1;
                }
                State::MissingSecond => {
                    self.places[place] |= 1;
                    return self.row.missing[1] += 1;
                }
                State::Inside => self.row.inside += 1,
                State::Higher | State::Lower => self.row.outside += 1,
                _ => unreachable!("flooded cells have their own counts"),
            }
        }
        let Seen::Values(values, _) = seen else {
            return;
        };
        let difference = values[1] - values[0];
        let size = difference.abs();
        if !self.again {
            self.places[place] |= 4;
            self.row.values += 1;
            self.row.equal += u64::from(size == 0.0);
            self.sum += difference;
            let larger =
                |m: &Most| size > m.size || size == m.size && (time, place) < (m.time, m.place);
            if self.most.as_ref().is_none_or(larger) {
                self.most = Some(Most {
                    size,
                    difference,
                    time,
                    place,
                    values,
                    tolerance,
                });
            }
        } else if State::missing(values).is_some() {
            return;
        }
        match &mut self.sizes {
            Sizes::Largest {
                held,
                enough,
                passed,
            } => {
                if size > *passed {
                    held.push(size);
                    if held.len() > *enough + *enough / 4 + 1000 {
                        let last = *enough - 1;
                        let last = held.select_nth_unstable_by(last, |a, b| b.total_cmp(a));
                        *passed = *last.1;
                        held.truncate(*enough);
                    }
                }
            }
            Sizes::Counts {
                counts,
                known,
                left,
                ..
            } => {
                let bits = size.to_bits();
                if bits >> *left == *known {
                    let next = bits >> (*left - BITS) & ((1 << BITS) - 1);
                    counts[next as usize] += 1;
                }
            }
        }
    }

    /// The highest velocities of a place. Each file keeps the one of the largest size, with its
    /// sign. So water that swings back and forth can have any of the two signs, and only the sizes
    /// say how far the files are apart.
    pub fn see_sizes(&mut self, place: usize, values: [f64; 2], single: [bool; 2], tolerance: f64) {
        self.see(0, place, Seen::sizes(values, single), tolerance);
        // It is shown as the files keep it.
        if let Some(most) = self.most.as_mut().filter(|most| most.place == place) {
            most.values = values;
        }
        let [a, b] = values;
        if a.is_finite() && b.is_finite() && (a < 0.0 && b > 0.0 || a > 0.0 && b < 0.0) {
            self.row.other_way += 1;
            self.row.equal -= u64::from(a == -b);
        }
    }

    /// Whether everything has to be gone through once more. Asked after each time.
    pub fn more(&mut self) -> bool {
        self.finished = self.finished || !self.next();
        !self.finished
    }

    fn next(&mut self) -> bool {
        let first = !self.again;
        self.again = true;
        let Sizes::Counts {
            counts,
            known,
            left,
            rank,
        } = &mut self.sizes
        else {
            return false;
        };
        if first {
            *rank = (99 * self.row.values).div_ceil(100);
        }
        if self.row.values == 0 {
            return false;
        }
        let mut next = 0;
        while counts[next] < *rank {
            *rank -= counts[next];
            next += 1;
        }
        *known = *known << BITS | next as u64;
        *left -= BITS;
        counts.fill(0);
        *left > 0
    }

    /// The largest difference, if there is one: its time and its place.
    pub fn most(&self) -> Option<(usize, usize)> {
        self.most.as_ref().map(|m| (m.time, m.place))
    }

    /// The size of the largest difference, and less than none before there is one.
    pub fn size(&self) -> f64 {
        self.most.as_ref().map_or(-1.0, |m| m.size)
    }

    /// Adds what was counted at the places behind these, with the same number of values at most.
    pub fn join(&mut self, next: Self) {
        let (row, more) = (&mut self.row, next.row);
        row.values += more.values;
        row.equal += more.equal;
        row.inside += more.inside;
        row.outside += more.outside;
        row.missing[0] += more.missing[0];
        row.missing[1] += more.missing[1];
        row.missing_in_both += more.missing_in_both;
        self.sum += next.sum;
        let size = self.size();
        if let Some(mut most) = next.most.filter(|m| m.size > size) {
            most.place += self.places.len();
            self.most = Some(most);
        }
        self.places.extend(next.places);
        if let Sizes::Largest { held: more, .. } = next.sizes
            && let Sizes::Largest { held, .. } = &mut self.sizes
        {
            held.extend(more);
        }
    }

    /// The numbers of a row. `when` are the times of the largest difference in both files.
    pub fn numbers(
        &mut self,
        place: impl Fn(usize) -> Place,
        when: [Option<i64>; 2],
    ) -> Differences {
        let n = self.row.values;
        if n > 0 {
            self.row.mean = Some(self.sum / n as f64);
            let larger = (n - (99 * n).div_ceil(100)) as usize;
            self.row.size_99 = Some(match &mut self.sizes {
                Sizes::Largest { held, .. } => {
                    *held.select_nth_unstable_by(larger, |a, b| b.total_cmp(a)).1
                }
                Sizes::Counts { known, .. } => f64::from_bits(*known),
            });
        }
        self.row.places = self.places.iter().filter(|has| **has > 3).count() as u64;
        self.row.largest = self.most.take().map(|most| Largest {
            place: place(most.place),
            times: when.map(|ms| ms.map(Moment)),
            values: most.values,
            difference: most.difference,
            tolerance: most.tolerance,
        });
        std::mem::take(&mut self.row)
    }

    /// The numbers of a row, and the places that only one of the files has numbers for.
    pub(super) fn done(
        mut self,
        quantity: Quantity,
        kind: &Kind,
        place: impl Fn(usize) -> Place,
        when: [Option<i64>; 2],
    ) -> (Numbers, Not) {
        let row = self.numbers(&place, when);
        let mut beside = Not::default();
        for (file, only_other) in [2, 1].into_iter().enumerate() {
            let all = self.places.iter().enumerate();
            let all = all.filter(|(_, has)| **has & only_other > 0);
            let all = all.map(|(i, has)| (place(i), *has != only_other));
            beside.add(&lacking(file, &quantity.to_string(), kind, all));
        }
        (Numbers::Differences(row), beside)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(tally: Tally) -> Differences {
        let kind = Kind::CrossSections;
        match tally
            .done(Quantity::Flow, &kind, Place::Number, [None; 2])
            .0
        {
            Numbers::Differences(row) => row,
            other => panic!("{other:?}"),
        }
    }

    /// Not all sizes are kept, so this is held against all of them in order.
    #[test]
    fn the_size_at_99_percent_is_exact_for_many_values() {
        for count in [1, 99, 100, 101, 50_000] {
            // Some sizes come several times, and there are values for only half of the places.
            let size = |i: usize| ((i * 7919) % count / 3) as f64 / 7.0;
            let mut all: Vec<_> = (0..count).map(size).collect();
            all.sort_by(f64::total_cmp);
            let rank = (99 * count).div_ceil(100);
            // The second has no room for them and has to count three times.
            for (room, times) in [(SIZES, 1), (0, 3)] {
                let mut tally = Tally::with(2 * count, 1, room);
                let mut gone = 0;
                loop {
                    for i in 0..count {
                        let to = if i % 2 == 0 { size(i) } else { -size(i) };
                        tally.see(0, i, Seen::Values([0.0, to], [false; 2]), 1.0);
                        if let Sizes::Largest { held, enough, .. } = &tally.sizes {
                            assert!(held.len() <= enough + enough / 4 + 1000);
                        }
                    }
                    tally.see(0, count, Seen::DryInBoth, 1.0);
                    tally.see(0, count, Seen::Values([f64::NAN, 1.0], [false; 2]), 1.0);
                    gone += 1;
                    if !tally.more() {
                        break;
                    }
                }
                assert_eq!(gone, times);
                let row = done(tally);
                assert_eq!(row.size_99, Some(all[rank - 1]), "of {count}");
                let found = (row.values, row.missing, row.dry_in_both);
                assert_eq!(found, (count as u64, [1, 0], 1));
            }
        }
        for room in [SIZES, 0] {
            let mut tally = Tally::with(5, 1, room);
            assert!(!tally.more());
            assert_eq!(done(tally).size_99, None);
        }
    }

    /// The water surfaces of an area can fit where its velocities, of which there are more, don't.
    #[test]
    fn a_finished_row_counts_nothing_that_another_one_sees_again() {
        let mut both = [SIZES, 0].map(|room| Tally::with(1000, 1, room));
        let mut gone = 0;
        loop {
            for tally in &mut both {
                for i in 0..1000 {
                    let to = (i + 1) as f64;
                    tally.see(0, i, Seen::Values([0.0, to], [false; 2]), 1.0);
                }
            }
            gone += 1;
            if !both.each_mut().map(Tally::more).contains(&true) {
                break;
            }
        }
        assert_eq!(gone, 3);
        for tally in both {
            let row = done(tally);
            assert_eq!((row.values, row.size_99), (1000, Some(990.0)));
        }
    }

    /// The last digit of 1 and of 1.125 is the same in 32 bits.
    #[test]
    fn exactly_the_rounding_of_both_numbers_is_no_longer_inside() {
        let digit = f64::from(f32::EPSILON);
        for (over, expected) in [(0.0, true), (0.5, true), (0.99, true), (1.0, false)] {
            let values = [1.0, 1.125 + over * digit];
            assert_eq!(inside(values, [true; 2], 0.125), expected, "{over}");
            assert_eq!(inside(values, [false; 2], 0.125), over == 0.0, "{over}");
        }
    }

    /// A file can keep the ground with other digits than the water surface.
    #[test]
    fn the_ground_of_a_dry_cell_counts_with_its_own_digits() {
        for (pair, expected) in [([1.0, 3.0], [true, false]), ([3.0, 1.0], [false, true])] {
            match levels(pair, [false; 2], 2.0, [true; 2]) {
                Seen::Values(_, single) => assert_eq!(single, expected),
                _ => panic!("only one is dry"),
            }
        }
    }

    #[test]
    fn the_first_of_several_largest_counts_in_any_order() {
        let mut all = [(1, 5), (0, 7), (2, 0), (0, 9)];
        for _ in 0..all.len() {
            all.rotate_left(1);
            let mut tally = Tally::new(10, 3);
            for (time, place) in all {
                tally.see(time, place, Seen::Values([0.0, 1.0], [true; 2]), 0.5);
            }
            assert_eq!(tally.most(), Some((0, 7)));
        }
    }
}
