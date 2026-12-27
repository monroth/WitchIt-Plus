// Witch It+: the launcher of the Witch It+ mods. It finds the game (Steam or Epic), installs,
// updates and removes mods from their sources (choosing versions that work together and asking
// first), keeps presets, and starts and stops the game (with mods, or vanilla for one start).
// Playing never needs it: the store's own start loads the installed mods too.
#![cfg_attr(windows, windows_subsystem = "windows")]
mod app;
mod care;
mod config;
mod desktop;
mod game;
mod install;
mod mods;
mod pages;
mod registry;
mod resolve;
mod secret;
mod theme;
mod update;

use eframe::egui;
use std::time::Duration;

impl eframe::App for app::App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick();
        self.draw(ctx);
        let soon = self.busy() || self.updating_launcher() || self.indexes.len() < self.config.sources.len();
        ctx.request_repaint_after(if soon { Duration::from_millis(200) } else { Duration::from_secs(2) });
    }
}

/// The launcher's icon (assets/icon/make_icon.py): the window's, so the taskbar shows it.
const ICON: &[u8] = include_bytes!("../assets/icon/witchit-plus.png");

fn main() -> eframe::Result<()> {
    let icon = image::load_from_memory(ICON).map(|i| i.into_rgba8()).ok()
        .map(|i| egui::IconData { width: i.width(), height: i.height(), rgba: i.into_raw() });
    let mut viewport = egui::ViewportBuilder::default().with_inner_size([1080.0, 720.0]).with_min_inner_size([800.0, 560.0])
        .with_title("Witch It+").with_app_id(desktop::APP_ID);
    if let Some(icon) = icon { viewport = viewport.with_icon(icon) }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("Witch It+", options, Box::new(|cc| {
        theme::apply(&cc.egui_ctx);
        update::sweep();
        Ok(Box::new(app::App::new()))
    }))
}
