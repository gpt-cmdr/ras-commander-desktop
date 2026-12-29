//! What HEC-RAS prepares for a plan `M.p##`, made up for the tests, with the short identifier `id ##`.

/// The plan HDF. What follows its end tells the stand-in engine what to do.
pub fn hdf(plan: &str, does: &str) -> Vec<u8> {
    let mut hdf = include_bytes!("prepared.hdf").to_vec();
    let id = hdf.windows(5).position(|w| w == b"id 00").unwrap();
    hdf[id + 3..id + 5].copy_from_slice(plan.as_bytes());
    hdf.extend(format!("\n{does}").bytes());
    hdf
}

/// The plan's `.b##`.
pub fn boundary(plan: &str) -> String {
    format!(
        "HEC-RAS 6.6 September 2024\nProject Title, Plan Title and Plan ShortID\nS\nT\nid {plan}\n\
         Computational Time Window\n  Start Date/Time       = 31Dec2023 2400\n  \
         End Date/Time         = 02Jan2024 1200\n"
    )
}

/// The `.x##` of the plan's geometry, last written for this plan.
pub fn execution(plan: &str) -> String {
    format!("HEC-RAS 6.6 September 2024\nSection - Arrays Sizes\nid {plan}\n1 2\n")
}
