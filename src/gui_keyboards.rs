use crate::app_state::{AppState, ConsolePart};
use eframe::egui;
use rust_i18n::t;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Window that lists the keyboards and swell pedals of the organ and lets the user assign a real
/// one to each.
#[derive(Default)]
pub struct KeyboardsUi {
    pub visible: bool,
    /// The part that waits for the real one to be played, and since when
    learning: Option<(ConsolePart, Instant)>,
}

impl KeyboardsUi {
    pub fn show(&mut self, ctx: &egui::Context, app_state: &Arc<Mutex<AppState>>) {
        if !self.visible {
            self.learning = None;
            return;
        }
        let mut state = app_state.lock().unwrap();

        if let Some((part, since)) = self.learning {
            if state.is_part_outdated(since) || state.assign_played_part(part, since).is_some() {
                self.learning = None;
            }
        }

        let mut part_to_clear = None;
        let mut visible = self.visible;
        egui::Window::new(t!("keyboards.title"))
            .open(&mut visible)
            .default_width(500.0)
            .show(ctx, |ui| {
                let parts = state.list_console_parts();
                if parts.is_empty() {
                    ui.label(t!("keyboards.none"));
                    return;
                }
                ui.label(t!("keyboards.hint"));
                if !state.organ.enclosures.is_empty() {
                    ui.label(t!("keyboards.pedal_hint"));
                }
                ui.add_space(10.0);

                egui::Grid::new("keyboard_list_grid")
                    .striped(true)
                    .num_columns(3)
                    .show(ui, |ui| {
                        for (part, name, input) in parts {
                            ui.label(name);
                            match &input {
                                Some(input) => ui.label(input),
                                None => ui.weak(t!("keyboards.not_assigned")),
                            };
                            ui.horizontal(|ui| {
                                if self.learning.is_some_and(|(p, _)| p == part) {
                                    let listening =
                                        egui::Button::new(t!("midi_learn.status_listening"))
                                            .fill(egui::Color32::ORANGE);
                                    if ui.add(listening).clicked() {
                                        self.learning = None;
                                    }
                                } else if ui.button(t!("midi_learn.btn_learn")).clicked() {
                                    self.learning = Some((part, Instant::now()));
                                }
                                if input.is_some()
                                    && ui.button(t!("midi_learn.btn_clear")).clicked()
                                {
                                    part_to_clear = Some(part);
                                }
                            });
                            ui.end_row();
                        }
                    });
            });
        self.visible = visible;

        if let Some(part) = part_to_clear {
            state.clear_console_part(part);
        }
    }
}
