//! Settings tab: the device profile as forms, one page per topic, with a live preview.

use std::collections::HashMap;

use eframe::egui::{self, RichText, Ui};
use indexmap::IndexMap;
use periphsim_core::matcher::{parse_hex, to_ascii, to_hex};
use periphsim_core::profile::{ColumnRef, FieldSpec, Flow, FrameSpec, Order, Parity, ReplyRule, SendMode, Transport};
use periphsim_core::{Profile, Renderer};

use super::bytes::{self, Part};
use super::theme::{self as c, FACE};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Connection,
    Fields,
    Messages,
    Sending,
    Replies,
    Text,
}

const PAGES: &[(Page, &str)] = &[
    (Page::General, "General"),
    (Page::Connection, "Connection"),
    (Page::Fields, "Data fields"),
    (Page::Messages, "Messages"),
    (Page::Sending, "Sending"),
    (Page::Replies, "Replies"),
    (Page::Text, "Text (expert)"),
];

pub struct State {
    pub page: Page,
    sel_field: usize,
    sel_frame: usize,
    expert: String,
    expert_error: Option<String>,
    ports: Option<Vec<String>>,
    check: Check,
}

#[derive(Default)]
struct Check {
    for_profile: Option<Profile>,
    problem: Option<String>,
    previews: HashMap<String, Result<Vec<u8>, String>>,
}

impl Default for State {
    fn default() -> Self {
        State {
            page: Page::General,
            sel_field: 0,
            sel_frame: 0,
            expert: String::new(),
            expert_error: None,
            ports: None,
            check: Check::default(),
        }
    }
}

pub enum Action {
    None,
    Apply,
    Revert,
}

impl State {
    fn refresh_check(&mut self, draft: &Profile) {
        if self.check.for_profile.as_ref() == Some(draft) {
            return;
        }
        let mut check = Check { for_profile: Some(draft.clone()), ..Default::default() };
        check.problem = draft.validate().err().map(|e| e.to_string());
        // Previews are rendered per frame even if something else in the profile is wrong.
        match Renderer::new(draft) {
            Ok(r) => {
                let mut r = r.with_seed(7);
                for name in draft.frames.keys() {
                    let res =
                        r.render(name, &HashMap::new(), &HashMap::new()).map(|(b, _)| b).map_err(|e| e.to_string());
                    check.previews.insert(name.clone(), res);
                }
            }
            Err(e) => {
                for name in draft.frames.keys() {
                    check.previews.insert(name.clone(), Err(e.to_string()));
                }
            }
        }
        self.check = check;
    }
}

pub fn show(
    ui: &mut Ui,
    st: &mut State,
    draft: &mut Profile,
    dirty: bool,
    apply_error: Option<&str>,
    dev: u64,
) -> Action {
    st.refresh_check(draft);
    let mut action = Action::None;

    egui::Panel::bottom(("settings-buttons", dev)).frame(egui::Frame::new().fill(FACE).inner_margin(6)).show(
        ui,
        |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if c::button(ui, dirty, "Revert").on_hover_text("Discard changes made here").clicked() {
                        action = Action::Revert;
                    }
                    let ok = dirty && st.check.problem.is_none();
                    if c::primary_button(ui, ok, "Apply")
                        .on_hover_text("Save these settings to the device (Ctrl+S)")
                        .clicked()
                    {
                        action = Action::Apply;
                    }
                    ui.add_space(8.0);
                    if let Some(e) = apply_error {
                        c::error_text(ui, e);
                    } else if let Some(p) = &st.check.problem {
                        c::error_text(ui, &format!("Problem: {p}"));
                    } else if dirty {
                        ui.label("Changes not applied yet.");
                    } else {
                        ui.label(RichText::new("All settings applied.").color(c::GRAY_TEXT));
                    }
                });
            });
        },
    );

    egui::Panel::left(("settings-pages", dev))
        .exact_size(150.0)
        .frame(egui::Frame::new().fill(FACE).inner_margin(6))
        .show(ui, |ui| {
            ui.add_space(8.0);
            c::sunken(ui, 24.0 * PAGES.len() as f32 + 8.0, |ui| {
                for (page, label) in PAGES {
                    let sel = st.page == *page;
                    let resp = c::list_row(ui, sel, 22.0, |p, r, fg| {
                        p.text(
                            r.left_center() + egui::vec2(6.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            *label,
                            egui::FontId::proportional(13.0),
                            fg,
                        );
                    });
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, sel, *label));
                    if resp.clicked() && !sel {
                        st.page = *page;
                        if *page == Page::Text {
                            st.expert = draft.to_toml();
                            st.expert_error = None;
                        }
                    }
                }
            });
        });

    egui::CentralPanel::no_frame().show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt(("settings-page", dev)).auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(2.0);
            match st.page {
                Page::General => general(ui, draft, dev),
                Page::Connection => connection(ui, st, draft, dev),
                Page::Fields => fields(ui, st, draft, dev),
                Page::Messages => messages(ui, st, draft, dev),
                Page::Sending => sending(ui, draft, dev),
                Page::Replies => replies(ui, draft, dev),
                Page::Text => expert(ui, st, draft),
            }
            ui.add_space(10.0);
        });
    });
    action
}

fn form<R>(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Grid::new(id).num_columns(2).spacing([8.0, 6.0]).striped(false).show(ui, add).inner
}

// ---------------------------------------------------------------------------------------------

fn general(ui: &mut Ui, p: &mut Profile, dev: u64) {
    c::group(ui, "Device", |ui| {
        form(ui, ("gen", dev), |ui| {
            c::field_label(ui, "Name:");
            c::string(ui, (dev, "name"), &mut p.name, 320.0);
            ui.end_row();
            c::field_label(ui, "Description:");
            ui.add(egui::TextEdit::multiline(&mut p.description).desired_width(420.0).desired_rows(5));
            ui.end_row();
        });
        c::hint(ui, "The name is shown in the device list and used in Control API addresses.");
    });
}

// ---------------------------------------------------------------------------------------------

fn split_addr(addr: &str) -> (String, String) {
    match addr.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.to_string()),
        None => (addr.to_string(), String::new()),
    }
}

/// Host + port inputs over one `host:port` string.
fn addr_inputs(ui: &mut Ui, salt: (u64, &str), addr: &mut String, host_label: &str, port_label: &str, host_hint: &str) {
    let (mut host, port) = split_addr(addr);
    let mut port_num: u16 = port.parse().unwrap_or(0);
    c::field_label(ui, host_label);
    ui.horizontal(|ui| {
        if c::string(ui, (salt, "host"), &mut host, 160.0) {
            *addr = format!("{host}:{port_num}");
        }
        c::hint(ui, host_hint);
    });
    ui.end_row();
    c::field_label(ui, port_label);
    if c::num(ui, (salt, "port"), &mut port_num, 80.0) {
        *addr = format!("{host}:{port_num}");
    }
    ui.end_row();
}

fn default_serial_port() -> String {
    if cfg!(windows) { "rfc2217:127.0.0.1:4001".into() } else { "virtual".into() }
}

fn connection(ui: &mut Ui, st: &mut State, p: &mut Profile, dev: u64) {
    let kind = match &p.transport {
        Transport::TcpServer { .. } => 0,
        Transport::TcpClient { .. } => 1,
        Transport::Udp { .. } => 2,
        Transport::Serial { .. } => 3,
    };
    c::group(ui, "How does your application talk to this device?", |ui| {
        let options = [
            ("TCP server", "The simulator listens; your application connects to it."),
            ("TCP client", "The simulator connects to your application, and reconnects if the link drops."),
            ("UDP", "The simulator sends datagrams to an address; requests are answered to the sender."),
            (
                "Serial port (RS-232 / RS-485)",
                "Through a COM port (real or USB adapter), or a network serial port that needs no driver.",
            ),
        ];
        for (i, (label, help)) in options.iter().enumerate() {
            if ui.radio(kind == i, *label).clicked() && kind != i {
                p.transport = match i {
                    0 => Transport::TcpServer { bind: "127.0.0.1:4001".into(), max_clients: None },
                    1 => Transport::TcpClient { connect: "127.0.0.1:4001".into(), reconnect_ms: 2000 },
                    2 => Transport::Udp { bind: "0.0.0.0:0".into(), target: Some("127.0.0.1:5000".into()) },
                    _ => Transport::Serial {
                        port: default_serial_port(),
                        baud: 9600,
                        data_bits: 8,
                        parity: Parity::None,
                        stop_bits: 1,
                        flow: Flow::None,
                    },
                };
            }
            ui.horizontal(|ui| {
                ui.add_space(24.0);
                c::hint(ui, help);
            });
        }
    });

    match &mut p.transport {
        Transport::TcpServer { bind, max_clients } => c::group(ui, "TCP server", |ui| {
            form(ui, ("tcps", dev), |ui| {
                addr_inputs(
                    ui,
                    (dev, "bind"),
                    bind,
                    "Listen on address:",
                    "Port:",
                    "127.0.0.1 = this computer only, 0.0.0.0 = all networks",
                );
                c::field_label(ui, "Maximum clients:");
                ui.horizontal(|ui| {
                    c::opt_num(ui, (dev, "maxc"), max_clients, 80.0);
                    c::hint(ui, "empty = unlimited");
                });
                ui.end_row();
            });
            c::hint(
                ui,
                "Point your application at this address and port. Every message goes to every connected client.",
            );
        }),
        Transport::TcpClient { connect, reconnect_ms } => c::group(ui, "TCP client", |ui| {
            form(ui, ("tcpc", dev), |ui| {
                addr_inputs(
                    ui,
                    (dev, "conn"),
                    connect,
                    "Connect to address:",
                    "Port:",
                    "where your application listens",
                );
                c::field_label(ui, "Retry every:");
                ui.horizontal(|ui| {
                    c::num(ui, (dev, "reco"), reconnect_ms, 80.0);
                    ui.label("ms");
                });
                ui.end_row();
            });
        }),
        Transport::Udp { bind, target } => c::group(ui, "UDP", |ui| {
            form(ui, ("udp", dev), |ui| {
                addr_inputs(ui, (dev, "ubind"), bind, "Local address:", "Local port:", "port 0 = any free port");
                let mut has_target = target.is_some();
                c::field_label(ui, "Send messages to:");
                if ui.checkbox(&mut has_target, "a fixed address").changed() {
                    *target = has_target.then(|| "127.0.0.1:5000".to_string());
                }
                ui.end_row();
                if let Some(t) = target {
                    addr_inputs(ui, (dev, "utgt"), t, "Target address:", "Target port:", "");
                }
            });
            c::hint(
                ui,
                "Without a fixed address, messages go to every address that has sent something to the simulator.",
            );
        }),
        Transport::Serial { port, baud, data_bits, parity, stop_bits, flow } => c::group(ui, "Serial port", |ui| {
            form(ui, ("ser", dev), |ui| {
                c::field_label(ui, "Port:");
                ui.horizontal(|ui| {
                    c::string(ui, (dev, "port"), port, 180.0);
                    ui.menu_button("Choose ▼", |ui| {
                        let ports = st.ports.get_or_insert_with(periphsim_engine::serial_ports).clone();
                        if ui.button("Network serial port  (RFC 2217, no driver)").clicked() {
                            *port = "rfc2217:127.0.0.1:4001".into();
                            ui.close();
                        }
                        if !cfg!(windows) && ui.button("virtual  (create a port for me)").clicked() {
                            *port = "virtual".into();
                            ui.close();
                        }
                        ui.separator();
                        for p in &ports {
                            if ui.button(p).clicked() {
                                *port = p.clone();
                                ui.close();
                            }
                        }
                        if ports.is_empty() {
                            ui.label(RichText::new("(no serial ports found)").color(c::GRAY_TEXT));
                        }
                        ui.separator();
                        if ui.button("Refresh list").clicked() {
                            st.ports = Some(periphsim_engine::serial_ports());
                        }
                    });
                });
                ui.end_row();
                c::field_label(ui, "Baud rate:");
                ui.horizontal(|ui| {
                    c::num(ui, (dev, "baud"), baud, 80.0);
                    ui.menu_button("▼", |ui| {
                        for b in [1200u32, 2400, 4800, 9600, 19200, 38400, 57600, 115200] {
                            if ui.button(b.to_string()).clicked() {
                                *baud = b;
                                ui.close();
                            }
                        }
                    });
                });
                ui.end_row();
                c::field_label(ui, "Data bits:");
                c::combo(ui, (dev, "db"), data_bits, &[(5, "5"), (6, "6"), (7, "7"), (8, "8")], 80.0);
                ui.end_row();
                c::field_label(ui, "Parity:");
                c::combo(
                    ui,
                    (dev, "par"),
                    parity,
                    &[(Parity::None, "None"), (Parity::Odd, "Odd"), (Parity::Even, "Even")],
                    80.0,
                );
                ui.end_row();
                c::field_label(ui, "Stop bits:");
                c::combo(ui, (dev, "sb"), stop_bits, &[(1, "1"), (2, "2")], 80.0);
                ui.end_row();
                c::field_label(ui, "Flow control:");
                c::combo(
                    ui,
                    (dev, "flow"),
                    flow,
                    &[(Flow::None, "None"), (Flow::Software, "XON/XOFF"), (Flow::Hardware, "RTS/CTS")],
                    80.0,
                );
                ui.end_row();
            });
            if port.starts_with(periphsim_engine::RFC2217_PREFIX) {
                c::hint(
                    ui,
                    "Network serial port: no driver or cable needed. Open rfc2217://127.0.0.1:4001 in your \
                     application (pyserial serial_for_url, or any serial library with RFC 2217 support). Use \
                     0.0.0.0 instead of 127.0.0.1 to allow other computers.",
                );
            } else if cfg!(windows) {
                c::hint(
                    ui,
                    "A real COM port or USB-serial adapter. Without hardware, choose Network serial port (RFC 2217); \
                     an application that can only open COM ports needs two USB-serial adapters and a null-modem cable.",
                );
            } else {
                c::hint(
                    ui,
                    "\"virtual\" creates a port for you; its path (e.g. /dev/pts/3) is shown in the status once started. \
                     \"virtual:/tmp/ttyScale\" also adds a fixed name. Network serial port (RFC 2217) also works.",
                );
            }
        }),
    }
}

// ---------------------------------------------------------------------------------------------

const GENERATORS: &[(&str, &str, &str)] = &[
    ("const", "Fixed value", "Always the same value."),
    ("list", "List of values", "Takes the next value from a list, in order or at random."),
    ("range", "Random number", "A random number between a minimum and a maximum."),
    ("counter", "Counter", "Counts up (or down) by a step every message."),
    ("hex", "Random hex code", "Random bytes written as hex, e.g. an RFID tag or card number."),
    ("ean13", "Random EAN-13 barcode", "A 13-digit barcode with a correct check digit."),
    ("walk", "Weight on a scale", "A load is placed, settles, stays for a while and is removed again."),
    ("pick", "Depends on another field", "One value or another, depending on an earlier field."),
    ("time", "Date / time", "The current local time in the format you choose."),
    ("csv", "Values from a CSV file", "Takes values from one column of a CSV file."),
];

fn gen_kind(spec: &FieldSpec) -> &'static str {
    match spec {
        FieldSpec::Const { .. } => "const",
        FieldSpec::List { .. } => "list",
        FieldSpec::Range { .. } => "range",
        FieldSpec::Counter { .. } => "counter",
        FieldSpec::Hex { .. } => "hex",
        FieldSpec::Ean13 { .. } => "ean13",
        FieldSpec::Walk { .. } => "walk",
        FieldSpec::Pick { .. } => "pick",
        FieldSpec::Time { .. } => "time",
        FieldSpec::Csv { .. } => "csv",
    }
}

fn gen_label(kind: &str) -> &'static str {
    GENERATORS.iter().find(|(k, _, _)| *k == kind).map(|(_, l, _)| *l).unwrap_or("?")
}

fn new_spec(kind: &str) -> FieldSpec {
    let s = |v: &str| toml::Value::String(v.into());
    match kind {
        "list" => FieldSpec::List { values: vec![s("A"), s("B")], order: Order::Sequence },
        "range" => FieldSpec::Range { min: 0.0, max: 100.0, decimals: 0 },
        "counter" => FieldSpec::Counter { start: 1, step: 1, max: None },
        "hex" => FieldSpec::Hex { bytes: 4, prefix: String::new() },
        "ean13" => FieldSpec::Ean13 { prefix: String::new() },
        "walk" => FieldSpec::Walk {
            rest: 0.0,
            min: 100.0,
            max: 1000.0,
            rate: 0.35,
            noise: 0.0,
            resolution: 0.1,
            hold: 10,
            idle: 10,
        },
        "pick" => FieldSpec::Pick { when: String::new(), then: s("YES"), otherwise: s("NO") },
        "time" => FieldSpec::Time { format: "%Y-%m-%d %H:%M:%S".into() },
        "csv" => FieldSpec::Csv { path: "values.csv".into(), column: ColumnRef::Index(0), order: Order::Sequence },
        _ => FieldSpec::Const { value: s("") },
    }
}

fn unique(base: &str, taken: impl Fn(&str) -> bool) -> String {
    (1..).map(|i| format!("{base}{i}")).find(|n| !taken(n)).unwrap()
}

/// Renames a key in place and keeps its position.
fn rename_key<V>(map: &mut IndexMap<String, V>, old: &str, new: &str) {
    if let Some(idx) = map.get_index_of(old)
        && let Some(v) = map.shift_remove(old)
    {
        map.shift_insert(idx, new.to_string(), v);
    }
}

fn rename_field(p: &mut Profile, old: &str, new: &str) {
    rename_key(&mut p.fields, old, new);
    let fix = |s: &str| {
        s.replace(&format!("{{{old}}}"), &format!("{{{new}}}"))
            .replace(&format!("{{{old}:"), &format!("{{{new}:"))
            .replace(&format!("{{{old}_stable"), &format!("{{{new}_stable"))
    };
    for f in p.frames.values_mut() {
        if let Some(t) = &mut f.text {
            *t = fix(t);
        }
        if let Some(b) = &mut f.bytes {
            for tok in b.iter_mut() {
                *tok = fix(tok);
            }
        }
    }
    for spec in p.fields.values_mut() {
        if let FieldSpec::Pick { when, .. } = spec {
            let (neg, w) = match when.strip_prefix('!') {
                Some(w) => ("!", w.to_string()),
                None => ("", when.clone()),
            };
            if w == old {
                *when = format!("{neg}{new}");
            } else if w == format!("{old}_stable") {
                *when = format!("{neg}{new}_stable");
            }
        }
    }
}

fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// List box with Add / Remove / Up / Down under it. Returns the clicked command.
enum ListCmd {
    Add,
    Remove,
    Up,
    Down,
}

fn master_list(ui: &mut Ui, items: &[(String, String)], sel: &mut usize) -> Option<ListCmd> {
    let mut cmd = None;
    ui.vertical(|ui| {
        ui.set_width(196.0);
        ui.add_space(8.0);
        c::sunken(ui, 240.0, |ui| {
            egui::ScrollArea::vertical().id_salt("master").show(ui, |ui| {
                for (i, (name, kind)) in items.iter().enumerate() {
                    let resp = c::list_row(ui, *sel == i, 20.0, |p, r, fg| {
                        p.text(
                            r.left_center() + egui::vec2(5.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            name,
                            egui::FontId::proportional(13.0),
                            fg,
                        );
                        let kc = if fg == c::TEXT { c::GRAY_TEXT } else { fg };
                        p.text(
                            r.right_center() - egui::vec2(5.0, 0.0),
                            egui::Align2::RIGHT_CENTER,
                            kind,
                            egui::FontId::proportional(11.0),
                            kc,
                        );
                    });
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, *sel == i, name));
                    if resp.clicked() {
                        *sel = i;
                    }
                }
                if items.is_empty() {
                    ui.label(RichText::new("  (none)").color(c::GRAY_TEXT));
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if c::button_sized(ui, true, "Add", 44.0).clicked() {
                cmd = Some(ListCmd::Add);
            }
            if c::button_sized(ui, !items.is_empty(), "Remove", 60.0).clicked() {
                cmd = Some(ListCmd::Remove);
            }
            if c::button_sized(ui, *sel > 0, "Up", 40.0).clicked() {
                cmd = Some(ListCmd::Up);
            }
            if c::button_sized(ui, *sel + 1 < items.len(), "Down", 46.0).clicked() {
                cmd = Some(ListCmd::Down);
            }
        });
    });
    cmd
}

fn fields(ui: &mut Ui, st: &mut State, p: &mut Profile, dev: u64) {
    c::hint(
        ui,
        "Data fields are the values that change from message to message (a weight, a tag number, a counter). \
         Messages use them as {name}. Every message sent advances every field once.",
    );
    let items: Vec<(String, String)> =
        p.fields.iter().map(|(n, s)| (n.clone(), gen_label(gen_kind(s)).to_string())).collect();
    st.sel_field = st.sel_field.min(items.len().saturating_sub(1));
    ui.horizontal_top(|ui| {
        match master_list(ui, &items, &mut st.sel_field) {
            Some(ListCmd::Add) => {
                let name = unique("field", |n| p.fields.contains_key(n));
                p.fields.insert(name, new_spec("const"));
                st.sel_field = p.fields.len() - 1;
            }
            Some(ListCmd::Remove) => {
                p.fields.shift_remove_index(st.sel_field);
                st.sel_field = st.sel_field.saturating_sub(1);
            }
            Some(ListCmd::Up) => {
                p.fields.swap_indices(st.sel_field, st.sel_field - 1);
                st.sel_field -= 1;
            }
            Some(ListCmd::Down) => {
                p.fields.swap_indices(st.sel_field, st.sel_field + 1);
                st.sel_field += 1;
            }
            None => {}
        }
        ui.vertical(|ui| {
            let Some((name, _)) = p.fields.get_index(st.sel_field).map(|(n, s)| (n.clone(), s.clone())) else {
                c::group(ui, "Field", |ui| c::hint(ui, "No fields yet. Press Add to create one."));
                return;
            };
            // Names that `pick` may refer to: fields above this one, plus `<walk>_stable`.
            let mut earlier: Vec<String> = Vec::new();
            for (n, s) in p.fields.iter().take(st.sel_field) {
                earlier.push(n.clone());
                if matches!(s, FieldSpec::Walk { .. }) {
                    earlier.push(format!("{n}_stable"));
                }
            }
            let mut rename = None;
            c::group(ui, &format!("Field \"{name}\""), |ui| {
                let salt = (dev, "field", st.sel_field);
                form(ui, ("fieldform", dev), |ui| {
                    c::field_label(ui, "Name:");
                    ui.horizontal(|ui| {
                        let t = c::text_input(ui, (salt, "name"), &name, 160.0);
                        let taken = t.text != name && p.fields.contains_key(t.text.trim());
                        if !valid_name(t.text.trim()) || taken {
                            ui.painter().rect_stroke(
                                t.resp.rect.expand(1.0),
                                0.0,
                                egui::Stroke::new(1.5, c::RED),
                                egui::StrokeKind::Outside,
                            );
                        }
                        if t.resp.lost_focus() && t.text.trim() != name && valid_name(t.text.trim()) && !taken {
                            rename = Some(t.text.trim().to_string());
                        }
                        c::hint(ui, "letters, digits, _");
                    });
                    ui.end_row();
                    let spec = p.fields.get_mut(&name).unwrap();
                    c::field_label(ui, "Value comes from:");
                    let mut kind = gen_kind(spec);
                    let opts: Vec<(&str, &str)> = GENERATORS.iter().map(|(k, l, _)| (*k, *l)).collect();
                    if c::combo(ui, (salt, "kind"), &mut kind, &opts, 220.0) {
                        *spec = new_spec(kind);
                    }
                    ui.end_row();
                    c::field_label(ui, "");
                    c::hint(ui, GENERATORS.iter().find(|(k, _, _)| *k == kind).map(|(_, _, h)| *h).unwrap_or(""));
                    ui.end_row();
                    generator_form(ui, salt, spec, &name, &earlier);
                });
            });
            if let Some(new) = rename {
                rename_field(p, &name, &new);
            }
        });
    });
}

fn generator_form(ui: &mut Ui, salt: (u64, &str, usize), spec: &mut FieldSpec, name: &str, earlier: &[String]) {
    let row = |ui: &mut Ui, label: &str, add: &mut dyn FnMut(&mut Ui)| {
        c::field_label(ui, label);
        ui.horizontal(|ui| add(ui));
        ui.end_row();
    };
    match spec {
        FieldSpec::Const { value } => row(ui, "Value:", &mut |ui| {
            c::value(ui, (salt, "v"), value, 220.0);
        }),
        FieldSpec::List { values, order } => {
            c::field_label(ui, "Values (one per line):");
            let shown: Vec<String> = values.iter().map(c::value_to_text).collect();
            let mut text = shown.join("\n");
            if ui
                .add(
                    egui::TextEdit::multiline(&mut text)
                        .desired_width(260.0)
                        .desired_rows(5)
                        .font(egui::TextStyle::Monospace),
                )
                .changed()
            {
                *values = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).map(c::text_to_value).collect();
            }
            ui.end_row();
            row(ui, "Order:", &mut |ui| {
                c::combo(ui, (salt, "ord"), order, &[(Order::Sequence, "In order"), (Order::Random, "Random")], 120.0);
            });
        }
        FieldSpec::Range { min, max, decimals } => {
            row(ui, "Minimum:", &mut |ui| {
                c::num(ui, (salt, "min"), min, 100.0);
            });
            row(ui, "Maximum:", &mut |ui| {
                c::num(ui, (salt, "max"), max, 100.0);
            });
            row(ui, "Decimals:", &mut |ui| {
                c::num(ui, (salt, "dec"), decimals, 60.0);
                c::hint(ui, "0 = whole numbers");
            });
        }
        FieldSpec::Counter { start, step, max } => {
            row(ui, "Start at:", &mut |ui| {
                c::num(ui, (salt, "start"), start, 100.0);
            });
            row(ui, "Step:", &mut |ui| {
                c::num(ui, (salt, "step"), step, 100.0);
            });
            row(ui, "Start over after:", &mut |ui| {
                c::opt_num(ui, (salt, "max"), max, 100.0);
                c::hint(ui, "empty = never");
            });
        }
        FieldSpec::Hex { bytes, prefix } => {
            row(ui, "Number of bytes:", &mut |ui| {
                c::num(ui, (salt, "bytes"), bytes, 60.0);
                c::hint(ui, "12 bytes = a 96-bit EPC");
            });
            row(ui, "Fixed start:", &mut |ui| {
                c::string(ui, (salt, "prefix"), prefix, 160.0);
                c::hint(ui, "hex digits put before the random part");
            });
        }
        FieldSpec::Ean13 { prefix } => row(ui, "Fixed start:", &mut |ui| {
            c::string(ui, (salt, "prefix"), prefix, 120.0);
            c::hint(ui, "up to 12 digits, e.g. a country prefix");
        }),
        FieldSpec::Walk { rest, min, max, rate, noise, resolution, hold, idle } => {
            row(ui, "Empty scale shows:", &mut |ui| {
                c::num(ui, (salt, "rest"), rest, 90.0);
            });
            row(ui, "Lightest load:", &mut |ui| {
                c::num(ui, (salt, "min"), min, 90.0);
            });
            row(ui, "Heaviest load:", &mut |ui| {
                c::num(ui, (salt, "max"), max, 90.0);
            });
            row(ui, "Resolution:", &mut |ui| {
                c::num(ui, (salt, "res"), resolution, 90.0);
                c::hint(ui, "smallest step of the display");
            });
            row(ui, "Settling speed:", &mut |ui| {
                c::num(ui, (salt, "rate"), rate, 90.0);
                c::hint(ui, "0.1 = slow ... 1 = instant");
            });
            row(ui, "Wobble while moving:", &mut |ui| {
                c::num(ui, (salt, "noise"), noise, 90.0);
                c::hint(ui, "± random amount");
            });
            row(ui, "Messages loaded:", &mut |ui| {
                c::num(ui, (salt, "hold"), hold, 90.0);
                c::hint(ui, "how long the load stays (stable)");
            });
            row(ui, "Messages empty:", &mut |ui| {
                c::num(ui, (salt, "idle"), idle, 90.0);
            });
            c::field_label(ui, "");
            c::hint(
                ui,
                &format!("Also provides \"{name}_stable\" (true while the reading is stable) for other fields."),
            );
            ui.end_row();
        }
        FieldSpec::Pick { when, then, otherwise } => {
            let (mut negate, mut cond) = match when.strip_prefix('!') {
                Some(w) => (true, w.to_string()),
                None => (false, when.clone()),
            };
            let mut changed = false;
            row(ui, "When field:", &mut |ui| {
                changed |= c::name_combo(ui, (salt, "when"), &mut cond, earlier, 180.0);
                changed |= ui.checkbox(&mut negate, "is NOT true").changed();
            });
            if changed {
                *when = format!("{}{cond}", if negate { "!" } else { "" });
            }
            if earlier.is_empty() {
                c::field_label(ui, "");
                c::hint(ui, "Only fields listed above this one can be used. Move this field down.");
                ui.end_row();
            }
            row(ui, "then the value is:", &mut |ui| {
                c::value(ui, (salt, "then"), then, 160.0);
            });
            row(ui, "otherwise:", &mut |ui| {
                c::value(ui, (salt, "else"), otherwise, 160.0);
            });
        }
        FieldSpec::Time { format } => {
            row(ui, "Format:", &mut |ui| {
                c::string(ui, (salt, "fmt"), format, 200.0);
            });
            c::field_label(ui, "Looks like:");
            let mut sample = String::new();
            use std::fmt::Write;
            let ok = write!(sample, "{}", chrono::Local::now().format(format)).is_ok();
            ui.monospace(if ok { sample } else { "(invalid format)".into() });
            ui.end_row();
            c::field_label(ui, "");
            c::hint(ui, "%Y year  %m month  %d day  %H hour  %M minute  %S second  %.3f milliseconds");
            ui.end_row();
        }
        FieldSpec::Csv { path, column, order } => {
            row(ui, "File:", &mut |ui| {
                c::string(ui, (salt, "path"), path, 240.0);
                if c::button(ui, true, "Browse...").clicked()
                    && let Some(f) = rfd::FileDialog::new().add_filter("CSV", &["csv", "txt"]).pick_file()
                {
                    *path = f.display().to_string();
                }
            });
            let mut col = match column {
                ColumnRef::Index(i) => i.to_string(),
                ColumnRef::Name(n) => n.clone(),
            };
            row(ui, "Column:", &mut |ui| {
                if c::string(ui, (salt, "col"), &mut col, 120.0) {
                    *column =
                        col.trim().parse().map(ColumnRef::Index).unwrap_or_else(|_| ColumnRef::Name(col.trim().into()));
                }
                c::hint(ui, "header name, or number starting at 0");
            });
            row(ui, "Order:", &mut |ui| {
                c::combo(ui, (salt, "ord"), order, &[(Order::Sequence, "In order"), (Order::Random, "Random")], 120.0);
            });
        }
    }
}

// ---------------------------------------------------------------------------------------------

fn rename_frame(p: &mut Profile, old: &str, new: &str) {
    rename_key(&mut p.frames, old, new);
    if p.send.frame.as_deref() == Some(old) {
        p.send.frame = Some(new.to_string());
    }
    for r in &mut p.reply {
        if r.frame == old {
            r.frame = new.to_string();
        }
    }
}

fn messages(ui: &mut Ui, st: &mut State, p: &mut Profile, dev: u64) {
    c::hint(
        ui,
        "A message is what the device sends: a line of text, or a sequence of bytes. \
         Most devices have one; add more if the device answers different requests differently.",
    );
    let items: Vec<(String, String)> = p
        .frames
        .iter()
        .map(|(n, f)| (n.clone(), if f.bytes.is_some() { "binary" } else { "text" }.to_string()))
        .collect();
    st.sel_frame = st.sel_frame.min(items.len().saturating_sub(1));
    let field_names: Vec<String> = p.fields.keys().cloned().collect();
    let mut placeholders: Vec<String> = Vec::new();
    for (n, s) in &p.fields {
        placeholders.push(n.clone());
        if matches!(s, FieldSpec::Walk { .. }) {
            placeholders.push(format!("{n}_stable"));
        }
    }
    ui.horizontal_top(|ui| {
        match master_list(ui, &items, &mut st.sel_frame) {
            Some(ListCmd::Add) => {
                let name = unique("message", |n| p.frames.contains_key(n));
                p.frames.insert(name, FrameSpec { text: Some("HELLO\r\n".into()), bytes: None });
                st.sel_frame = p.frames.len() - 1;
            }
            Some(ListCmd::Remove) => {
                if let Some((name, _)) = p.frames.shift_remove_index(st.sel_frame)
                    && p.send.frame.as_deref() == Some(&name)
                {
                    p.send.frame = None;
                }
                st.sel_frame = st.sel_frame.saturating_sub(1);
            }
            Some(ListCmd::Up) => {
                p.frames.swap_indices(st.sel_frame, st.sel_frame - 1);
                st.sel_frame -= 1;
            }
            Some(ListCmd::Down) => {
                p.frames.swap_indices(st.sel_frame, st.sel_frame + 1);
                st.sel_frame += 1;
            }
            None => {}
        }
        ui.vertical(|ui| {
            let Some(name) = p.frames.get_index(st.sel_frame).map(|(n, _)| n.clone()) else {
                c::group(ui, "Message", |ui| c::hint(ui, "No messages yet. Press Add to create one."));
                return;
            };
            let salt = (dev, "frame", st.sel_frame);
            let mut rename = None;
            c::group(ui, &format!("Message \"{name}\""), |ui| {
                form(ui, ("frameform", dev), |ui| {
                    c::field_label(ui, "Name:");
                    let t = c::text_input(ui, (salt, "name"), &name, 160.0);
                    let taken = t.text != name && p.frames.contains_key(t.text.trim());
                    if t.resp.lost_focus() && t.text.trim() != name && valid_name(t.text.trim()) && !taken {
                        rename = Some(t.text.trim().to_string());
                    }
                    ui.end_row();
                    let f = p.frames.get_mut(&name).unwrap();
                    c::field_label(ui, "Format:");
                    ui.horizontal(|ui| {
                        let is_text = f.bytes.is_none();
                        if ui.radio(is_text, "Text line").clicked() && !is_text {
                            let parts: Vec<Part> =
                                f.bytes.take().unwrap_or_default().iter().map(|t| Part::parse(t)).collect();
                            let text = if parts.iter().all(|p| matches!(p, Part::Text(_))) {
                                parts.iter().map(|p| if let Part::Text(t) = p { t.as_str() } else { "" }).collect()
                            } else {
                                String::new()
                            };
                            f.text = Some(text);
                        }
                        if ui.radio(!is_text, "Binary (byte by byte)").clicked() && is_text {
                            let t = f.text.take().unwrap_or_default();
                            f.bytes = Some(if t.contains('{') || t.is_empty() {
                                vec!["02".into()]
                            } else {
                                vec![format!("text:{t}")]
                            });
                        }
                    });
                    ui.end_row();
                });
                let f = p.frames.get_mut(&name).unwrap();
                if let Some(t) = &mut f.text {
                    text_frame(ui, salt, t, &placeholders);
                } else if let Some(b) = &mut f.bytes {
                    binary_frame(ui, salt, b, &field_names);
                }
            });
            c::group(ui, "Preview (sample values)", |ui| preview(ui, st.check.previews.get(&name)));
            if let Some(new) = rename {
                rename_frame(p, &name, &new);
            }
        });
    });
}

fn text_frame(ui: &mut Ui, salt: (u64, &str, usize), t: &mut String, placeholders: &[String]) {
    ui.add_space(4.0);
    ui.label("Text to send:");
    c::escaped(ui, (salt, "text"), t, ui.available_width() - 4.0);
    ui.horizontal(|ui| {
        ui.menu_button("Insert field ▼", |ui| {
            for n in placeholders {
                if ui.button(n).clicked() {
                    t.push_str(&format!("{{{n}}}"));
                    ui.close();
                }
            }
            if placeholders.is_empty() {
                ui.label("(no data fields yet)");
            }
        });
        ui.menu_button("Insert checksum ▼", |ui| {
            for (label, tok) in [
                ("XOR, as 2 hex digits, between $ and * (NMEA)", "{@xor8(1..-1)}"),
                ("XOR of everything before, as 2 hex digits", "{@xor8}"),
                ("Sum of everything before, as 2 hex digits", "{@sum8}"),
                ("CRC-16 CCITT of everything before, as 4 hex digits", "{@crc16_ccitt}"),
            ] {
                if ui.button(label).clicked() {
                    t.push_str(tok);
                    ui.close();
                }
            }
        });
        if ui.button("Insert line end (\\r\\n)").clicked() {
            t.push_str("\r\n");
        }
    });
    c::hint(
        ui,
        "{name} puts a field's value here. Formatting: {weight:+08.2} = always a sign, zero-padded to 8 characters, \
         2 decimals;  {n:05} = 5 digits;  {code:X} = hex. Special characters: \\r \\n \\t \\xNN.",
    );
}

fn binary_frame(ui: &mut Ui, salt: (u64, &str, usize), tokens: &mut Vec<String>, fields: &[String]) {
    ui.add_space(4.0);
    ui.label("Parts, in the order they are sent:");
    let mut parts: Vec<Part> = tokens.iter().map(|t| Part::parse(t)).collect();
    let mut remove = None;
    let mut swap = None;
    egui::Grid::new(("parts", salt)).num_columns(4).striped(true).spacing([6.0, 4.0]).show(ui, |ui| {
        ui.label(RichText::new("#").color(c::GRAY_TEXT));
        ui.label(RichText::new("Part").color(c::GRAY_TEXT));
        ui.label(RichText::new("Settings").color(c::GRAY_TEXT));
        ui.label("");
        ui.end_row();
        let n = parts.len();
        for (i, part) in parts.iter_mut().enumerate() {
            let s = (salt, "part", i);
            ui.label(format!("{}", i + 1));
            let mut kind = part.kind();
            if c::combo(ui, (s, "kind"), &mut kind, bytes::KINDS, 130.0) {
                *part = Part::new_of_kind(kind, fields.first().map(String::as_str));
            }
            ui.horizontal(|ui| part_settings(ui, s, part, fields));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if c::button_sized(ui, i > 0, "▲", 24.0).on_hover_text("Move up").clicked() {
                    swap = Some((i, i - 1));
                }
                if c::button_sized(ui, i + 1 < n, "▼", 24.0).on_hover_text("Move down").clicked() {
                    swap = Some((i, i + 1));
                }
                if c::button_sized(ui, n > 1, "✕", 24.0).on_hover_text("Remove").clicked() {
                    remove = Some(i);
                }
            });
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        parts.remove(i);
    }
    if let Some((a, b)) = swap {
        parts.swap(a, b);
    }
    ui.horizontal(|ui| {
        ui.menu_button("Add part ▼", |ui| {
            for (k, label) in bytes::KINDS {
                if ui.button(*label).clicked() {
                    parts.push(Part::new_of_kind(k, fields.first().map(String::as_str)));
                    ui.close();
                }
            }
        });
    });
    c::hint(
        ui,
        "Length counts the bytes after it (or a range like 3..-2). A checksum covers everything before it \
         (or a range: 1.. skips the first byte, 1..-1 also stops one byte before the checksum).",
    );
    let new: Vec<String> = parts.iter().map(Part::token).collect();
    if new != *tokens {
        *tokens = new;
    }
}

fn part_settings(ui: &mut Ui, s: impl std::hash::Hash + std::fmt::Debug + Copy, part: &mut Part, fields: &[String]) {
    match part {
        Part::Hex(h) => {
            let t = c::text_input(ui, (s, "hex"), h, 220.0);
            if parse_hex(&t.text).is_err() {
                ui.painter().rect_stroke(
                    t.resp.rect.expand(1.0),
                    0.0,
                    egui::Stroke::new(1.5, c::RED),
                    egui::StrokeKind::Outside,
                );
            }
            if t.changed {
                *h = t.text;
            }
            c::hint(ui, "e.g. 02 or A0 01 FF");
        }
        Part::Text(t) => {
            c::escaped(ui, (s, "txt"), t, 220.0);
        }
        Part::Field { name, enc, arg } => {
            c::name_combo(ui, (s, "f"), name, fields, 110.0);
            let mut e = enc.as_str();
            if c::combo(ui, (s, "enc"), &mut e, bytes::FIELD_ENCODINGS, 165.0) {
                *enc = e.to_string();
                arg.clear();
            }
            match enc.as_str() {
                "ascii" => {
                    ui.label("format:");
                    c::string(ui, (s, "arg"), arg, 60.0);
                }
                "bcd" => {
                    ui.label("bytes:");
                    c::string(ui, (s, "arg"), arg, 40.0);
                }
                _ => {}
            }
        }
        Part::Len { enc, range } => {
            let mut e = enc.as_str();
            if c::combo(ui, (s, "lenc"), &mut e, bytes::LEN_ENCODINGS, 130.0) {
                *enc = e.to_string();
            }
            ui.label("range:");
            c::string(ui, (s, "lr"), range, 60.0);
        }
        Part::Check { algo, out, range } => {
            let mut a = algo.as_str();
            if c::combo(ui, (s, "algo"), &mut a, bytes::CHECKSUMS, 150.0) {
                *algo = a.to_string();
            }
            let mut o = out.as_str();
            if c::combo(ui, (s, "out"), &mut o, bytes::CHECK_OUTPUTS, 135.0) {
                *out = o.to_string();
            }
            ui.label("range:");
            c::string(ui, (s, "cr"), range, 60.0);
        }
    }
}

fn preview(ui: &mut Ui, res: Option<&Result<Vec<u8>, String>>) {
    match res {
        Some(Ok(b)) => {
            form(ui, "preview", |ui| {
                c::field_label(ui, "As text:");
                ui.add(egui::Label::new(RichText::new(to_ascii(b)).monospace()).truncate());
                ui.end_row();
                c::field_label(ui, "As hex:");
                ui.add(egui::Label::new(RichText::new(to_hex(b)).monospace()).truncate());
                ui.end_row();
                c::field_label(ui, "Length:");
                ui.label(format!("{} bytes", b.len()));
                ui.end_row();
            });
        }
        Some(Err(e)) => c::error_text(ui, e),
        None => {}
    }
}

// ---------------------------------------------------------------------------------------------

fn sending(ui: &mut Ui, p: &mut Profile, dev: u64) {
    let frames: Vec<String> = p.frames.keys().cloned().collect();
    c::group(ui, "When does the device send?", |ui| {
        if ui.radio(p.send.mode == SendMode::Manual, "Only when I press Send (or the Control API asks)").clicked() {
            p.send.mode = SendMode::Manual;
        }
        ui.indent("man", |ui| {
            c::hint(ui, "Like a reader that reports a tag only when one passes. Reply rules still answer requests.")
        });
        if ui.radio(p.send.mode == SendMode::Interval, "Automatically, on a timer").clicked() {
            p.send.mode = SendMode::Interval;
        }
        ui.indent("auto", |ui| {
            ui.add_enabled_ui(p.send.mode == SendMode::Interval, |ui| {
                form(ui, ("timer", dev), |ui| {
                    c::field_label(ui, "Every:");
                    ui.horizontal(|ui| {
                        c::num(ui, (dev, "int"), &mut p.send.interval_ms, 80.0);
                        ui.label("ms");
                    });
                    ui.end_row();
                    c::field_label(ui, "Plus random up to:");
                    ui.horizontal(|ui| {
                        c::num(ui, (dev, "jit"), &mut p.send.jitter_ms, 80.0);
                        ui.label("ms");
                    });
                    ui.end_row();
                    c::field_label(ui, "Stop after:");
                    ui.horizontal(|ui| {
                        c::opt_num(ui, (dev, "count"), &mut p.send.count, 80.0);
                        ui.label("messages");
                        c::hint(ui, "empty = never stop");
                    });
                    ui.end_row();
                });
            });
        });
    });
    c::group(ui, "What does it send?", |ui| {
        form(ui, ("what", dev), |ui| {
            c::field_label(ui, "Message:");
            let mut pick = p.default_frame().to_string();
            if c::name_combo(ui, (dev, "sendframe"), &mut pick, &frames, 180.0) {
                p.send.frame = Some(pick);
            }
            ui.end_row();
            c::field_label(ui, "");
            ui.checkbox(&mut p.send.on_connect, "Also send it once as soon as a connection opens");
            ui.end_row();
        });
    });
}

// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum MatchKind {
    Text,
    Hex,
    Regex,
    Any,
}

fn split_pattern(s: &str) -> (MatchKind, String) {
    if s == "any" {
        (MatchKind::Any, String::new())
    } else if let Some(h) = s.strip_prefix("hex:") {
        (MatchKind::Hex, h.to_string())
    } else if let Some(r) = s.strip_prefix("regex:") {
        (MatchKind::Regex, r.to_string())
    } else {
        (MatchKind::Text, s.strip_prefix("text:").unwrap_or(s).to_string())
    }
}

fn join_pattern(kind: MatchKind, body: &str) -> String {
    match kind {
        MatchKind::Any => "any".into(),
        MatchKind::Hex => format!("hex:{body}"),
        MatchKind::Regex => format!("regex:{body}"),
        // Keep an explicit prefix when the text itself could be read as one.
        MatchKind::Text
            if body == "any" || body.starts_with("hex:") || body.starts_with("regex:") || body.starts_with("text:") =>
        {
            format!("text:{body}")
        }
        MatchKind::Text => body.to_string(),
    }
}

fn replies(ui: &mut Ui, p: &mut Profile, dev: u64) {
    let frames: Vec<String> = p.frames.keys().cloned().collect();
    c::group(ui, "Answer requests", |ui| {
        c::hint(
            ui,
            "For devices that are polled: when the received data contains the pattern, the device answers with \
             a message. Requests split over several packets, or several requests in one packet, are handled.",
        );
        ui.add_space(4.0);
        let mut remove = None;
        egui::Grid::new(("replies", dev)).num_columns(6).striped(true).spacing([6.0, 4.0]).show(ui, |ui| {
            // Fixed header widths: grid columns otherwise keep the width of their first frame.
            for (h, w) in [
                ("#", 0.0),
                ("Match type", 0.0),
                ("When received data contains", 204.0),
                ("Answer with", 0.0),
                ("After", 0.0),
            ] {
                let label = egui::Label::new(RichText::new(h).color(c::GRAY_TEXT));
                if w > 0.0 {
                    ui.add_sized([w, 16.0], label);
                } else {
                    ui.add(label);
                }
            }
            ui.label("");
            ui.end_row();
            for (i, rule) in p.reply.iter_mut().enumerate() {
                let s = (dev, "reply", i);
                ui.label(format!("{}", i + 1));
                let (mut kind, mut body) = split_pattern(&rule.pattern);
                let mut changed = c::combo(
                    ui,
                    (s, "k"),
                    &mut kind,
                    &[
                        (MatchKind::Text, "Text"),
                        (MatchKind::Hex, "Hex bytes"),
                        (MatchKind::Regex, "Regex"),
                        (MatchKind::Any, "Anything"),
                    ],
                    100.0,
                );
                ui.horizontal(|ui| match kind {
                    MatchKind::Any => {
                        ui.label(RichText::new("(any data)").color(c::GRAY_TEXT));
                    }
                    MatchKind::Text => changed |= c::escaped(ui, (s, "b"), &mut body, 200.0),
                    _ => changed |= c::string(ui, (s, "b"), &mut body, 200.0),
                });
                if changed {
                    rule.pattern = join_pattern(kind, &body);
                }
                c::name_combo(ui, (s, "f"), &mut rule.frame, &frames, 130.0);
                ui.horizontal(|ui| {
                    c::num(ui, (s, "d"), &mut rule.delay_ms, 50.0);
                    ui.label("ms");
                });
                if c::button_sized(ui, true, "Remove", 60.0).clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
        if let Some(i) = remove {
            p.reply.remove(i);
        }
        if p.reply.is_empty() {
            ui.label(RichText::new("No reply rules: the device never answers.").color(c::GRAY_TEXT));
        }
        ui.add_space(4.0);
        if c::button_sized(ui, !frames.is_empty(), "Add rule", 90.0).clicked() {
            p.reply.push(ReplyRule { pattern: "?\r\n".into(), frame: frames[0].clone(), delay_ms: 0 });
        }
        c::hint(ui, "Text: \\r \\n \\xNN for special characters. Hex: 01 03. Regex: (?s-u) lets . match any byte.");
    });
}

// ---------------------------------------------------------------------------------------------

fn expert(ui: &mut Ui, st: &mut State, p: &mut Profile) {
    c::group(ui, "Settings as text", |ui| {
        c::hint(
            ui,
            "The same settings in TOML, for copying between computers or for options not on the forms. \
             Edit, then press \"Use this text\"; the forms update. See Help > Message format for every option.",
        );
        ui.horizontal(|ui| {
            if c::button_sized(ui, true, "Use this text", 110.0).clicked() {
                match Profile::from_toml(&st.expert) {
                    Ok(mut new) => {
                        new.base_dir = p.base_dir.clone();
                        *p = new;
                        st.expert_error = None;
                    }
                    Err(e) => st.expert_error = Some(e.to_string()),
                }
            }
            if c::button_sized(ui, true, "Reload from forms", 130.0).clicked() {
                st.expert = p.to_toml();
                st.expert_error = None;
            }
            if c::button_sized(ui, true, "Save to file...", 110.0).clicked()
                && let Some(path) =
                    rfd::FileDialog::new().add_filter("TOML", &["toml"]).set_file_name("device.toml").save_file()
                && let Err(e) = std::fs::write(&path, &st.expert)
            {
                st.expert_error = Some(format!("{}: {e}", path.display()));
            }
        });
        if let Some(e) = &st.expert_error {
            c::error_text(ui, e);
        }
        ui.add(egui::TextEdit::multiline(&mut st.expert).code_editor().desired_width(f32::INFINITY).desired_rows(26));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_round_trip() {
        for s in ["Q\r\n", "hex:01 03", "regex:R\\d+", "any", "text:any", "text:hex:x"] {
            let (k, b) = split_pattern(s);
            assert_eq!(join_pattern(k, &b), s);
        }
    }

    #[test]
    fn renaming_a_field_updates_references() {
        let mut p = periphsim_core::presets::get("scale-continuous").unwrap().profile();
        rename_field(&mut p, "weight", "gross");
        assert!(p.validate().is_ok(), "{:?}", p.validate());
        assert_eq!(p.frames["reading"].text.as_deref(), Some("{status},GS,{gross:+09.1}kg\r\n"));
        assert!(matches!(&p.fields["status"], FieldSpec::Pick { when, .. } if when == "gross_stable"));
        assert_eq!(p.fields.get_index_of("gross"), Some(0));
    }
}
