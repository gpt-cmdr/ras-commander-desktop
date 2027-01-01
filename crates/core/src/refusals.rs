//! What the engine has against a plan, in the words of someone who models with HEC-RAS.
//!
//! The engine names each refusal by a key and says in its own terms what it found. Here the keys a
//! user is likely to meet get a sentence about the model, and keys that mean the same get one.

use crate::engine::Feature;

/// Features by which the 1D engine refuses any 2D plan.
const ONLY_2D: [&str; 5] = [
    "plan.2d_only",
    "geometry.2d_flow_areas",
    "geometry.2d_mesh_authoring",
    "geometry.bc_lines",
    "geometry.no_cross_sections",
];

/// What the 1D engine refuses in a 2D plan too, and the 2D engine takes or refuses by other keys.
const ALSO_2D: [&str; 3] = [
    "geometry.structures",
    "geometry.storage_areas",
    "geometry.calibration_region_output",
];

/// The key of a refusal for the HEC-RAS version that made a plan's files.
pub(crate) const FILE_VERSION: &str = "root.file_version";

const LACKS_TABLE: &str = "The plan's files lack a table the solver needs.";

fn lacks_table(f: &Feature) -> bool {
    f.key == "route.model_rejected" && f.detail.contains("missing dataset")
}

/// Whether a plan that is refused would have to be preprocessed by another HEC-RAS version than the
/// one that made its files.
pub fn of_version(written_by: &str, refused: &[Feature]) -> bool {
    let followed = ["6.6", "7.0"].iter().any(|v| written_by.starts_with(v));
    let says_so = |f: &Feature| f.key == FILE_VERSION || lacks_table(f);
    too_old(written_by) || !written_by.is_empty() && !followed && refused.iter().any(says_so)
}

/// Whether the feature only says that the plan is 2D.
pub(crate) fn only_2d(f: &Feature) -> bool {
    ONLY_2D.contains(&f.key.as_str())
}

/// The refusals as reasons, each once. What only follows from a plan being 2D is left out, unless
/// there is nothing else.
pub fn reasons(refused: &[Feature]) -> Vec<String> {
    // Whatever else is refused then only follows from that.
    if refused.iter().any(lacks_table) {
        return vec![LACKS_TABLE.into()];
    }
    let two_d = refused.iter().any(only_2d);
    let follows = |f: &Feature| only_2d(f) || (two_d && ALSO_2D.contains(&f.key.as_str()));
    let all = refused.iter().all(follows);
    let mut found: Vec<String> = Vec::new();
    for f in refused.iter().filter(|f| all || !follows(f)) {
        let text = sentence(f);
        if !found.contains(&text) {
            found.push(text);
        }
    }
    found
}

/// What permissions, or features a run used, are for.
pub fn in_words(keys: &[String]) -> String {
    let feature = |key: &String| Feature {
        key: key.clone(),
        detail: key.clone(),
        support: String::new(),
    };
    let features: Vec<Feature> = keys.iter().map(feature).collect();
    reasons(&features).join(" ")
}

/// A failed check of the files of a plan, as the engine names it.
pub fn failed_check(item: &str, detail: &str) -> String {
    const UNFINISHED: [&str; 4] = [
        "File Type",
        "Complete Geometry",
        "GeomPreprocess",
        "Completed Successfully",
    ];
    if UNFINISHED.iter().any(|u| item.contains(u)) {
        "HEC-RAS did not finish preparing this plan. Prepare it again.".into()
    } else {
        format!("{item}: {detail}")
    }
}

fn sentence(f: &Feature) -> String {
    if f.key == "geometry.2d_bridges" && f.detail.contains("A 2D bridge deck cannot share a cell") {
        return "A bridge deck shares a cell with an internal flow line or connection.".into();
    }
    if f.key == "bc.2d_internal_line"
        && (f.detail.contains("withdrawal")
            || f.detail.contains("cover ")
            || f.detail.contains("invalid row"))
    {
        return "Check the inflows and cell coverage of the internal flow lines.".into();
    }
    if matches!(
        f.key.as_str(),
        "geometry.same_mesh_connection" | "route.model_rejected"
    ) && f.detail.contains("culvert group")
    {
        return "The engine cannot use one or more culvert groups.".into();
    }
    if only_2d(f) {
        return "This is a 2D plan.".into();
    }
    // A route that refuses a feature names it: `geometry.x: what (not qualified on the … path)`.
    let inner = f.detail.split_once(": ");
    let key = match inner {
        Some((key, _)) if f.key == "route.unqualified_feature" => key,
        _ => &f.key,
    };
    let mut known = SENTENCES.iter();
    let known = known.find(|(names, _)| {
        names.split(' ').any(|name| match name.strip_suffix('*') {
            Some(start) => key.starts_with(start),
            None => key == name,
        })
    });
    if let Some((_, text)) = known {
        return (*text).to_owned();
    }
    if key.contains(".unknown_") {
        // Its detail ends with the group's name: `unrecognised 'Geometry/Name'`.
        let name = f.detail.rsplit('\'').nth(1).unwrap_or(&f.detail);
        return format!("The plan holds data the engine does not know: {name}.");
    }
    f.detail.clone()
}

/// Keys, or their beginnings, and what they say about the model. The first that fits counts. All
/// hold for a plan the engine cannot run and for one it runs only with permission.
const SENTENCES: &[(&str, &str)] = &[
    ("plan.breach", "A structure in this plan breaches."),
    (
        "units.*",
        "The plan's units, together with its other features, are not covered: the engine takes some \
         SI plans only.",
    ),
    (
        "ruleset.*",
        "The engine does not solve this kind of plan as the chosen HEC-RAS version. Choose another \
         under \"as\".",
    ),
    (
        "root.file_version",
        "The engine has no rules for the HEC-RAS version that made the plan's files.",
    ),
    (
        "event.2d_rainfall*",
        "It rains on a 2D area, in a combination with other features of the plan that is not covered.",
    ),
    ("event.wind", "Wind acts on a 2D area."),
    (
        "event.meteorology",
        "The plan's weather data is of a kind that is not covered.",
    ),
    (
        "bc.2d_precipitation_hydrograph bc.precip_hydrograph_out_of_scope",
        "A 2D area has a precipitation hydrograph.",
    ),
    (
        "geometry.2d_infiltration* geometry.2d_percent_impervious* geometry.infiltration*",
        "The 2D areas have infiltration, in a form or combination that is not covered.",
    ),
    (
        "plan.2d_equation_set",
        "The 2D equation set, or the mix of them, is not covered for this kind of plan.",
    ),
    (
        "plan.2d_coriolis",
        "The Coriolis effect is on for a 2D area.",
    ),
    (
        "plan.2d_adaptive_time_step*",
        "The time step changes during the run (Courant), in a combination with other features of the \
         plan that is not covered.",
    ),
    (
        "plan.2d_ws_convergence_tolerance plan.2d_advanced_convergence",
        "The advanced 2D convergence test is on.",
    ),
    (
        "plan.2d_matrix_solver",
        "The plan asks for a 2D matrix solver other than PARDISO.",
    ),
    (
        "plan.2d_with_fv1d",
        "A reach solved with finite volumes is connected to a 2D area.",
    ),
    (
        "geometry.2d_multiple_areas geometry.coupled_2d_multiple_areas",
        "The plan has several 2D areas, connected in a way that is not covered.",
    ),
    (
        "geometry.direct_1d_2d_interface",
        "The end of a river reach is connected directly to a 2D area.",
    ),
    ("geometry.2d_bridges", "There is a bridge inside a 2D area."),
    (
        "geometry.same_mesh_* geometry.sa_2d_*",
        "An SA/2D connection has a weir, gate or culvert setup that is not covered.",
    ),
    (
        "bc.2d_internal_line",
        "A 2D boundary condition line lies inside a 2D area, not on its edge.",
    ),
    (
        "bc.2d_node_index",
        "A 2D boundary condition line is assigned to another 2D area than the one it lies on.",
    ),
    (
        "geometry.2d_mesh_authoring_unbuilt",
        "The mesh of a 2D area is not made yet. Make it in RAS Mapper, then prepare the plan again.",
    ),
    (
        "ic.restart_file",
        "The plan starts from a restart file that is missing or cannot be read.",
    ),
    (
        "ic.prior_ws",
        "The plan starts from the water surface of another run.",
    ),
    (
        "geometry.2d_ic_points ic.*",
        "The plan's initial conditions are of a kind that is not covered.",
    ),
    ("geometry.pipe_networks", "The geometry has pipe networks."),
    (
        "geometry.structure_outlets",
        "A structure has an outlet rating curve or an outlet time series.",
    ),
    (
        "structure.lateral_* geometry.lateral_*",
        "A lateral structure has a weir, gate or culvert setup that is not covered.",
    ),
    (
        "geometry.pump_station geometry.reach_pump geometry.pump_ramps",
        "A pump station has a setup that is not covered.",
    ),
    (
        "geometry.storage_areas geometry.storage_weirs geometry.pool_network \
         geometry.compound_river_storage",
        "Storage areas are connected in a way that is not covered.",
    ),
    (
        "geometry.routing_reach geometry.modified_puls_experimental",
        "A river reach uses Modified Puls routing.",
    ),
    (
        "geometry.structures geometry.inline_* geometry.river_crossings geometry.coupled_bridges \
         structure.*",
        "A bridge, culvert, weir or gate has a setup that is not covered.",
    ),
    (
        "geometry.xs_minor_loss",
        "Cross sections have minor losses.",
    ),
    (
        "bc.operation_rules bc.pump_rules bc.gate_control",
        "Rules operate gates or pumps in this plan.",
    ),
    (
        "bc.unsupported_type",
        "A boundary condition is of a type that is not covered.",
    ),
    (
        "bc.old_river_diversion bc.ground_water_interflow bc.stage_flow_ungaged",
        "The flow file has diversions, groundwater interflow or ungaged areas.",
    ),
    (
        "plan.encroachments geometry.encroachment_tables",
        "The plan has encroachments.",
    ),
    (
        "plan.1d_methodology* plan.friction_slope_method*",
        "The plan uses a 1D method that is not covered.",
    ),
    (
        "plan.theta*",
        "The plan's 1D theta is outside the range that is covered.",
    ),
    ("plan.time_slicing", "Time slicing is on."),
    (
        "plan.hdf_output_flag plan.hdf_write_warmup",
        "The plan asks for output the engine does not write: warm-up steps or face velocities at \
         nodes. Turn that off in the HDF output options, then prepare the plan again.",
    ),
    (
        "plan.gate_submergence_decay_exponent plan.weir_submergence_decay_exponent",
        "The plan changes how submergence reduces the flow over weirs or through gates.",
    ),
    (
        "plan.extra_commands",
        "The plan has extra commands for the HEC-RAS solver.",
    ),
    (
        "plan.auto_calibration",
        "The plan calibrates Manning's n automatically.",
    ),
    (
        "plan.flow_roughness_factors",
        "The plan changes the roughness with the flow or the season.",
    ),
    (
        "route.backend_unavailable solver.vram_resident_unavailable",
        "This engine does not have the solver. Choose another one.",
    ),
    (
        "solver.amg_swe_elm",
        "Multigrid is experimental for these SWE-ELM equations.",
    ),
    (
        "solver.faer_fv_stage",
        "Pure Rust is experimental for a downstream stage on a 1D finite-volume reach.",
    ),
    (
        "solver.*",
        "The solver is not covered for this kind of plan. Choose another one.",
    ),
    (
        "route.model_rejected",
        "The model combines features in a way that is not covered.",
    ),
];

/// The HEC-RAS that wrote a plan HDF, `6.3.1`, when it is one whose files the engine was not made for.
/// Such files may still work. This explains why the engine refused them or could not read them.
pub fn too_old(written_by: &str) -> bool {
    let mut parts = written_by.split('.').map(|n| n.parse::<u32>().ok());
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(major), minor) => (major, minor.unwrap_or(0)) < (6, 4),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(key: &str, detail: &str) -> Feature {
        Feature {
            key: key.into(),
            detail: detail.into(),
            support: "refused".into(),
        }
    }

    fn texts(refusals: &[(&str, &str)]) -> Vec<String> {
        let all: Vec<Feature> = refusals.iter().map(|(k, d)| refused(k, d)).collect();
        reasons(&all)
    }

    #[test]
    fn engine_072_internal_lines() {
        for detail in ["withdrawal", "cover 3 cells", "invalid row"] {
            assert_eq!(
                texts(&[("bc.2d_internal_line", detail)]),
                ["Check the inflows and cell coverage of the internal flow lines."]
            );
        }
    }

    #[test]
    fn engine_072_culvert_groups() {
        for key in ["geometry.same_mesh_connection", "route.model_rejected"] {
            assert_eq!(
                texts(&[(key, "culvert group A")]),
                ["The engine cannot use one or more culvert groups."]
            );
        }
    }

    #[test]
    fn deck_conflicts_and_new_permissions_have_their_own_words() {
        let detail = "A 2D bridge deck cannot share a cell with an internal flow boundary. Conflicting 2DBR Cells (zero-based), bridges and sources:\n- area A, cell 0: B — internal flow line C\n- area A, cell 91: D — SA/2D connection E";
        let brief = texts(&[("geometry.2d_bridges", detail)]);
        assert_eq!(
            brief,
            ["A bridge deck shares a cell with an internal flow line or connection."]
        );
        assert!(in_words(&["solver.amg_swe_elm".into()]).contains("SWE-ELM"));
        assert!(in_words(&["solver.faer_fv_stage".into()]).contains("downstream stage"));
    }

    #[test]
    fn refusals_become_sentences_about_the_model() {
        let two_d = [
            ("plan.2d_only", "2D Only = True"),
            ("geometry.2d_flow_areas", "1"),
            ("geometry.bc_lines", "3"),
            ("geometry.structures", "4 structure(s)"),
        ];
        let structure = "A bridge, culvert, weir or gate has a setup that is not covered.";
        assert_eq!(texts(&two_d), ["This is a 2D plan.", structure]);
        // For a 1D plan that is a reason like others.
        let one_d = [two_d[3], ("plan.encroachments", "")];
        assert_eq!(texts(&one_d), [structure, "The plan has encroachments."]);
        let mut all = two_d.to_vec();
        all.extend([
            ("plan.breach", "Dam: active"),
            ("structure.lateral_gate_to_2d", "a gate at RS 5"),
            ("structure.lateral_culvert_to_2d", "a culvert at RS 7"),
            ("geometry.unknown_group", "unrecognised 'Geometry/Sediment'"),
            (
                "route.unqualified_feature",
                "geometry.xs_minor_loss: 3 sections (not qualified on the coupled path)",
            ),
            ("plan.something_new", "what the engine says of it"),
        ]);
        assert_eq!(
            texts(&all),
            [
                "A structure in this plan breaches.",
                "A lateral structure has a weir, gate or culvert setup that is not covered.",
                "The plan holds data the engine does not know: Geometry/Sediment.",
                "Cross sections have minor losses.",
                "what the engine says of it",
            ]
        );
        assert_eq!(
            in_words(&["plan.breach".into(), "plan.something_new".into()]),
            "A structure in this plan breaches. plan.something_new"
        );
    }

    #[test]
    fn each_key_has_the_sentence_that_is_meant_for_it() {
        // An earlier line for a whole family must not take the keys of a later one.
        for (i, (names, text)) in SENTENCES.iter().enumerate() {
            for name in names.split(' ') {
                let key = name.trim_end_matches('*');
                assert_eq!(sentence(&refused(key, "")), *text, "{name} in line {i}");
                assert!(name.contains('.'), "{name:?}");
            }
        }
    }

    /// What a missing table brings with it says nothing about the model.
    #[test]
    fn a_missing_table_is_the_only_reason() {
        let rejected = |detail| {
            texts(&[
                (
                    "geometry.calibration_region_output",
                    "3 calibration region(s)",
                ),
                ("route.model_rejected", detail),
                ("geometry.structures", "a bridge"),
            ])
        };
        let lacks = "2d_diffusion_wave: missing dataset Geometry/Structures/US Cells";
        assert_eq!(rejected(lacks), [LACKS_TABLE]);
        assert_eq!(rejected("2d_diffusion_wave: no such start").len(), 3);
    }

    #[test]
    fn files_are_refused_for_the_version_that_made_them() {
        let lacks = [refused(
            "route.model_rejected",
            "2d_diffusion_wave: missing dataset Geometry/Structures/US Cells",
        )];
        let version = [refused(FILE_VERSION, "root: File Version has a rule set")];
        let other = [refused("geometry.pipe_networks", "")];
        for by in ["6.4.1", "6.5", "7.1"] {
            assert!(of_version(by, &lacks) && of_version(by, &version), "{by}");
            assert!(!of_version(by, &other), "{by}");
        }
        // Whatever these are refused for, the engine was not made for them.
        assert!(of_version("6.3.1", &other));
        // Made by a version the engine follows, or nobody knows by which.
        for by in ["6.6", "7.0.2", ""] {
            assert!(!of_version(by, &lacks), "{by}");
        }
    }

    #[test]
    fn files_from_before_6_4_are_old() {
        for old in ["6.1.0", "6.3.1", "5.0.7", "6"] {
            assert!(too_old(old), "{old}");
        }
        for new in ["6.4", "6.4.1", "6.6", "7.0.2", "", "unknown"] {
            assert!(!too_old(new), "{new}");
        }
    }
}
