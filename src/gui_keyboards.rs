use crate::app_state::AppState;
use eframe::egui;
use rust_i18n::t;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Window that lists the keyboards of the organ and lets the user assign a real one to each.
#[derive(Default)]
pub struct KeyboardsUi {
    pub visible: bool,
    /// The channel of the keyboard that waits for a key, and since when
    learning: Option<(u8, Instant)>,
}

impl KeyboardsUi {
    pub fn show(&mut self, ctx: &egui::Context, app_state: &Arc<Mutex<AppState>>) {
        if !self.visible {
            self.learning = None;
            return;
        }
        let mut state = app_state.lock().unwrap();

        if let Some((channel, since)) = self.learning {
            if state.assign_pressed_keyboard(channel, since).is_some() {
                self.learning = None;
            }
        }

        let mut clear_channel = None;
        let mut visible = self.visible;
        egui::Window::new(t!("keyboards.title"))
            .open(&mut visible)
            .default_width(500.0)
            .show(ctx, |ui| {
                let keyboards = state.get_keyboards();
                if keyboards.is_empty() {
                    ui.label(t!("keyboards.none"));
                    return;
                }
                ui.label(t!("keyboards.hint"));
                ui.add_space(10.0);

                egui::Grid::new("keyboard_list_grid")
                    .striped(true)
                    .num_columns(3)
                    .show(ui, |ui| {
                        for (channel, name, input) in keyboards {
                            ui.label(name);
                            match &input {
                                Some(input) => ui.label(format!(
                                    "{}, {}",
                                    input.device,
                                    t!("midi_learn.channel_fmt", num = input.channel + 1)
                                )),
                                None => ui.weak(t!("keyboards.not_assigned")),
                            };
                            ui.horizontal(|ui| {
                                if self.learning.is_some_and(|(c, _)| c == channel) {
                                    let listening =
                                        egui::Button::new(t!("midi_learn.status_listening"))
                                            .fill(egui::Color32::ORANGE);
                                    if ui.add(listening).clicked() {
                                        self.learning = None;
                                    }
                                } else if ui.button(t!("midi_learn.btn_learn")).clicked() {
                                    self.learning = Some((channel, Instant::now()));
                                }
                                if input.is_some()
                                    && ui.button(t!("midi_learn.btn_clear")).clicked()
                                {
                                    clear_channel = Some(channel);
                                }
                            });
                            ui.end_row();
                        }
                    });
            });
        self.visible = visible;

        if let Some(channel) = clear_channel {
            state.clear_keyboard(channel);
        }
    }
}
