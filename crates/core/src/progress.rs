//! What a run is doing and how far it is. The window, snapshots and agents take their words from here,
//! so all of them say the same.

use serde::Deserialize;
use serde_json::Value;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub(crate) const SCHEMA: &str = "fast-unsteady-progress/v1";

/// Said once where the engine is silent about a plan.
pub const UNREPORTED: &str = "This engine version doesn't report progress for this kind of plan.";

/// An engine that reports does so every second. After so long without a word, that is worth saying.
const SILENCE: Duration = Duration::from_secs(20);
/// The least time, and the least share of the work, from which the time left is worked out.
const RECENT: Duration = Duration::from_secs(5);
const ENOUGH: f64 = 0.02;
/// The speed of a long run is that of its last minutes.
const LONGEST: Duration = Duration::from_secs(300);

/// What is being done, in the order in which it is done. `native.py` uses the same names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    Waiting,
    /// It goes on, and nobody says with what.
    #[default]
    Running,
    Reading,
    PreCompute,
    Geometry,
    Computing,
    Writing,
    Comparing,
}

impl Stage {
    pub fn words(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting to start",
            Self::Running => "Running",
            Self::Reading => "Reading the model",
            Self::PreCompute => "Pre-compute",
            Self::Geometry => "Geometry preprocessor",
            Self::Computing => "Computing",
            Self::Writing => "Writing the results",
            Self::Comparing => "Comparing with HEC-RAS",
        }
    }
}

/// A line in which the engine says how far it is. What it lacks or makes no sense is `None`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    hours: Option<f64>,
    total: Option<f64>,
    step: Option<f64>,
    stage: Stage,
    warm_up: bool,
}

impl Progress {
    /// `None` for a line that is ordinary log text.
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let line: Value = serde_json::from_str(line).ok()?;
        (line["schema"] == SCHEMA).then_some(())?;
        let hours = line["sim_hours"].as_f64();
        let phase = line["phase"].as_str().unwrap_or_default();
        let marks = ["warmup", "warm_up", "warm-up"];
        Some(Self {
            hours,
            total: line["total_hours"].as_f64().filter(|t| *t > 0.0),
            step: line["step_seconds"].as_f64().filter(|s| *s > 0.0),
            stage: match phase {
                _ if line["done"] == true => Stage::Writing,
                "read" | "setup" => Stage::Reading,
                "write" => Stage::Writing,
                _ => Stage::Computing,
            },
            warm_up: marks.iter().any(|m| phase == *m || line[*m] == true)
                || hours.is_some_and(|h| h < 0.0),
        })
    }
}

/// Follows what the engine says in one run.
#[derive(Debug, Clone)]
pub struct Course {
    began: Instant,
    /// When the simulated time begins, as [`crate::prepared::minutes`] counts.
    pub(crate) starts: Option<i64>,
    /// How it stood at the last line, without the times.
    last: Standing,
    heard: Option<Instant>,
    /// The furthest it has been.
    hours: Option<f64>,
    step: Option<f64>,
    /// How far it was when, lately.
    marks: VecDeque<(Instant, f64)>,
    /// When it will have computed all.
    end: Option<Instant>,
}

impl Course {
    /// `reports` is whether this engine says how far such a plan is, where that is known.
    pub fn new(began: Instant, reports: Option<bool>) -> Self {
        let stage = match reports {
            Some(true) => Stage::Reading,
            Some(false) => Stage::Computing,
            None => Stage::Running,
        };
        Self {
            began,
            starts: None,
            last: Standing {
                stage,
                reports,
                ..Standing::default()
            },
            heard: None,
            hours: None,
            step: None,
            marks: VecDeque::new(),
            end: None,
        }
    }

    pub fn hear(&mut self, said: &Progress, now: Instant) {
        // Lines can come in another order, and after the last one. A run never goes back.
        if self.heard.replace(now).is_none() || said.stage > self.last.stage {
            self.last = Standing {
                stage: said.stage,
                reports: Some(true),
                ..Standing::default()
            };
            self.end = None;
        }
        if [said.stage, self.last.stage] != [Stage::Computing; 2] {
            return;
        }
        // It comes before the plan's own time and is no part of it.
        if said.warm_up {
            self.last.warm_up = self.hours.is_none();
            return;
        }
        let further = |h: &f64| self.hours.is_none_or(|before| *h >= before);
        let Some(hours) = said.hours.filter(further) else {
            return;
        };
        let first = self.hours.replace(hours).is_none();
        self.last.warm_up = false;
        let computed = hours.min(said.total.unwrap_or(hours));
        let minutes = (computed * 60.0 + 1e-6) as i64;
        let moment = |start: i64| crate::prepared::moment(start.saturating_add(minutes));
        self.last.simulated = self.starts.map(moment);
        if let Some(step) = said.step {
            let changed = self.step.replace(step).is_some_and(|before| before != step);
            if changed || self.last.step.is_some() {
                self.last.step = Some(step);
            }
        }
        let Some(total) = said.total else { return };
        self.last.share = Some(computed / total);
        // The first line tells when it began, and the beginning is faster than the rest.
        if !first {
            self.look_ahead(computed / total, now);
        }
    }

    fn look_ahead(&mut self, share: f64, now: Instant) {
        self.marks.push_back((now, share));
        let lately = ((now - self.began) / 3).clamp(RECENT, LONGEST);
        while self.marks.get(1).is_some_and(|m| now - m.0 >= lately) {
            self.marks.pop_front();
        }
        let (then, before) = self.marks[0];
        if now - then < RECENT || share < ENOUGH || share <= before {
            return;
        }
        let left = (1.0 - share) / (share - before) * (now - then).as_secs_f64();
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

    pub fn standing(&self, now: Instant) -> Standing {
        let since = |then: Instant| now.saturating_duration_since(then);
        let computing = self.last.stage == Stage::Computing;
        let silent = self.heard.filter(|_| computing).map(since);
        let silent = silent.filter(|s| *s >= SILENCE);
        let end = self.end.filter(|_| silent.is_none());
        Standing {
            elapsed: Some(since(self.began)),
            left: end.map(|end| end.saturating_duration_since(now)),
            silent,
            ..self.last.clone()
        }
    }
}

/// Where a run stands at one moment, as far as that is known.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Standing {
    pub stage: Stage,
    /// Whether it says how far it is. `None` when nobody can tell.
    pub reports: Option<bool>,
    /// How much of the simulated time is computed, from 0 to 1.
    pub share: Option<f64>,
    /// `02JAN1900 08:04`
    pub simulated: Option<String>,
    /// The time step in seconds, once it has changed.
    pub step: Option<f64>,
    pub warm_up: bool,
    pub elapsed: Option<Duration>,
    pub left: Option<Duration>,
    /// How long nothing was heard, once that is long.
    pub silent: Option<Duration>,
}

impl Standing {
    /// How much of the whole is done, from 0 to 1, for a run that says so.
    pub fn bar(&self) -> Option<f64> {
        let done = f64::from(self.stage > Stage::Computing);
        (self.reports == Some(true)).then(|| self.share.unwrap_or(done))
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
        let share = self.share.map(|s| format!(" {}", percent(s, step)));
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
        if self.warm_up {
            return "Warm-up before the simulated time".into();
        }
        let step = self.step.map(|s| (s * 100.0).round() / 100.0);
        let step = step.map(|s| format!("time step {s} s"));
        joined([self.simulated.clone(), step])
    }

    /// What is to be expected, as far as that can be said.
    pub fn outlook(&self) -> String {
        let silent = self.silent.map(|s| format!("No news for {}", rough(s)));
        silent.or(self.left.map(left)).unwrap_or_default()
    }

    /// All of it in a line.
    pub fn text(&self) -> String {
        joined([self.word(), self.moment(), self.outlook()].map(Some))
    }
}

/// Several plans that run one after the other or together.
#[derive(Debug, Clone, PartialEq)]
pub struct Overall {
    pub done: usize,
    pub total: usize,
    /// How much of all of them is done, each plan counting the same. `None` when one doesn't say.
    pub share: Option<f64>,
    /// Never with plans that still wait: nobody knows how long they take.
    left: Option<Duration>,
}

impl Overall {
    pub fn of(done: usize, going: &[Standing], waiting: usize) -> Self {
        let total = done + going.len() + waiting;
        let parts: Option<Vec<f64>> = going.iter().map(Standing::bar).collect();
        let lefts: Option<Vec<_>> = going.iter().map(|s| s.left).collect();
        let lefts = lefts.filter(|_| waiting == 0);
        Self {
            done,
            total,
            share: parts.map(|p| (done as f64 + p.iter().sum::<f64>()) / total.max(1) as f64),
            left: lefts.and_then(|l| l.into_iter().max()),
        }
    }

    pub fn counted(&self) -> String {
        format!("{} of {} done", self.done, self.total)
    }

    fn all(&self, step: u32) -> Option<String> {
        // What is still being written is not done.
        self.share.map(|s| percent(s.min(0.99), step) + " of all")
    }

    /// How far all of them are, and when they will be done.
    pub fn outlook(&self) -> String {
        joined([self.all(1), self.left.map(left)])
    }

    pub fn text(&self) -> String {
        joined([self.counted(), self.outlook()].map(Some))
    }

    /// The same for a screen reader ([`Standing::read`]).
    pub fn read(&self) -> String {
        joined([Some(self.counted()), self.all(10)])
    }
}

/// How long the parts of a finished run took, as far as the engine's report says.
pub(crate) fn took(report: &Value) -> Option<String> {
    let part = |key: &str| report["timings"][key].as_f64().filter(|s| *s >= 0.0);
    let reading = part("read_s").map(|s| s + part("setup_s").unwrap_or(0.0));
    let said = |what: &str, s: Option<f64>| s.map(|s| format!("{what} {s:.1} s"));
    let parts = joined([
        said("reading", reading),
        said("computing", part("solve_s")),
        said("writing", part("write_s")),
    ]);
    Some(parts).filter(|text| !text.is_empty())
}

fn joined<const N: usize>(parts: [Option<String>; N]) -> String {
    let parts = parts.into_iter().flatten().filter(|p| !p.is_empty());
    parts.collect::<Vec<_>>().join(", ")
}

/// Never more than is done.
fn percent(share: f64, step: u32) -> String {
    // 0.29 times 100 is a little less than 29.
    let percent = (share * 100.0 + 1e-6) as u32;
    format!("{} %", percent / step * step)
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
fn rough(time: Duration) -> String {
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
