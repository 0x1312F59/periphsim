//! Desktop UI (egui). Device list on the left; the selected device's controls, profile editor
//! and fault sliders in the middle; a traffic monitor at the bottom.

mod monitor;
mod style;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText};
use indexmap::IndexMap;
use periphsim_core::matcher::parse_hex;
use periphsim_core::profile::SendMode;
use periphsim_core::session::{self, LoadedDevice};
use periphsim_core::{Faults, Profile, presets};
use periphsim_engine::{DeviceId, Engine, Event, Trigger};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use monitor::{Line, Monitor};

const SESSION_FILE: &str = "periphsim-session.toml";

pub fn run(files: Vec<PathBuf>) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("periphsim")
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([760.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "periphsim",
        options,
        Box::new(move |cc| {
            style::apply(&cc.egui_ctx);
            Ok(Box::new(App::new(files)?))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}

/// The session lives next to the executable so the app stays portable (USB stick, shared folder).
fn session_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(SESSION_FILE)))
        .filter(|p| p.parent().is_some_and(|d| !d.metadata().is_ok_and(|m| m.permissions().readonly())))
        .unwrap_or_else(|| PathBuf::from(SESSION_FILE))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Control,
    Profile,
    Faults,
}

struct DeviceUi {
    id: DeviceId,
    /// Editor buffer.
    text: String,
    /// Text of the profile currently running.
    applied: String,
    error: Option<String>,
    tab: Tab,
    monitor: Monitor,
    values: IndexMap<String, String>,
    overrides: IndexMap<String, (bool, String)>,
    faults: Faults,
    raw: String,
    raw_hex: bool,
    count: u32,
    frame_pick: String,
}

impl DeviceUi {
    fn new(id: DeviceId, text: String, profile: &Profile) -> DeviceUi {
        let mut d = DeviceUi {
            id,
            applied: text.clone(),
            text,
            error: None,
            tab: Tab::Control,
            monitor: Monitor::for_profile(profile),
            values: IndexMap::new(),
            overrides: IndexMap::new(),
            faults: profile.faults.clone(),
            raw: String::new(),
            raw_hex: false,
            count: 1,
            frame_pick: profile.default_frame().to_string(),
        };
        d.sync_fields(profile);
        d
    }

    fn sync_fields(&mut self, profile: &Profile) {
        let old = std::mem::take(&mut self.overrides);
        for name in profile.fields.keys() {
            let v = old.get(name).cloned().unwrap_or((false, String::new()));
            self.overrides.insert(name.clone(), v);
        }
        self.values.retain(|k, _| profile.fields.contains_key(k));
        if !profile.frames.contains_key(&self.frame_pick) {
            self.frame_pick = profile.default_frame().to_string();
        }
    }

    fn dirty(&self) -> bool {
        self.text != self.applied
    }
}

struct ApiUi {
    addr: String,
    stop: Option<CancellationToken>,
    error: Option<String>,
}

pub struct App {
    rt: tokio::runtime::Runtime,
    engine: Engine,
    events: broadcast::Receiver<Event>,
    devices: Vec<DeviceUi>,
    selected: Option<usize>,
    session: PathBuf,
    notice: Option<(String, bool, Instant)>,
    api: ApiUi,
    confirm_remove: Option<DeviceId>,
}

impl App {
    fn new(files: Vec<PathBuf>) -> anyhow::Result<App> {
        App::with_session(files, session_path())
    }

    fn with_session(files: Vec<PathBuf>, session: PathBuf) -> anyhow::Result<App> {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let engine = Engine::new(rt.handle().clone());
        let events = engine.subscribe();
        let mut app = App {
            rt,
            engine,
            events,
            devices: vec![],
            selected: None,
            session,
            notice: None,
            api: ApiUi { addr: "127.0.0.1:8790".into(), stop: None, error: None },
            confirm_remove: None,
        };
        if app.session.exists() {
            match session::load(&app.session) {
                Ok(devs) => devs.into_iter().for_each(|d| app.add_loaded(d)),
                Err(e) => app.notify(format!("could not load saved session: {e}"), true),
            }
        }
        for f in files {
            app.open_file(&f);
        }
        if !app.devices.is_empty() {
            app.selected = Some(0);
        }
        Ok(app)
    }

    fn notify(&mut self, msg: impl Into<String>, error: bool) {
        self.notice = Some((msg.into(), error, Instant::now()));
    }

    fn add_loaded(&mut self, d: LoadedDevice) {
        let id = self.engine.add(d.profile.clone());
        let profile = self.engine.profile(id).unwrap_or(d.profile);
        self.devices.push(DeviceUi::new(id, d.text, &profile));
        if d.autostart {
            let _ = self.engine.start(id);
        }
        self.selected = Some(self.devices.len() - 1);
    }

    fn add_text(&mut self, text: &str, start: bool) {
        match Profile::from_toml(text) {
            Ok(profile) => {
                self.add_loaded(LoadedDevice { text: text.to_string(), profile, autostart: start, path: None });
                self.save_session();
            }
            Err(e) => self.notify(format!("invalid profile: {e}"), true),
        }
    }

    fn open_file(&mut self, path: &std::path::Path) {
        match session::load(path) {
            Ok(devs) => {
                let n = devs.len();
                for mut d in devs {
                    d.autostart = false;
                    self.add_loaded(d);
                }
                self.notify(format!("added {n} device(s) from {}", path.display()), false);
                self.save_session();
            }
            Err(e) => self.notify(e.to_string(), true),
        }
    }

    fn save_session(&mut self) {
        let list: Vec<(String, bool)> =
            self.devices.iter().map(|d| (d.applied.clone(), self.engine.is_running(d.id))).collect();
        if let Err(e) = session::save(&self.session, &list) {
            self.notify(format!("could not save session: {e}"), true);
        }
    }

    fn drain_events(&mut self) {
        loop {
            match self.events.try_recv() {
                Ok(ev) => {
                    let id = match &ev {
                        Event::Traffic { device, .. } | Event::Values { device, .. } | Event::Log { device, .. } => {
                            *device
                        }
                    };
                    let Some(d) = self.devices.iter_mut().find(|d| d.id == id) else { continue };
                    match ev {
                        Event::Traffic { dir, peer, bytes, at, .. } => {
                            d.monitor.push(Line::Traffic { at, dir, peer, bytes })
                        }
                        Event::Log { error, message, at, .. } => {
                            d.monitor.push(Line::Note { at, error, text: message })
                        }
                        Event::Values { values, .. } => {
                            for (k, v) in values {
                                d.values.insert(k, v);
                            }
                        }
                    }
                }
                Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    }

    fn toggle_api(&mut self) {
        if let Some(stop) = self.api.stop.take() {
            stop.cancel();
            return;
        }
        let addr = self.api.addr.clone();
        match self.rt.block_on(tokio::net::TcpListener::bind(&addr)) {
            Ok(listener) => {
                let stop = CancellationToken::new();
                self.rt.spawn(periphsim_engine::api::serve(self.engine.clone(), listener, stop.clone()));
                self.api.stop = Some(stop);
                self.api.error = None;
            }
            Err(e) => self.api.error = Some(format!("{addr}: {e}")),
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.save_session();
        self.engine.stop_all();
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.drain_events();
        let ctx = ui.ctx().clone();
        if self.devices.iter().any(|d| self.engine.is_running(d.id)) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S))
            && let Some(i) = self.selected
        {
            self.apply_profile(i);
        }

        egui::Panel::top("top").frame(style::bar_frame()).show(ui, |ui| self.top_bar(ui));
        egui::Panel::left("devices")
            .resizable(true)
            .default_size(270.0)
            .size_range(200.0..=420.0)
            .show(ui, |ui| self.device_list(ui));
        egui::CentralPanel::default().show(ui, |ui| match self.selected {
            Some(i) if i < self.devices.len() => self.device_view(ui, i),
            _ => self.welcome(ui),
        });
        self.remove_dialog(&ctx);
    }
}

// ---------------------------------------------------------------------------------------------
// Top bar & device list

impl App {
    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("periphsim").strong().size(16.0).color(style::ACCENT));
            ui.add_space(12.0);
            ui.menu_button("+ Add device", |ui| {
                for p in presets::ALL {
                    if ui.button(p.title()).on_hover_text(p.id).clicked() {
                        self.add_text(p.toml, false);
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("Open profile or session file…").clicked() {
                    ui.close();
                    if let Some(path) = rfd::FileDialog::new().add_filter("TOML", &["toml"]).pick_file() {
                        self.open_file(&path);
                    }
                }
            });
            if ui.button("Save session as…").clicked()
                && let Some(path) =
                    rfd::FileDialog::new().add_filter("TOML", &["toml"]).set_file_name(SESSION_FILE).save_file()
            {
                let list: Vec<(String, bool)> =
                    self.devices.iter().map(|d| (d.applied.clone(), self.engine.is_running(d.id))).collect();
                match session::save(&path, &list) {
                    Ok(()) => self.notify(format!("saved {}", path.display()), false),
                    Err(e) => self.notify(e.to_string(), true),
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let on = self.api.stop.is_some();
                let label = if on { "■ Stop API" } else { "▶ Control API" };
                if ui
                    .button(label)
                    .on_hover_text("HTTP API for automated tests: GET /devices, POST /devices/{name}/trigger …")
                    .clicked()
                {
                    self.toggle_api();
                }
                let addr = ui.add_enabled(
                    !on,
                    egui::TextEdit::singleline(&mut self.api.addr)
                        .desired_width(130.0)
                        .font(egui::TextStyle::Monospace),
                );
                let api_label = ui.label(RichText::new("API").color(if on { style::OK } else { style::MUTED }));
                addr.labelled_by(api_label.id);
                if let Some(e) = &self.api.error {
                    ui.label(RichText::new(e).color(style::ERR));
                }
                if let Some((msg, err, at)) = &self.notice {
                    if at.elapsed() < Duration::from_secs(8) {
                        ui.label(RichText::new(msg).color(if *err { style::ERR } else { style::MUTED }));
                    } else {
                        self.notice = None;
                    }
                }
            });
        });
    }

    fn device_list(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("DEVICES").small().color(style::MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Stop all").clicked() {
                    self.engine.stop_all();
                    self.save_session();
                }
                if ui.small_button("Start all").clicked() {
                    for d in &self.devices {
                        let _ = self.engine.start(d.id);
                    }
                    self.save_session();
                }
            });
        });
        ui.add_space(4.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let mut toggle = None;
            for (i, d) in self.devices.iter().enumerate() {
                let Some(p) = self.engine.profile(d.id) else { continue };
                let st = self.engine.status(d.id).unwrap_or_default();
                let selected = self.selected == Some(i);
                let frame = egui::Frame::new()
                    .fill(if selected { style::SELECTED } else { Color32::TRANSPARENT })
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::symmetric(8, 6));
                let resp = frame
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            style::dot(ui, st.state);
                            ui.label(RichText::new(&p.name).strong());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let running = self.engine.is_running(d.id);
                                if ui
                                    .small_button(if running { "■" } else { "▶" })
                                    .on_hover_text(if running { "Stop" } else { "Start" })
                                    .clicked()
                                {
                                    toggle = Some(d.id);
                                }
                            });
                        });
                        ui.add(
                            egui::Label::new(RichText::new(p.transport.summary()).small().color(style::MUTED))
                                .truncate(),
                        );
                        ui.add(
                            egui::Label::new(RichText::new(&st.detail).small().color(style::state_color(st.state)))
                                .truncate(),
                        );
                    })
                    .response;
                if resp.interact(egui::Sense::click()).clicked() {
                    self.selected = Some(i);
                }
            }
            if let Some(id) = toggle {
                if self.engine.is_running(id) {
                    self.engine.stop(id);
                } else {
                    let _ = self.engine.start(id);
                }
                self.save_session();
            }
            if self.devices.is_empty() {
                ui.label(RichText::new("No devices yet. Use + Add device.").color(style::MUTED));
            }
        });
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Simulate a peripheral").size(22.0).strong());
            ui.label(
                RichText::new(
                    "Scales, RFID readers, scanners, sensors: over TCP, UDP or a serial port, without the hardware.",
                )
                .color(style::MUTED),
            );
            ui.add_space(18.0);
            for p in presets::ALL {
                if ui.add_sized([360.0, 30.0], egui::Button::new(p.title())).clicked() {
                    self.add_text(p.toml, false);
                }
            }
        });
    }

    fn remove_dialog(&mut self, ctx: &egui::Context) {
        let Some(id) = self.confirm_remove else { return };
        let name = self.engine.profile(id).map(|p| p.name).unwrap_or_default();
        let mut open = true;
        let mut decided = None;
        egui::Window::new("Remove device")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(format!("Remove \"{name}\" and its profile from the session?"));
                ui.horizontal(|ui| {
                    if ui.button("Remove").clicked() {
                        decided = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        decided = Some(false);
                    }
                });
            });
        if decided == Some(true) {
            self.engine.remove(id);
            self.devices.retain(|d| d.id != id);
            self.selected = if self.devices.is_empty() {
                None
            } else {
                Some(self.selected.unwrap_or(0).min(self.devices.len() - 1))
            };
            self.save_session();
        }
        if decided.is_some() || !open {
            self.confirm_remove = None;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Selected device

impl App {
    fn device_view(&mut self, ui: &mut egui::Ui, i: usize) {
        let id = self.devices[i].id;
        let Some(profile) = self.engine.profile(id) else { return };
        let st = self.engine.status(id).unwrap_or_default();
        let running = self.engine.is_running(id);

        ui.horizontal(|ui| {
            ui.label(RichText::new(&profile.name).size(20.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Remove").clicked() {
                    self.confirm_remove = Some(id);
                }
                if ui.button("Duplicate").clicked() {
                    let text = self.devices[i].applied.clone();
                    self.add_text(&text, false);
                }
                if ui
                    .add_enabled(running, egui::Button::new("Drop connections"))
                    .on_hover_text("Close current connections; clients/devices reconnect")
                    .clicked()
                {
                    let _ = self.engine.disconnect(id);
                }
                let (label, fill) = if running { ("■  Stop", style::ERR_BG) } else { ("▶  Start", style::OK_BG) };
                if ui.add(egui::Button::new(RichText::new(label).strong()).fill(fill)).clicked() {
                    if running {
                        self.engine.stop(id);
                    } else if let Err(e) = self.engine.start(id) {
                        self.notify(e, true);
                    }
                    self.save_session();
                }
            });
        });
        ui.horizontal(|ui| {
            style::dot(ui, st.state);
            ui.label(RichText::new(&st.detail).color(style::state_color(st.state)));
            ui.label(RichText::new("·").color(style::MUTED));
            ui.label(RichText::new(profile.transport.summary()).color(style::MUTED));
        });
        ui.horizontal(|ui| {
            let stat = |ui: &mut egui::Ui, k: &str, v: String| {
                ui.label(RichText::new(k).small().color(style::MUTED));
                ui.label(RichText::new(v).monospace());
                ui.add_space(10.0);
            };
            stat(ui, "frames", st.frames_sent.to_string());
            stat(ui, "out", human_bytes(st.bytes_sent));
            stat(ui, "in", human_bytes(st.bytes_received));
            stat(ui, "dropped", st.dropped.to_string());
            if !st.peers.is_empty() {
                stat(ui, "peers", st.peers.join(", "));
            }
        });
        if !profile.description.is_empty() {
            ui.collapsing(RichText::new("About this device").color(style::MUTED), |ui| {
                ui.label(RichText::new(profile.description.trim()).color(style::MUTED));
            });
        }
        ui.add_space(4.0);

        egui::Panel::bottom("monitor").resizable(true).default_size(280.0).size_range(120.0..=900.0).show(ui, |ui| {
            self.devices[i].monitor.ui(ui);
        });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                let d = &mut self.devices[i];
                ui.selectable_value(&mut d.tab, Tab::Control, "Control");
                let dirty = if d.dirty() { " •" } else { "" };
                ui.selectable_value(&mut d.tab, Tab::Profile, format!("Profile{dirty}"));
                let faulty = if d.faults.is_active() { " ⚠" } else { "" };
                ui.selectable_value(&mut d.tab, Tab::Faults, format!("Faults{faulty}"));
            });
            ui.separator();
            match self.devices[i].tab {
                Tab::Control => self.control_tab(ui, i, &profile, running),
                Tab::Profile => self.profile_tab(ui, i),
                Tab::Faults => self.faults_tab(ui, i),
            }
        });
    }

    fn control_tab(&mut self, ui: &mut egui::Ui, i: usize, profile: &Profile, running: bool) {
        egui::ScrollArea::vertical().id_salt("control").auto_shrink([false, false]).show(ui, |ui| {
            let id = self.devices[i].id;
            let d = &mut self.devices[i];
            ui.horizontal(|ui| {
                let mode = match profile.send.mode {
                    SendMode::Interval => format!("Timer: every {} ms", profile.send.interval_ms),
                    SendMode::Manual => "Sends on demand".into(),
                };
                ui.label(RichText::new(mode).color(style::MUTED));
                if !profile.reply.is_empty() {
                    ui.label(RichText::new(format!("· {} reply rule(s)", profile.reply.len())).color(style::MUTED));
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if profile.frames.len() > 1 {
                    egui::ComboBox::from_id_salt("frame").selected_text(&d.frame_pick).show_ui(ui, |ui| {
                        for f in profile.frames.keys() {
                            ui.selectable_value(&mut d.frame_pick, f.clone(), f);
                        }
                    });
                }
                ui.add(egui::DragValue::new(&mut d.count).range(1..=1000).suffix("×"));
                let send = ui.add_enabled(
                    running,
                    egui::Button::new(RichText::new(format!("Send {}", d.frame_pick)).strong()).fill(style::ACCENT_BG),
                );
                if send.clicked() {
                    let t = Trigger { frame: Some(d.frame_pick.clone()), fields: Default::default(), count: d.count };
                    if let Err(e) = self.engine.trigger(id, t) {
                        d.monitor.push(Line::note(true, e));
                    }
                }
                if !running {
                    ui.label(RichText::new("start the device to send").color(style::MUTED));
                }
            });

            ui.add_space(10.0);
            if !d.overrides.is_empty() {
                ui.label(RichText::new("FIELDS").small().color(style::MUTED));
                egui::Grid::new("fields").num_columns(3).striped(true).spacing([14.0, 6.0]).show(ui, |ui| {
                    ui.label(RichText::new("name").small().color(style::MUTED));
                    ui.label(RichText::new("last sent").small().color(style::MUTED));
                    ui.label(RichText::new("fixed value (override)").small().color(style::MUTED));
                    ui.end_row();
                    let mut changed = Vec::new();
                    for (name, (on, val)) in d.overrides.iter_mut() {
                        let name_label = ui.label(RichText::new(name).monospace());
                        ui.label(
                            RichText::new(d.values.get(name).map(String::as_str).unwrap_or("—"))
                                .monospace()
                                .color(style::VALUE),
                        );
                        ui.horizontal(|ui| {
                            let c = ui
                                .checkbox(on, "")
                                .on_hover_text("Use this fixed value instead of the generator")
                                .labelled_by(name_label.id)
                                .changed();
                            let t = ui
                                .add(
                                    egui::TextEdit::singleline(val)
                                        .desired_width(260.0)
                                        .font(egui::TextStyle::Monospace)
                                        .hint_text("generated"),
                                )
                                .labelled_by(name_label.id);
                            if c || (t.changed() && *on) {
                                changed.push((name.clone(), on.then(|| val.clone())));
                            }
                            if t.changed() && !*on && !val.is_empty() {
                                *on = true;
                                changed.push((name.clone(), Some(val.clone())));
                            }
                        });
                        ui.end_row();
                    }
                    for (name, v) in changed {
                        self.engine.set_override(id, &name, v);
                    }
                });
            }

            ui.add_space(12.0);
            let raw_label = ui.label(RichText::new("SEND RAW BYTES").small().color(style::MUTED));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut d.raw_hex, false, "Text");
                ui.selectable_value(&mut d.raw_hex, true, "Hex");
                let hint = if d.raw_hex { "02 41 42 03" } else { "OK\\r\\n  (escapes: \\r \\n \\t \\xNN)" };
                let resp = ui
                    .add(
                        egui::TextEdit::singleline(&mut d.raw)
                            .desired_width(320.0)
                            .font(egui::TextStyle::Monospace)
                            .hint_text(hint),
                    )
                    .labelled_by(raw_label.id);
                let go = ui.add_enabled(running && !d.raw.is_empty(), egui::Button::new("Send")).clicked()
                    || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && running);
                if go {
                    let bytes =
                        if d.raw_hex { parse_hex(&d.raw).map_err(|e| e.to_string()) } else { Ok(unescape(&d.raw)) };
                    match bytes.and_then(|b| self.engine.send_raw(id, b)) {
                        Ok(()) => {}
                        Err(e) => d.monitor.push(Line::note(true, e)),
                    }
                }
            });
        });
    }

    fn apply_profile(&mut self, i: usize) {
        let d = &mut self.devices[i];
        match Profile::from_toml(&d.text) {
            Ok(mut profile) => {
                if let Some(old) = self.engine.profile(d.id) {
                    profile.base_dir = old.base_dir;
                }
                match self.engine.replace(d.id, profile) {
                    Ok(()) => {
                        d.applied = d.text.clone();
                        d.error = None;
                        if let Some(p) = self.engine.profile(d.id) {
                            d.faults = p.faults.clone();
                            d.sync_fields(&p);
                        }
                        for (k, (on, v)) in &d.overrides {
                            if *on {
                                self.engine.set_override(d.id, k, Some(v.clone()));
                            }
                        }
                        d.monitor.push(Line::note(false, "profile applied".into()));
                        self.save_session();
                    }
                    Err(e) => d.error = Some(e),
                }
            }
            Err(e) => d.error = Some(e.to_string()),
        }
    }

    fn profile_tab(&mut self, ui: &mut egui::Ui, i: usize) {
        ui.horizontal(|ui| {
            let dirty = self.devices[i].dirty();
            if ui
                .add_enabled(dirty, egui::Button::new(RichText::new("Apply  (Ctrl+S)").strong()).fill(style::ACCENT_BG))
                .clicked()
            {
                self.apply_profile(i);
            }
            let d = &mut self.devices[i];
            if ui.add_enabled(dirty, egui::Button::new("Revert")).clicked() {
                d.text = d.applied.clone();
                d.error = None;
            }
            if ui.button("Save to file…").clicked()
                && let Some(path) =
                    rfd::FileDialog::new().add_filter("TOML", &["toml"]).set_file_name("device.toml").save_file()
                && let Err(e) = std::fs::write(&path, &d.text)
            {
                d.error = Some(format!("{}: {e}", path.display()));
            }
            ui.label(RichText::new("Running devices restart on apply.").small().color(style::MUTED));
        });
        if let Some(e) = &self.devices[i].error {
            ui.label(RichText::new(e).color(style::ERR).monospace());
        }
        ui.add_space(4.0);
        egui::Panel::right("reference").resizable(true).default_size(330.0).size_range(200.0..=600.0).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("ref").show(ui, |ui| {
                ui.label(RichText::new(REFERENCE).monospace().small().color(style::MUTED));
            });
        });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("editor").auto_shrink([false, false]).show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.devices[i].text)
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .desired_rows(30)
                        .lock_focus(true),
                );
            });
        });
    }

    fn faults_tab(&mut self, ui: &mut egui::Ui, i: usize) {
        let d = &mut self.devices[i];
        let before = d.faults.clone();
        ui.label(
            RichText::new("Applied to every outgoing frame while the device runs. Raw sends are never altered.")
                .color(style::MUTED),
        );
        ui.add_space(8.0);
        let f = &mut d.faults;
        egui::Grid::new("faults").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            ui.label("Delay");
            ui.add(egui::Slider::new(&mut f.delay_ms, 0..=5000).suffix(" ms"));
            ui.end_row();
            ui.label("Jitter");
            ui.add(egui::Slider::new(&mut f.jitter_ms, 0..=2000).suffix(" ms"));
            ui.end_row();
            ui.label("Drop frames");
            percent(ui, &mut f.drop);
            ui.end_row();
            ui.label("Corrupt one byte");
            percent(ui, &mut f.corrupt);
            ui.end_row();
            ui.label("Junk before frame");
            percent(ui, &mut f.garbage);
            ui.end_row();
            ui.label("Split into pieces");
            ui.add(egui::Slider::new(&mut f.split, 1..=16));
            ui.end_row();
            ui.label("Gap between pieces");
            ui.add_enabled(f.split > 1, egui::Slider::new(&mut f.split_gap_ms, 1..=1000).suffix(" ms"));
            ui.end_row();
        });
        ui.add_space(8.0);
        if ui.button("Reset all faults").clicked() {
            d.faults = Faults::default();
        }
        if d.faults != before {
            self.engine.set_faults(d.id, d.faults.clone());
        }
    }
}

fn percent(ui: &mut egui::Ui, p: &mut f64) {
    let mut v = *p * 100.0;
    if ui.add(egui::Slider::new(&mut v, 0.0..=100.0).suffix(" %").fixed_decimals(0)).changed() {
        *p = (v / 100.0).clamp(0.0, 1.0);
    }
}

fn human_bytes(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.1} KB", n as f64 / 1024.0),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0),
    }
}

/// `\r \n \t \\ \xNN` escapes for the raw text box.
fn unescape(s: &str) -> Vec<u8> {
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

const REFERENCE: &str = r#"QUICK REFERENCE

[transport]
kind = "tcp_server"  bind = "0.0.0.0:4001"
kind = "tcp_client"  connect = "127.0.0.1:2077"
kind = "udp"         target = "127.0.0.1:10110"
kind = "serial"      port = "COM5" | "virtual"
                     | "virtual:/tmp/ttyScale"
                     baud parity stop_bits flow

[fields.<name>]  gen =
  const   value
  list    values = [...]  order = "random"
  range   min max decimals
  counter start step max
  hex     bytes = 12
  ean13   prefix
  walk    min max rate noise resolution
          hold idle  (+ <name>_stable)
  pick    when = "x_stable" then else
  time    format = "%H:%M:%S"
  csv     path column

[frames.<name>]
text  = "{status},GS,{weight:+08.2}kg\r\n"
        spec: [<>][+][0]width[.prec][d f x X b]
        "*{@xor8(1..-1)}" = NMEA checksum
bytes = ["@len:u8", "00 EE 00",
         "{epc:hex}", "@crc16_mcrf4xx:le"]
  literal  "A0 01"  "text:OK\r\n"
  field    {f} {f:hex} {f:u16be} {f:i32le}
           {f:f32be} {f:bcd:3} {f:ascii:05}
  length   @len:u8|u16be|u16le|ascii
           @len(3..-2) explicit range
  check    @sum8 @xor8 @lrc8 @crc16_modbus
           @crc16_mcrf4xx @crc16_ccitt
           @crc16_xmodem @crc32
           (start..end)  :le :be :hex :hexl

[send]
mode = "interval" | "manual"
interval_ms jitter_ms frame on_connect count

[[reply]]
match = "Q\r\n" | "hex:01 03"
        | "regex:..." | "any"
frame = "reading"   delay_ms = 30

[faults]
delay_ms jitter_ms drop corrupt garbage
split split_gap_ms
"#;

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders the README screenshot with live traffic. Needs a GPU or a software Vulkan driver
    /// (lavapipe): `cargo test -p periphsim screenshot -- --ignored`.
    #[test]
    #[ignore = "writes docs/screenshot.png"]
    fn screenshot() {
        let dir = std::env::temp_dir().join(format!("periphsim-shot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let session = dir.join("session.toml");
        let mut harness = egui_kittest::Harness::builder().with_size([1320.0, 820.0]).wgpu().build_eframe(|cc| {
            style::apply(&cc.egui_ctx);
            App::with_session(vec![], session).unwrap()
        });
        {
            let app = harness.state_mut();
            let rfid = presets::get("rfid-uhf-tcp-server")
                .unwrap()
                .toml
                .replace("127.0.0.1:6000", &format!("127.0.0.1:{port}"));
            app.add_text(&rfid, true);
            app.add_text(presets::get("scale-continuous").unwrap().toml, true);
            app.add_text(presets::get("barcode-tcp").unwrap().toml, false);
            app.add_text(presets::get("modbus-rtu-sensor").unwrap().toml, false);
            app.selected = Some(0);
            let id = app.devices[0].id;
            app.devices[0].overrides.insert("epc".into(), (false, String::new()));
            app.engine.set_faults(id, Faults { jitter_ms: 40, ..Default::default() });
            app.devices[0].faults = app.engine.faults(id);
        }
        let client = std::thread::spawn(move || {
            use std::io::{Read, Write};
            std::thread::sleep(Duration::from_millis(300));
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
            let start = Instant::now();
            let mut buf = [0u8; 256];
            while start.elapsed() < Duration::from_millis(5200) {
                let _ = s.read(&mut buf);
                if start.elapsed() > Duration::from_millis(2500) && start.elapsed() < Duration::from_millis(2700) {
                    let _ = s.write_all(b"\x40\x06\xEE\x00");
                }
            }
        });
        for _ in 0..120 {
            harness.step();
            std::thread::sleep(Duration::from_millis(50));
        }
        client.join().unwrap();
        harness.step();
        let img = harness.render().expect("render");
        std::fs::create_dir_all("../../docs").unwrap();
        img.save("../../docs/screenshot.png").unwrap();
        harness.state().engine.stop_all();
    }

    #[test]
    fn unescapes() {
        assert_eq!(unescape("OK\\r\\n"), b"OK\r\n");
        assert_eq!(unescape("\\x02A\\x03"), vec![2, b'A', 3]);
        assert_eq!(unescape("a\\qb"), b"a\\qb");
        assert_eq!(unescape("\\x0"), b"\\x0");
    }
}
