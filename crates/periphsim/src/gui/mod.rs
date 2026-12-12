//! Desktop UI: menu bar, toolbar, device list on the left, Run / Settings tabs
//! for the selected device, status bar at the bottom.

mod bytes;
mod help;
mod monitor;
mod run;
mod settings;
mod theme;

use std::path::PathBuf;
use std::time::Duration;

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, RichText};
use periphsim_core::session::{self, LoadedDevice};
use periphsim_core::{Profile, presets};
use periphsim_engine::{DeviceId, Engine, Event, LinkState, slug};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use monitor::{Line, Monitor};
use theme::{self as c, FACE};

const SESSION_FILE: &str = "periphsim-session.toml";

/// The window has one fixed size (no resizing, no maximize). On a screen too small for it, it is
/// shrunk once at startup to fit and then stays fixed at that size.
const WINDOW_SIZE: [f32; 2] = [1200.0, 760.0];
/// Width of the device list on the left.
const SIDEBAR_WIDTH: f32 = 290.0;

const NEW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const APPLY: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const START: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F5);
const STOP: KeyboardShortcut = KeyboardShortcut::new(Modifiers::SHIFT, Key::F5);
const SEND: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F9);
const HELP: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F1);

pub fn run(files: Vec<PathBuf>) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("periphsim - peripheral simulator")
            .with_inner_size(WINDOW_SIZE)
            .with_min_inner_size(WINDOW_SIZE)
            .with_max_inner_size(WINDOW_SIZE)
            .with_resizable(false)
            .with_maximize_button(false),
        ..Default::default()
    };
    eframe::run_native(
        "periphsim",
        options,
        Box::new(move |cc| {
            c::setup(&cc.egui_ctx);
            Ok(Box::new(App::new(files)?))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}

/// The session lives next to the executable so the app stays portable.
fn session_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(SESSION_FILE)))
        .filter(|p| p.parent().is_some_and(|d| !d.metadata().is_ok_and(|m| m.permissions().readonly())))
        .unwrap_or_else(|| PathBuf::from(SESSION_FILE))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Run,
    Settings,
}

struct DeviceUi {
    id: DeviceId,
    /// Settings being edited; applied to the engine with Apply.
    draft: Profile,
    tab: Tab,
    settings: settings::State,
    run: run::State,
    monitor: Monitor,
    apply_error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HelpTab {
    QuickStart,
    Reference,
}

struct NewDevice {
    template: usize,
    name: String,
}

pub struct App {
    rt: tokio::runtime::Runtime,
    engine: Engine,
    events: broadcast::Receiver<Event>,
    devices: Vec<DeviceUi>,
    selected: Option<usize>,
    session: PathBuf,
    status_msg: Option<(String, bool)>,
    api_addr: String,
    api_stop: Option<CancellationToken>,
    api_error: Option<String>,
    new_device: Option<NewDevice>,
    confirm_delete: Option<DeviceId>,
    show_api: bool,
    help: Option<HelpTab>,
    show_about: bool,
    /// The window was checked against the screen size.
    fitted: bool,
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
            status_msg: None,
            api_addr: "127.0.0.1:8790".into(),
            api_stop: None,
            api_error: None,
            new_device: None,
            confirm_delete: None,
            show_api: false,
            help: None,
            show_about: false,
            fitted: false,
        };
        if app.session.exists() {
            match session::load(&app.session) {
                Ok(devs) => devs.into_iter().for_each(|d| {
                    app.add_device(d.profile, d.autostart);
                }),
                Err(e) => app.status(format!("Could not load the saved session: {e}"), true),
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

    fn status(&mut self, msg: impl Into<String>, error: bool) {
        self.status_msg = Some((msg.into(), error));
    }

    fn add_device(&mut self, profile: Profile, start: bool) -> usize {
        let id = self.engine.add(profile);
        let profile = self.engine.profile(id).expect("just added");
        self.devices.push(DeviceUi {
            id,
            run: run::State::new(&profile),
            monitor: Monitor::for_profile(&profile),
            draft: profile,
            tab: Tab::Run,
            settings: settings::State::default(),
            apply_error: None,
        });
        if start {
            let _ = self.engine.start(id);
        }
        self.selected = Some(self.devices.len() - 1);
        self.devices.len() - 1
    }

    fn open_file(&mut self, path: &std::path::Path) {
        match session::load(path) {
            Ok(devs) => {
                let n = devs.len();
                for LoadedDevice { profile, .. } in devs {
                    self.add_device(profile, false);
                }
                self.status(format!("Added {n} device(s) from {}", path.display()), false);
                self.save_session();
            }
            Err(e) => self.status(e.to_string(), true),
        }
    }

    /// Profile as it should be saved: applied settings plus the live fault settings.
    fn saved_profile(&self, id: DeviceId) -> Option<Profile> {
        let mut p = self.engine.profile(id)?;
        p.faults = self.engine.faults(id);
        Some(p)
    }

    fn session_list(&self) -> Vec<(String, bool)> {
        self.devices
            .iter()
            .filter_map(|d| self.saved_profile(d.id).map(|p| (p.to_toml(), self.engine.is_running(d.id))))
            .collect()
    }

    fn save_session(&mut self) {
        if let Err(e) = session::save(&self.session, &self.session_list()) {
            self.status(format!("Could not save the session: {e}"), true);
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
                                d.run.values.insert(k, v);
                            }
                        }
                    }
                }
                Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    }

    fn selected_id(&self) -> Option<DeviceId> {
        self.selected.and_then(|i| self.devices.get(i)).map(|d| d.id)
    }

    fn dirty(&self, i: usize) -> bool {
        let d = &self.devices[i];
        match self.engine.profile(d.id) {
            Some(mut p) => {
                p.faults = d.draft.faults.clone();
                p != d.draft
            }
            None => false,
        }
    }

    fn start(&mut self, id: DeviceId) {
        if let Some(i) = self.devices.iter().position(|d| d.id == id)
            && self.dirty(i)
        {
            self.status("Note: this device has settings that are not applied yet.", false);
        }
        if let Err(e) = self.engine.start(id) {
            self.status(e, true);
        }
        self.save_session();
    }

    fn stop(&mut self, id: DeviceId) {
        self.engine.stop(id);
        self.save_session();
    }

    fn send_now(&mut self) {
        if let Some(i) = self.selected
            && let Some(d) = self.devices.get_mut(i)
        {
            if self.engine.is_running(d.id) {
                run::send(&d.run, &mut d.monitor, &self.engine, d.id);
            } else {
                self.status("Start the device before sending (F5).", true);
            }
        }
    }

    fn duplicate(&mut self, id: DeviceId) {
        if let Some(p) = self.saved_profile(id) {
            self.add_device(p, false);
            self.save_session();
        }
    }

    fn apply(&mut self, i: usize) {
        let id = self.devices[i].id;
        let mut p = self.devices[i].draft.clone();
        p.faults = self.engine.faults(id);
        if let Err(e) = p.validate() {
            self.devices[i].apply_error = Some(format!("Not applied: {e}"));
            return;
        }
        let was_running = self.engine.is_running(id);
        match self.engine.replace(id, p) {
            Ok(()) => {
                let applied = self.engine.profile(id).expect("device exists");
                let d = &mut self.devices[i];
                d.draft = applied.clone();
                d.apply_error = None;
                d.run.sync(&applied);
                for (k, (on, v)) in &d.run.overrides {
                    if *on {
                        self.engine.set_override(id, k, Some(v.clone()));
                    }
                }
                d.monitor.push(Line::note(false, "settings applied".into()));
                self.status(
                    if was_running { "Settings applied; the device was restarted." } else { "Settings applied." },
                    false,
                );
                self.save_session();
            }
            Err(e) => self.devices[i].apply_error = Some(e),
        }
    }

    fn revert(&mut self, i: usize) {
        let d = &mut self.devices[i];
        if let Some(p) = self.engine.profile(d.id) {
            d.draft = p;
            d.apply_error = None;
        }
    }

    fn toggle_api(&mut self) {
        if let Some(stop) = self.api_stop.take() {
            stop.cancel();
            return;
        }
        match self.rt.block_on(tokio::net::TcpListener::bind(&self.api_addr)) {
            Ok(listener) => {
                let stop = CancellationToken::new();
                self.rt.spawn(periphsim_engine::api::serve(self.engine.clone(), listener, stop.clone()));
                self.api_stop = Some(stop);
                self.api_error = None;
            }
            Err(e) => self.api_error = Some(format!("{}: {e}", self.api_addr)),
        }
    }

    fn open_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new().add_filter("periphsim device or session", &["toml"]).pick_file() {
            self.open_file(&path);
        }
    }

    fn save_as_dialog(&mut self) {
        if let Some(path) =
            rfd::FileDialog::new().add_filter("periphsim session", &["toml"]).set_file_name(SESSION_FILE).save_file()
        {
            match session::save(&path, &self.session_list()) {
                Ok(()) => self.status(format!("Saved {}", path.display()), false),
                Err(e) => self.status(e.to_string(), true),
            }
        }
    }

    fn export_device(&mut self, id: DeviceId) {
        let Some(p) = self.saved_profile(id) else { return };
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("periphsim device", &["toml"])
            .set_file_name(format!("{}.toml", slug(&p.name)))
            .save_file()
        {
            match std::fs::write(&path, p.to_toml()) {
                Ok(()) => self.status(format!("Saved {}", path.display()), false),
                Err(e) => self.status(format!("{}: {e}", path.display()), true),
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let (new, open, apply, start, stop, send, help) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&NEW),
                i.consume_shortcut(&OPEN),
                i.consume_shortcut(&APPLY),
                i.consume_shortcut(&START),
                i.consume_shortcut(&STOP),
                i.consume_shortcut(&SEND),
                i.consume_shortcut(&HELP),
            )
        });
        if new {
            self.new_device = Some(NewDevice { template: 0, name: String::new() });
        }
        if open {
            self.open_dialog();
        }
        if apply
            && let Some(i) = self.selected
            && i < self.devices.len()
            && self.dirty(i)
        {
            self.apply(i);
        }
        if let Some(id) = self.selected_id() {
            if start {
                self.start(id);
            }
            if stop {
                self.stop(id);
            }
        }
        if send {
            self.send_now();
        }
        if help {
            self.help = Some(HelpTab::QuickStart);
        }
    }
}

impl App {
    /// Shrinks the fixed window once if the screen (minus taskbar and title bar) is smaller.
    fn fit_to_screen(&mut self, ctx: &egui::Context) {
        if self.fitted {
            return;
        }
        let Some(screen) = ctx.input(|i| i.viewport().monitor_size) else { return };
        self.fitted = true;
        let want = egui::Vec2::from(WINDOW_SIZE);
        let fit = want.min(screen - egui::vec2(24.0, 96.0)).max(egui::vec2(900.0, 560.0));
        if fit != want {
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(fit));
            ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(fit));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(fit));
            let pos = ((screen - fit) / 2.0 - egui::vec2(0.0, 16.0)).max(egui::Vec2::ZERO);
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos.to_pos2()));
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
        self.fit_to_screen(&ctx);
        self.shortcuts(&ctx);

        let white = egui::Frame::new().fill(c::WINDOW).inner_margin(egui::Margin::symmetric(6, 3));
        egui::Panel::top("menu").frame(white).show(ui, |ui| self.menu_bar(ui));
        egui::Panel::top("toolbar")
            .frame(
                egui::Frame::new()
                    .fill(c::WINDOW)
                    .inner_margin(egui::Margin { left: 8, right: 8, top: 4, bottom: 8 })
                    .stroke(egui::Stroke::NONE),
            )
            .show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("statusbar")
            .frame(egui::Frame::new().fill(FACE).inner_margin(egui::Margin::symmetric(6, 4)))
            .show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("devices")
            .resizable(false)
            .exact_size(SIDEBAR_WIDTH)
            .frame(egui::Frame::new().fill(FACE).inner_margin(egui::Margin { left: 10, right: 8, top: 10, bottom: 8 }))
            .show(ui, |ui| self.device_list(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(FACE).inner_margin(egui::Margin { left: 12, right: 12, top: 10, bottom: 8 }))
            .show(ui, |ui| match self.selected {
                Some(i) if i < self.devices.len() => self.device_page(ui, i),
                _ => self.getting_started(ui),
            });
        self.dialogs(&ctx);
    }
}

// ---------------------------------------------------------------------------------------------
// Menu, toolbar, status bar

impl App {
    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        let sel = self.selected_id();
        let running = sel.is_some_and(|id| self.engine.is_running(id));
        let shortcut = |ui: &egui::Ui, s: &KeyboardShortcut| ui.ctx().format_shortcut(s);
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.add(egui::Button::new("New device...").shortcut_text(shortcut(ui, &NEW))).clicked() {
                    self.new_device = Some(NewDevice { template: 0, name: String::new() });
                }
                if ui.add(egui::Button::new("Open device or session...").shortcut_text(shortcut(ui, &OPEN))).clicked() {
                    ui.close();
                    self.open_dialog();
                }
                ui.separator();
                if ui.add_enabled(sel.is_some(), egui::Button::new("Save device as...")).clicked() {
                    ui.close();
                    if let Some(id) = sel {
                        self.export_device(id);
                    }
                }
                if ui.button("Save session as...").clicked() {
                    ui.close();
                    self.save_as_dialog();
                }
                ui.separator();
                if ui.button("Exit").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Device", |ui| {
                let id = sel.unwrap_or_default();
                if ui
                    .add_enabled(
                        sel.is_some() && !running,
                        egui::Button::new("Start").shortcut_text(shortcut(ui, &START)),
                    )
                    .clicked()
                {
                    self.start(id);
                }
                if ui.add_enabled(running, egui::Button::new("Stop").shortcut_text(shortcut(ui, &STOP))).clicked() {
                    self.stop(id);
                }
                if ui
                    .add_enabled(running, egui::Button::new("Send message").shortcut_text(shortcut(ui, &SEND)))
                    .clicked()
                {
                    self.send_now();
                }
                if ui
                    .add_enabled(running, egui::Button::new("Drop connections"))
                    .on_hover_text("Clients / the device reconnect")
                    .clicked()
                {
                    let _ = self.engine.disconnect(id);
                }
                ui.separator();
                if ui
                    .add_enabled(sel.is_some(), egui::Button::new("Apply settings").shortcut_text(shortcut(ui, &APPLY)))
                    .clicked()
                    && let Some(i) = self.selected
                {
                    self.apply(i);
                }
                ui.separator();
                if ui.add_enabled(sel.is_some(), egui::Button::new("Duplicate")).clicked() {
                    self.duplicate(id);
                }
                if ui.add_enabled(sel.is_some(), egui::Button::new("Delete...")).clicked() {
                    self.confirm_delete = sel;
                }
                ui.separator();
                if ui.button("Start all").clicked() {
                    for d in &self.devices {
                        let _ = self.engine.start(d.id);
                    }
                    self.save_session();
                }
                if ui.button("Stop all").clicked() {
                    self.engine.stop_all();
                    self.save_session();
                }
            });
            ui.menu_button("View", |ui| {
                if ui.add_enabled(sel.is_some(), egui::Button::new("Run tab")).clicked()
                    && let Some(i) = self.selected
                {
                    self.devices[i].tab = Tab::Run;
                }
                if ui.add_enabled(sel.is_some(), egui::Button::new("Settings tab")).clicked()
                    && let Some(i) = self.selected
                {
                    self.devices[i].tab = Tab::Settings;
                }
                if ui.add_enabled(sel.is_some(), egui::Button::new("Clear monitor")).clicked()
                    && let Some(i) = self.selected
                {
                    self.devices[i].monitor.clear();
                }
            });
            ui.menu_button("Tools", |ui| {
                if ui.button("Control API...").clicked() {
                    self.show_api = true;
                }
            });
            ui.menu_button("Help", |ui| {
                if ui.add(egui::Button::new("Quick start").shortcut_text(shortcut(ui, &HELP))).clicked() {
                    self.help = Some(HelpTab::QuickStart);
                }
                if ui.button("Message format reference").clicked() {
                    self.help = Some(HelpTab::Reference);
                }
                ui.separator();
                if ui.button("About periphsim").clicked() {
                    self.show_about = true;
                }
            });
        });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let sel = self.selected_id();
        let running = sel.is_some_and(|id| self.engine.is_running(id));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if c::button(ui, true, "New...").on_hover_text("New device (Ctrl+N)").clicked() {
                self.new_device = Some(NewDevice { template: 0, name: String::new() });
            }
            if c::button(ui, true, "Open...").on_hover_text("Open a device or session file (Ctrl+O)").clicked() {
                self.open_dialog();
            }
            ui.separator();
            if let Some(id) = sel {
                if c::button(ui, !running, "Start").on_hover_text("Start the selected device (F5)").clicked() {
                    self.start(id);
                }
                if c::button(ui, running, "Stop").on_hover_text("Stop the selected device (Shift+F5)").clicked() {
                    self.stop(id);
                }
            } else {
                c::button(ui, false, "Start");
                c::button(ui, false, "Stop");
            }
            if c::button(ui, running, "Send").on_hover_text("Send the selected message now (F9)").clicked() {
                self.send_now();
            }
            ui.separator();
            let label = if self.api_stop.is_some() { "API: on" } else { "API: off" };
            if c::button(ui, true, label).on_hover_text("Control API for automated tests").clicked() {
                self.show_api = true;
            }
            if c::button(ui, true, "Help").on_hover_text("Quick start (F1)").clicked() {
                self.help = Some(HelpTab::QuickStart);
            }
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let running = self.devices.iter().filter(|d| self.engine.is_running(d.id)).count();
        let msg = match &self.status_msg {
            Some((m, _)) => m.clone(),
            None => match self.selected_id().and_then(|id| self.engine.status(id)) {
                Some(st) => st.detail,
                None => "Ready".into(),
            },
        };
        let err = self.status_msg.as_ref().is_some_and(|(_, e)| *e);
        let api = match (&self.api_stop, &self.api_error) {
            (Some(_), _) => format!("API: http://{}", self.api_addr),
            (None, Some(_)) => "API: error".into(),
            (None, None) => "API: off".into(),
        };
        ui.horizontal(|ui| {
            let cell = |ui: &mut egui::Ui, w: f32, text: &str, color: egui::Color32| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 20.0), egui::Sense::hover());
                c::frame_box(ui.painter(), rect);
                let p = ui.painter_at(rect.shrink(2.0));
                p.text(
                    rect.left_center() + egui::vec2(5.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    text,
                    egui::FontId::proportional(12.0),
                    color,
                );
            };
            let right = 220.0 + 170.0 + 8.0;
            cell(ui, (ui.available_width() - right).max(100.0), &msg, if err { c::RED } else { c::TEXT });
            cell(ui, 170.0, &format!("Devices: {} ({running} running)", self.devices.len()), c::TEXT);
            cell(ui, 220.0, &api, c::TEXT);
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Device list & device page

impl App {
    fn device_list(&mut self, ui: &mut egui::Ui) {
        ui.label(c::bold("Devices"));
        ui.add_space(2.0);
        let height = ui.available_height() - 34.0;
        let mut select = None;
        let mut action: Option<(DeviceId, &str)> = None;
        c::sunken(ui, height, |ui| {
            c::list_header(ui, &[("Name", 170.0), ("Status", 0.0)]);
            egui::ScrollArea::vertical().id_salt("devlist").auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, d) in self.devices.iter().enumerate() {
                    let Some(p) = self.engine.profile(d.id) else { continue };
                    let st = self.engine.status(d.id).unwrap_or_default();
                    let running = self.engine.is_running(d.id);
                    let sel = self.selected == Some(i);
                    let state = if running { st.state } else { LinkState::Stopped };
                    let status = match (running, st.peers.len()) {
                        (false, _) => "Stopped".to_string(),
                        (true, 0) => c::state_word(state).to_string(),
                        (true, n) => format!("{} ({n})", c::state_word(state)),
                    };
                    let resp = c::list_row(ui, sel, 20.0, |paint, r, fg| {
                        c::lamp(paint, r.left_center() + egui::vec2(9.0, 0.0), state);
                        let font = egui::FontId::proportional(13.0);
                        let name_clip = paint
                            .with_clip_rect(egui::Rect::from_min_max(r.min, egui::pos2(r.left() + 168.0, r.bottom())));
                        name_clip.text(
                            r.left_center() + egui::vec2(19.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            &p.name,
                            font.clone(),
                            fg,
                        );
                        paint.text(
                            r.left_center() + egui::vec2(175.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            &status,
                            font,
                            fg,
                        );
                    });
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, sel, &p.name));
                    let resp = resp.on_hover_text(format!("{}\n{}", p.transport.summary(), st.detail));
                    if resp.clicked() {
                        select = Some(i);
                    }
                    resp.context_menu(|ui| {
                        if ui.add_enabled(!running, egui::Button::new("Start")).clicked() {
                            action = Some((d.id, "start"));
                        }
                        if ui.add_enabled(running, egui::Button::new("Stop")).clicked() {
                            action = Some((d.id, "stop"));
                        }
                        ui.separator();
                        if ui.button("Duplicate").clicked() {
                            action = Some((d.id, "dup"));
                        }
                        if ui.button("Delete...").clicked() {
                            action = Some((d.id, "del"));
                        }
                    });
                }
                if self.devices.is_empty() {
                    ui.label(RichText::new("  No devices.").color(c::GRAY_TEXT));
                }
            });
        });
        if let Some(i) = select {
            self.selected = Some(i);
        }
        match action {
            Some((id, "start")) => self.start(id),
            Some((id, "stop")) => self.stop(id),
            Some((id, "dup")) => self.duplicate(id),
            Some((id, "del")) => self.confirm_delete = Some(id),
            _ => {}
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if c::button(ui, true, "New...").clicked() {
                self.new_device = Some(NewDevice { template: 0, name: String::new() });
            }
            if c::button(ui, self.selected_id().is_some(), "Delete...").clicked() {
                self.confirm_delete = self.selected_id();
            }
        });
    }

    fn getting_started(&mut self, ui: &mut egui::Ui) {
        c::group(ui, "Getting started", |ui| {
            ui.add(
                egui::Label::new(
                    "periphsim pretends to be a device (scale, RFID reader, scanner, sensor...) so you can test the \
                     software that talks to it without the hardware.",
                )
                .wrap(),
            );
            ui.add_space(6.0);
            egui::Grid::new("gs").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                for (title, text) in help::QUICK_START {
                    ui.label(c::bold(*title));
                    ui.add(egui::Label::new(*text).wrap());
                    ui.end_row();
                }
            });
            ui.add_space(8.0);
            if c::button_sized(ui, true, "New device...", 120.0).clicked() {
                self.new_device = Some(NewDevice { template: 0, name: String::new() });
            }
        });
    }

    fn device_page(&mut self, ui: &mut egui::Ui, i: usize) {
        let id = self.devices[i].id;
        let Some(profile) = self.engine.profile(id) else { return };
        let st = self.engine.status(id).unwrap_or_default();
        let running = self.engine.is_running(id);
        let dirty = self.dirty(i);

        ui.horizontal(|ui| {
            ui.label(c::bold(&profile.name).size(15.0));
            ui.add_space(8.0);
            c::lamp_ui(ui, if running { st.state } else { LinkState::Stopped });
            // The window has a fixed width: cut long states off (full text on hover) instead of
            // letting them widen the page.
            let color = if running { c::state_color(st.state) } else { c::GRAY_TEXT };
            ui.add(egui::Label::new(RichText::new(&st.detail).color(color)).truncate()).on_hover_text(&st.detail);
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new(profile.transport.summary()).color(c::GRAY_TEXT));
            ui.label(
                RichText::new(format!(
                    "|  sent {} messages, {} bytes  |  received {} bytes  |  lost {}",
                    st.frames_sent, st.bytes_sent, st.bytes_received, st.dropped
                ))
                .color(c::GRAY_TEXT),
            );
        });
        if !st.peers.is_empty() {
            ui.label(RichText::new(format!("Connected: {}", st.peers.join(", "))).color(c::GRAY_TEXT));
        }
        ui.add_space(4.0);
        let settings_label = if dirty { "Settings *" } else { "Settings" };
        c::tabs(ui, &mut self.devices[i].tab, &[(Tab::Run, "Run"), (Tab::Settings, settings_label)]);
        ui.add_space(2.0);

        match self.devices[i].tab {
            Tab::Run => {
                let d = &mut self.devices[i];
                run::show(ui, &mut d.run, &mut d.monitor, &self.engine, id, &profile);
            }
            Tab::Settings => {
                let d = &mut self.devices[i];
                let action = settings::show(ui, &mut d.settings, &mut d.draft, dirty, d.apply_error.as_deref(), id);
                match action {
                    settings::Action::Apply => self.apply(i),
                    settings::Action::Revert => self.revert(i),
                    settings::Action::None => {}
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Dialogs

impl App {
    fn dialogs(&mut self, ctx: &egui::Context) {
        self.new_device_dialog(ctx);
        self.delete_dialog(ctx);
        self.api_dialog(ctx);
        self.help_window(ctx);
        self.about_dialog(ctx);
    }

    fn new_device_dialog(&mut self, ctx: &egui::Context) {
        let Some(nd) = &mut self.new_device else { return };
        let mut create = false;
        let mut cancel = false;
        let resp = egui::Modal::new(egui::Id::unique("new-device")).frame(dialog_frame()).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.label(c::bold("New device"));
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    "Start from the template closest to your device. Everything can be changed afterwards under Settings.",
                )
                .wrap(),
            );
            c::group(ui, "Template", |ui| {
                c::sunken(ui, 22.0 * presets::ALL.len() as f32 + 6.0, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (i, p) in presets::ALL.iter().enumerate() {
                        let sel = nd.template == i;
                        let resp = c::list_row(ui, sel, 22.0, |paint, r, fg| {
                            paint.text(
                                r.left_center() + egui::vec2(6.0, 0.0),
                                egui::Align2::LEFT_CENTER,
                                p.title,
                                egui::FontId::proportional(13.0),
                                fg,
                            );
                        });
                        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, sel, p.title));
                        if resp.clicked() {
                            nd.template = i;
                        }
                        if resp.double_clicked() {
                            create = true;
                        }
                    }
                });
                ui.add_space(4.0);
                let desc = presets::ALL[nd.template].profile().description;
                ui.add(egui::Label::new(desc.split_whitespace().collect::<Vec<_>>().join(" ")).wrap());
            });
            c::group(ui, "Name", |ui| {
                ui.horizontal(|ui| {
                    let l = ui.label("Device name:");
                    let hint = presets::ALL[nd.template].profile().name;
                    ui.add(egui::TextEdit::singleline(&mut nd.name).hint_text(hint).desired_width(260.0)).labelled_by(l.id);
                });
            });
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if c::button(ui, true, "Cancel").clicked() {
                    cancel = true;
                }
                if c::primary_button(ui, true, "Create").clicked() {
                    create = true;
                }
            });
        });
        if resp.should_close() {
            cancel = true;
        }
        if create {
            let nd = self.new_device.take().unwrap();
            let mut p = presets::ALL[nd.template].profile();
            if !nd.name.trim().is_empty() {
                p.name = nd.name.trim().to_string();
            }
            let i = self.add_device(p, false);
            let d = &mut self.devices[i];
            d.tab = Tab::Settings;
            d.settings.page = settings::Page::Connection;
            self.status("Device created. Check the connection, then press Apply and Start (F5).", false);
            self.save_session();
        } else if cancel {
            self.new_device = None;
        }
    }

    fn delete_dialog(&mut self, ctx: &egui::Context) {
        let Some(id) = self.confirm_delete else { return };
        let name = self.engine.profile(id).map(|p| p.name).unwrap_or_default();
        let mut decided = None;
        let resp = egui::Modal::new(egui::Id::unique("delete")).frame(dialog_frame()).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label(c::bold("Delete device"));
            ui.add_space(6.0);
            ui.label(format!("Delete \"{name}\"? Its settings are removed from the session."));
            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if c::button(ui, true, "Cancel").clicked() {
                    decided = Some(false);
                }
                if c::button(ui, true, "Delete").clicked() {
                    decided = Some(true);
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
        if decided.is_some() || resp.should_close() {
            self.confirm_delete = None;
        }
    }

    fn api_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_api {
            return;
        }
        let mut open = true;
        let example = self
            .selected_id()
            .and_then(|id| self.engine.profile(id))
            .map(|p| slug(&p.name))
            .unwrap_or_else(|| "my-device".into());
        let mut toggle = false;
        egui::Window::new("Control API")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .frame(dialog_frame())
            .show(ctx, |ui| {
                ui.set_width(540.0);
                ui.label("A small HTTP interface so test scripts can drive the simulated devices.");
                c::group(ui, "Server", |ui| {
                    ui.horizontal(|ui| {
                        let l = ui.label("Address:");
                        ui.add_enabled(
                            self.api_stop.is_none(),
                            egui::TextEdit::singleline(&mut self.api_addr).desired_width(160.0),
                        )
                        .labelled_by(l.id);
                        let label = if self.api_stop.is_some() { "Stop" } else { "Start" };
                        if c::button(ui, true, label).clicked() {
                            toggle = true;
                        }
                    });
                    match (&self.api_stop, &self.api_error) {
                        (Some(_), _) => {
                            ui.label(RichText::new(format!("Running at http://{}", self.api_addr)).color(c::GREEN));
                        }
                        (None, Some(e)) => c::error_text(ui, e),
                        _ => c::hint(
                            ui,
                            "Stopped. Keep 127.0.0.1 unless other computers must reach it: there is no password.",
                        ),
                    }
                });
                c::group(ui, "Examples", |ui| {
                    let a = &self.api_addr;
                    let text = format!(
                        "GET  http://{a}/devices\n\
                         POST http://{a}/devices/{example}/start\n\
                         POST http://{a}/devices/{example}/trigger   {{\"fields\": {{\"epc\": \"E200...\"}}}}\n\
                         POST http://{a}/devices/{example}/send      {{\"text\": \"OK\\r\\n\"}}\n\
                         PUT  http://{a}/devices/{example}/overrides {{\"weight\": \"12.5\"}}\n\
                         PUT  http://{a}/devices/{example}/faults    {{\"drop\": 0.1}}\n\
                         POST http://{a}/devices/{example}/stop"
                    );
                    ui.add(egui::Label::new(RichText::new(text).monospace()).wrap());
                });
            });
        if toggle {
            self.toggle_api();
        }
        self.show_api = open;
    }

    fn help_window(&mut self, ctx: &egui::Context) {
        let Some(mut tab) = self.help else { return };
        let mut open = true;
        egui::Window::new("periphsim Help")
            .open(&mut open)
            .resizable(false)
            .fixed_size([640.0, 500.0])
            .frame(dialog_frame())
            .show(ctx, |ui| {
                c::tabs(ui, &mut tab, &[(HelpTab::QuickStart, "Quick start"), (HelpTab::Reference, "Message format")]);
                egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| match tab {
                    HelpTab::QuickStart => {
                        for (title, text) in help::QUICK_START {
                            ui.add_space(6.0);
                            ui.label(c::bold(*title));
                            ui.add(egui::Label::new(*text).wrap());
                        }
                        ui.add_space(10.0);
                        ui.label(c::bold("Serial ports"));
                        ui.add(egui::Label::new(help::SERIAL_TIPS).wrap());
                    }
                    HelpTab::Reference => {
                        ui.add_space(6.0);
                        ui.label(RichText::new(help::REFERENCE).monospace());
                    }
                });
            });
        self.help = open.then_some(tab);
    }

    fn about_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }
        let mut close = false;
        let resp = egui::Modal::new(egui::Id::unique("about")).frame(dialog_frame()).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(c::bold(format!("periphsim {}", env!("CARGO_PKG_VERSION"))));
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    "Simulates peripherals over TCP, UDP and serial ports, so software can be developed and tested \
                     without the hardware.",
                )
                .wrap(),
            );
            ui.add_space(4.0);
            ui.label(RichText::new(env!("CARGO_PKG_REPOSITORY")).color(c::BLUE));
            ui.label(RichText::new("MIT License. Fonts: Noto Sans (OFL 1.1), DejaVu Sans Mono.").color(c::GRAY_TEXT));
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if c::button(ui, true, "OK").clicked() {
                    close = true;
                }
            });
        });
        if close || resp.should_close() {
            self.show_about = false;
        }
    }
}

fn dialog_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(c::WINDOW)
        .stroke(egui::Stroke::new(1.0, c::BORDER_STRONG))
        .corner_radius(8)
        .shadow(egui::Shadow { offset: [0, 6], blur: 24, spread: 0, color: egui::Color32::from_black_alpha(50) })
        .inner_margin(18)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The monitor must keep its place while traffic streams in (it used to grow upwards over the
    /// controls, a little every frame).
    #[test]
    fn monitor_stays_in_place() {
        use egui_kittest::kittest::Queryable;
        let dir = std::env::temp_dir().join(format!("periphsim-mon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut harness = egui_kittest::Harness::builder().with_size(WINDOW_SIZE).build_eframe(|cc| {
            c::setup(&cc.egui_ctx);
            App::with_session(vec![], dir.join("session.toml")).unwrap()
        });
        {
            let app = harness.state_mut();
            let mut p = presets::get("empty").unwrap().profile();
            p.transport =
                periphsim_core::Transport::Udp { bind: "127.0.0.1:0".into(), target: Some("127.0.0.1:9".into()) };
            p.send.mode = periphsim_core::profile::SendMode::Interval;
            p.send.interval_ms = 5;
            app.add_device(p, true);
        }
        let place = |h: &egui_kittest::Harness<'_, App>| {
            (
                h.get_by_label("Monitor").rect().top(),
                h.get_by_label("Send now  (F9)").rect().top(),
                h.get_by_label("Run").rect().left(),
            )
        };
        harness.run_steps(5);
        let first = place(&harness);
        for _ in 0..60 {
            harness.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(place(&harness), first);
        harness.state().engine.stop_all();
    }

    /// Renders the README screenshots with live traffic. Needs a GPU or a software Vulkan driver
    /// (lavapipe): `cargo test -p periphsim screenshot -- --ignored`.
    #[test]
    #[ignore = "writes docs/screenshot*.png"]
    fn screenshot() {
        let dir = std::env::temp_dir().join(format!("periphsim-shot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let session = dir.join("session.toml");
        let mut harness = egui_kittest::Harness::builder().with_size(WINDOW_SIZE).wgpu().build_eframe(|cc| {
            c::setup(&cc.egui_ctx);
            App::with_session(vec![], session).unwrap()
        });
        {
            let app = harness.state_mut();
            let mut rfid = presets::get("rfid-uhf-tcp-server").unwrap().profile();
            rfid.transport =
                periphsim_core::Transport::TcpServer { bind: format!("127.0.0.1:{port}"), max_clients: None };
            app.add_device(presets::get("scale-continuous").unwrap().profile(), true);
            app.add_device(rfid, true);
            app.add_device(presets::get("barcode-tcp").unwrap().profile(), false);
            app.add_device(presets::get("modbus-rtu-sensor").unwrap().profile(), false);
            app.selected = Some(1);
        }
        let client = std::thread::spawn(move || {
            use std::io::{Read, Write};
            std::thread::sleep(Duration::from_millis(300));
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
            let start = std::time::Instant::now();
            let mut buf = [0u8; 256];
            let mut wrote = false;
            while start.elapsed() < Duration::from_millis(4500) {
                let _ = s.read(&mut buf);
                if !wrote && start.elapsed() > Duration::from_millis(2000) {
                    let _ = s.write_all(b"\x04\xFF\x01\x00");
                    wrote = true;
                }
            }
        });
        for _ in 0..100 {
            harness.step();
            std::thread::sleep(Duration::from_millis(50));
        }
        client.join().unwrap();
        harness.step();
        std::fs::create_dir_all("../../docs").unwrap();
        harness.render().expect("render").save("../../docs/screenshot.png").unwrap();

        {
            let app = harness.state_mut();
            app.devices[1].tab = Tab::Settings;
            app.devices[1].settings.page = settings::Page::Messages;
        }
        for _ in 0..4 {
            harness.step();
        }
        harness.render().expect("render").save("../../docs/screenshot-settings.png").unwrap();

        // Extra pages for checking the layout (not used in the README).
        std::fs::create_dir_all("../../target/shots").unwrap();
        for (dev, page, file) in [
            (0, settings::Page::Connection, "connection"),
            (0, settings::Page::Fields, "fields"),
            (0, settings::Page::Sending, "sending"),
            (3, settings::Page::Replies, "replies"),
            (0, settings::Page::Messages, "text-message"),
        ] {
            let app = harness.state_mut();
            app.selected = Some(dev);
            app.devices[dev].tab = Tab::Settings;
            app.devices[dev].settings.page = page;
            for _ in 0..4 {
                harness.step();
            }
            harness.render().expect("render").save(format!("../../target/shots/{file}.png")).unwrap();
        }
        // A TCP client with nothing listening: the status must explain what to do and still fit.
        {
            let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
            let app = harness.state_mut();
            let mut p = presets::get("rfid-uhf-tcp-client").unwrap().profile();
            p.transport = periphsim_core::Transport::TcpClient { connect: closed.to_string(), reconnect_ms: 2000 };
            app.add_device(p, true);
            app.selected = Some(app.devices.len() - 1);
        }
        for _ in 0..20 {
            harness.step();
            std::thread::sleep(Duration::from_millis(50));
        }
        harness.render().expect("render").save("../../target/shots/client-refused.png").unwrap();
        harness.state_mut().selected = Some(1);

        harness.state_mut().new_device = Some(NewDevice { template: 1, name: String::new() });
        for _ in 0..4 {
            harness.step();
        }
        harness.render().expect("render").save("../../docs/screenshot-new.png").unwrap();
        harness.state().engine.stop_all();
    }
}
