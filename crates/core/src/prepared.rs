//! Whether the files HEC-RAS prepared for a plan are whole and belong together.
//!
//! The engine finds most of this out when it reads them. Here a plan with such files is not offered as
//! ready in the first place. Only the ends of the files and a few names in the HDF are read, so it
//! takes no longer for a large plan.

use crate::project::Companions;
use crate::refusals;
use crate::results::{AREAS, open, text};
use crate::stage::{PLAN_NAMES, line_after};
use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;

/// As much of the start of a file as holds the lines that name the plan.
const HEAD: u64 = 1 << 20;

/// What HEC-RAS computes for the faces and cells of a 2D area. When it is stopped before that, it may
/// have called the geometry complete all the same.
const TABLES: [&str; 4] = [
    "Faces Area Elevation Info",
    "Faces Area Elevation Values",
    "Cells Volume Elevation Info",
    "Cells Volume Elevation Values",
];

/// What is wrong with a plan's files, in a sentence without its full stop.
pub fn problem(hdf: &Path, companions: &Companions) -> Option<String> {
    check(hdf, companions).err()
}

fn check(hdf: &Path, companions: &Companions) -> Result<(), String> {
    whole(hdf)?;
    let session = open(hdf)?;
    let attribute = |group: &str, name: &str| {
        let all = session.typed_group_attributes(group).ok()?;
        let found = all.iter().find(|a| a.name == name)?;
        Some(text(&found.value).trim().to_owned())
    };
    let yes = |group, name| attribute(group, name).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let groups = |of: &str| session.group_members(of).map(|g| g.groups);
    let geometry = groups("Geometry").unwrap_or_default();
    let tables = geometry.iter().any(|n| n == "GeomPreprocess");
    let whole_2d = |area: &String| {
        let area = session.group_members(&format!("{AREAS}/{area}"));
        area.is_ok_and(|a| {
            let has = |name: &str| a.datasets.iter().any(|d| d == name);
            // An area has a perimeter before it has cells.
            let mesh = has("Cells Face and Orientation Info");
            let area = mesh || has("Perimeter");
            !area || mesh && TABLES.iter().all(|t| has(t))
        })
    };
    let areas = if geometry.iter().any(|n| n == "2D Flow Areas") {
        groups(AREAS).map_err(|e| e.to_string())?
    } else {
        Vec::new()
    };
    let version = attribute("/", "File Version").unwrap_or_default();
    if !tables
        || !areas.iter().all(whole_2d)
        || !yes("Geometry", "Complete Geometry")
        || !yes("Event Conditions", "Completed Successfully")
    {
        let by = version.split_whitespace().nth(1).unwrap_or_default();
        return Err(if refusals::too_old(by) {
            format!(
                "HEC-RAS {by} wrote {}, and the engine needs files from 6.6 or later",
                name(hdf)
            )
        } else {
            format!("HEC-RAS did not finish preparing {}", name(hdf))
        });
    }

    let boundary = ends(&companions.boundary)?;
    let execution = ends(&companions.execution)?;
    let strangers = |file: &Path| {
        format!(
            "{} and {} are not from the same preparation",
            name(hdf),
            name(file)
        )
    };
    for (head, file) in [
        (&boundary, &companions.boundary),
        (&execution, &companions.execution),
    ] {
        let first = head.split(|b| *b == b'\n').next().unwrap_or_default();
        if first.trim_ascii() != version.as_bytes() {
            return Err(strangers(file));
        }
    }
    // The `.x##` file may name another plan of the same geometry. That is put right for the run.
    let plan = "Plan Data/Plan Information";
    let line = |title, n| {
        let line = &boundary[line_after(&boundary, title, n)?];
        Some(String::from_utf8_lossy(line).trim().to_owned())
    };
    // HEC-RAS writes both parts in every such file.
    if line(PLAN_NAMES, 3).is_none() || line("Computational Time Window", 2).is_none() {
        return Err(cut_off(&companions.boundary));
    }
    if !execution.trim_ascii_end().contains(&b'\n') {
        return Err(cut_off(&companions.execution));
    }
    let id = attribute(plan, "Plan ShortID");
    let window = |n, name| {
        let line = line("Computational Time Window", n)?;
        let stated = minutes(line.split_once('=')?.1)?;
        Some(stated == minutes(&attribute(plan, name)?)?)
    };
    if id.zip(line(PLAN_NAMES, 3)).is_some_and(|(a, b)| a != b)
        || window(1, "Simulation Start Time") == Some(false)
        || window(2, "Simulation End Time") == Some(false)
    {
        return Err(strangers(&companions.boundary));
    }
    Ok(())
}

fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

fn cut_off(path: &Path) -> String {
    format!("{} is cut off", name(path))
}

/// Whether an HDF file is as long as it says it is.
pub fn whole(hdf: &Path) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{} cannot be read: {e}", name(hdf));
    let mut start = [0; 64];
    let mut file = File::open(hdf).map_err(failed)?;
    let size = file.metadata().map_err(failed)?.len();
    let cut = || format!("{} is cut off or still being written", name(hdf));
    file.read_exact(&mut start).map_err(|_| cut())?;
    if !start.starts_with(b"\x89HDF\r\n\x1a\n") {
        return Err(format!("{} is not an HDF file", name(hdf)));
    }
    let number = |at: usize| u64::from_le_bytes(start[at..at + 8].try_into().unwrap_or_default());
    // Where the base and end-of-file addresses are depends on the version of the format.
    let (base, end) = match start[8] {
        0 => (24, 40),
        1 => (28, 44),
        _ => (12, 28),
    };
    if number(base).saturating_add(number(end)) > size {
        return Err(cut());
    }
    Ok(())
}

/// The start of a text file, which must end with the end of a line.
fn ends(path: &Path) -> Result<Vec<u8>, String> {
    let failed = |e: std::io::Error| format!("{} cannot be read: {e}", name(path));
    let mut file = File::open(path).map_err(failed)?;
    let mut head = Vec::new();
    file.by_ref()
        .take(HEAD)
        .read_to_end(&mut head)
        .map_err(failed)?;
    let mut last = [0];
    if head.is_empty()
        || file.seek(SeekFrom::End(-1)).is_err()
        || file.read_exact(&mut last).is_err()
        || last != *b"\n"
    {
        return Err(cut_off(path));
    }
    Ok(head)
}

/// Minutes since a fixed day of `31Dec2023 2400` or `01Jan2024 00:00:00`, which are the same.
fn minutes(time: &str) -> Option<i64> {
    const MONTHS: &str = "janfebmaraprmayjunjulaugsepoctnovdec";
    let (date, time) = time.trim().split_once(' ')?;
    let day: i64 = date.get(..2)?.parse().ok()?;
    let month = MONTHS.find(&date.get(2..5)?.to_ascii_lowercase())? as i64 / 3;
    let year: i64 = date.get(5..)?.parse().ok()?;
    let time: String = time.chars().filter(char::is_ascii_digit).collect();
    let (hours, minutes): (i64, i64) =
        (time.get(..2)?.parse().ok()?, time.get(2..4)?.parse().ok()?);
    // Years that begin in March end with the leap day.
    let (year, month) = if month < 2 {
        (year - 1, month + 10)
    } else {
        (year, month - 2)
    };
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + day;
    Some((days * 24 + hours) * 60 + minutes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::made_up;
    use std::path::PathBuf;

    #[test]
    fn the_same_moment_is_written_in_two_ways() {
        let same = |a, b| assert_eq!(minutes(a).unwrap(), minutes(b).unwrap(), "{a}, {b}");
        same("31Dec2023 2400", "01Jan2024 00:00:00");
        same("28FEB2023 2400", " 01Mar2023 00:00:00");
        same("28Feb2024 2400", "29Feb2024 00:00:00");
        same("29Feb2024 2400", "01Mar2024 00:00:00");
        same("28Feb1900 2400", "01Mar1900 00:00:00");
        assert_eq!(
            minutes("02Jan2024 1230").unwrap() - minutes("31Dec2023 0100").unwrap(),
            2 * 1440 + 11 * 60 + 30
        );
        assert_eq!(minutes(",,,"), None);
    }

    #[test]
    fn files_that_are_not_whole_or_not_of_one_preparation_are_found() {
        let dir = std::env::temp_dir().join(format!("ras-gui-prepared-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hdf: PathBuf = dir.join("M.p02.tmp.hdf");
        let companions = Companions {
            boundary: dir.join("M.b02"),
            execution: dir.join("M.x01"),
        };
        let good = [
            made_up::hdf("02", "ok"),
            made_up::boundary("02").into_bytes(),
            // Another plan of the geometry was computed since.
            made_up::execution("01").into_bytes(),
        ];
        // What is said when one file is changed.
        let said = |which: usize, change: &dyn Fn(&mut Vec<u8>)| {
            let mut files = good.clone();
            change(&mut files[which]);
            let paths = [&hdf, &companions.boundary, &companions.execution];
            for (path, bytes) in paths.iter().zip(&files) {
                std::fs::write(path, bytes).unwrap();
            }
            problem(&hdf, &companions).unwrap_or_default()
        };
        let swap = |old: &'static str, new: &'static str| {
            move |bytes: &mut Vec<u8>| {
                let at = bytes.windows(old.len()).position(|w| w == old.as_bytes());
                let at = at.expect(old);
                bytes[at..at + old.len()].copy_from_slice(new.as_bytes());
            }
        };
        assert_eq!(said(0, &|_| ()), "");
        assert!(said(0, &|b| b.truncate(3000)).contains("M.p02.tmp.hdf is cut off"));
        assert!(said(0, &|b| b.truncate(20)).contains("cut off"));
        assert!(said(0, &|b| b[0] = 0).contains("not an HDF file"));
        let unfinished = "HEC-RAS did not finish preparing M.p02.tmp.hdf";
        assert_eq!(
            said(0, &swap("GeomPreprocess", "GeomPreprocesS")),
            unfinished
        );
        assert_eq!(
            said(0, &swap("Completed Succ", "completed Succ")),
            unfinished
        );
        // One of two 2D areas lacks a table. These files are of plan 00.
        let good_2d = include_bytes!("../tests/data/prepared-2d.hdf");
        for table in TABLES {
            let mut hdf_2d = good_2d.to_vec();
            std::fs::write(&companions.boundary, made_up::boundary("00")).unwrap();
            std::fs::write(&hdf, &hdf_2d).unwrap();
            assert_eq!(problem(&hdf, &companions), None);
            let at = hdf_2d
                .windows(table.len())
                .position(|w| w == table.as_bytes());
            hdf_2d[at.expect(table) + table.len() - 1] = b'_';
            std::fs::write(&hdf, &hdf_2d).unwrap();
            let found = problem(&hdf, &companions);
            assert_eq!(found.as_deref(), Some(unfinished), "without {table}");
        }
        // One of the areas has its perimeter, but no mesh.
        let mut hdf_2d = good_2d.to_vec();
        for (old, new) in [
            (
                "Cells Face and Orientation Info",
                "Cells Face and Orientation Inf_",
            ),
            ("Cells Volume Elevation Info", "Perimeter\0"),
        ] {
            let at = hdf_2d.windows(old.len()).position(|w| w == old.as_bytes());
            let at = at.expect(old);
            hdf_2d[at..at + new.len()].copy_from_slice(new.as_bytes());
        }
        std::fs::write(&hdf, &hdf_2d).unwrap();
        assert_eq!(problem(&hdf, &companions).as_deref(), Some(unfinished));
        assert!(said(1, &|b| b.truncate(b.len() - 1)).contains("M.b02 is cut off"));
        assert!(said(2, &|b| b.clear()).contains("M.x01 is cut off"));
        // Cut at the end of a line.
        let first_line = |b: &mut Vec<u8>| {
            let end = b.iter().position(|c| *c == b'\n').unwrap();
            b.truncate(end + 1);
        };
        assert!(said(1, &first_line).contains("M.b02 is cut off"));
        assert!(said(2, &first_line).contains("M.x01 is cut off"));
        let strange =
            |file: &str| format!("M.p02.tmp.hdf and {file} are not from the same preparation");
        assert_eq!(said(1, &swap("id 02", "id 03")), strange("M.b02"));
        assert_eq!(said(1, &swap("02Jan2024", "03Jan2024")), strange("M.b02"));
        assert_eq!(said(2, &swap("RAS 6.6", "RAS 6.5")), strange("M.x01"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
