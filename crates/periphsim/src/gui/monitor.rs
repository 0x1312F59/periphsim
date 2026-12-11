//! Traffic monitor: what went over the wire, both directions, plus device notes.

use std::collections::VecDeque;

use chrono::{DateTime, Local};
use eframe::egui::{self, RichText};
use periphsim_core::matcher::{to_ascii, to_hex};
use periphsim_engine::Dir;

use super::style;

const MAX_LINES: usize = 5000;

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
    /// Lines received while paused (not shown until resumed).
    held: Vec<Line>,
}

impl Default for Monitor {
    fn default() -> Self {
        Monitor {
            lines: VecDeque::new(),
            view: View::Text,
            paused: false,
            show_in: true,
            show_out: true,
            show_notes: true,
            held: vec![],
        }
    }
}

impl Monitor {
    /// Binary protocols read better as hex.
    pub fn for_profile(profile: &periphsim_core::Profile) -> Monitor {
        let binary = profile.frames.values().all(|f| f.bytes.is_some());
        Monitor { view: if binary { View::Hex } else { View::Text }, ..Default::default() }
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

    fn visible(&self, l: &Line) -> bool {
        match l {
            Line::Traffic { dir: Dir::In, .. } => self.show_in,
            Line::Traffic { dir: Dir::Out, .. } => self.show_out,
            Line::Note { .. } => self.show_notes,
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("MONITOR").small().color(style::MUTED));
            ui.selectable_value(&mut self.view, View::Text, "Text");
            ui.selectable_value(&mut self.view, View::Hex, "Hex");
            ui.selectable_value(&mut self.view, View::Both, "Both");
            ui.separator();
            ui.toggle_value(&mut self.show_out, "-> out");
            ui.toggle_value(&mut self.show_in, "<- in");
            ui.toggle_value(&mut self.show_notes, "notes");
            ui.separator();
            let label = if self.paused { format!("▶ Resume ({})", self.held.len()) } else { "⏸ Pause".into() };
            if ui.button(label).clicked() {
                self.paused = !self.paused;
                if !self.paused {
                    for l in std::mem::take(&mut self.held) {
                        self.push(l);
                    }
                }
            }
            if ui.button("Clear").clicked() {
                self.lines.clear();
                self.held.clear();
            }
            if ui.button("Copy").on_hover_text("Copy the visible lines").clicked() {
                let text: Vec<String> =
                    self.lines.iter().filter(|l| self.visible(l)).map(|l| self.render_plain(l)).collect();
                ui.ctx().copy_text(text.join("\n"));
            }
        });
        ui.separator();
        let rows: Vec<&Line> = self.lines.iter().filter(|l| self.visible(l)).collect();
        let row_h = ui.text_style_height(&egui::TextStyle::Monospace);
        egui::ScrollArea::both().id_salt("monitor").auto_shrink([false, false]).stick_to_bottom(true).show_rows(
            ui,
            row_h,
            rows.len(),
            |ui, range| {
                for l in &rows[range] {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        match l {
                            Line::Traffic { at, dir, peer, bytes } => {
                                ui.label(
                                    RichText::new(at.format("%H:%M:%S%.3f").to_string())
                                        .monospace()
                                        .color(style::MUTED),
                                );
                                let (arrow, color) =
                                    if *dir == Dir::Out { ("->", style::OUT) } else { ("<-", style::IN) };
                                ui.label(RichText::new(arrow).monospace().color(color).strong());
                                ui.label(RichText::new(format!("{peer:<21}")).monospace().color(style::MUTED));
                                ui.label(RichText::new(format!("{:>4}B", bytes.len())).monospace().color(style::MUTED));
                                ui.add(
                                    egui::Label::new(RichText::new(self.data(bytes)).monospace().color(color)).extend(),
                                );
                            }
                            Line::Note { at, error, text } => {
                                ui.label(
                                    RichText::new(at.format("%H:%M:%S%.3f").to_string())
                                        .monospace()
                                        .color(style::MUTED),
                                );
                                let c = if *error { style::ERR } else { style::NOTE };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("·  {text}")).monospace().italics().color(c),
                                    )
                                    .extend(),
                                );
                            }
                        }
                    });
                }
            },
        );
    }

    fn data(&self, bytes: &[u8]) -> String {
        match self.view {
            View::Text => to_ascii(bytes),
            View::Hex => to_hex(bytes),
            View::Both => format!("{}   │ {}", to_hex(bytes), to_ascii(bytes)),
        }
    }

    fn render_plain(&self, l: &Line) -> String {
        match l {
            Line::Traffic { at, dir, peer, bytes } => {
                let arrow = if *dir == Dir::Out { "->" } else { "<-" };
                format!("{} {arrow} {peer} {}", at.format("%H:%M:%S%.3f"), self.data(bytes))
            }
            Line::Note { at, text, .. } => format!("{} -- {text}", at.format("%H:%M:%S%.3f")),
        }
    }
}
