//! The two files: what they say about their times, and words for what can't be read.

use super::job::{Got, Not, from_each, stopped};
use super::{GEOMETRY, HIGHEST, Moment, NAMES, RESULTS, ROOM, TIME, Window};
use crate::META_BYTES;
use crate::tables::{Stamp, stamp};
use hdf5_reader::Hdf5File;
use hdf5_reader::io::Cursor;
use hdf5_reader::messages::HdfMessage;
use hdf5_reader::messages::layout::DataLayout;
use ras_commander_fast_hdf::hdf::metadata::{MetadataValue, TypedAttribute};
use ras_commander_fast_hdf::hdf::time::{parse_hec_ms_stamp, parse_hec_stamp};
use ras_commander_fast_hdf::hdf::{DecodeBudget, ReadOnlyHdfSession};
use ras_commander_fast_hdf::{Error, ErrorKind};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// More texts than this in one list can't be names or times of a model.
const MANY: u64 = 1_000_000;

/// What isn't there is `None`. What is there and can't be read stays an error.
pub(super) fn there<T>(read: Result<T, Error>) -> Result<Option<T>, String> {
    match read {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Something in a file doesn't agree with itself or with the rest.
pub(super) fn bad(file: &File, name: &str, why: &str) -> Not {
    format!("\"{name}\" of the {} {why}.", NAMES[file.which]).into()
}

/// The library can't read something in a file.
pub(super) fn broken(file: &File, name: &str, detail: &str) -> Not {
    let mut not = bad(file, name, "can't be read");
    not.detail = Some(format!("{name}: {detail}"));
    not
}

/// `None` also for a value that is no number.
pub(crate) fn number(attributes: &[TypedAttribute], name: &str) -> Option<f64> {
    let number = match &attributes.iter().find(|a| a.name == name)?.value {
        MetadataValue::Float(v) => *v.first()?,
        MetadataValue::Signed(v) => *v.first()? as f64,
        MetadataValue::Unsigned(v) => *v.first()? as f64,
        _ => return None,
    };
    number.is_finite().then_some(number)
}

pub(crate) fn texts<'a>(attributes: &'a [TypedAttribute], name: &str) -> &'a [String] {
    match attributes.iter().find(|a| a.name == name).map(|a| &a.value) {
        Some(MetadataValue::Strings(v)) => v,
        _ => &[],
    }
}

pub(super) fn last_part(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// When a file's values over time were written.
pub(super) struct Times {
    /// In milliseconds since 1970, each later than the one before.
    pub all: Vec<i64>,
    /// How many rows the file made room for. HEC-RAS can write fewer times than that.
    pub rows: usize,
    pub interval: Option<i64>,
}

impl Times {
    /// Those of a run that was planned from `start` to `end`, if the file says so. The reason of an
    /// error goes on after "The times can't be used:".
    fn read(file: &File, planned: &Got<[i64; 2]>) -> Got<Self> {
        let exact = file.list(&format!("{TIME}/Time Date Stamp (ms)"))?;
        let parse = match exact {
            Some(_) => parse_hec_ms_stamp,
            None => parse_hec_stamp,
        };
        let stamps = match exact {
            Some(stamps) => stamps,
            None => {
                let none = "it doesn't say when its values were written";
                let stamps = file.list(&format!("{TIME}/Time Date Stamp"))?;
                stamps.ok_or_else(|| Not::from(none.to_owned()))?
            }
        };
        let rows = stamps.len();
        let written = file.written(rows, META_BYTES)?;
        let all = stamps[..written].iter().map(|text| match parse(text) {
            Ok(stamp) => Ok(stamp.timestamp.ms_since_epoch()),
            Err(e) => {
                let mut not = Not::from(format!("\"{text}\" is no date and time"));
                not.detail = Some(e.to_string());
                Err(not)
            }
        });
        let all = all.collect::<Got<Vec<_>>>()?;
        if all.is_empty() {
            return Err("no output time was written".to_owned().into());
        }
        if !all.is_sorted_by(|a, b| a < b) {
            return Err("the output times aren't in increasing order"
                .to_owned()
                .into());
        }
        if let Ok([start, end]) = *planned
            && (all[0] < start || all[all.len() - 1] > end)
        {
            let (start, end) = (Moment(start), Moment(end));
            return Err(
                format!("some output times lie outside of its run, {start} to {end}").into(),
            );
        }
        // The last interval can be shorter, so use the middle one.
        let mut steps: Vec<_> = all.windows(2).map(|t| t[1] - t[0]).collect();
        steps.sort_unstable();
        let interval = steps.get(steps.len() / 2).copied();
        Ok(Self {
            all,
            rows,
            interval,
        })
    }
}

/// One of the two results.
pub(super) struct File {
    pub s: ReadOnlyHdfSession,
    /// The first result is 0, the second 1, a repeat 2. From [`GEOMETRY`] on, for the mesh only.
    pub which: usize,
    pub times: Got<Times>,
    pub window: Got<Window>,
    pub planned_end: Option<Moment>,
    /// The version of HEC-RAS, as the file says it.
    pub version: String,
    pub run: super::Run,
    /// The library's own reader. It knows where in the file a table is.
    places: Hdf5File,
    /// What the file was before anything was read.
    pub before: Stamp,
    pub snapshot: Option<[u8; 32]>,
}

impl File {
    pub fn short_name(&self) -> &'static str {
        ["first", "second", "repeat", "first", "second"][self.which]
    }

    /// Opens both, or says what is against either.
    pub fn both(paths: [&Path; 2], cancel: &AtomicBool, tick: &dyn Fn(usize)) -> Got<[Self; 2]> {
        Self::pair(paths, cancel, tick, ROOM / 16)
    }

    pub(super) fn pair(
        paths: [&Path; 2],
        cancel: &AtomicBool,
        tick: &dyn Fn(usize),
        room: usize,
    ) -> Got<[Self; 2]> {
        // Whatever a damaged file says, the library takes no more than this for all that is read
        // at the same time.
        let budget = DecodeBudget::new(ROOM as u64 / 2, Duration::from_secs(10));
        let budget = Arc::new(budget.map_err(|e| e.to_string())?);
        from_each(|i| {
            stopped(cancel)?;
            Self::open(paths[i], i, budget.clone(), room, cancel, tick)
        })
    }

    pub fn open(
        path: &Path,
        which: usize,
        budget: Arc<DecodeBudget>,
        room: usize,
        cancel: &AtomicBool,
        tick: &dyn Fn(usize),
    ) -> Got<Self> {
        let refused = |why: &str, detail: Option<String>| Not {
            detail,
            ..Not::from(format!("{} {why}.", path.display()))
        };
        let unread = |detail: String| refused("can't be read", Some(detail));
        let before = stamp(path).map_err(unread)?;
        // For small results the reader can use exactly the bytes we hash.
        let mut snapshot = None;
        let s = if before.length <= room as u64 {
            use std::io::Read;
            let input = std::fs::File::open(path).map_err(|e| unread(e.to_string()))?;
            let mut data = Vec::with_capacity(before.length as usize);
            let digest = super::hash(input.take(before.length), cancel, Some(&mut data), tick);
            stopped(cancel)?;
            snapshot = Some(digest.map_err(|e| unread(e.to_string()))?);
            if data.len() as u64 != before.length {
                return Err(refused("was cut off while it was read", None));
            }
            ReadOnlyHdfSession::from_bytes(data, path, 1, false)
        } else {
            // A cache with one slot counts even chunks that aren't retained. That is how
            // we distinguish unwritten chunks from zeros.
            ReadOnlyHdfSession::with_cache_options(path, 1, false, 1, 1)
        };
        let s = s.map_err(|e| unread(e.to_string()))?;
        // Some of a file that is cut off can be read, and a part would pass for the whole.
        if crate::prepared::whole(path).is_err() {
            return Err(refused("is cut off or still being written", None));
        }
        s.set_decode_budget(budget);
        let attrs = |path: &str| {
            there(s.typed_group_attributes(path))
                .map_err(unread)
                .map(Option::unwrap_or_default)
        };
        let results = attrs(RESULTS)?;
        let summary = attrs("Results/Unsteady/Summary")?;
        let for_results = which < GEOMETRY;
        if for_results && super::origin::placeholder(&results, &summary) {
            return Err(super::origin::no_result(path));
        }
        let has = |path: &str| there(s.group_members(path)).map_err(unread);
        if for_results && has(TIME)?.is_none() && has(HIGHEST)?.is_none() {
            return Err(refused("holds no unsteady results", None));
        }
        if has("Geometry")?.is_none() {
            return Err(refused("holds no geometry", None));
        }
        let about = attrs("/")?;
        let plan = attrs("Plan Data/Plan Parameters");
        let run = super::Run::read(&results, &summary, plan, &about);
        let mut file = Self {
            s,
            which,
            times: Err(Not::default()),
            window: Err(Not::default()),
            planned_end: None,
            version: texts(&about, "File Version").concat(),
            run,
            places: Hdf5File::open(path).map_err(|e| unread(e.to_string()))?,
            before,
            snapshot,
        };
        // The map already has the run record and must not reread its message log.
        if room != 0 {
            file.run.errors(&file.s, &summary);
        }
        let planned = planned(&file);
        file.planned_end = planned.as_ref().ok().map(|p| Moment(p[1]));
        file.times = Times::read(&file, &planned);
        file.window = window(&file, planned);
        if file.window.as_ref().is_ok_and(|w| w.ended_early) {
            file.run.finished = super::Fact::Known(false);
        }
        Ok(file)
    }

    /// An error if somebody wrote to it since it was opened.
    pub fn unchanged(&self) -> Got<()> {
        self.check_stamp(stamp(self.s.path()).ok())
    }

    pub fn check_stamp(&self, other: Option<Stamp>) -> Got<()> {
        if other.as_ref() == Some(&self.before) {
            return Ok(());
        }
        Err(format!("{} changed while it was compared.", self.s.path().display()).into())
    }

    /// Whether a table that is stored in one piece has a place in the file. One that was never
    /// written has none, and the library gives zeros for it.
    pub fn stored(&self, path: &str) -> Got<bool> {
        let table = self.places.dataset(path);
        let about = table.and_then(|t| self.places.get_or_parse_header(t.address()));
        let about = about.map_err(|e| broken(self, last_part(path), &e.to_string()))?;
        let wide = self.places.superblock().offset_size;
        Ok(!about.messages.iter().any(|message| {
            matches!(message, HdfMessage::DataLayout(l) if matches!(l.layout,
                DataLayout::Contiguous { address, .. } if Cursor::is_undefined_offset(address, wide)))
        }))
    }

    /// The groups below a path. Empty if it isn't there.
    pub fn groups(&self, path: &str) -> Got<Vec<String>> {
        let members = there(self.s.group_members(path));
        let members = members.map_err(|e| broken(self, last_part(path), &e))?;
        Ok(members.map_or_else(Vec::new, |m| m.groups))
    }

    /// The groups and tables below a path. Empty if it isn't there.
    pub fn members(&self, path: &str) -> Got<Vec<String>> {
        let members =
            there(self.s.group_members(path)).map_err(|e| broken(self, last_part(path), &e))?;
        Ok(members.map_or_else(Vec::new, |mut m| {
            m.groups.extend(m.datasets);
            m.groups
        }))
    }

    /// A list of names or of times. `None` if the file has none.
    pub fn list(&self, path: &str) -> Got<Option<Vec<String>>> {
        let unread = |e: String| broken(self, last_part(path), &e);
        let Some(about) = there(self.s.numeric_capability(path)).map_err(unread)? else {
            return Ok(None);
        };
        if !matches!(about.shape[..], [all] if all <= MANY) {
            return Err(bad(self, last_part(path), "is no list"));
        }
        there(self.s.read_strings(path)).map_err(unread)
    }

    /// How many of the times were written. HEC-RAS makes room for all of them before it starts.
    fn written(&self, rows: usize, budget: usize) -> Got<usize> {
        let unclear = |what: String| {
            Not::from(format!(
                "how many output times were written isn't clear, because {what}"
            ))
        };
        let path = format!("{TIME}/Time");
        let about = there(self.s.typed_dataset_attributes(&path, budget));
        let about = about.map_err(|e| broken(self, "Time", &e))?;
        if about
            .as_ref()
            .is_some_and(|a| !a.is_unavailable() && a.value().is_none())
        {
            return Err(unclear(
                "the information about the time steps can't be read".into(),
            ));
        }
        let about = about.as_ref().and_then(|a| a.value());
        let name = "Number of actual Time Steps";
        let mut about = about.into_iter().flatten();
        let Some(count) = about.find(|a| a.name == name) else {
            return Ok(rows);
        };
        let count = match &count.value {
            MetadataValue::Signed(v) => v.iter().map(|n| i128::from(*n)).collect(),
            MetadataValue::Unsigned(v) => v.iter().map(|n| i128::from(*n)).collect(),
            _ => Vec::new(),
        };
        let [count] = count[..] else {
            return Err(unclear(format!("\"{name}\" isn't one whole number")));
        };
        let known = usize::try_from(count).ok().filter(|n| *n <= rows);
        known.ok_or_else(|| unclear(format!("it says {count} and has {rows}")))
    }
}

fn attributes(file: &File, path: &str) -> Got<Vec<TypedAttribute>> {
    let read = there(file.s.typed_group_attributes(path));
    let read = read.map_err(|e| broken(file, last_part(path), &e))?;
    Ok(read.unwrap_or_default())
}

/// The start and the end that a run was to have.
fn planned(file: &File) -> Got<[i64; 2]> {
    let plan = attributes(file, "Plan Data/Plan Information")?;
    let planned = |name: &str| {
        let text = texts(&plan, name).first();
        let text = text.ok_or_else(|| Not::from(format!("it has no \"{name}\"")))?;
        match parse_hec_stamp(text) {
            Ok(stamp) => Ok(stamp.timestamp.ms_since_epoch()),
            Err(e) => Err(Not {
                detail: Some(e.to_string()),
                ..Not::from(format!("its \"{name}\", {text}, is no date and time"))
            }),
        }
    };
    let start = planned("Simulation Start Time")?;
    let end = planned("Simulation End Time")?;
    if end < start {
        return Err("its planned end lies before its start".to_owned().into());
    }
    Ok([start, end])
}

/// The reason of an error goes on after "Which time it covers isn't known:".
fn window(file: &File, planned: Got<[i64; 2]>) -> Got<Window> {
    let times = file.times.as_ref().map_err(Clone::clone)?;
    let last = times.all[times.all.len() - 1];
    let [start, end] = planned?;
    let failed = file.run.finished == super::Fact::Known(false);
    // The planned end can lie between two outputs. Then the last one before it is no early end.
    let one_more = times.interval.is_none_or(|step| last + step <= end);
    let ended_early = failed || last < end && one_more;
    Ok(Window {
        start: Moment(start),
        end: Moment(if ended_early { last } else { end }),
        ended_early,
    })
}

/// A time given in days after the start. HEC-RAS keeps them in 32 bits, and after three days those
/// are up to a hundredth of a second off. So a time that close to a whole minute or second is that.
/// `None` for a time that no calendar has.
pub(super) fn moment(start: i64, days: f64, single: bool) -> Option<i64> {
    let ms = days * 86_400_000.0;
    let precision = if single {
        f64::from(f32::EPSILON)
    } else {
        f64::EPSILON
    };
    let off = ms.abs() * precision / 2.0 + 0.5;
    let near = [60_000.0, 1_000.0].map(|unit| (ms / unit).round() * unit);
    let near = near.into_iter().find(|n| (n - ms).abs() <= off);
    let ms = near.unwrap_or(ms.round());
    // Ten thousand years.
    let possible = ms.abs() < 3.2e14;
    possible.then(|| start + ms as i64)
}

/// Writes small files. The tests of the whole comparison use more of it.
#[cfg(test)]
#[allow(dead_code)]
#[path = "../../tests/data/hdf.rs"]
pub(super) mod made_up;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue80_unreadable_step_count_is_not_an_absent_count() {
        use made_up::Values;
        let mut data = made_up::File::default();
        let time = format!("{TIME}/Time");
        data.put(&time, &[4], Values::F64(vec![0.; 4]));
        data.say(
            &time,
            "Number of actual Time Steps",
            &[1],
            Values::I32(vec![2]),
        );
        data.put("Geometry/Area", &[1], Values::I32(vec![0]));
        let path = std::env::temp_dir().join(format!("validate-count-{}.hdf", std::process::id()));
        std::fs::write(&path, data.bytes()).unwrap();
        let files = File::both([&path, &path], &AtomicBool::new(false), &|_| {}).unwrap();
        assert_eq!(files[0].written(4, 4), Ok(2));
        let limited = files[0].written(4, 3);
        drop(files);
        std::fs::remove_file(path).unwrap();
        assert!(limited.unwrap_err().reason.contains("how many"));
    }

    #[test]
    fn unreadable_plan_parameters_are_not_an_absent_solver() {
        use made_up::Values;
        let mut data = made_up::File::default();
        data.put(&format!("{TIME}/Time"), &[1], Values::F64(vec![0.]));
        data.put("Geometry/Area", &[1], Values::I32(vec![0]));
        data.say(
            RESULTS,
            "Program Name",
            &[],
            Values::Text(made_up::texts(&["HEC-RAS"])),
        );
        let path = std::env::temp_dir().join(format!("validate-plan-{}.hdf", std::process::id()));
        std::fs::write(&path, data.bytes()).unwrap();
        let files = File::both([&path, &path], &AtomicBool::new(false), &|_| {}).unwrap();
        let results = attributes(&files[0], RESULTS).unwrap();
        drop(files);
        std::fs::remove_file(path).unwrap();
        let run = crate::validate::Run::read(&results, &[], Err(Not::default()), &[]);
        assert_eq!(run.solver, crate::validate::Fact::Unreadable);
    }

    #[test]
    fn a_time_in_32_bits_is_the_minute_it_was() {
        for minutes in 0..200_000 {
            let days = f64::from((f64::from(minutes) / 1440.0) as f32);
            assert_eq!(moment(0, days, true), Some(i64::from(minutes) * 60_000));
        }
        // What isn't near a whole second stays as it is.
        assert_eq!(moment(5, 0.000_01, true), Some(869));
        for nonsense in [f64::NAN, f64::INFINITY, 1e300, -1e300] {
            for start in [-2_208_902_400_000, 0, 1] {
                assert_eq!(moment(start, nonsense, true), None);
            }
        }
    }
}
