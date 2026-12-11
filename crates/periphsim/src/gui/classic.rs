//! Classic desktop look: grey 3D face, bevelled buttons, etched group boxes, white sunken lists,
//! square corners, no shadows. Plus solid form inputs that keep what the user is typing.

use std::fmt::Display;
use std::hash::Hash;
use std::str::FromStr;

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Painter, Pos2, Rect, Response, RichText, Role, Sense,
    Shadow, Stroke, TextStyle, Ui, Vec2, WidgetInfo, WidgetText, pos2, vec2,
};
use eframe::epaint::text::{FontData, FontInsert, FontPriority, InsertFontFamily};
use periphsim_engine::LinkState;

pub const FACE: Color32 = Color32::from_rgb(0xD4, 0xD0, 0xC8);
pub const LIGHT: Color32 = Color32::WHITE;
pub const SHADOW: Color32 = Color32::from_rgb(0x80, 0x80, 0x80);
pub const DARK: Color32 = Color32::from_rgb(0x40, 0x40, 0x40);
pub const TEXT: Color32 = Color32::BLACK;
pub const GRAY_TEXT: Color32 = Color32::from_rgb(0x6D, 0x6D, 0x6D);
pub const NAVY: Color32 = Color32::from_rgb(0x0A, 0x24, 0x6A);
pub const WINDOW: Color32 = Color32::WHITE;
pub const GREEN: Color32 = Color32::from_rgb(0x00, 0x80, 0x00);
pub const AMBER: Color32 = Color32::from_rgb(0xB8, 0x86, 0x00);
pub const RED: Color32 = Color32::from_rgb(0xC0, 0x00, 0x00);
pub const BLUE: Color32 = Color32::from_rgb(0x00, 0x00, 0xA0);

pub fn setup(ctx: &egui::Context) {
    let font = |name: &str, data: &'static [u8], family: FontFamily| {
        FontInsert::new(
            name,
            FontData::from_static(data),
            vec![InsertFontFamily { family, priority: FontPriority::Highest }],
        )
    };
    ctx.add_font(font("DejaVuSans", include_bytes!("../../assets/fonts/DejaVuSans.ttf"), FontFamily::Proportional));
    ctx.add_font(font(
        "DejaVuSansMono",
        include_bytes!("../../assets/fonts/DejaVuSansMono.ttf"),
        FontFamily::Monospace,
    ));
    ctx.add_font(font(
        "DejaVuSansBold",
        include_bytes!("../../assets/fonts/DejaVuSans-Bold.ttf"),
        FontFamily::Name("bold".into()),
    ));

    let mut v = egui::Visuals::light();
    v.panel_fill = FACE;
    v.window_fill = FACE;
    v.extreme_bg_color = WINDOW;
    v.text_edit_bg_color = Some(WINDOW);
    v.faint_bg_color = Color32::from_rgb(0xF2, 0xF0, 0xEB);
    v.selection.bg_fill = NAVY;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.hyperlink_color = BLUE;
    v.window_corner_radius = CornerRadius::ZERO;
    v.menu_corner_radius = CornerRadius::ZERO;
    v.window_shadow = Shadow::NONE;
    v.popup_shadow = Shadow::NONE;
    v.window_stroke = Stroke::new(1.0, DARK);
    v.text_cursor.stroke = Stroke::new(1.0, TEXT);
    v.grid.striped = false;
    v.indent_has_left_vline = false;
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = FACE;
    w.noninteractive.weak_bg_fill = FACE;
    w.noninteractive.bg_stroke = Stroke::new(1.0, SHADOW);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.bg_fill = WINDOW;
    w.inactive.weak_bg_fill = FACE;
    w.inactive.bg_stroke = Stroke::new(1.0, SHADOW);
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.hovered.bg_fill = WINDOW;
    w.hovered.weak_bg_fill = Color32::from_rgb(0xE4, 0xE1, 0xDA);
    w.hovered.bg_stroke = Stroke::new(1.0, DARK);
    w.hovered.fg_stroke = Stroke::new(1.0, TEXT);
    w.active.bg_fill = WINDOW;
    w.active.weak_bg_fill = Color32::from_rgb(0xC4, 0xC0, 0xB8);
    w.active.bg_stroke = Stroke::new(1.0, TEXT);
    w.active.fg_stroke = Stroke::new(1.0, TEXT);
    w.open = w.active;
    for s in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        s.corner_radius = CornerRadius::ZERO;
        s.expansion = 0.0;
    }
    ctx.set_visuals(v);
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(11.0)),
            (TextStyle::Body, FontId::proportional(13.0)),
            (TextStyle::Button, FontId::proportional(13.0)),
            (TextStyle::Heading, FontId::new(15.0, FontFamily::Name("bold".into()))),
            (TextStyle::Monospace, FontId::monospace(12.5)),
        ]
        .into();
        s.spacing.item_spacing = vec2(6.0, 5.0);
        s.spacing.button_padding = vec2(8.0, 3.0);
        s.spacing.interact_size.y = 22.0;
        s.spacing.menu_margin = Margin::same(3);
        s.spacing.window_margin = Margin::same(10);
        s.interaction.selectable_labels = false;
    });
}

pub fn bold(text: impl Into<String>) -> RichText {
    RichText::new(text).family(FontFamily::Name("bold".into()))
}

fn hline(p: &Painter, x0: f32, x1: f32, y: f32, c: Color32) {
    p.line_segment([pos2(x0, y + 0.5), pos2(x1, y + 0.5)], Stroke::new(1.0, c));
}

fn vline(p: &Painter, x: f32, y0: f32, y1: f32, c: Color32) {
    p.line_segment([pos2(x + 0.5, y0), pos2(x + 0.5, y1)], Stroke::new(1.0, c));
}

/// Windows-classic 3D edge. `raised` for buttons and panels, otherwise sunken (inputs, lists).
pub fn bevel(p: &Painter, r: Rect, raised: bool) {
    let (outer_tl, outer_br, inner_tl, inner_br) =
        if raised { (LIGHT, DARK, FACE, SHADOW) } else { (SHADOW, LIGHT, DARK, FACE) };
    let (l, t, rr, b) = (r.left(), r.top(), r.right() - 1.0, r.bottom() - 1.0);
    hline(p, l, rr, t, outer_tl);
    vline(p, l, t, b, outer_tl);
    hline(p, l, rr + 1.0, b, outer_br);
    vline(p, rr, t, b + 1.0, outer_br);
    hline(p, l + 1.0, rr - 1.0, t + 1.0, inner_tl);
    vline(p, l + 1.0, t + 1.0, b - 1.0, inner_tl);
    hline(p, l + 1.0, rr, b - 1.0, inner_br);
    vline(p, rr - 1.0, t + 1.0, b, inner_br);
}

/// A push button with a raised edge; drawn pressed while held.
pub fn button(ui: &mut Ui, enabled: bool, label: &str) -> Response {
    button_sized(ui, enabled, label, 75.0)
}

pub fn button_sized(ui: &mut Ui, enabled: bool, label: &str, min_width: f32) -> Response {
    let galley =
        WidgetText::from(label).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, TextStyle::Button);
    let size = vec2((galley.size().x + 18.0).max(min_width), 23.0);
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let pressed = enabled && resp.is_pointer_button_down_on();
        p.rect_filled(rect, 0.0, FACE);
        bevel(p, rect, !pressed);
        let mut pos = rect.center() - galley.size() / 2.0;
        if pressed {
            pos += vec2(1.0, 1.0);
        }
        if enabled {
            p.galley(pos, galley, TEXT);
        } else {
            p.galley(pos + vec2(1.0, 1.0), galley.clone(), LIGHT);
            p.galley(pos, galley, SHADOW);
        }
        if resp.has_focus() {
            p.rect_stroke(rect.shrink(4.0), 0.0, Stroke::new(1.0, DARK), egui::StrokeKind::Inside);
        }
    }
    resp
}

/// Etched frame with a caption, like a Windows group box. Fills the available width.
pub fn group<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(8.0);
    let width = ui.available_width();
    let inner = egui::Frame::new().inner_margin(Margin { left: 10, right: 10, top: 14, bottom: 9 }).show(ui, |ui| {
        ui.set_width(width - 20.0);
        add(ui)
    });
    let r = inner.response.rect;
    let p = ui.painter();
    let r1 = Rect::from_min_max(r.min, r.max - vec2(1.0, 1.0));
    p.rect_stroke(r1, 0.0, Stroke::new(1.0, SHADOW), egui::StrokeKind::Inside);
    p.rect_stroke(r1.translate(vec2(1.0, 1.0)), 0.0, Stroke::new(1.0, LIGHT), egui::StrokeKind::Inside);
    let galley =
        WidgetText::from(title).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, TextStyle::Body);
    let pos = pos2(r.left() + 8.0, r.top() - galley.size().y / 2.0);
    p.rect_filled(Rect::from_min_size(pos - vec2(3.0, 0.0), galley.size() + vec2(6.0, 0.0)), 0.0, FACE);
    p.galley(pos, galley, TEXT);
    inner.inner
}

/// White sunken area (list boxes, the monitor).
pub fn sunken<R>(ui: &mut Ui, height: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let width = ui.available_width();
    let inner = egui::Frame::new().fill(WINDOW).inner_margin(Margin::same(2)).show(ui, |ui| {
        ui.set_width(width - 4.0);
        ui.set_height(height - 4.0);
        add(ui)
    });
    bevel(ui.painter(), inner.response.rect, false);
    inner.inner
}

/// One row of a list view: full-width selection in navy, like a classic list box.
pub fn list_row(ui: &mut Ui, selected: bool, height: f32, paint: impl FnOnce(&Painter, Rect, Color32)) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter_at(rect);
        let fg = if selected {
            p.rect_filled(rect, 0.0, NAVY);
            Color32::WHITE
        } else {
            TEXT
        };
        paint(&p, rect, fg);
    }
    resp
}

/// Column header strip for list views.
pub fn list_header(ui: &mut Ui, columns: &[(&str, f32)]) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let p = ui.painter_at(rect);
    let mut x = rect.left();
    for (i, (name, w)) in columns.iter().enumerate() {
        let w = if i + 1 == columns.len() { rect.right() - x } else { *w };
        let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height()));
        p.rect_filled(cell, 0.0, FACE);
        bevel(&p, cell, true);
        p.text(
            pos2(cell.left() + 5.0, cell.center().y),
            egui::Align2::LEFT_CENTER,
            *name,
            FontId::proportional(12.0),
            TEXT,
        );
        x += w;
    }
}

pub fn state_color(s: LinkState) -> Color32 {
    match s {
        LinkState::Stopped => SHADOW,
        LinkState::Waiting => AMBER,
        LinkState::Ready => GREEN,
        LinkState::Error => RED,
    }
}

pub fn state_word(s: LinkState) -> &'static str {
    match s {
        LinkState::Stopped => "Stopped",
        LinkState::Waiting => "Waiting",
        LinkState::Ready => "Running",
        LinkState::Error => "Error",
    }
}

/// Small square status lamp.
pub fn lamp(p: &Painter, center: Pos2, s: LinkState) {
    let r = Rect::from_center_size(center, vec2(9.0, 9.0));
    p.rect_filled(r, 0.0, state_color(s));
    p.rect_stroke(r, 0.0, Stroke::new(1.0, DARK), egui::StrokeKind::Inside);
}

pub fn lamp_ui(ui: &mut Ui, s: LinkState) {
    let (rect, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
    lamp(ui.painter(), rect.center(), s);
}

/// Grey explanatory text under a control.
pub fn hint(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(GRAY_TEXT).size(12.0)).wrap());
}

pub fn error_text(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(RED)).wrap());
}

/// Classic tab strip. Returns true if the selection changed.
pub fn tabs<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, items: &[(T, &str)]) -> bool {
    let mut changed = false;
    let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let mut x = strip.left() + 2.0;
    let mut selected_rect = None;
    for (value, label) in items {
        let galley =
            WidgetText::from(*label).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, TextStyle::Body);
        let w = galley.size().x + 22.0;
        let sel = *current == *value;
        let r = if sel {
            Rect::from_min_max(pos2(x - 2.0, strip.top()), pos2(x + w + 2.0, strip.bottom() + 1.0))
        } else {
            Rect::from_min_max(pos2(x, strip.top() + 2.0), pos2(x + w, strip.bottom()))
        };
        let resp = ui.interact(r, ui.scope_id().with(("tab", *label)), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::ListItem, true, sel, *label));
        if resp.clicked() && !sel {
            *current = *value;
            changed = true;
        }
        let p = ui.painter();
        p.rect_filled(r, 0.0, FACE);
        hline(p, r.left() + 1.0, r.right() - 2.0, r.top(), LIGHT);
        vline(p, r.left(), r.top() + 1.0, r.bottom(), LIGHT);
        vline(p, r.right() - 1.0, r.top() + 1.0, r.bottom(), DARK);
        vline(p, r.right() - 2.0, r.top() + 1.0, r.bottom(), SHADOW);
        let text_pos = pos2(r.center().x - galley.size().x / 2.0, r.center().y - galley.size().y / 2.0);
        p.galley(text_pos, galley, TEXT);
        if sel {
            selected_rect = Some(r);
        }
        x += w;
    }
    // Top edge of the page, interrupted under the selected tab.
    let p = ui.painter();
    let y = strip.bottom();
    match selected_rect {
        Some(s) => {
            hline(p, strip.left(), s.left(), y, LIGHT);
            hline(p, s.right(), strip.right(), y, LIGHT);
        }
        None => hline(p, strip.left(), strip.right(), y, LIGHT),
    }
    changed
}

// ---------------------------------------------------------------------------------------------
// Form inputs. Each keeps the raw text while it has focus, so half-typed values ("1.", "-")
// are not reformatted under the cursor, and shows a red frame while the text is invalid.

pub struct Typed {
    pub resp: Response,
    pub text: String,
    pub changed: bool,
}

pub fn text_input(ui: &mut Ui, salt: impl Hash + std::fmt::Debug, shown: &str, width: f32) -> Typed {
    let id = ui.make_persistent_id(salt);
    let focused = ui.memory(|m| m.has_focus(id));
    let mut buf = if focused {
        ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| shown.to_string())
    } else {
        shown.to_string()
    };
    let resp = ui.add(egui::TextEdit::singleline(&mut buf).id(id).desired_width(width));
    let changed = resp.changed();
    if resp.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, buf.clone()));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    Typed { resp, text: buf, changed }
}

fn mark_invalid(ui: &Ui, resp: &Response) {
    ui.painter().rect_stroke(resp.rect.expand(1.0), 0.0, Stroke::new(1.5, RED), egui::StrokeKind::Outside);
}

/// Plain string field. Returns true when the value changed.
pub fn string(ui: &mut Ui, salt: impl Hash + std::fmt::Debug, v: &mut String, width: f32) -> bool {
    let t = text_input(ui, salt, v, width);
    if t.changed {
        *v = t.text;
    }
    t.changed
}

pub fn num<T: FromStr + Display>(ui: &mut Ui, salt: impl Hash + std::fmt::Debug, v: &mut T, width: f32) -> bool {
    let t = text_input(ui, salt, &v.to_string(), width);
    let parsed = t.text.trim().parse::<T>();
    if parsed.is_err() {
        mark_invalid(ui, &t.resp);
    }
    match parsed {
        Ok(x) if t.changed => {
            *v = x;
            true
        }
        _ => false,
    }
}

/// Number that may be left empty (= `None`).
pub fn opt_num<T: FromStr + Display>(
    ui: &mut Ui,
    salt: impl Hash + std::fmt::Debug,
    v: &mut Option<T>,
    width: f32,
) -> bool {
    let shown = v.as_ref().map(ToString::to_string).unwrap_or_default();
    let t = text_input(ui, salt, &shown, width);
    let trimmed = t.text.trim();
    let parsed = if trimmed.is_empty() { Ok(None) } else { trimmed.parse::<T>().map(Some) };
    if parsed.is_err() {
        mark_invalid(ui, &t.resp);
    }
    match parsed {
        Ok(x) if t.changed => {
            *v = x;
            true
        }
        _ => false,
    }
}

/// Percentage field over a 0..1 probability.
pub fn percent(ui: &mut Ui, salt: impl Hash + std::fmt::Debug, p: &mut f64, width: f32) -> bool {
    let mut pct = (*p * 1000.0).round() / 10.0;
    if num(ui, salt, &mut pct, width) && (0.0..=100.0).contains(&pct) {
        *p = pct / 100.0;
        return true;
    }
    false
}

/// String shown with `\r \n \t \\ \xNN` escapes so control characters can be typed.
pub fn escaped(ui: &mut Ui, salt: impl Hash + std::fmt::Debug, v: &mut String, width: f32) -> bool {
    let t = text_input(ui, salt, &escape(v), width);
    if t.changed {
        *v = String::from_utf8_lossy(&unescape(&t.text)).into_owned();
    }
    t.changed
}

/// A TOML scalar typed as text: numbers stay numbers only if they read back identically
/// ("007" and "1.50" stay text), `true`/`false` become booleans.
pub fn value(ui: &mut Ui, salt: impl Hash + std::fmt::Debug, v: &mut toml::Value, width: f32) -> bool {
    let t = text_input(ui, salt, &value_to_text(v), width);
    if t.changed {
        *v = text_to_value(&t.text);
    }
    t.changed
}

pub fn value_to_text(v: &toml::Value) -> String {
    match v {
        toml::Value::String(s) => s.clone(),
        toml::Value::Float(f) => periphsim_core::value::trim_float(*f),
        other => other.to_string(),
    }
}

pub fn text_to_value(s: &str) -> toml::Value {
    if let Ok(i) = s.parse::<i64>()
        && i.to_string() == s
    {
        return toml::Value::Integer(i);
    }
    if let Ok(f) = s.parse::<f64>()
        && f.is_finite()
        && periphsim_core::value::trim_float(f) == s
    {
        return toml::Value::Float(f);
    }
    match s {
        "true" => toml::Value::Boolean(true),
        "false" => toml::Value::Boolean(false),
        _ => toml::Value::String(s.to_string()),
    }
}

/// Drop-down list. Returns true when the selection changed.
pub fn combo<T: PartialEq + Clone>(
    ui: &mut Ui,
    salt: impl Hash + std::fmt::Debug,
    v: &mut T,
    options: &[(T, &str)],
    width: f32,
) -> bool {
    let current = options.iter().find(|(o, _)| o == v).map(|(_, l)| *l).unwrap_or("(choose)");
    let before = v.clone();
    egui::ComboBox::from_id_salt(salt).width(width).selected_text(current).show_ui(ui, |ui| {
        for (o, label) in options {
            ui.selectable_value(v, o.clone(), *label);
        }
    });
    *v != before
}

/// Drop-down over owned strings (field and message names).
pub fn name_combo(
    ui: &mut Ui,
    salt: impl Hash + std::fmt::Debug,
    v: &mut String,
    names: &[String],
    width: f32,
) -> bool {
    let before = v.clone();
    let shown = if v.is_empty() { "(choose)".to_string() } else { v.clone() };
    egui::ComboBox::from_id_salt(salt).width(width).selected_text(shown).show_ui(ui, |ui| {
        for n in names {
            ui.selectable_value(v, n.clone(), n);
        }
    });
    *v != before
}

pub fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// `\r \n \t \0 \\ \xNN` escapes.
pub fn unescape(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            match b[i + 1] {
                b'r' => out.push(b'\r'),
                b'n' => out.push(b'\n'),
                b't' => out.push(b'\t'),
                b'0' => out.push(0),
                b'\\' => out.push(b'\\'),
                b'x' => {
                    if let Some(v) = s.get(i + 2..i + 4).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                        out.push(v);
                        i += 4;
                        continue;
                    }
                    out.extend_from_slice(b"\\x");
                }
                other => out.extend_from_slice(&[b'\\', other]),
            }
            i += 2;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

/// Label cell for form grids: fixed width so the inputs line up.
pub fn field_label(ui: &mut Ui, text: &str) -> Response {
    ui.add_sized(Vec2::new(150.0, 22.0), egui::Label::new(text).halign(egui::Align::LEFT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_round_trip() {
        assert_eq!(unescape("OK\\r\\n"), b"OK\r\n");
        assert_eq!(unescape("\\x02A\\x03"), vec![2, b'A', 3]);
        assert_eq!(unescape("a\\qb"), b"a\\qb");
        assert_eq!(unescape("\\x0"), b"\\x0");
        let s = "ST,{w}\r\n\t\\x";
        assert_eq!(String::from_utf8(unescape(&escape(s))).unwrap(), s);
    }

    #[test]
    fn typed_values() {
        assert_eq!(text_to_value("12"), toml::Value::Integer(12));
        assert_eq!(text_to_value("2.5"), toml::Value::Float(2.5));
        assert_eq!(text_to_value("007"), toml::Value::String("007".into()));
        assert_eq!(text_to_value("1.50"), toml::Value::String("1.50".into()));
        assert_eq!(text_to_value("ST"), toml::Value::String("ST".into()));
        assert_eq!(text_to_value("true"), toml::Value::Boolean(true));
    }
}
