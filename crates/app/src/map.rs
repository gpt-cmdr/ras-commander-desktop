//! The RustGIS map, embedded: RustGIS holds the layers and draws them, and this program only gives
//! it data through its commands.

use eframe::{egui, egui_wgpu};
use ras_gui_core::layers::{LayerKind, Layers};
use rustgis_engine::map::Renderer;
use rustgis_engine::{Project, Session};
use rustgis_ui_egui::RustGisApp;
use serde_json::{Value, json};
use std::path::PathBuf;

const STREETS: &str = "https://tile.openstreetmap.org/{z}/{x}/{y}.png";
/// RustGIS's name for a drawing in its own coordinates.
const LOCAL: &str = "ENGINEERING";
const METRES_PER_FOOT: f64 = 0.3048;
const STREETS_NAME: &str = "OpenStreetMap";

/// Colour, lower bound and upper bound.
pub type DepthClass = (egui::Color32, f64, f64);

pub struct Map {
    gis: RustGisApp,
    /// The file whose layers are shown.
    pub shown: Option<PathBuf>,
    pub notes: Vec<String>,
    pub streets: bool,
    /// Whether the layers have a real position.
    pub placed: bool,
    /// Frames left in which to zoom to the layers: the map's size is known only once drawn.
    fit: u8,
}

fn new_gis() -> RustGisApp {
    let mut gis = RustGisApp::new(Session::new(Project::default()));
    // Commands run on the window's own thread.
    gis.session.in_place_wait = false;
    gis.session.on_window_thread = true;
    // This program lays out the window, so RustGIS leaves out its view tabs. It never calls this
    // function: `map_view` is drawn directly.
    gis.chrome = Some(|_, _| {});
    gis
}

impl Default for Map {
    fn default() -> Self {
        Self {
            gis: new_gis(),
            shown: None,
            notes: Vec::new(),
            streets: false,
            placed: false,
            fit: 0,
        }
    }
}

impl Map {
    /// RustGIS's own per-frame work, with the graphics card it may draw on.
    pub fn logic(&mut self, ctx: &egui::Context, render: Option<egui_wgpu::RenderState>) {
        self.gis.set_render_state(render);
        self.gis.logic(ctx);
    }

    fn run(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.gis.session.run(id, &params)
    }

    /// Replaces the map's layers. `crs` is used when the file states none. With neither, the
    /// layers are drawn as a drawing without a place on the ground: a position is never guessed.
    /// `unit` is the model's length unit, which the scale bar uses.
    pub fn show(
        &mut self,
        file: PathBuf,
        mut layers: Layers,
        crs: &str,
        unit: &str,
    ) -> Result<(), String> {
        let stated = layers
            .crs
            .clone()
            .or_else(|| Some(crs.trim().to_owned()).filter(|c| !c.is_empty()));
        self.placed = stated.is_some();
        let crs = stated.unwrap_or_else(|| LOCAL.into());
        self.run("project.new", json!({}))?;
        self.shown = None;
        self.gis.ui.measurement_imperial = unit == "ft";
        if !self.placed && unit == "ft" {
            // RustGIS takes a drawing's own coordinates as metres.
            layers.scale(METRES_PER_FOOT);
        }
        self.notes = layers.notes;
        if !self.placed {
            let scale = match unit {
                "ft" | "m" => "",
                _ => " and the scale bar's units are not meaningful",
            };
            self.notes.push(format!(
                "This file does not say which coordinate system it uses, so it is drawn without \
                 a real position{scale}. If you know the system, enter its EPSG code and press \
                 Apply."
            ));
        }
        self.streets = false;
        for layer in &layers.layers {
            let added = self.run(
                "layer.addDataText",
                json!({"fileName": "layer.csv", "text": layer.csv, "name": layer.name,
                       "wkt": "wkt", "crs": crs}),
            );
            if let Err(e) = added.and_then(|_| self.style(&layer.name, layer.kind)) {
                self.notes.push(format!("{}: {e}", layer.name));
            }
        }
        self.fit = 2;
        self.shown = Some(file);
        Ok(())
    }

    fn style(&mut self, name: &str, kind: LayerKind) -> Result<(), String> {
        match kind {
            LayerKind::CellResults => {
                // Dry cells would hide the wet extent under the lowest colour.
                self.run(
                    "layer.definitionQuery",
                    json!({"layer": name, "where": "max_depth > 0"}),
                )?;
                self.run(
                    "layer.symbology",
                    json!({"layer": name, "type": "graduated", "field": "max_depth",
                           "classes": 7, "method": "quantile", "ramp": "Blues"}),
                )?;
                self.run("layer.outline", json!({"layer": name, "width": 0}))?;
            }
            LayerKind::Cells | LayerKind::AreaOutline => {
                self.run("layer.noFill", json!({"layer": name}))?;
                self.run(
                    "layer.outline",
                    json!({"layer": name, "color": "#7A8793", "width": 0.5}),
                )?;
            }
            LayerKind::Lines => {
                let color = match name {
                    "Cross sections" => "#2E8B57",
                    "River centerlines" => "#1F5FBF",
                    _ => "#C2410C",
                };
                self.run("layer.color", json!({"layer": name, "color": color}))?;
            }
        }
        Ok(())
    }

    /// Street tiles come from openstreetmap.org, so they are off until the user asks: the
    /// requests show that server which area is being looked at.
    pub fn set_streets(&mut self, on: bool) -> Result<(), String> {
        if on {
            self.run(
                "map.addTiles",
                json!({"url": STREETS, "kind": "raster", "name": STREETS_NAME, "maxZoom": 19,
                       "attribution": "© OpenStreetMap contributors"}),
            )?;
        } else {
            self.run("map.removeTiles", json!({"name": STREETS_NAME}))?;
        }
        self.streets = on;
        Ok(())
    }

    pub fn zoom_full(&mut self) -> Result<(), String> {
        self.run("map.zoomFull", json!({})).map(|_| ())
    }

    /// The whole map as a PNG image.
    pub fn picture(&mut self) -> Result<Vec<u8>, String> {
        self.zoom_full()?;
        rustgis_engine::cmd::share::map_png(&mut self.gis.session, None, None, Some(96.0))
    }

    /// Per depth layer, its name and classes. Every 2D flow area
    /// has its own classes.
    pub fn depth_classes(&self) -> Vec<(String, Vec<DepthClass>)> {
        let mut layers = Vec::new();
        for l in &self.gis.session.project.map().layers {
            let Renderer::Graduated {
                breaks,
                symbols,
                min,
                ..
            } = &l.renderer
            else {
                continue;
            };
            let mut low = *min;
            let mut classes = Vec::new();
            for (high, symbol) in breaks.iter().zip(symbols) {
                let [r, g, b, a] = symbol.fill.0;
                let color = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
                classes.push((color, low, *high));
                low = *high;
            }
            layers.push((l.name.clone(), classes));
        }
        layers
    }

    pub fn view(&mut self, ui: &mut egui::Ui) {
        self.gis.map_view(ui);
        if self.fit > 0 {
            self.fit -= 1;
            if let Err(e) = self.zoom_full() {
                self.notes.push(e);
            }
            ui.ctx().request_repaint();
        }
    }

    #[cfg(test)]
    pub(crate) fn layer_names(&self) -> Vec<String> {
        self.gis
            .session
            .project
            .maps
            .iter()
            .flat_map(|m| m.layers.iter().map(|l| l.name.clone()))
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn scale_bar_in_feet(&self) -> bool {
        self.gis.ui.measurement_imperial
    }

    /// West, south, east and north of every layer, in degrees.
    #[cfg(test)]
    pub(crate) fn extent(&self) -> [f64; 4] {
        let e = self.gis.session.project.map().full_extent();
        [e.min_x, e.min_y, e.max_x, e.max_y]
    }
}
