//! Traffic monitor: every byte in both directions, plus device notes,.

use std::collections::VecDeque;

use chrono::{DateTime, Local};
use eframe::egui::{self, Color32, RichText};
use periphsim_core::Profile;
use periphsim_core::matcher::{to_ascii, to_hex};
use periphsim_engine::{DeviceId, Dir};

use super::theme as c;

const MAX_LINES: usize = 5000;
const OUT: Color32 = Color32::from_rgb(0x00, 0x60, 0x00);
const IN: Color32 = Color32::from_rgb(0x00, 0x00, 0xA0);
const NOTE: Color32 = Color32::from_rgb(0x60, 0x60, 0x60);

pub enum Line {
    Traffic { at: DateTime<Local>, dir: Dir, peer: String, bytes: Vec<u8> },
    Note { at: DateTime<Local>, error: bool, text: String },
}

impl Line {
    pub fn note(error: bool, text: String) -> Line {
        Line::Note { at: Local::now(), error, text }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Text,
    Hex,
    Both,
}

pub struct Monitor {
    lines: VecDeque<Line>,
    view: View,
    paused: bool,
    show_in: bool,
    show_out: bool,
    show_notes: bool,
    held: Vec<Line>,
}

impl Monitor {
    /// Binary protocols read better as hex.
    pub fn for_profile(profile: &Profile) -> Monitor {
        let binary = profile.frames.values().all(|f| f.bytes.is_some());
        Monitor {
            lines: VecDeque::new(),
            view: if binary { View::Hex } else { View::Text },
            paused: false,
            show_in: true,
            show_out: true,
            show_notes: true,
            held: vec![],
        }
    }

    pub fn push(&mut self, line: Line) {
        if self.paused {
            if self.held.len() < MAX_LINES {
                self.held.push(line);
            }
            return;
        }
        if self.lines.len() >= MAX_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.held.clear();
    }

    fn visible(&self, l: &Line) -> bool {
        match l {
            Line::Traffic { dir: Dir::In, .. } => self.show_in,
            Line::Traffic { dir: Dir::Out, .. } => self.show_out,
            Line::Note { .. } => self.show_notes,
        }
    }

    /// Draws the monitor in exactly `height` points.
    pub fn ui(&mut self, ui: &mut egui::Ui, id: DeviceId, height: f32) {
        let top = ui.cursor().top();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(c::bold("Monitor"));
            ui.add_space(8.0);
            ui.label("Show as:");
            c::combo(
                ui,
                (id, "mview"),
                &mut self.view,
                &[(View::Text, "Text"), (View::Hex, "Hex"), (View::Both, "Hex + text")],
                100.0,
            );
            ui.add_space(8.0);
            ui.checkbox(&mut self.show_out, "Sent");
            ui.checkbox(&mut self.show_in, "Received");
            ui.checkbox(&mut self.show_notes, "Notes");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if c::button(ui, true, "Copy").on_hover_text("Copy the visible lines").clicked() {
                    let text: Vec<String> =
                        self.lines.iter().filter(|l| self.visible(l)).map(|l| self.plain(l)).collect();
                    ui.ctx().copy_text(text.join("\n"));
                }
                if c::button(ui, true, "Clear").clicked() {
                    self.clear();
                }
                let label = if self.paused { format!("Resume ({})", self.held.len()) } else { "Pause".into() };
                if c::button(ui, true, &label).clicked() {
                    self.paused = !self.paused;
                    if !self.paused {
                        for l in std::mem::take(&mut self.held) {
                            self.push(l);
                        }
                    }
                }
            });
        });
        ui.add_space(2.0);
        let rows: Vec<&Line> = self.lines.iter().filter(|l| self.visible(l)).collect();
        let list_height = (height - (ui.cursor().top() - top)).max(40.0);
        c::sunken(ui, list_height, |ui| {
            c::list_header(ui, &[("Time", 96.0), ("", 30.0), ("Peer", 170.0), ("Bytes", 50.0), ("Data", 0.0)]);
            let row_h = 17.0;
            if rows.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("  Nothing yet. Start the device and connect your application.").color(c::GRAY_TEXT),
                );
                return;
            }
            egui::ScrollArea::both()
                .id_salt(("mon", id))
                .max_height(ui.available_height())
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show_rows(ui, row_h, rows.len(), |ui, range| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for l in &rows[range] {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width().max(1200.0), row_h),
                            egui::Sense::hover(),
                        );
                        let p = ui.painter_at(rect);
                        let font = egui::FontId::monospace(12.0);
                        let y = rect.center().y;
                        let at_x = |x: f32| egui::pos2(rect.left() + x, y);
                        match l {
                            Line::Traffic { at, dir, peer, bytes } => {
                                let (arrow, color) = if *dir == Dir::Out { ("-->", OUT) } else { ("<--", IN) };
                                p.text(
                                    at_x(4.0),
                                    egui::Align2::LEFT_CENTER,
                                    at.format("%H:%M:%S%.3f").to_string(),
                                    font.clone(),
                                    c::TEXT,
                                );
                                p.text(at_x(100.0), egui::Align2::LEFT_CENTER, arrow, font.clone(), color);
                                p.text(at_x(130.0), egui::Align2::LEFT_CENTER, peer, font.clone(), c::TEXT);
                                p.text(
                                    at_x(340.0),
                                    egui::Align2::RIGHT_CENTER,
                                    bytes.len().to_string(),
                                    font.clone(),
                                    c::TEXT,
                                );
                                p.text(at_x(352.0), egui::Align2::LEFT_CENTER, self.data(bytes), font, color);
                            }
                            Line::Note { at, error, text } => {
                                p.text(
                                    at_x(4.0),
                                    egui::Align2::LEFT_CENTER,
                                    at.format("%H:%M:%S%.3f").to_string(),
                                    font.clone(),
                                    c::TEXT,
                                );
                                let color = if *error { c::RED } else { NOTE };
                                p.text(at_x(100.0), egui::Align2::LEFT_CENTER, format!("***  {text}"), font, color);
                            }
                        }
                    }
                });
        });
    }

    fn data(&self, bytes: &[u8]) -> String {
        match self.view {
            View::Text => to_ascii(bytes),
            View::Hex => to_hex(bytes),
            View::Both => format!("{}  |  {}", to_hex(bytes), to_ascii(bytes)),
        }
    }

    fn plain(&self, l: &Line) -> String {
        match l {
            Line::Traffic { at, dir, peer, bytes } => {
                let arrow = if *dir == Dir::Out { "-->" } else { "<--" };
                format!("{} {arrow} {peer} {}", at.format("%H:%M:%S%.3f"), self.data(bytes))
            }
            Line::Note { at, text, .. } => format!("{} *** {text}", at.format("%H:%M:%S%.3f")),
        }
    }
}
