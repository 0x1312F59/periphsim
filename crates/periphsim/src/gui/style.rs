//! Look & feel: dark "bench instrument" palette with an amber accent.

use eframe::egui::{self, Color32, CornerRadius, Stroke};
use periphsim_engine::LinkState;

pub const ACCENT: Color32 = Color32::from_rgb(0xF0, 0xA8, 0x3C);
pub const ACCENT_BG: Color32 = Color32::from_rgb(0x5A, 0x40, 0x16);
pub const MUTED: Color32 = Color32::from_rgb(0x8A, 0x93, 0x9F);
pub const VALUE: Color32 = Color32::from_rgb(0xE6, 0xE1, 0xD3);
pub const OK: Color32 = Color32::from_rgb(0x6C, 0xC9, 0x8A);
pub const OK_BG: Color32 = Color32::from_rgb(0x1F, 0x4A, 0x2E);
pub const WAIT: Color32 = Color32::from_rgb(0xE5, 0xC0, 0x5C);
pub const ERR: Color32 = Color32::from_rgb(0xEE, 0x6B, 0x63);
pub const ERR_BG: Color32 = Color32::from_rgb(0x5A, 0x22, 0x20);
pub const OUT: Color32 = Color32::from_rgb(0x9F, 0xD7, 0xB1);
pub const IN: Color32 = Color32::from_rgb(0x8F, 0xC1, 0xF0);
pub const NOTE: Color32 = Color32::from_rgb(0xC8, 0xB0, 0x7A);
pub const SELECTED: Color32 = Color32::from_rgb(0x26, 0x2C, 0x35);
const BG: Color32 = Color32::from_rgb(0x14, 0x17, 0x1C);
const PANEL: Color32 = Color32::from_rgb(0x1A, 0x1E, 0x24);
const WIDGET: Color32 = Color32::from_rgb(0x25, 0x2A, 0x32);
const BAR: Color32 = Color32::from_rgb(0x10, 0x12, 0x16);

pub fn apply(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = PANEL;
    v.extreme_bg_color = BG;
    v.faint_bg_color = Color32::from_rgb(0x1E, 0x23, 0x2A);
    v.selection.bg_fill = ACCENT_BG;
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT;
    v.widgets.inactive.weak_bg_fill = WIDGET;
    v.widgets.inactive.bg_fill = WIDGET;
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x30, 0x36, 0x40);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(0x3A, 0x41, 0x4C);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(5);
    }
    ctx.set_visuals(v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
    });
}

pub fn bar_frame() -> egui::Frame {
    egui::Frame::new().fill(BAR).inner_margin(egui::Margin::symmetric(12, 8))
}

pub fn state_color(s: LinkState) -> Color32 {
    match s {
        LinkState::Stopped => MUTED,
        LinkState::Waiting => WAIT,
        LinkState::Ready => OK,
        LinkState::Error => ERR,
    }
}

pub fn dot(ui: &mut egui::Ui, s: LinkState) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.5, state_color(s));
}
