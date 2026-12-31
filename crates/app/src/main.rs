//! `ras-commander-desktop [project.prj | mcp]`
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use eframe::egui;
use eframe::egui_wgpu::{WgpuSetup, wgpu::Backends};
use ras_commander_desktop::App;

struct Window(App);

impl eframe::App for Window {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.0.logic(ctx, frame.wgpu_render_state().cloned());
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.0.ui(ui);
    }
}

fn main() -> eframe::Result {
    let project = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    #[cfg(windows)]
    if project.as_deref() == Some(std::path::Path::new("mcp")) {
        ras_gui_core::mcp::channel::stdio();
        return Ok(());
    }
    // Be discoverable before the graphics driver starts.
    #[cfg(windows)]
    let channel = match ras_gui_core::mcp::channel::Channel::open(project.is_none()) {
        Ok(None) => return Ok(()),
        Ok(Some(channel)) => Ok(channel),
        Err(e) => Err(e),
    };
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("RAS Commander Desktop")
            .with_icon(ras_commander_desktop::icon())
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    // As RustGIS does: Vulkan can take over ten seconds to open the window on Windows.
    // `WGPU_BACKEND` still decides when it is set.
    if cfg!(windows)
        && Backends::from_env().is_none()
        && let WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup
    {
        setup.instance_descriptor.backends = Backends::DX12 | Backends::GL;
    }
    let started = eframe::run_native(
        "ras-commander-desktop",
        options,
        Box::new(move |cc| {
            let mut app = App::new(ras_commander_desktop::settings::load());
            if let Some(p) = project {
                // Dropped on the program's icon, a folder arrives here too.
                if p.is_dir() {
                    app.offer(vec![p], &cc.egui_ctx);
                } else {
                    app.open_project(&p, &cc.egui_ctx);
                }
            }
            #[cfg(windows)]
            app.agent_channel(channel, &cc.egui_ctx);
            Ok(Box::new(Window(app)))
        }),
    );
    if let Err(e) = &started {
        // There is no window and no console to say this in, so Windows shows it.
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("RAS Commander Desktop")
            .set_description(ras_commander_desktop::startup_message(&e.to_string()))
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
    started
}
