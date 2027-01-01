//! What this program is, and what a bug report has to say about it.

use super::*;

pub(super) const MARK: &[u8] = include_bytes!("../assets/mark.png");
pub(super) const CLB: &[u8] = include_bytes!("../assets/clb.png");

const NOT_HEC: &str = "This is not HEC software. Neither the program nor the Fast Unsteady Engine is \
                       produced, reviewed or endorsed by the U.S. Army Corps of Engineers Hydrologic \
                       Engineering Center (HEC).";
const LICENCES: &str = "Under the MIT licence. The licences of everything it is made of are in the \
                        folder Licences beside the program.";

#[derive(Default)]
pub(super) struct About {
    pub(super) shown: bool,
    /// Whether what is copied names files, and what other programs said, which can name them too.
    paths: bool,
    /// The version in a package of this program, which is more exact than the one built in.
    package: Option<Job<Option<String>>>,
}

/// The version and the commit that a package was made of.
pub(super) fn package() -> Option<String> {
    let file = std::env::current_exe()
        .ok()?
        .with_file_name("versions.json");
    let all: serde_json::Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let of = |name: &str| all["program"][name].as_str();
    let commit = of("commit")?.get(..12)?;
    Some(format!("{}, commit {commit}", of("version")?))
}

impl App {
    /// What to know about the program and what it works with.
    fn facts(&mut self, ctx: &egui::Context) -> Vec<(&'static str, String)> {
        self.ask_about(ctx);
        let paths = self.about_window.paths;
        let version = self
            .about_window
            .package
            .get_or_insert_with(|| Job::start(ctx, package));
        version.poll();
        let version = version.ready().cloned().flatten();
        let mut facts = vec![(
            "Version",
            version.unwrap_or_else(|| env!("CARGO_PKG_VERSION").into()),
        )];
        let engine = match (&self.engine, self.about.as_ref().and_then(Job::ready)) {
            (None, _) => "not found".into(),
            (_, None) => "found, and not asked yet for its version".into(),
            (_, Some(Err(_))) => "found, but does not start".into(),
            (_, Some(Ok(d))) if d.version.is_empty() => {
                "found, and too old to say its version".into()
            }
            (_, Some(Ok(d))) => {
                let gpu = match d.gpu_plugin_problem {
                    Some(_) => ", without the GPU solvers",
                    None if d.gpu_plugin_loads => ", with the GPU solvers",
                    None => "",
                };
                format!("{}{gpu}", d.version)
            }
        };
        facts.push(("Engine", engine));
        let tools = self.tools(ctx).cloned();
        let hec_ras = match &tools {
            None => "being looked for".into(),
            Some(t) if t.releases.is_empty() => "none found".into(),
            Some(t) => {
                let names: Vec<&str> = t.releases.iter().map(|r| r.name.as_str()).collect();
                names.join(", ")
            }
        };
        facts.push(("HEC-RAS", hec_ras));
        let python = match &tools {
            None => "being looked for",
            Some(t) if t.python.is_some() => "found, with RAS Commander",
            Some(_) => "none found that has RAS Commander",
        };
        facts.push(("Python", python.into()));
        if paths {
            let program = std::env::current_exe().ok();
            let engine = self.engine.as_ref().map(|e| e.exe.clone());
            let python = tools.as_ref().and_then(|t| t.python.clone());
            for (name, path) in [
                ("Program file", program),
                ("Engine file", engine),
                ("Python file", python),
                ("Settings file", self.settings.file.clone()),
            ] {
                facts.extend(path.map(|p| (name, p.display().to_string())));
            }
            let engine = self.about.as_ref().and_then(Job::ready);
            let said = match engine {
                Some(Err(e)) => Some(e.clone()),
                Some(Ok(d)) => d.gpu_plugin_problem.clone(),
                None => None,
            };
            facts.extend(said.map(|s| ("The engine said", s)));
            let said = tools.and_then(|t| t.broken.or(t.chosen_python_problem));
            facts.extend(said.map(|s| ("The search said", s)));
        }
        facts
    }

    pub(super) fn about_window(&mut self, ctx: &egui::Context) {
        if !self.about_window.shown {
            return;
        }
        let facts = self.facts(ctx);
        let under = frame::under_bar(ctx);
        let mut shown = true;
        egui::Window::new("About")
            .id(egui::Id::unique("About"))
            .open(&mut shown)
            .collapsible(false)
            .resizable(false)
            // As high as what is in it, where there is room.
            .default_height(under.height())
            .pivot(egui::Align2::CENTER_TOP)
            .default_pos(under.center_top() + egui::vec2(0.0, 24.0))
            .constrain_to(under)
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.horizontal(|ui| {
                    look::decoration(ui, MARK);
                    ui.vertical(|ui| {
                        ui.add_space(8.0);
                        ui.heading("RAS Commander Desktop");
                        ui.label("by CLB Engineering");
                    });
                    let right = egui::Layout::right_to_left(egui::Align::Center);
                    ui.with_layout(right, |ui| {
                        // Its picture has a white ground.
                        look::white(ui, |ui| {
                            ui.add(look::picture(ctx, CLB).alt_text("CLB Engineering Corporation"));
                        });
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let copy = ui.button("Copy");
                    if copy.on_hover_text("For a bug report").clicked() {
                        let lines = facts
                            .iter()
                            .map(|(name, value)| format!("\n{name}: {value}"));
                        let lines: String = lines.collect();
                        ctx.copy_text(format!("RAS Commander Desktop{lines}"));
                    }
                    ui.checkbox(&mut self.about_window.paths, "Include file paths")
                        .on_hover_text("They can name you or your computer.");
                });
                // What the engine said can be longer than the window can be high.
                let room = ui.available_height();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        scroll_keys(ui, room);
                        egui::Grid::new("facts").num_columns(2).show(ui, |ui| {
                            for (name, value) in &facts {
                                // The table itself puts a name in the middle of a high row.
                                ui.vertical(|ui| {
                                    let name = egui::RichText::new(*name).weak();
                                    ui.add(egui::Label::new(name).extend());
                                });
                                ui.vertical(|ui| ui.add(egui::Label::new(value).wrap()));
                                ui.end_row();
                            }
                        });
                        ui.separator();
                        ui.label(NOT_HEC);
                        ui.label(LICENCES);
                    });
            });
        self.about_window.shown = shown;
    }
}
