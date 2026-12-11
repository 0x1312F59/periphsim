//! Look of the desktop UI: a light, flat desktop style with clear borders, one accent colour and
//! solid inputs. Plus form inputs that keep what the user is typing.

use std::fmt::Display;
use std::hash::Hash;
use std::str::FromStr;

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Painter, Pos2, Rect, Response, RichText, Role, Sense,
    Shadow, Stroke, TextStyle, Ui, WidgetInfo, WidgetText, pos2, vec2,
};
use eframe::epaint::text::{FontData, FontInsert, FontPriority, InsertFontFamily};
use periphsim_engine::LinkState;

/// Window background (toolbars, panels).
pub const FACE: Color32 = Color32::from_rgb(0xF3, 0xF4, 0xF6);
/// Cards, lists and inputs.
pub const WINDOW: Color32 = Color32::WHITE;
pub const BORDER: Color32 = Color32::from_rgb(0xDA, 0xDD, 0xE2);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0xB4, 0xB9, 0xC1);
pub const HEADER: Color32 = Color32::from_rgb(0xF7, 0xF8, 0xFA);
pub const HOVER: Color32 = Color32::from_rgb(0xEE, 0xF1, 0xF5);
pub const PRESSED: Color32 = Color32::from_rgb(0xE2, 0xE6, 0xEC);
pub const TEXT: Color32 = Color32::from_rgb(0x1F, 0x23, 0x28);
pub const GRAY_TEXT: Color32 = Color32::from_rgb(0x5F, 0x66, 0x70);
pub const DISABLED_TEXT: Color32 = Color32::from_rgb(0xA2, 0xA8, 0xB0);
pub const ACCENT: Color32 = Color32::from_rgb(0x1F, 0x5F, 0xBF);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(0xE2, 0xEB, 0xF8);
pub const GREEN: Color32 = Color32::from_rgb(0x1E, 0x7F, 0x3A);
pub const AMBER: Color32 = Color32::from_rgb(0xB0, 0x6A, 0x00);
pub const RED: Color32 = Color32::from_rgb(0xC0, 0x29, 0x29);
pub const BLUE: Color32 = ACCENT;
pub const STOPPED: Color32 = Color32::from_rgb(0x9A, 0xA0, 0xA8);

const R_SMALL: u8 = 4;
const R_CARD: u8 = 6;

pub fn setup(ctx: &egui::Context) {
    let font = |name: &str, data: &'static [u8], family: FontFamily| {
        FontInsert::new(
            name,
            FontData::from_static(data),
            vec![InsertFontFamily { family, priority: FontPriority::Highest }],
        )
    };
    ctx.add_font(font("NotoSans", include_bytes!("../../assets/fonts/NotoSans-Regular.ttf"), FontFamily::Proportional));
    let mono: &'static [u8] = include_bytes!("../../assets/fonts/DejaVuSansMono.ttf");
    ctx.add_font(font("DejaVuSansMono", mono, FontFamily::Monospace));
    // Fallback for symbols Noto Sans lacks (arrows and the like).
    ctx.add_font(FontInsert::new(
        "DejaVuSansMonoFallback",
        FontData::from_static(mono),
        vec![InsertFontFamily { family: FontFamily::Proportional, priority: FontPriority::Lowest }],
    ));
    ctx.add_font(font(
        "NotoSansBold",
        include_bytes!("../../assets/fonts/NotoSans-Bold.ttf"),
        FontFamily::Name("bold".into()),
    ));

    let mut v = egui::Visuals::light();
    v.panel_fill = FACE;
    v.window_fill = WINDOW;
    v.extreme_bg_color = WINDOW;
    v.text_edit_bg_color = Some(WINDOW);
    v.faint_bg_color = HEADER;
    v.selection.bg_fill = ACCENT_SOFT;
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT;
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(R_CARD);
    v.window_shadow = Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(40) };
    v.popup_shadow = Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(30) };
    v.window_stroke = Stroke::new(1.0, BORDER_STRONG);
    v.text_cursor.stroke = Stroke::new(1.5, ACCENT);
    v.grid.striped = false;
    v.indent_has_left_vline = false;
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = WINDOW;
    w.noninteractive.weak_bg_fill = WINDOW;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.bg_fill = WINDOW;
    w.inactive.weak_bg_fill = WINDOW;
    w.inactive.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.hovered.bg_fill = WINDOW;
    w.hovered.weak_bg_fill = HOVER;
    w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x8C, 0x93, 0x9D));
    w.hovered.fg_stroke = Stroke::new(1.0, TEXT);
    w.active.bg_fill = WINDOW;
    w.active.weak_bg_fill = PRESSED;
    w.active.bg_stroke = Stroke::new(1.0, ACCENT);
    w.active.fg_stroke = Stroke::new(1.0, TEXT);
    w.open = w.active;
    w.open.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    for s in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        s.corner_radius = CornerRadius::same(R_SMALL);
        s.expansion = 0.0;
    }
    ctx.set_visuals(v);
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(11.5)),
            (TextStyle::Body, FontId::proportional(13.5)),
            (TextStyle::Button, FontId::proportional(13.5)),
            (TextStyle::Heading, FontId::new(16.0, FontFamily::Name("bold".into()))),
            (TextStyle::Monospace, FontId::monospace(12.5)),
        ]
        .into();
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(10.0, 4.0);
        s.spacing.interact_size.y = 26.0;
        s.spacing.menu_margin = Margin::same(6);
        s.spacing.window_margin = Margin::same(14);
        s.interaction.selectable_labels = false;
    });
}

pub fn bold(text: impl Into<String>) -> RichText {
    RichText::new(text).family(FontFamily::Name("bold".into()))
}

/// Bordered box (status bar cells and similar).
pub fn frame_box(p: &Painter, r: Rect) {
    p.rect_filled(r, R_SMALL, WINDOW);
    p.rect_stroke(r, R_SMALL, Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);
}

/// A push button: white, bordered, slightly rounded.
pub fn button(ui: &mut Ui, enabled: bool, label: &str) -> Response {
    button_sized(ui, enabled, label, 72.0)
}

pub fn button_sized(ui: &mut Ui, enabled: bool, label: &str, min_width: f32) -> Response {
    paint_button(ui, enabled, label, min_width, false)
}

/// The main action of a form (Apply, Create): filled with the accent colour.
pub fn primary_button(ui: &mut Ui, enabled: bool, label: &str) -> Response {
    paint_button(ui, enabled, label, 80.0, true)
}

fn paint_button(ui: &mut Ui, enabled: bool, label: &str, min_width: f32, primary: bool) -> Response {
    let galley =
        WidgetText::from(label).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, TextStyle::Button);
    let size = vec2((galley.size().x + 22.0).max(min_width), 27.0);
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let pressed = enabled && resp.is_pointer_button_down_on();
        let hovered = enabled && resp.hovered();
        let (fill, stroke, text) = match (primary, enabled) {
            (true, true) => {
                let fill = if pressed {
                    Color32::from_rgb(0x17, 0x4A, 0x96)
                } else if hovered {
                    Color32::from_rgb(0x1B, 0x55, 0xAB)
                } else {
                    ACCENT
                };
                (fill, fill, Color32::WHITE)
            }
            (true, false) => (Color32::from_rgb(0xC9, 0xD6, 0xEA), Color32::from_rgb(0xC9, 0xD6, 0xEA), WINDOW),
            (false, true) => {
                let fill = if pressed {
                    PRESSED
                } else if hovered {
                    HOVER
                } else {
                    WINDOW
                };
                (fill, if hovered { Color32::from_rgb(0x8C, 0x93, 0x9D) } else { BORDER_STRONG }, TEXT)
            }
            (false, false) => (FACE, BORDER, DISABLED_TEXT),
        };
        p.rect_filled(rect, R_SMALL, fill);
        p.rect_stroke(rect, R_SMALL, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
        p.galley(rect.center() - galley.size() / 2.0, galley, text);
        if resp.has_focus() {
            p.rect_stroke(rect.expand(2.0), R_SMALL + 2, Stroke::new(2.0, ACCENT_SOFT), egui::StrokeKind::Inside);
        }
    }
    resp
}

/// A white card with a bold caption, for one group of settings. Fills the available width.
pub fn group<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(6.0);
    let width = ui.available_width();
    egui::Frame::new()
        .fill(WINDOW)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(R_CARD)
        .inner_margin(Margin { left: 14, right: 14, top: 10, bottom: 12 })
        .show(ui, |ui| {
            ui.set_width(width - 30.0);
            ui.label(bold(title).color(TEXT));
            ui.add_space(4.0);
            add(ui)
        })
        .inner
}

/// White bordered area (list boxes, the monitor). Takes exactly `height` points.
pub fn sunken<R>(ui: &mut Ui, height: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let width = ui.available_width();
    egui::Frame::new()
        .fill(WINDOW)
        .stroke(Stroke::new(1.0, BORDER_STRONG))
        .corner_radius(R_SMALL)
        .inner_margin(Margin::same(1))
        .show(ui, |ui| {
            // 1 point margin + 1 point border on each side: the box is exactly width x height.
            ui.set_width(width - 4.0);
            ui.set_height(height - 4.0);
            add(ui)
        })
        .inner
}

/// One row of a list view: hover tint, selection in soft accent with a bar on the left.
pub fn list_row(ui: &mut Ui, selected: bool, height: f32, paint: impl FnOnce(&Painter, Rect, Color32)) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter_at(rect);
        if selected {
            p.rect_filled(rect, 0.0, ACCENT_SOFT);
            p.rect_filled(Rect::from_min_size(rect.min, vec2(3.0, rect.height())), 0.0, ACCENT);
        } else if resp.hovered() {
            p.rect_filled(rect, 0.0, HOVER);
        }
        paint(&p, rect, TEXT);
    }
    resp
}

/// Column header strip for list views.
pub fn list_header(ui: &mut Ui, columns: &[(&str, f32)]) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius { nw: R_SMALL - 1, ne: R_SMALL - 1, sw: 0, se: 0 }, HEADER);
    p.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, BORDER));
    let mut x = rect.left();
    for (i, (name, w)) in columns.iter().enumerate() {
        let w = if i + 1 == columns.len() { rect.right() - x } else { *w };
        if i > 0 {
            p.line_segment([pos2(x, rect.top() + 5.0), pos2(x, rect.bottom() - 5.0)], Stroke::new(1.0, BORDER));
        }
        p.text(
            pos2(x + 8.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            *name,
            FontId::new(12.0, FontFamily::Name("bold".into())),
            GRAY_TEXT,
        );
        x += w;
    }
}

pub fn state_color(s: LinkState) -> Color32 {
    match s {
        LinkState::Stopped => STOPPED,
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

/// Round status dot.
pub fn lamp(p: &Painter, center: Pos2, s: LinkState) {
    p.circle_filled(center, 4.5, state_color(s));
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

/// Tab strip with an underline under the selected tab. Returns true if the selection changed.
pub fn tabs<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, items: &[(T, &str)]) -> bool {
    let mut changed = false;
    let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    ui.painter().line_segment([strip.left_bottom(), strip.right_bottom()], Stroke::new(1.0, BORDER));
    let mut x = strip.left();
    for (value, label) in items {
        let sel = *current == *value;
        let font = if sel { FontId::new(13.5, FontFamily::Name("bold".into())) } else { FontId::proportional(13.5) };
        let galley = ui.painter().layout_no_wrap(label.to_string(), font, TEXT);
        let w = galley.size().x + 28.0;
        let r = Rect::from_min_max(pos2(x, strip.top()), pos2(x + w, strip.bottom()));
        let resp = ui.interact(r, ui.scope_id().with(("tab", *label)), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, sel, *label));
        if resp.clicked() && !sel {
            *current = *value;
            changed = true;
        }
        let p = ui.painter();
        if resp.hovered() && !sel {
            p.rect_filled(r.shrink2(vec2(2.0, 3.0)), R_SMALL, HOVER);
        }
        let color = if sel { ACCENT } else { GRAY_TEXT };
        p.galley_with_override_text_color(r.center() - galley.size() / 2.0, galley, color);
        if sel {
            p.rect_filled(
                Rect::from_min_max(pos2(r.left() + 4.0, r.bottom() - 2.5), pos2(r.right() - 4.0, r.bottom())),
                1.0,
                ACCENT,
            );
        }
        x += w + 2.0;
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
    ui.painter().rect_stroke(resp.rect, R_SMALL, Stroke::new(1.5, RED), egui::StrokeKind::Inside);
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
    ui.add_sized(vec2(150.0, 26.0), egui::Label::new(text).halign(egui::Align::LEFT))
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
