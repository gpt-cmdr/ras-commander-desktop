//! What a run is doing and how far it is. The window, snapshots and agents take their words from here,
//! so all of them say the same. What is not known for certain is left out.

use ras_commander_fast_hdf::hdf::time::{CivilTimestamp, parse_hec_stamp};
use serde::Deserialize;
use serde_json::Value;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub(crate) const SCHEMA: &str = "fast-unsteady-progress/v1";

/// Said once where the engine is silent about a plan.
pub const UNREPORTED: &str = "This engine version doesn't report progress for this kind of plan.";

/// An engine that reports does so every second. After so long without a word, that is worth saying.
const SILENCE: Duration = Duration::from_secs(20);
/// HEC-RAS can take minutes for one step. After so long without a change in its window, that is.
const LONG: Duration = Duration::from_secs(300);
/// Nothing is said of the time left when nothing more was computed for so long.
const STILL: Duration = Duration::from_secs(30);
/// The least time, and the least share of the work, from which the time left is worked out.
const RECENT: Duration = Duration::from_secs(5);
const ENOUGH: f64 = 0.02;
/// The speed of a long run is that of its last minutes.
const LONGEST: Duration = Duration::from_secs(300);
/// How far it was is noted this often at most.
const APART: Duration = Duration::from_millis(500);

/// What is being done, in the order in which it is done. `native.py` uses the same names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    Waiting,
    /// It goes on, and nobody says with what.
    #[default]
    Running,
    Reading,
    WarmUp,
    PreCompute,
    Geometry,
    Computing,
    Writing,
    /// HEC-RAS is done, and this program takes the results out of its copy.
    Keeping,
    Comparing,
}

impl Stage {
    pub fn words(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting to start",
            Self::Running => "Running",
            Self::Reading => "Reading the model",
            Self::WarmUp => "Warm-up",
            Self::PreCompute => "Pre-compute",
            Self::Geometry => "Geometry preprocessor",
            Self::Computing => "Computing",
            Self::Writing => "Writing the results",
            Self::Keeping => "Keeping the results",
            Self::Comparing => "Comparing with HEC-RAS",
        }
    }
}

/// A moment as HEC-RAS writes it, in milliseconds since 1970. `None` when that is no date and time.
pub(crate) fn moment(text: &str) -> Option<i64> {
    Some(parse_hec_stamp(text).ok()?.timestamp.ms_since_epoch())
}

/// `02JAN1900 08:04`
fn in_words(moment: i64) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
    ];
    let t = CivilTimestamp::from_ms_since_epoch(moment).ok()?;
    let month = MONTHS.get(usize::from(t.month).checked_sub(1)?)?;
    let (day, year, hour, minute) = (t.day, t.year, t.hour, t.minute);
    Some(format!("{day:02}{month}{year:04} {hour:02}:{minute:02}"))
}

/// A line in which the engine says how far it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    /// Whether each number that it names is one.
    sound: bool,
    /// `None` for a phase that this program doesn't know.
    stage: Option<Stage>,
    /// How much of the simulated time is computed, and all of it.
    hours: Option<f64>,
    total: Option<f64>,
    step: Option<f64>,
    /// How much of the results is written, from 0 to 1.
    written: Option<f64>,
}

impl Progress {
    /// `None` for a line that is ordinary log text.
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let line: Value = serde_json::from_str(line).ok()?;
        (line["schema"] == SCHEMA).then_some(())?;
        let number = |key: &str| line[key].as_f64();
        let numbers = ["sim_hours", "total_hours", "step_seconds", "write_fraction"];
        let hours = number("sim_hours");
        let phase = line["phase"].as_str().unwrap_or_default();
        let mut marks = ["warmup", "warm_up", "warm-up"].iter();
        let warm_up = marks.any(|m| phase == *m || line[*m] == true);
        Some(Self {
            sound: numbers
                .iter()
                .all(|key| line.get(key).is_none_or(Value::is_number)),
            stage: match phase {
                _ if line["done"] == true => Some(Stage::Writing),
                "write" => Some(Stage::Writing),
                _ if warm_up => Some(Stage::WarmUp),
                "read" | "setup" => Some(Stage::Reading),
                "solve" => Some(Stage::Computing),
                // Engines up to 0.7.1 name none.
                _ => hours.map(|_| Stage::Computing),
            },
            hours,
            total: number("total_hours"),
            step: number("step_seconds").filter(|s| *s > 0.0),
            written: number("write_fraction").filter(|w| (0.0..=1.0).contains(w)),
        })
    }
}

/// Follows one run, by what the engine says or by what the window of HEC-RAS shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Course {
    began: Instant,
    /// Whether this is HEC-RAS. It doesn't report, and its window is looked at.
    watched: bool,
    /// Whether the engine says how far it is. `None` when nobody can tell.
    reports: Option<bool>,
    stage: Stage,
    heard: Option<Instant>,
    /// When the simulated time begins, and how much of it is computed, in milliseconds. What HEC-RAS
    /// shows counts from 1970.
    pub(crate) starts: Option<i64>,
    simulated: Option<i64>,
    /// The moment that the window of HEC-RAS showed last, also when it could not be true.
    shown: Option<i64>,
    /// The simulated hours that are computed, and all of them.
    hours: Option<(f64, f64)>,
    share: Option<f64>,
    written: Option<f64>,
    /// The time step in seconds, and whether it was another one before.
    step: Option<(f64, bool)>,
    /// How far it was when, lately. Each is further than the one before.
    marks: VecDeque<(Instant, f64)>,
    /// When it will have computed all.
    end: Option<Instant>,
}

impl Course {
    /// `reports` is whether this engine says how far such a plan is, where that is known.
    pub fn new(began: Instant, reports: Option<bool>) -> Self {
        Self {
            began,
            watched: false,
            reports,
            stage: match reports {
                Some(true) => Stage::Reading,
                Some(false) => Stage::Computing,
                None => Stage::Running,
            },
            heard: None,
            starts: None,
            simulated: None,
            shown: None,
            hours: None,
            share: None,
            written: None,
            step: None,
            marks: VecDeque::new(),
            end: None,
        }
    }

    /// A run of HEC-RAS or of the pre-compute program.
    pub(crate) fn watched(began: Instant, stage: Stage) -> Self {
        Self {
            watched: true,
            starts: Some(0),
            stage,
            ..Self::new(began, None)
        }
    }

    /// Takes in a line of the engine as a whole, or not at all: what is shown together is of one moment.
    pub fn hear(&mut self, said: &Progress, now: Instant) {
        if !said.sound {
            return;
        }
        let stage = said.stage.unwrap_or(self.stage);
        // Lines can come in another order, and after the last one. A run never goes back.
        if self.heard.is_some() && stage < self.stage {
            self.heard = Some(now);
            return;
        }
        let hours = match (said.hours, said.total) {
            // While it reads, it doesn't know them yet, and a warm-up is no part of the plan's time.
            _ if stage < Stage::Computing => None,
            (None, _) => None,
            (Some(hours), total) => match self.place(hours, total) {
                Some(place) => Some(place),
                None => return,
            },
        };
        let goes_on = self.share.is_some() && stage == self.stage;
        (self.reports, self.heard, self.stage) = (Some(true), Some(now), stage);
        let further = |w: f64| w.max(self.written.unwrap_or(0.0));
        self.written = said.written.map(further).or(self.written);
        let Some((hours, total)) = hours else { return };
        self.hours = Some((hours, total));
        self.simulated = Some((hours * 3_600_000.0).round() as i64);
        self.share = Some(hours / total);
        if let Some(step) = said.step {
            let changed = self.step.is_some_and(|(s, changed)| changed || s != step);
            self.step = Some((step, changed));
        }
        // The first line tells when it began, and the beginning is faster than the rest.
        if goes_on && stage == Stage::Computing {
            self.look_ahead(hours / total, now);
        }
    }

    /// The simulated hours of a line and all of them, if they go with those before. The last digits can
    /// be rounded.
    fn place(&self, hours: f64, total: Option<f64>) -> Option<(f64, f64)> {
        let total = total.filter(|t| t.is_finite() && *t > 0.0)?;
        let (before, all) = self.hours.unwrap_or((0.0, total));
        let close = 1e-6 * all;
        let fits = (before - close..=all + close).contains(&hours);
        (fits && (total - all).abs() <= close).then(|| (hours.max(before).min(all), all))
    }

    /// Takes in what the window of HEC-RAS shows. What is missing there is not known any more.
    pub(crate) fn see(
        &mut self,
        stage: Stage,
        share: Option<f64>,
        simulated: Option<i64>,
        now: Instant,
    ) {
        let goes_on = self.share.is_some();
        // At midnight it can be read between the new time and the new day.
        let torn = simulated.is_some() && simulated < self.shown;
        self.shown = simulated.or(self.shown);
        (self.stage, self.heard) = (stage, Some(now));
        self.simulated = simulated.filter(|_| !torn);
        self.share = share.filter(|s| (0.0..=1.0).contains(s));
        if let Some(share) = self.share.filter(|_| goes_on) {
            self.look_ahead(share, now);
        }
    }

    fn look_ahead(&mut self, share: f64, now: Instant) {
        let age = |then: Instant| now.saturating_duration_since(then);
        let last = self.marks.back();
        if last.is_some_and(|m| share <= m.1 || age(m.0) < APART) {
            return;
        }
        self.marks.push_back((now, share));
        let lately = (age(self.began) / 3).clamp(RECENT, LONGEST);
        while self.marks.get(1).is_some_and(|m| age(m.0) >= lately) {
            self.marks.pop_front();
        }
        let (then, before) = self.marks[0];
        if age(then) < RECENT || share < ENOUGH {
            return;
        }
        let left = (1.0 - share) / (share - before) * age(then).as_secs_f64();
        let Ok(left) = Duration::try_from_secs_f64(left) else {
            return;
        };
        let said = self.end.map(|end| end.saturating_duration_since(now));
        // Small changes would only make the number jump. It counts down by itself.
        let same = |said: Duration| {
            left.abs_diff(said) <= left.max(said).mul_f64(0.25) + Duration::from_secs(3)
        };
        if !said.is_some_and(same) {
            self.end = now.checked_add(left);
        }
    }

    /// Whether nothing more was computed for some time. The share that HEC-RAS shows goes up by 1 % at a
    /// time, and in a long run each takes minutes.
    fn stands_still(&self, now: Instant) -> bool {
        let mut marks = self.marks.iter().rev().map(|m| m.0);
        let Some(last) = marks.next() else {
            return true;
        };
        let usual = marks.next().map(|m| last.saturating_duration_since(m));
        now.saturating_duration_since(last) >= STILL.max(3 * usual.unwrap_or_default())
    }

    pub fn standing(&self, now: Instant) -> Standing {
        let since = |then: Instant| now.saturating_duration_since(then);
        let computing = self.stage == Stage::Computing;
        let (heard, long) = match self.reports {
            _ if self.watched => (self.heard.filter(|_| self.stage < Stage::Keeping), LONG),
            // Also one that promised a first word.
            Some(true) => (self.heard.or(Some(self.began)), SILENCE),
            _ => (None, SILENCE),
        };
        let silent = heard.map(since).filter(|s| *s >= long);
        // Nobody knows how long the results are written once all is computed.
        let goes_on = computing && self.share.is_some_and(|s| in_percent(s) < 100);
        let said = goes_on && silent.is_none() && !self.stands_still(now);
        let end = self.end.filter(|end| said && *end > now);
        let simulated = || in_words(self.starts?.checked_add(self.simulated?)?);
        let step = self.step.filter(|(_, changed)| *changed);
        Standing {
            stage: self.stage,
            reports: self.reports,
            share: self.share,
            written: self.written,
            simulated: computing.then(simulated).flatten(),
            step: step.filter(|_| computing).map(|(step, _)| step),
            elapsed: (!self.watched).then(|| since(self.began)),
            left: end.map(|end| end.saturating_duration_since(now)),
            silent,
        }
    }
}

/// Where a run stands at one moment, as far as that is known.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Standing {
    pub stage: Stage,
    /// Whether it says how far it is. `None` when nobody can tell, and for HEC-RAS.
    pub reports: Option<bool>,
    /// How much of the simulated time is computed, from 0 to 1. It stays when that is done.
    pub share: Option<f64>,
    /// How much of the results is written, from 0 to 1.
    pub written: Option<f64>,
    /// `02JAN1900 08:04`
    pub simulated: Option<String>,
    /// The time step in seconds, once it has changed.
    pub step: Option<f64>,
    pub elapsed: Option<Duration>,
    pub left: Option<Duration>,
    /// How long nothing was heard, once that is long.
    pub silent: Option<Duration>,
}

impl Standing {
    /// How much of this stage is done, from 0 to 1, where that is known.
    pub fn bar(&self) -> Option<f64> {
        match self.stage {
            Stage::Computing => self.share,
            Stage::Writing => self.written,
            _ => None,
        }
    }

    /// The stage, with the percent where it is known.
    pub fn headline(&self) -> String {
        self.in_steps_of(1)
    }

    /// The same for a screen reader, which would otherwise have something new to say every second.
    pub fn read(&self) -> String {
        self.in_steps_of(10)
    }

    fn in_steps_of(&self, step: u32) -> String {
        let share = self.bar().map(|s| format!(" {}", percent(s, step)));
        self.stage.words().to_owned() + &share.unwrap_or_default()
    }

    /// The time so far.
    pub fn time(&self) -> String {
        self.elapsed.map(clock).unwrap_or_default()
    }

    /// The headline, or the stage with the time so far when that is all there is to say.
    pub fn word(&self) -> String {
        match self.reports {
            Some(true) => self.headline(),
            _ => format!("{} {}", self.headline(), self.time())
                .trim_end()
                .into(),
        }
    }

    /// Which moment is being computed.
    pub fn moment(&self) -> String {
        // To four digits, however small it is.
        let step = self.step.and_then(|s| format!("{s:.3e}").parse().ok());
        let step = step.map(|s: f64| format!("time step {s} s"));
        joined([self.simulated.clone(), step])
    }

    /// What is to be expected, as far as that can be said.
    pub fn outlook(&self) -> String {
        let silent = self.silent.map(|s| match self.reports {
            Some(_) => format!("No news for {}", rough(s)),
            None => format!("Last change in its window {} ago", rough(s)),
        });
        silent.or(self.left.map(left)).unwrap_or_default()
    }

    /// All of it in a line.
    pub fn text(&self) -> String {
        joined([self.word(), self.moment(), self.outlook()].map(Some))
    }
}

/// The plans that the engine has to run, one after the other or together.
#[derive(Debug, Clone, PartialEq)]
pub struct Overall {
    pub done: usize,
    pub total: usize,
    /// How much of the simulated time of all of them is computed, each plan counting the same. `None`
    /// when that is not known of one that runs.
    pub share: Option<f64>,
    left: Option<Duration>,
}

impl Overall {
    /// `others` is whether HEC-RAS has plans to compute as well. Nobody knows how long those take, nor
    /// those that are `waiting`.
    pub fn of(done: usize, going: &[Standing], waiting: usize, others: bool) -> Self {
        let total = done + going.len() + waiting;
        let parts: Option<Vec<f64>> = going.iter().map(|s| s.share).collect();
        let lefts: Option<Vec<_>> = going.iter().map(|s| s.left).collect();
        let lefts = lefts.filter(|_| waiting == 0 && !others);
        Self {
            done,
            total,
            share: parts.map(|p| (done as f64 + p.iter().sum::<f64>()) / total.max(1) as f64),
            left: lefts.and_then(|l| l.into_iter().max()),
        }
    }

    pub fn counted(&self) -> String {
        let plans = if self.total == 1 { "plan" } else { "plans" };
        format!("Engine: {} of {} {plans}", self.done, self.total)
    }

    fn computed(&self, step: u32) -> Option<String> {
        self.share.map(|s| percent(s, step) + " computed")
    }

    /// How far all of them are, and when they will have computed all.
    pub fn outlook(&self) -> String {
        joined([self.computed(1), self.left.map(left)])
    }

    pub fn text(&self) -> String {
        joined([self.counted(), self.outlook()].map(Some))
    }

    /// The same for a screen reader ([`Standing::read`]).
    pub fn read(&self) -> String {
        joined([Some(self.counted()), self.computed(10)])
    }
}

/// How long the parts of a finished run took, as far as the engine's report says.
pub(crate) fn took(report: &Value) -> Option<String> {
    let part = |key: &str| report["timings"][key].as_f64().filter(|s| *s >= 0.0);
    let said = |what: &str, s: Option<f64>| s.map(|s| format!("{what} {s:.1} s"));
    let parts = joined([
        said("reading", part("read_s")),
        said("setup", part("setup_s")),
        // Engines before 0.7.2 say only this, and elsewhere.
        said(
            "computing",
            part("solve_s").or(report["engine_report"]["run_s"].as_f64()),
        ),
        said("writing", part("write_s")),
    ]);
    Some(parts).filter(|text| !text.is_empty())
}

fn joined<const N: usize>(parts: [Option<String>; N]) -> String {
    let parts = parts.into_iter().flatten().filter(|p| !p.is_empty());
    parts.collect::<Vec<_>>().join(", ")
}

/// Never more than is done.
fn in_percent(share: f64) -> u32 {
    // 0.29 times 100 is a little less than 29.
    (share * 100.0 + 1e-6) as u32
}

fn percent(share: f64, step: u32) -> String {
    format!("{} %", in_percent(share) / step * step)
}

fn left(time: Duration) -> String {
    format!("about {} left", rough(time))
}

/// `1:05`, or `2:01:05` from an hour on.
fn clock(time: Duration) -> String {
    let s = time.as_secs();
    let (hours, minutes, seconds) = (s / 3600, s % 3600 / 60, s % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

/// A time as exactly as an estimate is worth.
pub(crate) fn rough(time: Duration) -> String {
    match time.as_secs() {
        s @ 0..60 => format!("{} s", (s / 5 * 5).max(5)),
        s @ 60..300 if s % 60 >= 30 => format!("{} min 30 s", s / 60),
        s @ 60..7200 => format!("{} min", s / 60),
        s => format!("{} h", s / 3600),
    }
}

#[cfg(test)]
#[path = "progress_tests.rs"]
mod tests;
