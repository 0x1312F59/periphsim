//! Run tab: send now, fix field values, send raw bytes, inject faults; traffic monitor below.

use eframe::egui::{self, RichText, Ui};
use indexmap::IndexMap;
use periphsim_core::Profile;
use periphsim_core::matcher::parse_hex;
use periphsim_core::profile::SendMode;
use periphsim_engine::{DeviceId, Engine, Trigger};

use super::classic::{self as c, FACE};
use super::monitor::{Line, Monitor};

pub struct State {
    pub frame_pick: String,
    pub count: u32,
    pub raw: String,
    pub raw_hex: bool,
    /// Per field: use fixed value?, the value.
    pub overrides: IndexMap<String, (bool, String)>,
    /// Values that went into the last message.
    pub values: IndexMap<String, String>,
}

impl State {
    pub fn new(profile: &Profile) -> State {
        let mut s = State {
            frame_pick: String::new(),
            count: 1,
            raw: String::new(),
            raw_hex: false,
            overrides: IndexMap::new(),
            values: IndexMap::new(),
        };
        s.sync(profile);
        s
    }

    /// Follows field / message changes after settings are applied.
    pub fn sync(&mut self, profile: &Profile) {
        let old = std::mem::take(&mut self.overrides);
        for name in profile.fields.keys() {
            self.overrides.insert(name.clone(), old.get(name).cloned().unwrap_or((false, String::new())));
        }
        self.values.retain(|k, _| profile.fields.contains_key(k));
        if !profile.frames.contains_key(&self.frame_pick) {
            self.frame_pick = profile.default_frame().to_string();
        }
    }
}

pub fn show(ui: &mut Ui, st: &mut State, monitor: &mut Monitor, engine: &Engine, id: DeviceId, profile: &Profile) {
    let running = engine.is_running(id);
    egui::Panel::bottom(("monitor", id))
        .resizable(true)
        .default_size(260.0)
        .size_range(110.0..=900.0)
        .frame(egui::Frame::new().fill(FACE).inner_margin(egui::Margin::symmetric(6, 2)))
        .show(ui, |ui| monitor.ui(ui, id));

    egui::CentralPanel::no_frame().show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt(("run", id)).auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let half = (ui.available_width() - 8.0) / 2.0;
                ui.vertical(|ui| {
                    ui.set_width(half);
                    send_group(ui, st, monitor, engine, id, profile, running);
                    raw_group(ui, st, monitor, engine, id, running);
                });
                ui.vertical(|ui| {
                    ui.set_width(half);
                    fields_group(ui, st, engine, id);
                    faults_group(ui, engine, id);
                });
            });
        });
    });
}

fn send_group(
    ui: &mut Ui,
    st: &mut State,
    monitor: &mut Monitor,
    engine: &Engine,
    id: DeviceId,
    p: &Profile,
    running: bool,
) {
    c::group(ui, "Send a message", |ui| {
        let frames: Vec<String> = p.frames.keys().cloned().collect();
        egui::Grid::new(("send", id)).num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Message:");
            c::name_combo(ui, (id, "pick"), &mut st.frame_pick, &frames, 160.0);
            ui.end_row();
            ui.label("Times:");
            c::num(ui, (id, "count"), &mut st.count, 60.0);
            ui.end_row();
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if c::button_sized(ui, running, "Send now  (F9)", 120.0).clicked() {
                send(st, monitor, engine, id);
            }
            if !running {
                c::hint(ui, "Start the device first (F5).");
            }
        });
        let how = match p.send.mode {
            SendMode::Interval => format!("This device also sends by itself every {} ms.", p.send.interval_ms),
            SendMode::Manual => "This device sends only when you press Send, or when it answers a request.".into(),
        };
        c::hint(ui, &how);
    });
}

pub fn send(st: &State, monitor: &mut Monitor, engine: &Engine, id: DeviceId) {
    let t =
        Trigger { frame: Some(st.frame_pick.clone()), fields: Default::default(), count: st.count.clamp(1, 10_000) };
    if let Err(e) = engine.trigger(id, t) {
        monitor.push(Line::note(true, e));
    }
}

fn fields_group(ui: &mut Ui, st: &mut State, engine: &Engine, id: DeviceId) {
    c::group(ui, "Field values", |ui| {
        if st.overrides.is_empty() {
            c::hint(ui, "This device has no data fields.");
            return;
        }
        let mut changed = Vec::new();
        egui::Grid::new(("vals", id)).num_columns(3).striped(true).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label(RichText::new("Field").color(c::GRAY_TEXT));
            ui.label(RichText::new("Last sent").color(c::GRAY_TEXT));
            ui.label(RichText::new("Fixed value").color(c::GRAY_TEXT));
            ui.end_row();
            for (name, (on, val)) in st.overrides.iter_mut() {
                let label = ui.label(name);
                ui.monospace(st.values.get(name).map(String::as_str).unwrap_or("-"));
                ui.horizontal(|ui| {
                    let c1 = ui
                        .checkbox(on, "")
                        .labelled_by(label.id)
                        .on_hover_text("Send this value instead of a generated one")
                        .changed();
                    let t = c::text_input(ui, (id, "ovr", name.as_str()), val, 150.0);
                    let t_resp = t.resp.labelled_by(label.id);
                    if t.changed {
                        *val = t.text;
                        if !val.is_empty() {
                            *on = true;
                        }
                    }
                    if c1 || (t.changed && *on) {
                        changed.push((name.clone(), on.then(|| val.clone())));
                    }
                    let _ = t_resp;
                });
                ui.end_row();
            }
        });
        for (name, v) in changed {
            engine.set_override(id, &name, v);
        }
        c::hint(ui, "Tick a field and type a value to send exactly that (e.g. a specific tag or weight).");
    });
}

fn raw_group(ui: &mut Ui, st: &mut State, monitor: &mut Monitor, engine: &Engine, id: DeviceId, running: bool) {
    c::group(ui, "Send raw data", |ui| {
        ui.horizontal(|ui| {
            ui.radio_value(&mut st.raw_hex, false, "Text");
            ui.radio_value(&mut st.raw_hex, true, "Hex");
        });
        let mut go = false;
        ui.horizontal(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut st.raw)
                    .desired_width(ui.available_width() - 90.0)
                    .font(egui::TextStyle::Monospace)
                    .hint_text(if st.raw_hex { "02 41 42 03" } else { "OK\\r\\n" }),
            );
            go |= resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && running;
            go |= c::button(ui, running && !st.raw.is_empty(), "Send").clicked();
        });
        if go {
            let bytes =
                if st.raw_hex { parse_hex(&st.raw).map_err(|e| e.to_string()) } else { Ok(c::unescape(&st.raw)) };
            if let Err(e) = bytes.and_then(|b| engine.send_raw(id, b)) {
                monitor.push(Line::note(true, e));
            }
        }
        c::hint(ui, "Sent exactly as typed, without fault injection. Text understands \\r \\n \\t \\xNN.");
    });
}

fn faults_group(ui: &mut Ui, engine: &Engine, id: DeviceId) {
    let mut f = engine.faults(id);
    let before = f.clone();
    c::group(ui, "Fault injection (takes effect at once)", |ui| {
        egui::Grid::new(("faults", id)).num_columns(3).spacing([8.0, 4.0]).show(ui, |ui| {
            let row = |ui: &mut Ui, label: &str, unit: &str, add: &mut dyn FnMut(&mut Ui)| {
                ui.label(label);
                add(ui);
                ui.label(RichText::new(unit).color(c::GRAY_TEXT));
                ui.end_row();
            };
            row(ui, "Delay each message:", "ms", &mut |ui| {
                c::num(ui, (id, "f-delay"), &mut f.delay_ms, 70.0);
            });
            row(ui, "Plus random delay:", "ms", &mut |ui| {
                c::num(ui, (id, "f-jit"), &mut f.jitter_ms, 70.0);
            });
            row(ui, "Lose messages:", "% of messages", &mut |ui| {
                c::percent(ui, (id, "f-drop"), &mut f.drop, 70.0);
            });
            row(ui, "Corrupt one byte:", "% of messages", &mut |ui| {
                c::percent(ui, (id, "f-cor"), &mut f.corrupt, 70.0);
            });
            row(ui, "Junk bytes before:", "% of messages", &mut |ui| {
                c::percent(ui, (id, "f-junk"), &mut f.garbage, 70.0);
            });
            row(ui, "Split each message into:", "pieces (1 = off)", &mut |ui| {
                let mut n = f.split.max(1);
                if c::num(ui, (id, "f-split"), &mut n, 70.0) {
                    f.split = n.clamp(1, 64);
                }
            });
            row(ui, "Pause between pieces:", "ms", &mut |ui| {
                c::num(ui, (id, "f-gap"), &mut f.split_gap_ms, 70.0);
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if c::button_sized(ui, f.is_active(), "Clear all faults", 120.0).clicked() {
                f = Default::default();
            }
            if f.is_active() {
                ui.label(RichText::new("Faults are ON").color(c::RED));
            }
        });
    });
    if f != before {
        engine.set_faults(id, f);
    }
}
