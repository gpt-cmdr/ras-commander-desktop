use super::*;
use std::io::Read;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(super) fn date(t: SystemTime) -> String {
    let s = t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    format!("{} UTC", validate::Moment(s as i64 * 1000))
}

// The saved time is UTC. Apply the reader's time zone for that date, including daylight saving.
#[cfg(windows)]
fn local_time(date: &str) -> Option<String> {
    use winsafe::{SYSTEMTIME, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};
    let mut parts = date.split(['-', ' ', ':']).map(str::parse::<u16>);
    let mut next = || parts.next()?.ok();
    let utc = SYSTEMTIME {
        wYear: next()?,
        wMonth: next()?,
        wDay: next()?,
        wHour: next()?,
        wMinute: next()?,
        wSecond: next()?,
        ..Default::default()
    };
    let local = SystemTimeToTzSpecificLocalTime(None, &utc).ok()?;
    let ticks = |t| SystemTimeToFileTime(t).ok().map(u64::from);
    let minutes = (ticks(&local)? as i64 - ticks(&utc)? as i64) / 600_000_000;
    let sign = if minutes < 0 { '-' } else { '+' };
    Some(format!(
        "{} {sign}{:02}:{:02}",
        &local.to_string()[..19],
        minutes.abs() / 60,
        minutes.abs() % 60
    ))
}

/// The reader's local time at this instant, including the UTC offset.
pub fn local_date(time: SystemTime) -> String {
    display_date(&date(time))
}

fn display_date(date: &str) -> String {
    #[cfg(windows)]
    if let Some(local) = local_time(date) {
        return local;
    }
    date.replace(" UTC", " +00:00")
}

pub(super) fn label(flag: &str) -> &str {
    Solver::from_flag(flag).map(Solver::label).unwrap_or(flag)
}

// Engine diagnostics can include arbitrary paths, including paths to files we never opened.
pub(super) fn private_paths(s: &str) -> String {
    let path = s.match_indices(['\\', '/']).find(|&(i, slash)| {
        slash == "\\"
            || !s[..i].ends_with(char::is_alphanumeric)
            || !s[i + 1..].starts_with(char::is_alphanumeric)
    });
    let Some((at, _)) = path else {
        return s.into();
    };
    let head = s[..at]
        .rsplit_once(char::is_whitespace)
        .map_or("", |(head, _)| head);
    format!("{head} [path omitted]").trim().into()
}

impl Comparison {
    pub(super) fn save(&self) -> Result<(), String> {
        attempt::inside(self.path.parent().unwrap())
            .and_then(|()| attempt::replace(&self.path, self))
            .map_err(attempt::reason)
    }

    // A shared lock on this snapshot lets readers distinguish a live writer from a closed one.
    // A network share may deny replacement while we have the file open. Release it on failure.
    pub(super) fn checkpoint(&mut self, live: &mut Option<fs::File>, show: &mut impl FnMut(&Self)) {
        self.times();
        for wait in [0, 40, 40, 40] {
            std::thread::sleep(Duration::from_millis(wait));
            self.unsaved = self
                .save()
                .err()
                .map(|e| format!("This table was not saved. {}", private_paths(&e)));
            if self.unsaved.is_none() {
                break;
            }
            *live = None;
        }
        *live = fs::File::open(&self.path)
            .ok()
            .filter(|f| f.try_lock_shared().is_ok());
        show(self);
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let bad = "This solver table is incomplete or unreadable.";
        for retry in [false, true] {
            let mut file = fs::File::open(path).map_err(attempt::reason)?;
            let mut bytes = vec![];
            file.read_to_end(&mut bytes).map_err(attempt::reason)?;
            let raw: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| bad)?;
            if raw["schema"] != SCHEMA {
                return Err("This solver table is from another version.".into());
            }
            let mut c: Self = serde_json::from_value(raw).map_err(|_| bad)?;
            c.path = path.into();
            if !c.finished
                && let Some(a) = c.attempts.iter_mut().find(|a| a.status == Status::Running)
                && !matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock))
            {
                // The writer may be between replacement and taking the new shared lock.
                drop(file);
                if !retry {
                    std::thread::sleep(Duration::from_millis(60));
                    continue;
                }
                a.status = Status::Unknown;
                c.message = Some(format!(
                    "How the {} run ended is unknown. Check its record.",
                    label(&a.solver)
                ));
            }
            return Ok(c);
        }
        unreachable!()
    }

    pub(super) fn times(&mut self) {
        for row in &mut self.rows {
            let completed: Vec<_> = self
                .attempts
                .iter()
                .filter(|a| a.solver == row.solver && a.status == Status::Written)
                .collect();
            let time = |get: fn(&Attempt) -> Option<f64>| {
                let mut values: Vec<_> = completed.iter().map(|a| get(a)).collect::<Option<_>>()?;
                if values.len() != usize::from(self.repeats) {
                    return None;
                }
                values.sort_by(f64::total_cmp);
                Some(Times {
                    min: values[0],
                    median: values[values.len() / 2],
                    max: *values.last()?,
                })
            };
            row.computing = time(|a| a.computing);
            row.total = time(|a| a.total);
        }
        let reference = self
            .rows
            .iter()
            .find(|r| Some(&r.solver) == self.reference.as_ref())
            .and_then(|r| r.computing.as_ref())
            .map(|t| t.median);
        for row in &mut self.rows {
            row.factor = reference
                .zip(row.computing.as_ref())
                .filter(|(a, b)| *a > 0. && b.median > 0.)
                .map(|(a, b)| a / b.median)
                .filter(|x| x.is_finite());
        }
    }

    pub fn text(&self) -> String {
        let time = |t: &Option<Times>| match t {
            None => String::new(),
            Some(t) if self.repeats == 3 => format!("{:.1} [{:.1}–{:.1}]", t.median, t.min, t.max),
            Some(t) => format!("{:.1}", t.median),
        };
        let count = |c: &Option<Count>| {
            c.as_ref()
                .map(|c| format!("{} of {}", c.outside, c.values))
                .unwrap_or_default()
        };
        let mut text = format!(
            "{} | {} | Fast Unsteady Engine {} | {} | asked for {} threads",
            self.plan,
            display_date(&self.started),
            self.engine_version,
            self.processor,
            self.cores_requested
        );
        if let Some(gpu) = &self.graphics_card {
            let _ = write!(text, " | {gpu}");
        }
        let _ = write!(
            text,
            "\nHEC-RAS version {} | Follow HEC-RAS exactly {} | Permissions {}",
            self.version.as_deref().unwrap_or("from plan"),
            if self.follow_ras { "on" } else { "off" },
            if self.permissions.is_empty() {
                "none".into()
            } else {
                refusals::in_words(&self.permissions)
            }
        );
        let _ = write!(
            text,
            "\nReference {}",
            label(self.reference.as_deref().unwrap_or("none"))
        );
        if let Some(file) = &self.reference_file {
            let _ = match file.rsplit_once(", modified ") {
                Some((name, t)) => write!(text, " {name}, modified {}", display_date(t)),
                None => write!(text, " {file}"),
            };
            if let Some(t) = self.reference_seconds {
                let _ = write!(
                    text,
                    " ({t:.1} s, time from the result file, computer not known)"
                );
            } else {
                text.push_str(" (computing time unavailable)");
            }
        }
        text.push_str(" | Water surface differences are solver minus reference. The factor shows how many times as fast as the reference each solver ran.");
        if self.repeats == 3 {
            text.push_str(" Differences and volume use the first run. Times show median [range] of three runs.");
        }
        text.push_str("\nSolver | Threads | Computing s | Total s | Factor | Largest water surface difference | Highest values outside tolerance | Values over time outside tolerance | Volume error % | Notes\n");
        for row in &self.rows {
            let threads = self
                .attempts
                .iter()
                .filter(|a| a.solver == row.solver)
                .map(|a| {
                    let mut used = a.threads.map(|n| n.to_string()).unwrap_or_default();
                    if let Some(m) = a.mkl_threads {
                        let _ = write!(used, " (MKL {m})");
                    }
                    used
                })
                .collect::<Vec<_>>()
                .join(", ");
            let largest = row
                .largest
                .as_ref()
                .map(|l| {
                    format!(
                        "{:+.4} {} at {} (tolerance {} {})",
                        l.difference, l.unit, l.place, l.tolerance, l.unit
                    )
                })
                .unwrap_or_default();
            let _ = writeln!(
                text,
                "{} | {} | {} | {} | {} | {} | {} | {} | {} | {}",
                label(&row.solver),
                threads,
                time(&row.computing),
                time(&row.total),
                row.factor.map(|v| format!("{v:.3}x")).unwrap_or_default(),
                largest,
                count(&row.highest),
                count(&row.over_time),
                row.volume_percent
                    .map(|v| format!("{v:+.4}"))
                    .unwrap_or_default(),
                row.notes.join(" ").replace(['\r', '\n'], " ")
            );
        }
        for m in [&self.warning, &self.message, &self.unsaved]
            .into_iter()
            .flatten()
        {
            let _ = writeln!(text, "{m}");
        }
        text
    }
}

fn attribute(path: &Path, group: &str, key: &str) -> Option<String> {
    let list = results::open(path)
        .ok()?
        .typed_group_attributes(group)
        .ok()?;
    validate::texts(&list, key).first().cloned()
}

pub(super) fn seconds(path: &Path) -> Option<f64> {
    let time = attribute(path, "Results/Unsteady/Summary", "Computation Time Total")?;
    let mut fields = time.trim().split(':');
    let h = fields.next()?.parse::<u32>().ok()?;
    let m = fields.next()?.parse::<u32>().ok()?;
    let s = fields.next()?.parse::<f64>().ok()?;
    (fields.next().is_none() && m < 60 && (0.0..60.).contains(&s))
        .then_some(f64::from(h) * 3600. + f64::from(m) * 60. + s)
}

pub(super) fn check_reference(path: &Path, req: &Request) -> Result<String, String> {
    results::open(path).map_err(|_| "The HEC-RAS reference is missing or unreadable.")?;
    if attribute(path, "Results/Unsteady/Summary", "Run Time Window")
        .is_some_and(|s| s.contains("placeholder"))
    {
        return Err("This is a solver result. Choose a HEC-RAS result.".into());
    }
    if let Some(plan) = attribute(path, "Plan Data/Plan Information", "Plan Filename") {
        let file = plan
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_lowercase();
        let input = req
            .input
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        if input != format!("{file}.hdf") && input != format!("{file}.tmp.hdf") {
            return Err("The reference is for another plan.".into());
        }
    }
    let mut name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    if let Some(v) = attribute(path, "/", "File Version") {
        let _ = write!(name, " ({v})");
    }
    if let Ok(t) = path.metadata().and_then(|m| m.modified()) {
        let _ = write!(name, ", modified {}", date(t));
    }
    Ok(name)
}

impl Row {
    pub(super) fn note(&mut self, s: String) {
        if !self.notes.contains(&s) {
            self.notes.push(s);
        }
    }

    pub(super) fn reference_volume(&mut self, path: &Path) {
        self.volume_percent = results::open(path)
            .ok()
            .and_then(|f| {
                f.typed_group_attributes("Results/Unsteady/Summary/Volume Accounting")
                    .ok()
            })
            .filter(|attrs| attrs.iter().any(|a| a.name == "Error"))
            .and_then(|attrs| validate::number(&attrs, "Error Percent"));
        if self.volume_percent.is_none() {
            self.note("Volume error percentage unavailable.".into());
        }
    }

    pub(super) fn compare(
        &mut self,
        first: &Path,
        second: &Path,
        opts: &Options,
        stop: &AtomicBool,
    ) {
        let name = label(&self.solver).to_owned();
        let (a, b) = (first.to_string_lossy(), second.to_string_lossy());
        let words = [
            (&*a, "the reference"),
            (&*b, &*name),
            ("first result", "reference"),
            ("First result", "Reference"),
            ("the second result", &*name),
            ("The second result", &*name),
            ("second result", &*name),
            ("Second result", &*name),
        ];
        let explain = |s: &str| {
            private_paths(
                &words
                    .iter()
                    .fold(s.to_owned(), |s, (from, to)| s.replace(from, to)),
            )
        };
        let result = match validate::compare(first, second, opts.settings, stop, &|_| {}) {
            Ok(Some(c)) => c,
            Ok(None) => return,
            Err(e) => {
                self.note(explain(&e.reason));
                return;
            }
        };
        for row in result.rows {
            let count = match row.quantity {
                Quantity::HighestWaterSurface => &mut self.highest,
                Quantity::WaterSurface => &mut self.over_time,
                Quantity::VolumeError if row.kind == Kind::WholeModel => {
                    if let Some(Numbers::Volume(v)) = row.numbers {
                        self.volume_percent = v[1].percent;
                    }
                    if let Some(reason) = row.reason {
                        self.note(explain(&reason));
                    }
                    continue;
                }
                _ => continue,
            };
            let what = format!("{} ({})", row.quantity, row.kind);
            if let Some(reason) = row.reason {
                self.notes.push(format!("{what} — {}", explain(&reason)));
            }
            for (kind, [a, b]) in [
                ("times", row.left_out.times),
                ("places", row.left_out.places.each_ref().map(Vec::len)),
            ] {
                if a + b > 0 {
                    self.notes.push(format!(
                        "{what} — {kind} left out (reference {a}, {name} {b})."
                    ));
                }
            }
            let Some(Numbers::Differences(d)) = row.numbers else {
                continue;
            };
            if d.values == 0 {
                continue;
            }
            let n = count.get_or_insert_with(Count::default);
            n.values += d.values;
            n.outside += d.outside;
            if let Some(l) = d.largest
                && self
                    .largest
                    .as_ref()
                    .is_none_or(|m| l.difference.abs() > m.difference.abs())
            {
                let time = l.times[1].map(|t| format!(", {t}")).unwrap_or_default();
                let place = match row.kind {
                    Kind::Cells(area) => format!("cell {} in {area}", l.place),
                    _ => format!("{} {}", row.kind, l.place),
                };
                self.largest = Some(Largest {
                    difference: l.difference,
                    tolerance: l.tolerance,
                    unit: row.unit.into(),
                    place: format!("{place}, {}{time}", row.quantity),
                });
            }
        }
        if self.largest.is_none() {
            self.note("No water surfaces were compared.".into());
        }
        if self.volume_percent.is_none() {
            self.note("Volume error percentage unavailable.".into());
        }
    }
}
