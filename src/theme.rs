// The window's look: deep twilight obsidian-plum with crisp 1px borders, teal & amber accents,
// custom vector icons painted via egui::Painter, and Nunito typography.
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Pos2, Rect, Sense, Stroke, Vec2};
use std::sync::Arc;

pub const BACKGROUND: Color32 = Color32::from_rgb(0x13, 0x10, 0x1c);
pub const PANEL: Color32 = Color32::from_rgb(0x18, 0x14, 0x25);
pub const CARD: Color32 = Color32::from_rgb(0x1c, 0x17, 0x2b);
pub const CARD_HOVER: Color32 = Color32::from_rgb(0x23, 0x1d, 0x37);
pub const CARD_ACTIVE: Color32 = Color32::from_rgb(0x26, 0x1f, 0x3d);
pub const INPUT_BG: Color32 = Color32::from_rgb(0x11, 0x0e, 0x19);
pub const BORDER: Color32 = Color32::from_rgb(0x2d, 0x25, 0x44);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x46, 0x39, 0x6b);

pub const TEXT: Color32 = Color32::from_rgb(0xf2, 0xec, 0xfc);
pub const MUTED: Color32 = Color32::from_rgb(0x9c, 0x8f, 0xb8);
pub const DIM: Color32 = Color32::from_rgb(0x74, 0x68, 0x93);

pub const TEAL: Color32 = Color32::from_rgb(0x4f, 0xd1, 0xc5);
pub const ORANGE: Color32 = Color32::from_rgb(0xf5, 0x9e, 0x4c);
pub const PURPLE: Color32 = Color32::from_rgb(0xc0, 0x84, 0xfc);
pub const RED: Color32 = Color32::from_rgb(0xf2, 0x6d, 0x7d);
pub const GREEN: Color32 = Color32::from_rgb(0x7e, 0xe3, 0x9b);

pub fn apply(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("nunito".into(), Arc::new(FontData::from_static(include_bytes!("../assets/Nunito-Regular.ttf"))));
    fonts.font_data.insert("nunito-bold".into(), Arc::new(FontData::from_static(include_bytes!("../assets/Nunito-Bold.ttf"))));
    fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "nunito".into());
    // (the bold face falls back to the regular one and egui's own fonts too: a sign Nunito lacks, the
    // arrow, drew as a box - user 11-21)
    let mut bold = vec!["nunito-bold".to_string()];
    bold.extend(fonts.families[&FontFamily::Proportional].iter().cloned());
    fonts.families.insert(FontFamily::Name("bold".into()), bold);
    ctx.set_fonts(fonts);

    // (always this dark look: egui follows the system's theme otherwise, and on a light Windows the window was the
    // default light one with this light text - live VM2 11-30)
    ctx.set_theme(egui::Theme::Dark);
    let mut style = (*ctx.style()).clone();
    style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
    style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(13.5));
    style.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
    style.text_styles.insert(egui::TextStyle::Monospace, egui::FontId::monospace(12.0));
    style.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(20.0, FontFamily::Name("bold".into())));
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.button_padding = egui::vec2(11.0, 5.0);
    style.spacing.interact_size.y = 28.0;
    style.spacing.scroll.bar_width = 7.0;

    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = BACKGROUND;
    v.window_fill = PANEL;
    v.extreme_bg_color = INPUT_BG;
    v.faint_bg_color = PANEL;
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = TEAL;
    v.selection.bg_fill = Color32::from_rgb(0x3a, 0x2c, 0x60);
    v.selection.stroke = Stroke::new(1.0_f32, TEAL);
    v.window_corner_radius = CornerRadius::same(14);
    v.window_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(120) };

    v.widgets.inactive.bg_fill = CARD_HOVER;
    v.widgets.inactive.weak_bg_fill = CARD_HOVER;
    v.widgets.inactive.corner_radius = CornerRadius::same(8);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);

    v.widgets.hovered.bg_fill = CARD_ACTIVE;
    v.widgets.hovered.weak_bg_fill = CARD_ACTIVE;
    v.widgets.hovered.corner_radius = CornerRadius::same(8);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, TEAL);

    v.widgets.active.bg_fill = Color32::from_rgb(0x33, 0x28, 0x52);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(0x33, 0x28, 0x52);
    v.widgets.active.corner_radius = CornerRadius::same(8);
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, TEAL);

    v.widgets.open.bg_fill = CARD_ACTIVE;
    v.widgets.open.weak_bg_fill = CARD_ACTIVE;
    v.widgets.open.corner_radius = CornerRadius::same(8);
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, TEAL);

    v.widgets.noninteractive.corner_radius = CornerRadius::same(8);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    ctx.set_style(style);
}

/// A card: the frame around one mod, preset, source or section.
pub fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(14))
}

/// A card with a coloured accent border (active profile, warning, pending change).
pub fn card_accent(color: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(CARD_ACTIVE)
        .stroke(Stroke::new(1.2_f32, color))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(14))
}

/// Recessed dark box inside a card or inspector.
pub fn inset() -> egui::Frame {
    egui::Frame::new()
        .fill(INPUT_BG)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(egui::Margin::same(10))
}

/// A small coloured pill badge, painted atomically so horizontal_wrapped wraps whole pills intact.
pub fn badge(ui: &mut egui::Ui, text: &str, color: Color32, meaning: &str) {
    let font = egui::FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let size = Vec2::new(galley.size().x + 14.0, galley.size().y + 6.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(7), color.gamma_multiply(0.16));
        p.rect_stroke(rect, CornerRadius::same(7), Stroke::new(1.0_f32, color.gamma_multiply(0.45)), egui::StrokeKind::Inside);
        p.galley(Pos2::new(rect.min.x + 7.0, rect.center().y - galley.size().y * 0.5), galley, color);
    }
    if !meaning.is_empty() { resp.on_hover_text(meaning); }
}

/// A subtle neutral tag chip, painted atomically so horizontal_wrapped wraps whole chips intact.
pub fn chip_static(ui: &mut egui::Ui, text: &str) {
    let font = egui::FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, MUTED);
    let size = Vec2::new(galley.size().x + 14.0, galley.size().y + 6.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(6), CARD_HOVER);
        p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0_f32, BORDER), egui::StrokeKind::Inside);
        p.galley(Pos2::new(rect.min.x + 7.0, rect.center().y - galley.size().y * 0.5), galley, MUTED);
    }
}

/// A selectable filter/category pill button.
pub fn pill_button(ui: &mut egui::Ui, text: &str, active: bool) -> egui::Response {
    let fill = if active { TEAL.gamma_multiply(0.16) } else { CARD };
    let stroke = if active { Stroke::new(1.0_f32, TEAL) } else { Stroke::new(1.0_f32, BORDER) };
    let color = if active { TEAL } else { MUTED };
    let label = if active { bold(text).size(12.0).color(color) } else { egui::RichText::new(text).size(12.0).color(color) };
    ui.add(egui::Button::new(label).wrap_mode(egui::TextWrapMode::Extend).fill(fill).stroke(stroke).corner_radius(CornerRadius::same(14)))
}

/// The big call to action (Play, Apply).
pub fn primary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(bold(text).size(15.0).color(BACKGROUND))
            .fill(ORANGE)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(10))
            .min_size(egui::vec2(132.0, 38.0)),
    )
}

/// Compact amber action button (Install, Update all).
pub fn accent_btn(ui: &mut egui::Ui, text: &str, color: Color32, filled: bool) -> egui::Response {
    let (fill, text_col, stroke) = if filled {
        (color, BACKGROUND, Stroke::NONE)
    } else {
        (color.gamma_multiply(0.15), color, Stroke::new(1.0_f32, color.gamma_multiply(0.5)))
    };
    ui.add(
        egui::Button::new(bold(text).size(12.0).color(text_col))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(8)),
    )
}

/// Red danger button (Delete, Remove all mods).
pub fn danger_btn(ui: &mut egui::Ui, text: &str) -> egui::Response {
    accent_btn(ui, text, RED, false)
}

/// Uppercase muted section eyebrow.
pub fn eyebrow(ui: &mut egui::Ui, text: &str) {
    ui.label(bold(text.to_uppercase()).size(10.5).color(DIM));
}

pub fn bold(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).family(FontFamily::Name("bold".into()))
}

/// Small coloured status dot.
pub fn dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.6, color);
}

/// Paint the brand "W+" emblem in the sidebar.
pub fn brand_mark(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(8), ORANGE);
    let accent = Rect::from_min_max(Pos2::new(rect.center().x - 2.0, rect.min.y), rect.max);
    p.rect_filled(accent, CornerRadius::same(8), Color32::from_rgba_unmultiplied(0xc0, 0x60, 0xe8, 125));
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "W+",
        egui::FontId::new(14.0, FontFamily::Name("bold".into())),
        BACKGROUND,
    );
}

#[derive(Clone, Copy)]
pub enum Icon { Play, Grid, Layers, Gear, Globe, Storage, Bolt, Wrench, Clock, Cube }

/// Crisp vector icon drawn directly with egui::Painter (sharp at any DPI).
pub fn draw_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.42;
    let s = Stroke::new((rect.width() * 0.08).max(1.6), color);
    match icon {
        Icon::Play => {
            let pts = vec![
                Pos2::new(c.x - r * 0.55, c.y - r * 0.85),
                Pos2::new(c.x + r * 0.9, c.y),
                Pos2::new(c.x - r * 0.55, c.y + r * 0.85),
            ];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Grid => {
            let g = r * 0.18;
            let sz = r * 0.78;
            for (dx, dy) in [(-sz - g, -sz - g), (g, -sz - g), (-sz - g, g), (g, g)] {
                painter.rect_stroke(Rect::from_min_size(Pos2::new(c.x + dx, c.y + dy), Vec2::splat(sz)), CornerRadius::same(2), s, egui::StrokeKind::Inside);
            }
        }
        Icon::Layers => {
            let w = r * 1.05;
            let h = r * 0.48;
            let top = vec![Pos2::new(c.x, c.y - r), Pos2::new(c.x + w, c.y - r + h), Pos2::new(c.x, c.y - r + h * 2.0), Pos2::new(c.x - w, c.y - r + h)];
            painter.add(egui::Shape::closed_line(top, s));
            for dy in [r * 0.25, r * 0.7] {
                painter.line_segment([Pos2::new(c.x - w, c.y + dy - h * 0.4), Pos2::new(c.x, c.y + dy + h * 0.4)], s);
                painter.line_segment([Pos2::new(c.x, c.y + dy + h * 0.4), Pos2::new(c.x + w, c.y + dy - h * 0.4)], s);
            }
        }
        Icon::Gear => {
            painter.circle_stroke(c, r * 0.45, s);
            for i in 0..6 {
                let a = (i as f32) * std::f32::consts::TAU / 6.0;
                let dir = Vec2::new(a.cos(), a.sin());
                painter.line_segment([c + dir * (r * 0.62), c + dir * (r * 0.98)], s);
            }
        }
        Icon::Globe => {
            painter.circle_stroke(c, r * 0.92, s);
            painter.line_segment([Pos2::new(c.x - r * 0.9, c.y), Pos2::new(c.x + r * 0.9, c.y)], s);
            painter.line_segment([Pos2::new(c.x, c.y - r * 0.9), Pos2::new(c.x, c.y + r * 0.9)], s);
        }
        Icon::Storage => {
            let box_r = Rect::from_center_size(c, Vec2::new(r * 1.6, r * 1.55));
            painter.rect_stroke(box_r, CornerRadius::same(3), s, egui::StrokeKind::Inside);
            painter.line_segment([Pos2::new(box_r.min.x, c.y), Pos2::new(box_r.max.x, c.y)], s);
            painter.circle_filled(Pos2::new(box_r.max.x - 4.0, box_r.min.y + box_r.height() * 0.25), 1.3, color);
            painter.circle_filled(Pos2::new(box_r.max.x - 4.0, box_r.min.y + box_r.height() * 0.75), 1.3, color);
        }
        Icon::Bolt => {
            let pts = vec![
                Pos2::new(c.x + r * 0.15, c.y - r * 0.95),
                Pos2::new(c.x - r * 0.65, c.y + r * 0.08),
                Pos2::new(c.x + r * 0.05, c.y + r * 0.08),
                Pos2::new(c.x - r * 0.2, c.y + r * 0.95),
                Pos2::new(c.x + r * 0.65, c.y - r * 0.12),
                Pos2::new(c.x - r * 0.05, c.y - r * 0.12),
            ];
            painter.add(egui::Shape::closed_line(pts, s));
        }
        Icon::Wrench => {
            painter.line_segment([Pos2::new(c.x - r * 0.75, c.y + r * 0.75), Pos2::new(c.x + r * 0.35, c.y - r * 0.35)], Stroke::new(2.2_f32, color));
            painter.circle_stroke(Pos2::new(c.x + r * 0.45, c.y - r * 0.45), r * 0.42, s);
        }
        Icon::Clock => {
            painter.circle_stroke(c, r * 0.9, s);
            painter.line_segment([c, Pos2::new(c.x, c.y - r * 0.5)], s);
            painter.line_segment([c, Pos2::new(c.x + r * 0.45, c.y + r * 0.2)], s);
        }
        Icon::Cube => {
            let w = r * 0.85;
            let top = vec![Pos2::new(c.x, c.y - r), Pos2::new(c.x + w, c.y - r * 0.45), Pos2::new(c.x, c.y + r * 0.1), Pos2::new(c.x - w, c.y - r * 0.45)];
            painter.add(egui::Shape::closed_line(top, s));
            painter.line_segment([Pos2::new(c.x - w, c.y - r * 0.45), Pos2::new(c.x - w, c.y + r * 0.45)], s);
            painter.line_segment([Pos2::new(c.x + w, c.y - r * 0.45), Pos2::new(c.x + w, c.y + r * 0.45)], s);
            painter.line_segment([Pos2::new(c.x, c.y + r * 0.1), Pos2::new(c.x, c.y + r)], s);
            painter.line_segment([Pos2::new(c.x - w, c.y + r * 0.45), Pos2::new(c.x, c.y + r)], s);
            painter.line_segment([Pos2::new(c.x + w, c.y + r * 0.45), Pos2::new(c.x, c.y + r)], s);
        }
    }
}

/// The size of a mod's tile in its card (user 12-11: the icons bigger - they were 32).
pub const TILE: f32 = 56.0;

/// A mod's own icon, in the place and shape of icon_tile.
pub fn image_tile(ui: &mut egui::Ui, texture: &egui::TextureHandle) {
    ui.add(egui::Image::new(texture).fit_to_exact_size(Vec2::splat(TILE)).corner_radius(12));
}

/// Category icon inside a coloured rounded tile (a mod without an icon of its own).
pub fn icon_tile(ui: &mut egui::Ui, icon: Icon, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(TILE), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(12), color.gamma_multiply(0.15));
    p.rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0_f32, color.gamma_multiply(0.38)), egui::StrokeKind::Inside);
    draw_icon(p, rect.shrink(TILE * 0.25), icon, color);
}
