// The window's pages: sidebar navigation (Play, Mods, Presets + Advanced: Sources, Library, Settings),
// easy & readable Mod Discovery with right-hand version/details inspector, and confirmation dialogs.
use crate::app::{App, Choice, ModsTab, Page};
use crate::config::Preset;
use crate::game;
use crate::mods::Mod;
use crate::resolve::{self, Catalog};
use crate::theme::{self, accent_btn, badge, bold, card, card_accent, chip_static, danger_btn, dot, eyebrow, inset, pill_button, primary, Icon};
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Vec2};
use std::collections::BTreeMap;

fn choice_label(choice: &Choice) -> String {
    match choice {
        Choice::None => "Not installed".into(),
        Choice::Version(v) => v.clone(),
        Choice::Track(t, v) => format!("{} ({v})", if t == "latest" { "Latest release" } else { "Latest nightly" }),
    }
}

/// A card that takes clicks as a whole; what stands on it (buttons, lists) takes its own first.
fn clickable<R>(ui: &mut egui::Ui, key: &str, frame: egui::Frame, add: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    ui.scope_builder(egui::UiBuilder::new().id_salt(("card", key)).sense(egui::Sense::click()), |ui| {
        ui.style_mut().interaction.selectable_labels = false; // (a click on the text is one on the card)
        frame.show(ui, add).inner
    })
}

fn short_version(v: &str) -> String {
    if let Some((base, _)) = v.split_once("-nightly.") {
        format!("v{base}-N")
    } else if let Some((base, _)) = v.split_once("-dev.") {
        format!("v{base}-dev")
    } else if v.starts_with('v') {
        v.to_string()
    } else {
        format!("v{v}")
    }
}

/// Who needs a mod.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Who { Everyone, Host, Builder, Me }

/// What a mod is (a mod may be several).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Gameplay, Maps, Creative, Utility, Library }

pub fn who(m: &Mod) -> Who {
    let tag = |t: &str| m.tags.iter().any(|x| x == t);
    if m.sync {
        Who::Everyone
    } else if tag("creative") && !tag("gameplay") {
        // Creative-only tools (Creative Tools, Switch links, Editor tweaks) are only used while
        // building/saving a map — neither players nor the match host need them to play it.
        Who::Builder
    } else if tag("host") && !tag("client") {
        Who::Host
    } else {
        Who::Me
    }
}

/// Its kinds from its tags ("technical" is the index's word for a library); none of them: a utility.
pub fn kinds(m: &Mod) -> Vec<Kind> {
    let tag = |t: &str| m.tags.iter().any(|x| x == t);
    if tag("library") || tag("technical") { return vec![Kind::Library] }
    let mut out = Vec::new();
    if tag("gameplay") { out.push(Kind::Gameplay) }
    if tag("maps") { out.push(Kind::Maps) }
    if tag("creative") { out.push(Kind::Creative) }
    if tag("utility") || out.is_empty() { out.push(Kind::Utility) }
    out
}

pub fn is_library(m: &Mod) -> bool {
    kinds(m).contains(&Kind::Library)
}

fn primary_kind(m: &Mod) -> Kind {
    let ks = kinds(m);
    if ks.contains(&Kind::Library) { Kind::Library }
    else if ks.contains(&Kind::Gameplay) || ks.contains(&Kind::Maps) { Kind::Gameplay }
    else if ks.contains(&Kind::Creative) { Kind::Creative }
    else { Kind::Utility }
}

fn kind_style(k: Kind) -> (Icon, Color32) {
    match k {
        Kind::Gameplay | Kind::Maps => (Icon::Bolt, theme::TEAL),
        Kind::Creative => (Icon::Wrench, theme::PURPLE),
        Kind::Utility => (Icon::Clock, theme::ORANGE),
        Kind::Library => (Icon::Cube, theme::MUTED),
    }
}

impl Who {
    pub fn label(self) -> (&'static str, Color32, &'static str) {
        match self {
            Who::Everyone => ("Everyone in match", theme::TEAL, "All players in the lobby need the host's version of this mod."),
            Who::Host => ("Match host only", theme::ORANGE, "Only the player hosting the match needs it."),
            Who::Builder => ("Map makers only", theme::PURPLE, "Only needed while building or saving maps in Creative. Neither players nor the match host need it to play."),
            Who::Me => ("Just me", theme::GREEN, "Client-only: changes your own game, friends do not need it."),
        }
    }
}

/// The runtime's own folders: part of Core, never shown as mods of their own.
pub fn runtime_folder(folder: &str) -> bool {
    matches!(folder, "WitchItRuntime" | "WitchItNativeProducer" | "shared" | "Keybinds" | "BPModLoaderMod" | "BPML_GenericFunctions")
}

fn display_name(id: &str, m: &Mod) -> String {
    if m.name.is_empty() { id.to_string() } else { m.name.clone() }
}

/// Versions newest first, in time: nightlies between the releases (when shown), alphas last.
fn version_list(m: &Mod, prerelease: bool) -> Vec<String> {
    let mut timed: Vec<((resolve::Release, u64), String)> = m.versions.keys()
        .filter(|v| prerelease || resolve::release(v).is_some())
        .filter_map(|v| resolve::chronology(v).map(|c| (c, v.clone()))).collect();
    timed.sort();
    timed.reverse();
    let mut out: Vec<String> = timed.into_iter().map(|(_, v)| v).collect();
    if prerelease {
        let mut others: Vec<String> = m.versions.keys().filter(|v| resolve::chronology(v).is_none()).cloned().collect();
        others.sort();
        out.extend(others);
    }
    out
}

/// A source that GitHub did not give without a token (it answers a private repository so): it waits for
/// its token, it is not broken - shown quietly (user 12-11: Anium's source is a default and private; it works
/// once a token is in).
fn needs_token(has_token: bool, err: &str) -> bool {
    !has_token && (err.contains("404") || err.contains("403") || err.contains("401"))
}

impl App {
    /// The sources not read: (those that failed, with why; those waiting for a token).
    fn unread_sources(&self) -> (Vec<(String, String)>, Vec<String>) {
        let (mut failed, mut locked) = (Vec::new(), Vec::new());
        for (name, result) in &self.indexes {
            let Err(e) = result else { continue };
            let has_token = self.config.sources.iter().any(|s| &s.name == name && s.token.is_some());
            if needs_token(has_token, e) { locked.push(name.clone()) } else { failed.push((name.clone(), e.clone())) }
        }
        (failed, locked)
    }

    /// Honest breakdown of currently installed packages: (total, user_mods, libraries).
    fn installed_counts(&self, catalog: &Catalog) -> (usize, usize, usize) {
        let mut libs = 0;
        let mut user = 0;
        for key in self.installed.keys() {
            if catalog.get(key).is_some_and(is_library) { libs += 1; } else { user += 1; }
        }
        (user + libs, user, libs)
    }

    pub fn draw(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.icons_rx {
            while let Ok((key, image)) = rx.try_recv() {
                let texture = ctx.load_texture(format!("icon {key}"), image, egui::TextureOptions::LINEAR);
                self.icons.insert(key, texture);
            }
        }
        let indexes = self.ready_indexes();
        let catalog = Catalog { indexes: &indexes };
        let (total_installed, user_installed, lib_installed) = self.installed_counts(&catalog);
        let (failed_sources, locked_sources) = self.unread_sources();
        let source_errors = failed_sources.len();
        let update_count = self.updates().len();

        // Left Sidebar Navigation
        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(184.0)
            .frame(egui::Frame::new()
                .fill(theme::PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .inner_margin(egui::Margin { left: 10, right: 10, top: 14, bottom: 12 }))
            .show(ctx, |ui| {
                // Brand
                ui.horizontal(|ui| {
                    theme::brand_mark(ui);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(bold("Witch It+").size(15.5).color(theme::TEXT));
                        ui.label(RichText::new(format!("v{}", crate::update::VERSION.split('-').next().unwrap_or(crate::update::VERSION))).size(10.5).color(theme::DIM));
                    });
                });
                ui.add_space(12.0);

                // Primary navigation
                self.nav_item(ui, Page::Home, Icon::Play, "Play", if update_count > 0 { Some((update_count.to_string(), theme::ORANGE)) } else { None }, false, "Launch Witch It, switch presets and check updates");
                let mods_badge = if total_installed > 0 { Some((total_installed.to_string(), theme::TEAL)) } else { None };
                let mods_tip = format!("{total_installed} installed ({user_installed} mods + {lib_installed} libraries)");
                self.nav_item(ui, Page::Mods, Icon::Grid, "Mods", mods_badge, false, &mods_tip);
                self.nav_item(ui, Page::Presets, Icon::Layers, "Presets", (!self.config.presets.is_empty()).then(|| (self.config.presets.len().to_string(), theme::MUTED)), false, "Switch, save, import and share mod sets");

                // Push Advanced section cleanly to the bottom of the sidebar without clipping
                let bottom_reserved = 236.0;
                let spare = (ui.available_height() - bottom_reserved).max(12.0);
                ui.add_space(spare);

                ui.separator();
                ui.add_space(4.0);
                ui.horizontal(|ui| { ui.add_space(6.0); eyebrow(ui, "Advanced"); });
                ui.add_space(2.0);

                let src_badge = if source_errors > 0 {
                    Some((format!("!{source_errors}"), theme::RED))
                } else {
                    Some((self.config.sources.len().to_string(), theme::MUTED))
                };
                self.nav_item(ui, Page::Sources, Icon::Globe, "Sources", src_badge, true, "GitHub mod repositories and private tokens");
                self.nav_item(ui, Page::Versions, Icon::Storage, "Library", (!self.library.is_empty()).then(|| (self.library.len().to_string(), theme::MUTED)), true, "All downloaded mod versions, cache cleanup and local builds");
                self.nav_item(ui, Page::Settings, Icon::Gear, "Settings", None, true, "Game folder, Proton, repair, bug report and launcher updates");

                ui.add_space(8.0);
                // Compact Game Status pill at bottom of sidebar
                inset().inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (dot_col, top_txt, sub_txt) = match self.install() {
                            None => (theme::ORANGE, "Game not found", "Click Settings to pick"),
                            Some(inst) if self.running => (theme::GREEN, inst.store.name(), "Witch It is running"),
                            Some(inst) => (theme::DIM, inst.store.name(), "Game is closed"),
                        };
                        dot(ui, dot_col);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(bold(top_txt).size(11.5).color(theme::TEXT));
                            ui.label(RichText::new(sub_txt).size(10.5).color(theme::DIM));
                        });
                    });
                });
            });

        // Bottom Status Bar
        egui::TopBottomPanel::bottom("status")
            .frame(egui::Frame::new()
                .fill(theme::PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .inner_margin(egui::Margin::symmetric(16, 6)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(text) = &self.job_text {
                        ui.spinner();
                        ui.label(RichText::new(text).size(12.5).color(theme::TEXT));
                    } else if !self.status.is_empty() {
                        ui.label(RichText::new(&self.status).size(12.5).color(theme::MUTED));
                    } else {
                        let ready = self.indexes.values().filter(|r| r.is_ok()).count();
                        let waiting = if locked_sources.is_empty() { String::new() } else { format!(" · {} need{} a token", locked_sources.len(), if locked_sources.len() == 1 { "s" } else { "" }) };
                        ui.label(RichText::new(format!("Ready · {ready} of {} sources synced{waiting} · {total_installed} installed ({user_installed} mods + {lib_installed} libs)", self.config.sources.len())).size(12.0).color(theme::DIM));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // (switching every installed mod at once: in Mods, only when it would change something -
                        // nightly only with pre-release versions shown; user 12-11)
                        if self.page == Page::Mods && !self.busy() {
                            if self.config.show_prerelease && self.track_switch_needed("nightly")
                                && ui.button(RichText::new("Switch to latest nightly").size(12.0).color(theme::ORANGE))
                                    .on_hover_text("Every installed mod to its newest nightly (pre-release: may contain bugs). Shows all changes before applying.").clicked() {
                                self.switch_all_track("nightly");
                            }
                            if self.track_switch_needed("latest")
                                && ui.button(RichText::new("Switch to latest release").size(12.0).color(theme::TEAL))
                                    .on_hover_text("Every installed mod to its newest release. Shows all changes before applying.").clicked() {
                                self.switch_all_track("latest");
                            }
                        }
                        if self.indexes.len() < self.config.sources.len() {
                            ui.label(RichText::new("Syncing sources…").size(11.5).color(theme::TEAL));
                            ui.spinner();
                        }
                    });
                });
            });

        // Main Content Panel
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BACKGROUND).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| match self.page {
                Page::Home => self.home(ui),
                Page::Mods => self.mods_page(ui),
                Page::Presets => self.presets_page(ui),
                Page::Versions => self.versions_page(ui),
                Page::Sources => self.sources_page(ui),
                Page::Settings => self.settings_page(ui),
            });

        self.dialogs(ctx);
    }

    fn nav_item(&mut self, ui: &mut egui::Ui, page: Page, icon: Icon, label: &str, badge_opt: Option<(String, Color32)>, compact: bool, tip: &str) {
        let selected = self.page == page;
        let height = if compact { 30.0 } else { 34.0 };
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), egui::Sense::click());
        let p = ui.painter();
        let fill = if selected { theme::CARD_ACTIVE } else if resp.hovered() { theme::CARD_HOVER } else { Color32::TRANSPARENT };
        let stroke = if selected { Stroke::new(1.0_f32, theme::BORDER_STRONG) } else { Stroke::NONE };
        p.rect_filled(rect, CornerRadius::same(9), fill);
        if stroke != Stroke::NONE { p.rect_stroke(rect, CornerRadius::same(9), stroke, egui::StrokeKind::Inside); }

        let icon_col = if selected { theme::TEAL } else if resp.hovered() { theme::TEXT } else if compact { theme::DIM } else { theme::MUTED };
        let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.min.x + 17.0, rect.center().y), Vec2::splat(16.0));
        theme::draw_icon(p, icon_rect, icon, icon_col);

        let text_col = if selected { theme::TEXT } else if resp.hovered() { theme::TEXT } else if compact { theme::MUTED } else { Color32::from_rgb(0xb8, 0xac, 0xd4) };
        let font = if selected {
            egui::FontId::new(if compact { 12.5 } else { 13.5 }, egui::FontFamily::Name("bold".into()))
        } else {
            egui::FontId::proportional(if compact { 12.5 } else { 13.5 })
        };
        p.text(egui::pos2(rect.min.x + 33.0, rect.center().y), egui::Align2::LEFT_CENTER, label, font, text_col);

        if let Some((txt, col)) = badge_opt {
            let galley = p.layout_no_wrap(txt, egui::FontId::new(10.5, egui::FontFamily::Name("bold".into())), col);
            let w = (galley.size().x + 11.0).max(20.0);
            let h = 17.0;
            let b_rect = egui::Rect::from_min_size(egui::pos2(rect.max.x - w - 8.0, rect.center().y - h * 0.5), Vec2::new(w, h));
            p.rect_filled(b_rect, CornerRadius::same(9), col.gamma_multiply(0.18));
            p.galley(egui::pos2(b_rect.center().x - galley.size().x * 0.5, b_rect.center().y - galley.size().y * 0.5), galley, col);
        }

        if resp.on_hover_text(tip).clicked() {
            self.page = page;
        }
    }

    // ------------------------------------------------------------------ PLAY (HOME)
    fn home(&mut self, ui: &mut egui::Ui) {
        let page_w = (ui.available_width() - 14.0).max(400.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(page_w);
            ui.set_max_width(page_w);
            // Conditional alert banners (only shown when action is actually needed)
            if let Some((version, _)) = self.launcher_update.clone() {
                card_accent(theme::TEAL).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        dot(ui, theme::TEAL);
                        ui.label(bold(format!("Witch It+ {version} is available")).color(theme::TEAL));
                        ui.label(RichText::new(format!("(current: {})", crate::update::VERSION)).small().color(theme::MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let updating = self.updating_launcher();
                            if accent_btn(ui, if updating { "Updating…" } else { "Update & restart" }, theme::TEAL, !updating).clicked() { self.update_launcher() }
                        });
                    });
                });
                ui.add_space(10.0);
            }

            let Some(install) = self.install().cloned() else {
                card_accent(theme::ORANGE).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(bold("Witch It was not found").size(16.0).color(theme::ORANGE));
                    ui.label(RichText::new("Paste your Witch It folder (the one containing WitchIt and Engine):").color(theme::MUTED));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.manual_path).hint_text("…/steamapps/common/WitchIt").desired_width(420.0));
                        if primary(ui, "Use folder").clicked() { self.use_manual_path() }
                    });
                });
                return;
            };

            let mut mods_load = true;
            if let Some(registry) = game::proton_registry(&install) {
                if !game::loads_mods(&registry) {
                    mods_load = false;
                    card_accent(theme::ORANGE).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(bold("Proton / Wine setup needed").color(theme::ORANGE));
                                ui.label(RichText::new("Sets the dwmapi override in the game's Wine prefix so mods load automatically.").small().color(theme::MUTED));
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if accent_btn(ui, "Fix Proton", theme::ORANGE, true).clicked() {
                                    self.status = if self.running { "Close the game, then press Fix Proton again.".into() }
                                        else { game::make_load_mods(&registry).map(|_| "Fixed: Proton loads mods now.".to_string()).unwrap_or_else(|e| e) };
                                }
                            });
                        });
                    });
                    ui.add_space(10.0);
                }
            }

            let failed = self.failed_since_change();
            if !failed.is_empty() {
                card_accent(theme::RED).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(bold("A mod failed after your last change").color(theme::RED));
                    for (_, folder, now, before) in &failed {
                        ui.label(format!("{folder} {now} stopped working in the game (was {before})."));
                    }
                    ui.add_space(4.0);
                    if accent_btn(ui, "Roll back to earlier versions", theme::RED, true).clicked() { self.go_back() }
                });
                ui.add_space(10.0);
            }

            if self.needs_first_install() {
                card_accent(theme::ORANGE).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(bold("Witch It+ is not installed in this game yet").color(theme::ORANGE));
                            ui.label(RichText::new("Install Core & the mod loader first, then pick any mods or presets.").small().color(theme::MUTED));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary(ui, "Install Witch It+").clicked() { self.first_install() }
                        });
                    });
                });
                ui.add_space(10.0);
            }

            // HERO BANNER CARD
            let indexes = self.ready_indexes();
            let catalog = Catalog { indexes: &indexes };
            let (total_installed, user_installed, lib_installed) = self.installed_counts(&catalog);
            let active_preset_name = self.active_preset().map(|p| p.name.clone());

            let hero_frame = egui::Frame::new()
                .fill(Color32::from_rgb(0x21, 0x19, 0x38))
                .stroke(Stroke::new(1.0_f32, theme::BORDER_STRONG))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(egui::Margin::same(18));
            hero_frame.show(ui, |ui| {
                let inner_w = (page_w - 38.0).max(340.0);
                let cta_w = 162.0;
                let left_w = (inner_w - cta_w - 16.0).max(200.0);
                ui.set_width(inner_w);
                ui.set_max_width(inner_w);
                ui.horizontal_top(|ui| {
                    // Left column: Active profile & installed chips
                    ui.allocate_ui_with_layout(Vec2::new(left_w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(left_w);
                        ui.set_max_width(left_w);
                        eyebrow(ui, "Active profile");
                        let heading = match &active_preset_name {
                            Some(name) => name.clone(),
                            None if total_installed == 0 => "Plain Witch It (no mods)".into(),
                            None => "Custom mod set".into(),
                        };
                        ui.label(bold(heading).size(22.0).color(Color32::WHITE));
                        let summary = if total_installed == 0 {
                            format!("{} · pick a preset below or browse Mods", install.store.name())
                        } else {
                            format!("{total_installed} installed ({user_installed} mods + {lib_installed} libraries) · {}", install.store.name())
                        };
                        ui.label(RichText::new(summary).size(12.5).color(theme::MUTED));
                        if total_installed > 0 {
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                let mut shown = 0;
                                for (key, ver) in &self.installed {
                                    if catalog.get(key).is_some_and(is_library) { continue }
                                    if shown < 6 {
                                        let name = name_of(&catalog, key);
                                        badge(ui, &format!("{name} {}", short_version(ver)), theme::TEAL, &format!("{key} @ {ver}"));
                                        shown += 1;
                                    }
                                }
                                if user_installed > shown {
                                    chip_static(ui, &format!("+{} more mods", user_installed - shown));
                                }
                                if lib_installed > 0 {
                                    chip_static(ui, &format!("+{lib_installed} libraries"));
                                }
                            });
                        }
                    });

                    ui.add_space(14.0);

                    // Right column: Big Play CTA (fixed width, centered text, never clips)
                    ui.allocate_ui_with_layout(Vec2::new(cta_w, 0.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                        ui.set_width(cta_w);
                        ui.set_max_width(cta_w);
                        if self.running {
                            if ui.allocate_ui_with_layout(Vec2::new(cta_w, 42.0), egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                                ui.add_enabled(!self.busy(), egui::Button::new(bold("Close game").size(15.0).color(theme::BACKGROUND))
                                    .fill(theme::RED).corner_radius(CornerRadius::same(10)))
                            }).inner.clicked() {
                                self.close_game();
                            }
                        } else {
                            if ui.allocate_ui_with_layout(Vec2::new(cta_w, 42.0), egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                                ui.add(egui::Button::new(bold("Play").size(16.0).color(theme::BACKGROUND))
                                    .fill(theme::ORANGE).stroke(Stroke::NONE).corner_radius(CornerRadius::same(10)))
                            }).inner
                                .on_hover_text(if mods_load { "Start Witch It with your installed mods." } else { "Mods will not load until Proton is fixed above." })
                                .clicked() {
                                if let Err(e) = game::launch(&install, false) { self.status = e }
                            }
                            ui.add_space(5.0);
                            if ui.allocate_ui_with_layout(Vec2::new(cta_w, 30.0), egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                                ui.add(egui::Button::new(RichText::new("Play without mods").size(12.5).color(theme::MUTED))
                                    .fill(theme::CARD).stroke(Stroke::new(1.0_f32, theme::BORDER)).corner_radius(CornerRadius::same(9)))
                            }).inner
                                .on_hover_text("Starts plain Witch It once without removing your mods.")
                                .clicked() {
                                if let Err(e) = game::launch(&install, true) { self.status = e }
                            }
                        }
                    });
                });
            });

            ui.add_space(12.0);

            // UPDATES & SOURCES STRIP
            let updates = self.updates();
            let (err_sources, locked_sources) = self.unread_sources();

            let strip_frame = if !updates.is_empty() { card_accent(theme::ORANGE.gamma_multiply(0.75)) } else { card() };
            strip_frame.inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if self.indexes.len() < self.config.sources.len() {
                        ui.spinner();
                        ui.label(RichText::new("Checking sources for updates…").color(theme::MUTED));
                    } else if !updates.is_empty() {
                        dot(ui, theme::ORANGE);
                        let names: Vec<String> = updates.keys().take(4).map(|k| name_of(&catalog, k)).collect();
                        let extra = if updates.len() > 4 { format!(" +{}", updates.len() - 4) } else { String::new() };
                        ui.label(bold(format!("{} update{} available", updates.len(), if updates.len() == 1 { "" } else { "s" })).color(theme::ORANGE));
                        ui.label(RichText::new(format!("· {}{extra}", names.join(", "))).small().color(theme::MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add_enabled(!self.busy(), egui::Button::new(bold("Update all").size(12.5).color(theme::BACKGROUND))
                                .fill(theme::ORANGE).corner_radius(CornerRadius::same(8))).clicked() {
                                self.update_all();
                            }
                        });
                    } else {
                        dot(ui, theme::GREEN);
                        ui.label(RichText::new("All installed mods are up to date").color(theme::GREEN));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Refresh").clicked() { self.fetch() }
                        });
                    }
                });
                if !err_sources.is_empty() || !locked_sources.is_empty() {
                    ui.add_space(6.0);
                    for (_, msg) in &err_sources {
                        ui.horizontal(|ui| {
                            dot(ui, theme::RED);
                            ui.label(RichText::new(msg).small().color(theme::RED));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("Open Sources").clicked() { self.page = Page::Sources }
                            });
                        });
                    }
                    for name in &locked_sources {
                        ui.horizontal(|ui| {
                            dot(ui, theme::DIM);
                            ui.label(RichText::new(format!("{name} is private: its mods show once you add its token")).small().color(theme::MUTED));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("Add token").clicked() {
                                    self.page = Page::Sources;
                                    self.token_for = Some(name.clone());
                                    self.new_token.clear();
                                }
                            });
                        });
                    }
                }
            });

            ui.add_space(16.0);

            // QUICK SWITCH PRESETS GRID
            ui.horizontal(|ui| {
                eyebrow(ui, "Quick switch preset");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Manage presets").clicked() { self.page = Page::Presets }
                });
            });
            ui.add_space(4.0);

            if self.config.presets.is_empty() {
                card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("No presets saved yet. Save your current mod set or import a friend's preset code.").color(theme::MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Go to Presets").clicked() { self.page = Page::Presets }
                        });
                    });
                });
            } else {
                let mut picked: Option<Preset> = None;
                let presets = self.config.presets.clone();
                let cols = if ui.available_width() >= 680.0 { 3 } else { 2 };
                let gap = 10.0;
                let col_w = ((ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32).max(180.0);
                for chunk in presets.chunks(cols) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for preset in chunk {
                            let is_active = active_preset_name.as_deref() == Some(preset.name.as_str());
                            let frame = if is_active { card_accent(theme::TEAL) } else { card() };
                            ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                                ui.set_width(col_w);
                                ui.set_max_width(col_w);
                                let resp = clickable(ui, &preset.name, frame.inner_margin(egui::Margin::same(12)), |ui| {
                                    let inner_w = (col_w - 26.0).max(120.0);
                                    ui.set_width(inner_w);
                                    ui.set_max_width(inner_w);
                                    ui.vertical(|ui| {
                                        ui.set_width(inner_w);
                                        ui.set_min_height(66.0);
                                        ui.horizontal(|ui| {
                                            ui.label(bold(&preset.name).size(13.5).color(theme::TEXT));
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                if is_active {
                                                    badge(ui, "Active", theme::TEAL, "Currently installed");
                                                } else if !preset.host.is_empty() {
                                                    badge(ui, "Host", theme::MUTED, &format!("Saved from {}", preset.host));
                                                }
                                            });
                                        });
                                        let total = preset.mods.len();
                                        let mut main_names: Vec<String> = Vec::new();
                                        let mut libs = 0;
                                        for k in preset.mods.keys() {
                                            if catalog.get(k).is_some_and(is_library) { libs += 1; }
                                            else { main_names.push(name_of(&catalog, k)); }
                                        }
                                        let preview = if main_names.is_empty() {
                                            format!("{total} installed packages")
                                        } else {
                                            let head = main_names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
                                            let more = if main_names.len() > 3 { format!(" +{}", main_names.len() - 3) } else { String::new() };
                                            format!("{head}{more}")
                                        };
                                        ui.add(egui::Label::new(RichText::new(preview).size(11.5).color(theme::MUTED)).wrap());
                                        ui.label(RichText::new(format!("{total} total ({} mods + {libs} libs)", total - libs)).size(10.5).color(theme::DIM));
                                    });
                                }).response;
                                if resp.on_hover_text("Click to review and switch to this preset").clicked() {
                                    picked = Some(preset.clone());
                                }
                            });
                        }
                    });
                    ui.add_space(6.0);
                }
                if let Some(p) = picked { self.apply_preset(&p) }
            }
        });
    }

    // ------------------------------------------------------------------ MODS (DISCOVERY + INSPECTOR)
    fn mods_page(&mut self, ui: &mut egui::Ui) {
        let indexes = self.ready_indexes();
        let catalog = Catalog { indexes: &indexes };
        let (total_installed, _user_installed, lib_installed) = self.installed_counts(&catalog);

        // Build full catalog list for accurate pill counts
        let mut all_mods: Vec<(String, String, Mod)> = Vec::new();
        for (source, index) in &indexes {
            for (id, m) in &index.mods {
                all_mods.push((format!("{source}:{id}"), source.clone(), m.clone()));
            }
        }
        all_mods.sort_by_key(|(key, _, m)| (!self.installed.contains_key(key), display_name(resolve::split(key).1, m).to_lowercase()));

        // Local mods: the installed ones, and the library's builds of a mod no source has - not an old build
        // ("local:<folder>", made before manifests named their source) of a mod a source offers now: that one is in the
        // Library page; here it stood beside the mod itself as "Not installed", on Installed too (VM2 12-11).
        let source_folders: std::collections::BTreeSet<String> = all_mods.iter().flat_map(|(_, _, m)| m.folders.iter().cloned()).collect();
        let local_all: Vec<String> = self.local_keys().into_iter().filter(|k| self.installed.contains_key(k)
            || !(resolve::split(k).0 == "local" && source_folders.contains(resolve::split(k).1))).collect();
        let local_keys: Vec<String> = if self.mods_tab == ModsTab::Installed {
            local_all.iter().filter(|k| self.installed.contains_key(*k)).cloned().collect()
        } else { local_all.clone() };
        let count_visible = |tab: ModsTab| -> usize {
            if tab == ModsTab::Installed { return total_installed; }
            let remote = all_mods.iter().filter(|(k, _, m)| {
                if is_library(m) && !self.config.show_libraries && !self.pending.contains_key(k) { return false }
                match tab {
                    ModsTab::All => true,
                    ModsTab::Gameplay => matches!(primary_kind(m), Kind::Gameplay | Kind::Maps),
                    ModsTab::Creative => primary_kind(m) == Kind::Creative,
                    ModsTab::Utility => primary_kind(m) == Kind::Utility,
                    ModsTab::Installed => true,
                }
            }).count();
            if tab == ModsTab::All { remote + local_all.len() } else { remote }
        };
        let (cnt_all, cnt_gp, cnt_cr, cnt_ut) = (
            count_visible(ModsTab::All),
            count_visible(ModsTab::Gameplay),
            count_visible(ModsTab::Creative),
            count_visible(ModsTab::Utility),
        );

        // Row 1: Search + Filters + Refresh
        ui.horizontal(|ui| {
            let search_w = (ui.available_width() - 185.0).max(180.0);
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search mods by name or description…").desired_width(search_w));
            let active_filters = self.who.is_some() || self.config.show_libraries || self.config.show_prerelease;
            let f_label = if self.filters_open { "Hide filters" } else if active_filters { "Filters •" } else { "Filters" };
            if pill_button(ui, f_label, self.filters_open || active_filters).clicked() {
                self.filters_open = !self.filters_open;
            }
            if ui.button("Refresh").on_hover_text("Re-read all mod sources from GitHub").clicked() {
                self.fetch();
            }
        });

        // Row 2: Clean Category Pills
        ui.horizontal_wrapped(|ui| {
            for (tab, name) in [
                (ModsTab::All, format!("All ({cnt_all})")),
                (ModsTab::Gameplay, format!("Gameplay ({cnt_gp})")),
                (ModsTab::Creative, format!("Creative ({cnt_cr})")),
                (ModsTab::Utility, format!("Utility ({cnt_ut})")),
            ] {
                if pill_button(ui, &name, self.mods_tab == tab).clicked() { self.mods_tab = tab; }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = format!("Installed ({total_installed})");
                if pill_button(ui, &label, self.mods_tab == ModsTab::Installed).clicked() {
                    self.mods_tab = ModsTab::Installed;
                }
            });
        });

        // Collapsible Filters Drawer
        if self.filters_open {
            inset().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Who needs it:").size(12.0).color(theme::MUTED));
                    for (val, lbl) in [
                        (None, "Anyone"),
                        (Some(Who::Everyone), "Everyone"),
                        (Some(Who::Host), "Match host"),
                        (Some(Who::Builder), "Map makers"),
                        (Some(Who::Me), "Just me"),
                    ] {
                        if pill_button(ui, lbl, self.who == val).clicked() { self.who = val; }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.checkbox(&mut self.config.show_libraries, "Show libraries")
                        .on_hover_text("Libraries (Core, UIKit, MapKit…) are auto-installed with mods that need them.")
                        .changed() { self.save() }
                    if ui.checkbox(&mut self.config.show_prerelease, "Show pre-release versions in picker").changed() { self.save() }
                });
            });
        }

        ui.add_space(4.0);

        // Filter visible rows
        let words: Vec<String> = self.search.to_lowercase().split_whitespace().map(String::from).collect();
        let rows: Vec<(String, String, Mod)> = all_mods.into_iter().filter(|(key, _, m)| {
            let lib = is_library(m);
            if lib && !self.config.show_libraries && !self.pending.contains_key(key) { return false }
            match self.mods_tab {
                ModsTab::All => {}
                ModsTab::Gameplay => if !matches!(primary_kind(m), Kind::Gameplay | Kind::Maps) { return false },
                ModsTab::Creative => if primary_kind(m) != Kind::Creative { return false },
                ModsTab::Utility => if primary_kind(m) != Kind::Utility { return false },
                ModsTab::Installed => if !self.installed.contains_key(key) && !self.pending.contains_key(key) { return false },
            }
            if self.who.is_some_and(|w| w != who(m)) { return false }
            let hay = format!("{} {} {}", display_name(resolve::split(key).1, m), resolve::split(key).1, m.description).to_lowercase();
            words.iter().all(|w| hay.contains(w))
        }).collect();

        // Ensure selected_mod defaults to the first visually shown mod (respecting group order on All tab)
        if self.selected_mod.as_ref().is_none_or(|k| !rows.iter().any(|(rk, _, _)| rk == k) && !local_keys.contains(k)) {
            let first_grouped = if self.mods_tab == ModsTab::All && words.is_empty() {
                let rank = |m: &Mod| match primary_kind(m) {
                    Kind::Gameplay | Kind::Maps => 0,
                    Kind::Creative => 1,
                    Kind::Utility => 2,
                    Kind::Library => 3,
                };
                rows.iter().min_by_key(|(_, _, m)| rank(m)).map(|(k, _, _)| k.clone())
            } else {
                rows.first().map(|(k, _, _)| k.clone())
            };
            self.selected_mod = first_grouped.or_else(|| local_keys.first().cloned());
        }

        let pending = self.pending.len();
        let pending_bar_h = if pending > 0 { 54.0 } else { 0.0 };
        let body_h = (ui.available_height() - pending_bar_h).max(160.0);
        let wide = ui.available_width() >= 680.0;
        let drawer_w = if wide { 276.0 } else { 0.0 };
        let catalog_w = if wide { (ui.available_width() - drawer_w - 12.0).max(320.0) } else { ui.available_width() };

        ui.horizontal_top(|ui| {
            // LEFT: Discovery Card Grid
            ui.allocate_ui_with_layout(Vec2::new(catalog_w, body_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(catalog_w);
                ui.set_max_width(catalog_w);
                egui::ScrollArea::vertical().id_salt("mods-catalog").max_height(body_h).auto_shrink([false, false]).show(ui, |ui| {
                    let inner_cat_w = (catalog_w - 14.0).max(260.0);
                    ui.set_width(inner_cat_w);
                    ui.set_max_width(inner_cat_w);
                    if rows.is_empty() && local_keys.is_empty() {
                        card().show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(if !self.sources_read() { "Loading mod catalog…" } else { "No mods match the current search or filter." }).color(theme::MUTED));
                        });
                    } else if self.mods_tab == ModsTab::All && words.is_empty() {
                        // Grouped discovery view
                        for (group_title, pred) in [
                            ("Gameplay & Modes", (|m: &Mod| matches!(primary_kind(m), Kind::Gameplay | Kind::Maps)) as fn(&Mod) -> bool),
                            ("Creative & Building", |m: &Mod| primary_kind(m) == Kind::Creative),
                            ("Utilities", |m: &Mod| primary_kind(m) == Kind::Utility),
                            ("Libraries", |m: &Mod| primary_kind(m) == Kind::Library),
                        ] {
                            let group: Vec<&(String, String, Mod)> = rows.iter().filter(|(_, _, m)| pred(m)).collect();
                            if group.is_empty() { continue }
                            eyebrow(ui, group_title);
                            ui.add_space(3.0);
                            self.mod_grid(ui, &group, inner_cat_w);
                            ui.add_space(10.0);
                        }
                    } else {
                        let refs: Vec<&(String, String, Mod)> = rows.iter().collect();
                        self.mod_grid(ui, &refs, inner_cat_w);
                    }

                    // Honest disclosure when Installed tab hides installed libraries
                    if self.mods_tab == ModsTab::Installed && !self.config.show_libraries && lib_installed > 0 {
                        ui.add_space(6.0);
                        inset().show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("+ {lib_installed} required libraries also installed (Core, UIKit, …)")).size(12.0).color(theme::MUTED));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button("Show libraries").clicked() {
                                        self.config.show_libraries = true;
                                        self.save();
                                    }
                                });
                            });
                        });
                    }

                    // Local mods section
                    if !local_keys.is_empty() && (self.mods_tab == ModsTab::All || self.mods_tab == ModsTab::Installed) {
                        for (title, local) in [("Unlisted mods", false), ("Local mods", true)] {
                            let keys: Vec<&String> = local_keys.iter().filter(|k| self.is_local(k) == local).collect();
                            if keys.is_empty() { continue }
                            ui.add_space(10.0);
                            eyebrow(ui, title);
                            ui.add_space(3.0);
                            for key in keys { self.local_discovery_card(ui, key); }
                        }
                    }
                });
            });

            // RIGHT: Inspector Drawer (version picker, dependencies, What's new)
            if wide {
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(Vec2::new(drawer_w, body_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(drawer_w);
                    ui.set_max_width(drawer_w);
                    egui::Frame::new()
                        .fill(theme::PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::same(14))
                        .show(ui, |ui| {
                            let inner_d = (drawer_w - 30.0).max(200.0);
                            ui.set_width(inner_d);
                            ui.set_max_width(inner_d);
                            ui.set_min_height(body_h - 30.0);
                            egui::ScrollArea::vertical().id_salt("mod-inspector").max_height(body_h - 30.0).auto_shrink([false, false]).show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(inner_d - 8.0);
                                    ui.set_max_width(inner_d - 8.0);
                                    self.mod_inspector(ui, &catalog);
                                });
                            });
                        });
                });
            }
        });

        // Sticky Pending Changes Bar
        if pending > 0 {
            ui.add_space(8.0);
            card_accent(theme::ORANGE).inner_margin(egui::Margin::symmetric(14, 9)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    dot(ui, theme::ORANGE);
                    ui.label(bold(format!("{pending} pending change{}", if pending == 1 { "" } else { "s" })).color(theme::ORANGE));
                    ui.label(RichText::new("· dependencies resolved automatically").small().color(theme::MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if accent_btn(ui, "Review & Apply", theme::ORANGE, true).clicked() { self.apply_choices() }
                        if ui.button("Discard").clicked() { self.pending.clear() }
                    });
                });
            });
        }
    }

    fn mod_grid(&mut self, ui: &mut egui::Ui, items: &[&(String, String, Mod)], avail_w: f32) {
        let cols = if avail_w >= 480.0 { 2 } else { 1 };
        let gap = 9.0;
        let card_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).floor().max(220.0);
        for chunk in items.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (key, _source, m) in chunk {
                    ui.allocate_ui_with_layout(Vec2::new(card_w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(card_w);
                        ui.set_max_width(card_w);
                        self.mod_discovery_card(ui, key, m, card_w);
                    });
                }
            });
            ui.add_space(7.0);
        }
    }

    fn mod_discovery_card(&mut self, ui: &mut egui::Ui, key: &str, m: &Mod, width: f32) {
        let (_, id) = resolve::split(key);
        let selected = self.selected_mod.as_deref() == Some(key);
        let installed = self.installed.contains_key(key);
        let chosen = self.chosen(key);
        let will_have = chosen != Choice::None;
        let changed = self.pending.contains_key(key);

        let frame = if changed {
            card_accent(theme::ORANGE)
        } else if selected {
            card_accent(theme::TEAL)
        } else {
            card()
        };

        let inner_w = (width - 26.0).max(160.0);
        let inner_resp = clickable(ui, key, frame.inner_margin(egui::Margin::same(12)), |ui| {
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            ui.set_min_height(114.0);
            ui.vertical(|ui| {
                ui.set_width(inner_w);
                ui.set_max_width(inner_w);
                ui.set_min_height(114.0);
                let (icon, icon_col) = kind_style(primary_kind(m));
                let (who_txt, who_col, who_tip) = who(m).label();

                // Header: Icon + Name + Who tag
                ui.horizontal(|ui| {
                    match self.icons.get(key) {
                        Some(texture) => theme::image_tile(ui, texture),
                        None => theme::icon_tile(ui, icon, icon_col),
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(bold(display_name(id, m)).size(13.5).color(theme::TEXT));
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            dot(ui, who_col);
                            ui.label(RichText::new(who_txt).size(11.0).color(who_col)).on_hover_text(who_tip);
                        });
                    });
                });

                ui.add_space(5.0);
                // Description: at most three lines in a box of three lines, so every card is as tall as the
                // others (user 12-11: the tiles' heights differed); the whole text on hover and in the inspector.
                let desc = if m.description.is_empty() { "No description." } else { m.description.as_str() };
                let mut job = egui::text::LayoutJob::simple(desc.to_owned(), egui::FontId::proportional(12.0), theme::MUTED, inner_w);
                job.wrap.max_rows = 3;
                let desc_h = 3.0 * 16.0;
                ui.allocate_ui_with_layout(Vec2::new(inner_w, desc_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_min_height(desc_h);
                    ui.add(egui::Label::new(job)).on_hover_text(desc);
                });

                ui.add_space(7.0);
                // Footer: version + 1-click Install / Installed toggle
                let ver_text = match &chosen {
                    Choice::Version(v) | Choice::Track(_, v) => short_version(v),
                    Choice::None => self.default_install_choice(m).and_then(|c| c.version().cloned()).map(|v| short_version(&v)).unwrap_or_default(),
                };
                let mut action_clicked = false;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(ver_text).monospace().size(11.0).color(theme::DIM));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let btn = if changed && will_have {
                            accent_btn(ui, "+ Will install", theme::ORANGE, true)
                        } else if changed && !will_have {
                            danger_btn(ui, "Will remove")
                        } else if installed {
                            accent_btn(ui, "Installed", theme::TEAL, false).on_hover_text("Click to mark for removal (or change version in the inspector)")
                        } else {
                            accent_btn(ui, "+ Install", theme::ORANGE, false).on_hover_text("Install latest release (dependencies handled automatically)")
                        };
                        if btn.clicked() { action_clicked = true; }
                    });
                });
                action_clicked
            }).inner
        });

        if inner_resp.inner {
            self.selected_mod = Some(key.to_string());
            if will_have {
                self.choose(key, Choice::None);
            } else if let Some(default_c) = self.default_install_choice(m) {
                self.choose(key, default_c);
            }
        } else if inner_resp.response.clicked() {
            self.selected_mod = Some(key.to_string());
        }
    }

    /// Of the mods no source lists: is this one a local build (not a version some source had)?
    fn is_local(&self, key: &str) -> bool { self.installed.get(key).is_none_or(|v| resolve::dev(v)) }

    /// What becomes of an installed mod no source lists.
    fn unlisted_note(&self, key: &str) -> String {
        let why = self.unlisted(key);
        let next = if self.moved.contains_key(key) { "It comes from there with your next change." } else { "It stays as it is, without updates." };
        format!("{}{}. {next}", why[..1].to_uppercase(), &why[1..])
    }

    fn local_discovery_card(&mut self, ui: &mut egui::Ui, key: &str) {
        let selected = self.selected_mod.as_deref() == Some(key);
        let frame = if selected { card_accent(theme::TEAL) } else { card() };
        let resp = clickable(ui, key, frame.inner_margin(egui::Margin::same(11)), |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(bold(resolve::split(key).1).size(13.5));
                if self.is_local(key) { badge(ui, "Local", theme::MUTED, "Not from a source: built or copied into the game."); }
                else { badge(ui, if self.moved.contains_key(key) { "Moved" } else { "Unlisted" }, theme::ORANGE, &self.unlisted_note(key)); }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.version_choice_compact(ui, key, None);
                });
            });
        }).response;
        if resp.clicked() { self.selected_mod = Some(key.to_string()); }
        ui.add_space(5.0);
    }

    /// Right-hand Inspector Drawer for the currently selected mod.
    fn mod_inspector(&mut self, ui: &mut egui::Ui, catalog: &Catalog) {
        let Some(key) = self.selected_mod.clone() else {
            ui.label(RichText::new("Select any mod to see its versions, dependencies and changelog.").color(theme::MUTED));
            return;
        };
        let (source, id) = resolve::split(&key);
        let m_opt = catalog.get(&key).cloned();

        if let Some(m) = m_opt {
            let pk = primary_kind(&m);
            let kind_name = match pk { Kind::Gameplay | Kind::Maps => "Gameplay", Kind::Creative => "Creative", Kind::Utility => "Utility", Kind::Library => "Library" };
            eyebrow(ui, kind_name);
            ui.label(bold(display_name(id, &m)).size(17.5).color(Color32::WHITE));
            ui.label(RichText::new(source).size(11.0).color(theme::DIM));
            ui.add_space(6.0);

            if !m.description.is_empty() {
                ui.label(RichText::new(&m.description).size(12.5).color(theme::TEXT));
                ui.add_space(6.0);
            }

            // Who needs it box
            let (who_txt, who_col, who_tip) = who(&m).label();
            inset().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    dot(ui, who_col);
                    ui.label(bold(who_txt).size(12.0).color(who_col));
                });
                ui.label(RichText::new(who_tip).size(11.5).color(theme::MUTED));
            });

            ui.add_space(8.0);
            eyebrow(ui, "Version / Track");
            self.version_choice(ui, &key, Some(&m));

            let chosen = self.chosen(&key);
            let active_ver = chosen.version().cloned()
                .or_else(|| self.default_install_choice(&m).and_then(|c| c.version().cloned()));

            // Auto-installed dependencies
            if let Some(v) = active_ver.as_deref().and_then(|v| m.versions.get(v)) {
                if !v.needs.is_empty() {
                    ui.add_space(8.0);
                    eyebrow(ui, "Auto-installed dependencies");
                    ui.horizontal_wrapped(|ui| {
                        for dep_key in v.needs.keys() {
                            let full = if dep_key.contains(':') { dep_key.clone() } else { format!("{source}:{dep_key}") };
                            chip_static(ui, &name_of(catalog, &full));
                        }
                    });
                }
            }

            // Lazy release notes ("What's new")
            if let Some(ver) = &active_ver {
                ui.add_space(8.0);
                eyebrow(ui, &format!("What's new ({})", short_version(ver)));
                if resolve::dev(ver) {
                    ui.label(RichText::new("Local build (no GitHub release notes).").small().color(theme::DIM));
                } else {
                    self.fetch_note_for(&key, ver);
                    match self.notes.get(&(key.clone(), ver.clone())) {
                        None | Some(None) => {
                            ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new("Loading release notes…").small().color(theme::DIM)); });
                        }
                        Some(Some(txt)) if txt.trim().is_empty() => {
                            ui.label(RichText::new("No release notes for this version.").small().color(theme::DIM));
                        }
                        Some(Some(txt)) => {
                            ui.label(RichText::new(txt.trim()).size(11.5).color(theme::MUTED));
                        }
                    }
                }
            }

            if !m.folders.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new(format!("Folders: {}", m.folders.join(", "))).size(11.0).color(theme::DIM));
            }

            ui.add_space(10.0);
            let will_have = chosen != Choice::None;
            let btn_w = ui.available_width();
            if will_have {
                if ui.allocate_ui_with_layout(Vec2::new(btn_w, 34.0), egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                    ui.add(egui::Button::new(bold("Remove mod").size(13.0).color(theme::RED))
                        .fill(theme::RED.gamma_multiply(0.14)).stroke(Stroke::new(1.0_f32, theme::RED.gamma_multiply(0.45)))
                        .corner_radius(CornerRadius::same(9)))
                }).inner.clicked() {
                    self.choose(&key, Choice::None);
                }
            } else if let Some(def) = self.default_install_choice(&m) {
                if ui.allocate_ui_with_layout(Vec2::new(btn_w, 34.0), egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                    ui.add(egui::Button::new(bold(format!("+ Install {}", display_name(id, &m))).size(13.0).color(theme::BACKGROUND))
                        .fill(theme::ORANGE).stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(9)))
                }).inner.clicked() {
                    self.choose(&key, def);
                }
            }
        } else {
            // Local mod inspector
            let local = self.is_local(&key);
            eyebrow(ui, if local { "Local mod" } else { "Unlisted mod" });
            ui.label(bold(id).size(17.5).color(Color32::WHITE));
            let note = if local { "Built or copied locally — not managed by a remote source.".to_string() } else { self.unlisted_note(&key) };
            ui.label(RichText::new(note).size(12.0).color(theme::MUTED));
            ui.add_space(8.0);
            eyebrow(ui, "Version");
            self.version_choice(ui, &key, None);
        }
    }

    /// The versions of a mod only the library has, newest first: its local builds, all of one no source lists.
    fn builds(&self, key: &str, listed: bool) -> Vec<String> {
        self.library.iter().filter(|e| e.key == key && (!listed || resolve::dev(&e.version))).rev().map(|e| e.version.clone()).collect()
    }

    fn version_choice_compact(&mut self, ui: &mut egui::Ui, key: &str, m: Option<&Mod>) -> Choice {
        let now = self.installed_choice(key);
        // (a mod no source lists follows nothing: it is just its version)
        let plain = |c: Choice| match c { Choice::Track(_, v) if m.is_none() => Choice::Version(v), c => c };
        let (installed, chosen) = (plain(now.clone()), plain(self.chosen(key)));
        let builds = self.builds(key, m.is_some());
        let mut selected = chosen.clone();
        let named = |c: &Choice| if *c == installed { format!("{} (installed)", choice_label(c)) } else { choice_label(c) };
        let width = ui.available_width().clamp(160.0, 236.0);
        egui::ComboBox::from_id_salt(("version", key)).selected_text(choice_label(&selected)).width(width).show_ui(ui, |ui| {
            ui.selectable_value(&mut selected, Choice::None, "Not installed");
            if let Some(m) = m {
                if let Some(v) = resolve::track(m, "latest") {
                    let c = Choice::Track("latest".into(), v);
                    ui.selectable_value(&mut selected, c.clone(), choice_label(&c)).on_hover_text("Follows new stable releases automatically.");
                }
                if let Some(v) = resolve::track(m, "nightly").filter(|_| resolve::newest_nightly(m).is_some()) {
                    let c = Choice::Track("nightly".into(), v);
                    // (only with pre-release versions shown - user 12-11 - or when it is what stands now)
                    if self.config.show_prerelease || chosen == c || installed == c {
                        ui.selectable_value(&mut selected, c.clone(), choice_label(&c))
                            .on_hover_text("Experimental pre-release track: follows the newest nightly builds (may contain bugs) or releases, whichever is newer.");
                    }
                }
                ui.separator();
                for v in version_list(m, self.config.show_prerelease) {
                    let c = Choice::Version(v);
                    ui.selectable_value(&mut selected, c.clone(), named(&c));
                }
            }
            if !builds.is_empty() {
                ui.separator();
                for v in &builds {
                    let c = Choice::Version(v.clone());
                    ui.selectable_value(&mut selected, c.clone(), named(&c))
                        .on_hover_text(if resolve::dev(v) { "Local build stored in your Library." } else { "Stored in your Library." });
                }
            }
        });
        if selected != chosen { self.choose(key, if selected == installed { now } else { selected }) }
        installed
    }

    /// The inspector's version list, with what is installed now while another choice waits.
    fn version_choice(&mut self, ui: &mut egui::Ui, key: &str, m: Option<&Mod>) {
        let installed = self.version_choice_compact(ui, key, m);
        if installed != Choice::None && self.pending.contains_key(key) {
            ui.label(RichText::new(format!("Currently installed: {}", choice_label(&installed))).size(11.0).color(theme::ORANGE));
        }
    }

    // ------------------------------------------------------------------ PRESETS
    fn presets_page(&mut self, ui: &mut egui::Ui) {
        let indexes = self.ready_indexes();
        let catalog = Catalog { indexes: &indexes };
        let active_name = self.active_preset().map(|p| p.name.clone());

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.heading("Presets");
                ui.label(RichText::new("Switch complete mod sets in one click, or share a preset code with friends.").small().color(theme::MUTED));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if pill_button(ui, "Import", self.import_preset_open).clicked() {
                    self.import_preset_open = !self.import_preset_open;
                    self.save_preset_open = false;
                }
                if accent_btn(ui, "+ Save current", theme::TEAL, self.save_preset_open).clicked() {
                    self.save_preset_open = !self.save_preset_open;
                    self.import_preset_open = false;
                }
            });
        });

        if self.save_preset_open {
            ui.add_space(6.0);
            card_accent(theme::TEAL).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(bold("Save currently installed mods & settings as a preset"));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.new_preset).hint_text("Preset name…").desired_width(280.0));
                    if accent_btn(ui, "Save", theme::TEAL, true).clicked() && !self.new_preset.trim().is_empty() {
                        let name = self.new_preset.trim().to_string();
                        self.save_preset(&name);
                        self.new_preset.clear();
                        self.save_preset_open = false;
                    }
                    if ui.button("Cancel").clicked() { self.save_preset_open = false }
                });
            });
        }

        if self.import_preset_open {
            ui.add_space(6.0);
            card_accent(theme::ORANGE).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(bold("Import preset from code or file path"));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.import_text).hint_text("Paste preset code or path to .json file…").desired_width(420.0));
                    if accent_btn(ui, "Import", theme::ORANGE, true).clicked() {
                        self.import_preset();
                        if self.import_text.is_empty() { self.import_preset_open = false; }
                    }
                    if ui.button("Cancel").clicked() { self.import_preset_open = false }
                });
            });
        }

        ui.add_space(6.0);
        if ui.checkbox(&mut self.config.save_host_presets, "Automatically save presets from hosts I join").changed() { self.save() }
        ui.add_space(6.0);

        let mut remove = None;
        let mut apply = None;
        let mut status = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (i, preset) in self.config.presets.iter().enumerate() {
                let is_active = active_name.as_deref() == Some(preset.name.as_str());
                let frame = if is_active { card_accent(theme::TEAL) } else { card() };
                frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let total = preset.mods.len();
                    let mut main_mods = Vec::new();
                    let mut lib_names = Vec::new();
                    for (k, v) in &preset.mods {
                        let ver = match v.as_str() { "latest" => "latest", "nightly" => "nightly", other => other };
                        let label = format!("{} · {ver}", name_of(&catalog, k));
                        if catalog.get(k).is_some_and(is_library) { lib_names.push(label); } else { main_mods.push(label); }
                    }
                    ui.horizontal(|ui| {
                        ui.label(bold(&preset.name).size(14.5).color(Color32::WHITE));
                        if is_active { badge(ui, "Active", theme::TEAL, "Matches your currently installed mods"); }
                        if !preset.host.is_empty() { badge(ui, "Host's set", theme::PURPLE, &format!("Saved from server {}", preset.host)); }
                        ui.label(RichText::new(format!("{total} total ({} mods + {} libs)", main_mods.len(), lib_names.len())).small().color(theme::DIM));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if danger_btn(ui, "Delete").clicked() { remove = Some(i) }
                            if ui.button("Save file").on_hover_text("Export preset as a file to share.").clicked() {
                                status = Some(match crate::care::save_preset_file(preset) {
                                    Ok(path) => { crate::care::reveal(&path); format!("Saved {}.", path.display()) }
                                    Err(e) => e,
                                });
                            }
                            if ui.button("Copy code").on_hover_text("Copy one-line code to paste in chat.").clicked() {
                                ui.ctx().copy_text(crate::care::preset_code(preset));
                                status = Some(format!("Copied code for “{}”.", preset.name));
                            }
                            if accent_btn(ui, if is_active { "Re-apply" } else { "Activate" }, theme::TEAL, !is_active).clicked() {
                                apply = Some(preset.clone());
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for m in &main_mods { chip_static(ui, m); }
                        if !lib_names.is_empty() {
                            badge(ui, &format!("+{} libraries", lib_names.len()), theme::MUTED, &lib_names.join("\n"));
                        }
                    });
                    if !preset.settings.is_empty() {
                        ui.label(RichText::new(format!("Includes saved settings for {} mod(s)", preset.settings.len())).small().color(theme::DIM));
                    }
                    let mut lost: BTreeMap<String, Vec<String>> = BTreeMap::new();
                    for (k, v) in preset.mods.iter().filter(|(k, v)| !self.available(k, v)) {
                        let why = if resolve::split(k).0 == "local" || resolve::dev(v) { "local builds no longer in Library".to_string() }
                            else { format!("{}, not in Library", self.unlisted(k)) };
                        lost.entry(why).or_default().push(format!("{} {v}", resolve::split(k).1));
                    }
                    for (why, mods) in &lost {
                        ui.label(RichText::new(format!("Unavailable: {} — {why}", mods.join(", "))).small().color(theme::RED));
                    }
                });
                ui.add_space(7.0);
            }
        });
        if let Some(text) = status { self.status = text }
        if let Some(i) = remove { self.config.presets.remove(i); self.save() }
        if let Some(preset) = apply { self.apply_preset(&preset) }
    }

    // ------------------------------------------------------------------ LIBRARY (VERSIONS & LOCAL BUILDS)
    fn versions_page(&mut self, ui: &mut egui::Ui) {
        let entries = self.registry();
        let users = crate::registry::users(&self.config.presets, |k, v| self.preset_version(k, v));
        let total_bytes: u64 = entries.iter().map(|e| e.bytes).sum();
        let unused: Vec<crate::registry::Entry> = entries.iter()
            .filter(|e| !users.contains_key(&(e.key.clone(), e.version.clone())) && self.installed.get(&e.key) != Some(&e.version))
            .cloned().collect();

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.heading("Library");
                ui.label(RichText::new(format!("{} stored versions · {:.1} MB total (downloaded archives & local builds)", entries.len(), total_bytes as f64 / 1e6)).small().color(theme::MUTED));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !unused.is_empty() && danger_btn(ui, &format!("Clean {} unused", unused.len()))
                    .on_hover_text("Delete versions not installed and not used by any preset.").clicked() {
                    self.deleting_many = Some(unused.clone());
                }
                if let Some(game) = self.game() {
                    if ui.button("Open Mods folder").on_hover_text("Open ue4ss/Mods in your file manager.").clicked() {
                        crate::care::reveal(&game.root.join("ue4ss").join("Mods"));
                    }
                }
            });
        });

        ui.add_space(8.0);
        card().inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(bold("Add local build"));
                ui.add(egui::TextEdit::singleline(&mut self.new_build).hint_text("Path to a mod folder containing manifest.lua…").desired_width((ui.available_width() - 210.0).max(200.0)));
                if ui.button("+ Add build").clicked() { self.add_build() }
            });
        });

        ui.add_space(8.0);
        egui::ScrollArea::vertical().show(ui, |ui| {
            let indexes = self.ready_indexes();
            let catalog = Catalog { indexes: &indexes };
            for e in &entries {
                let name = name_of(&catalog, &e.key);
                let used = users.get(&(e.key.clone(), e.version.clone())).cloned().unwrap_or_default();
                let installed = self.installed.get(&e.key) == Some(&e.version);
                card().inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(bold(&name));
                        ui.label(RichText::new(&e.version).monospace().color(theme::TEAL));
                        if resolve::dev(&e.version) { badge(ui, "Local build", theme::PURPLE, "Built or copied locally, not downloaded from a source."); }
                        if installed { badge(ui, "Installed", theme::GREEN, "Currently installed in the game."); }
                        let size_txt = if e.bytes < 100_000 { format!("{} KB", (e.bytes / 1024).max(1)) } else { format!("{:.1} MB", e.bytes as f64 / 1e6) };
                        ui.label(RichText::new(size_txt).small().color(theme::DIM));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add_enabled(!installed, egui::Button::new(RichText::new("Delete").size(12.0).color(if installed { theme::DIM } else { theme::RED })))
                                .on_disabled_hover_text("Currently installed in the game.").clicked() {
                                self.deleting = Some(e.clone());
                            }
                        });
                    });
                    if !used.is_empty() {
                        ui.label(RichText::new(format!("Used by presets: {}", used.join(", "))).small().color(theme::MUTED));
                    }
                });
                ui.add_space(5.0);
            }
        });
    }

    // ------------------------------------------------------------------ SOURCES
    fn sources_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.heading("Sources");
                ui.label(RichText::new("GitHub repositories offering Witch It+ mods. Private repos need a read-only token (Contents: read).").small().color(theme::MUTED));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Refresh all").clicked() { self.fetch() }
            });
        });
        ui.add_space(8.0);

        let mut remove = None;
        let mut token_set: Option<(String, String)> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for source in self.config.sources.clone() {
                let has_token = source.token.is_some();
                card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(bold(&source.name).size(14.0));
                        if source.name == crate::mods::BASE_SOURCE { badge(ui, "Base", theme::MUTED, "Required core libraries — cannot be removed."); }
                        if has_token { badge(ui, "Token", theme::TEAL, "Stored securely in your system keyring / DPAPI."); }
                        match self.indexes.get(&source.name) {
                            None => { ui.spinner(); }
                            Some(Ok(index)) => { badge(ui, &format!("{} mods", index.mods.len()), theme::GREEN, "Synced successfully"); }
                            Some(Err(e)) if needs_token(has_token, e) => {
                                badge(ui, "Needs a token", theme::MUTED, "A private repository: its mods show once you add a read-only token (Contents: read) from its owner.");
                            }
                            Some(Err(e)) => { ui.label(RichText::new(e).small().color(theme::RED)); }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if source.name != crate::mods::BASE_SOURCE && danger_btn(ui, "Remove")
                                .on_hover_text("Installed mods stay; they will no longer receive updates.").clicked() {
                                remove = Some(source.name.clone());
                            }
                            let editing = self.token_for.as_deref() == Some(source.name.as_str());
                            if !editing && ui.button(if has_token { "Change token" } else { "Add token" }).clicked() {
                                self.token_for = Some(source.name.clone());
                                self.new_token.clear();
                            }
                        });
                    });
                    if self.token_for.as_deref() == Some(source.name.as_str()) {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut self.new_token).password(true).hint_text("github_pat_…").desired_width(320.0));
                            if accent_btn(ui, "Save token", theme::TEAL, true).clicked() { token_set = Some((source.name.clone(), self.new_token.clone())) }
                            if has_token && danger_btn(ui, "Forget").clicked() { token_set = Some((source.name.clone(), String::new())) }
                            if ui.button("Cancel").clicked() { self.token_for = None }
                        });
                    }
                });
                ui.add_space(6.0);
            }

            ui.add_space(6.0);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(bold("Add a source"));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.new_source).hint_text("owner/repo or GitHub URL").desired_width(260.0));
                    if self.token_for.is_none() {
                        ui.add(egui::TextEdit::singleline(&mut self.new_token).password(true).hint_text("token (only if private)").desired_width(220.0));
                    }
                    if accent_btn(ui, "+ Add", theme::TEAL, true).clicked() { self.add_source() }
                });
            });
        });

        if let Some(name) = remove { self.remove_source(&name) }
        if let Some((name, token)) = token_set { self.set_token(&name, &token); self.token_for = None; self.new_token.clear(); }
    }

    // ------------------------------------------------------------------ SETTINGS
    fn settings_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("Settings");
        ui.add_space(6.0);

        egui::ScrollArea::vertical().show(ui, |ui| {
            // 1. Game & Maintenance
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(bold("Game installation").size(14.5));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(if self.show_change_folder { "Hide custom path" } else { "Pick custom folder" }).clicked() {
                            self.show_change_folder = !self.show_change_folder;
                        }
                    });
                });
                if self.installs.is_empty() {
                    ui.label(RichText::new("Witch It was not detected automatically. Enter its folder below.").color(theme::ORANGE));
                    self.show_change_folder = true;
                }
                let mut picked = None;
                for (i, install) in self.installs.iter().enumerate() {
                    let store = install.store.name();
                    if ui.radio(self.chosen == i, format!("{store}: {}", install.win64.display())).clicked() { picked = Some(i) }
                }
                if let Some(i) = picked { self.chosen = i; self.read_installed() }

                if self.show_change_folder {
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.manual_path).hint_text("…/steamapps/common/WitchIt").desired_width(380.0));
                        if ui.button("Use folder").clicked() { self.use_manual_path() }
                    });
                }

                if let Some(install) = self.install().cloned() {
                    ui.add_space(4.0);
                    if let Some(registry) = game::proton_registry(&install) {
                        ui.horizontal(|ui| {
                            if game::loads_mods(&registry) {
                                dot(ui, theme::GREEN);
                                ui.label(RichText::new("Wine / Proton is configured to load mods.").small().color(theme::GREEN));
                            } else {
                                dot(ui, theme::ORANGE);
                                ui.label(RichText::new("Wine / Proton dwmapi override is missing.").small().color(theme::ORANGE));
                                if accent_btn(ui, "Fix Proton", theme::ORANGE, true).clicked() {
                                    self.status = if self.running { "Close the game first.".into() }
                                        else { game::make_load_mods(&registry).map(|_| "Fixed.".to_string()).unwrap_or_else(|e| e) };
                                }
                            }
                        });
                        ui.add_space(4.0);
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(!self.busy(), egui::Button::new("Verify & repair mods"))
                            .on_hover_text("Compares installed files against cached archives and restores any differences (keeps settings).").clicked() {
                            self.check_and_repair();
                        }
                        if ui.button("Save bug report")
                            .on_hover_text("Creates a zip with UE4SS log, installed mod list and launcher config (no tokens).").clicked() {
                            self.bug_report();
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add_enabled(!self.busy() && !self.installed.is_empty(),
                                egui::Button::new(bold("Remove all mods").size(12.5).color(theme::RED))
                                    .fill(theme::RED.gamma_multiply(0.14)).stroke(Stroke::new(1.0_f32, theme::RED.gamma_multiply(0.45))))
                                .on_hover_text("Uninstalls all mods and the mod loader (keeps presets and Library cache).").clicked() {
                                self.uninstalling = true;
                            }
                        });
                    });
                }
            });

            ui.add_space(10.0);

            // 2. Launcher Updates
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(bold("Witch It+ launcher").size(14.5));
                    ui.label(RichText::new(format!("v{}", crate::update::VERSION)).small().color(theme::DIM));
                });
                let mut changed = false;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Automatic updates:").color(theme::MUTED));
                    for (value, label) in [("auto", "Auto"), ("ask", "Ask me"), ("never", "Never")] {
                        if pill_button(ui, label, self.config.launcher_updates == value).clicked() {
                            self.config.launcher_updates = value.into();
                            changed = true;
                        }
                    }
                });
                if changed { self.save(); self.recheck_launcher() }
            });
        });
    }

    // ------------------------------------------------------------------ DIALOGS (MODALS)
    fn dialogs(&mut self, ctx: &egui::Context) {
        let room = (ctx.content_rect().height() - 300.0).max(120.0);
        if let Some(proposal) = &self.proposal {
            let indexes = self.ready_indexes();
            let catalog = Catalog { indexes: &indexes };
            let mut answer = None;
            egui::Modal::new(egui::Id::new("proposal")).show(ctx, |ui| {
                ui.set_width(540.0);
                ui.heading(&proposal.request.title);
                ui.add_space(6.0);
                inset().show(ui, |ui| {
                    egui::ScrollArea::vertical().id_salt("changes-scroll").max_height(room).show(ui, |ui| {
                        egui::Grid::new("changes").num_columns(3).spacing([14.0, 6.0]).show(ui, |ui| {
                            for row in change_rows(&catalog, &proposal.changes) {
                                ui.label(bold(row.name));
                                ui.label(RichText::new(row.text).monospace().size(12.0).color(theme::TEAL));
                                ui.label(RichText::new(row.why).small().color(theme::MUTED));
                                ui.end_row();
                            }
                        });
                    });
                });
                let notes: Vec<(String, String)> = proposal.changes.iter().filter_map(|c| {
                    let to = c.to.clone()?;
                    let text = self.notes.get(&(c.key.clone(), to.clone()))?.clone()?;
                    (!text.is_empty()).then(|| (format!("{} {to}", name_of(&catalog, &c.key)), text))
                }).collect();
                if !notes.is_empty() {
                    ui.add_space(6.0);
                    ui.collapsing("What's new", |ui| {
                        egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                            for (title, text) in &notes {
                                ui.label(bold(title));
                                ui.label(RichText::new(text).small().color(theme::MUTED));
                                ui.add_space(4.0);
                            }
                        });
                    });
                }
                if self.running {
                    ui.add_space(6.0);
                    ui.label(RichText::new("Witch It is running: changes take effect after you restart the game.").color(theme::ORANGE));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if primary(ui, "Apply").clicked() { answer = Some(true) }
                    if ui.button("Cancel").clicked() { answer = Some(false) }
                });
            });
            match answer {
                Some(true) => self.accept(),
                Some(false) => self.proposal = None,
                None => {}
            }
        }
        if let Some(entry) = self.deleting.clone() {
            let users = crate::registry::users(&self.config.presets, |k, v| self.preset_version(k, v)).get(&(entry.key.clone(), entry.version.clone())).cloned().unwrap_or_default();
            let refetch = self.in_source(&entry.key, &entry.version);
            let mut answer = None;
            egui::Modal::new(egui::Id::new("delete-version")).show(ctx, |ui| {
                ui.set_width(480.0);
                ui.heading(format!("Delete {} {}?", resolve::split(&entry.key).1, entry.version));
                if resolve::dev(&entry.version) {
                    ui.label(RichText::new("Local build: it cannot be downloaded again.").color(theme::ORANGE));
                }
                if users.is_empty() {
                    ui.label(RichText::new("No preset uses this version.").color(theme::MUTED));
                } else if refetch {
                    ui.label(format!("Used by presets: {}. Still available in its source (will re-download if needed).", users.join(", ")));
                } else {
                    ui.label(RichText::new(format!("Used by presets that will no longer work: {}. Not available in any source.", users.join(", "))).color(theme::RED));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if danger_btn(ui, "Delete").clicked() { answer = Some(true) }
                    if ui.button("Keep").clicked() { answer = Some(false) }
                });
            });
            match answer {
                Some(true) => { self.delete_version(&entry); self.deleting = None }
                Some(false) => self.deleting = None,
                None => {}
            }
        }
        if let Some(entries) = self.deleting_many.clone() {
            let lost: Vec<String> = entries.iter().filter(|e| !self.in_source(&e.key, &e.version))
                .map(|e| format!("{} {}{}", resolve::split(&e.key).1, e.version, if resolve::dev(&e.version) { " (local build)" } else { "" }))
                .collect();
            let mut answer = None;
            egui::Modal::new(egui::Id::new("delete-many")).show(ctx, |ui| {
                ui.set_width(520.0);
                ui.heading(format!("Delete {} unused versions?", entries.len()));
                ui.label(RichText::new("Not installed and not referenced by any preset.").color(theme::MUTED));
                if !lost.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!("{} of them cannot be re-downloaded from any source:", lost.len())).color(theme::ORANGE));
                    inset().show(ui, |ui| {
                        egui::ScrollArea::vertical().max_height(160.0).auto_shrink([false, true]).show(ui, |ui| {
                            for line in &lost { ui.label(line); }
                        });
                    });
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if danger_btn(ui, "Delete all").clicked() { answer = Some(true) }
                    if ui.button("Keep everything").clicked() { answer = Some(false) }
                });
            });
            match answer {
                Some(true) => { for e in &entries { self.delete_version(e) } self.deleting_many = None }
                Some(false) => self.deleting_many = None,
                None => {}
            }
        }
        if let Some((preset, sources)) = self.trusting.clone() {
            let mut answer = None;
            egui::Modal::new(egui::Id::new("trust")).show(ctx, |ui| {
                ui.set_width(520.0);
                ui.heading(format!("Add sources for “{}”?", preset.name));
                ui.label(format!("This preset uses mods from {} not yet in your Sources:", if sources.len() == 1 { "a repository" } else { "repositories" }));
                for s in &sources { ui.label(bold(format!("github.com/{s}")).color(theme::TEAL)); }
                ui.label(RichText::new("Only add sources from authors you trust.").color(theme::ORANGE));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if primary(ui, "Add & switch").clicked() { answer = Some(true) }
                    if ui.button("Cancel").clicked() { answer = Some(false) }
                });
            });
            match answer {
                Some(true) => self.trust_and_apply(),
                Some(false) => self.trusting = None,
                None => {}
            }
        }
        if self.uninstalling {
            let mut answer = None;
            egui::Modal::new(egui::Id::new("uninstall")).show(ctx, |ui| {
                ui.set_width(480.0);
                ui.heading("Remove all mods?");
                ui.label("Removes every mod and the mod loader so Witch It launches plain. Your presets, mod settings and Library cache are kept.");
                if self.running { ui.label(RichText::new("Close the game first.").color(theme::ORANGE)); }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(!self.running, egui::Button::new(bold("Remove all").color(theme::RED))
                        .fill(theme::RED.gamma_multiply(0.16)).stroke(Stroke::new(1.0_f32, theme::RED))).clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Cancel").clicked() { answer = Some(false) }
                });
            });
            match answer {
                Some(true) => { self.uninstalling = false; self.uninstall_all() }
                Some(false) => self.uninstalling = false,
                None => {}
            }
        }
        if let Some((sources, request)) = self.missing_sources.clone() {
            let title = request.title;
            let mut answer = None;
            egui::Modal::new(egui::Id::new("missing-sources")).show(ctx, |ui| {
                ui.set_width(520.0);
                ui.heading(format!("{title}: add {}?", if sources.len() == 1 { "source" } else { "sources" }));
                ui.label("A selected mod requires dependencies from sources you do not have:");
                for s in &sources { ui.label(bold(format!("github.com/{s}")).color(theme::TEAL)); }
                ui.label(RichText::new("Only add sources from authors you trust.").color(theme::ORANGE));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if primary(ui, "Add & continue").clicked() { answer = Some(true) }
                    if ui.button("Cancel").clicked() { answer = Some(false) }
                });
            });
            match answer {
                Some(true) => self.add_missing_sources(),
                Some(false) => self.missing_sources = None,
                None => {}
            }
        }
        if let Some(problems) = &self.problems {
            let mut close = false;
            egui::Modal::new(egui::Id::new("problems")).show(ctx, |ui| {
                ui.set_width(520.0);
                ui.heading("Incompatible mod versions");
                inset().show(ui, |ui| {
                    egui::ScrollArea::vertical().id_salt("problems-scroll").max_height(room).show(ui, |ui| {
                        for p in problems {
                            ui.label(format!("{}: {}", resolve::split(&p.key).1, p.text));
                        }
                    });
                });
                ui.add_space(8.0);
                if ui.button("Back").clicked() { close = true }
            });
            if close { self.problems = None }
        }
    }
}

struct ChangeRow { name: String, text: String, why: String }

/// A mod's name for people: its source's, else its id (a local mod's folder).
fn name_of(catalog: &Catalog, key: &str) -> String {
    let id = resolve::split(key).1;
    catalog.get(key).map(|m| display_name(id, m)).unwrap_or_else(|| id.to_string())
}

/// The proposal's changes, one row per mod.
fn change_rows(catalog: &Catalog, changes: &[resolve::Change]) -> Vec<ChangeRow> {
    changes.iter().map(|c| {
        let text = match (&c.from, &c.to) {
            (None, Some(to)) => format!("+ {to}"),
            (Some(from), None) => format!("- {from}"),
            (Some(from), Some(to)) if from == to => to.clone(),
            (Some(from), Some(to)) => format!("{from}  ->  {to}"),
            (None, None) => String::new(),
        };
        ChangeRow { name: name_of(catalog, &c.key), text, why: c.why.clone() }
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clicks at a point of a card with a button and a text on it: (card clicked, button clicked).
    fn click(at: fn(egui::Rect, egui::Rect, egui::Rect) -> egui::Pos2) -> (bool, bool) {
        let ctx = egui::Context::default();
        let mut rects = [egui::Rect::NOTHING; 3];
        let mut hit = (false, false);
        for step in 0..4 {
            let pos = at(rects[0], rects[1], rects[2]);
            let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            let events = match step { 0 => vec![], 1 => vec![egui::Event::PointerMoved(pos)], 2 => vec![press(true)], _ => vec![press(false)] };
            let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let card = clickable(ui, "a", card(), |ui| {
                        ui.set_min_size(Vec2::new(300.0, 100.0));
                        (ui.label("text").rect, ui.button("button"))
                    });
                    rects = [card.response.rect, card.inner.0, card.inner.1.rect];
                    hit = (hit.0 || card.response.clicked(), hit.1 || card.inner.1.clicked());
                });
            });
        }
        hit
    }

    #[test]
    fn a_cards_button_is_clicked_before_the_card() {
        assert_eq!(click(|_, _, button| button.center()), (false, true));
        assert_eq!(click(|_, text, _| text.center()), (true, false));
        assert_eq!(click(|card, _, _| card.right_bottom() - Vec2::splat(20.0)), (true, false));
    }
}
