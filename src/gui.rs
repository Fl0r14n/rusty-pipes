use anyhow::Result;
use eframe::{App, Frame, egui};
use egui::{Stroke, UiBuilder};
use rust_i18n::t;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc::Sender},
};

use crate::{
    app::MainLoopAction,
    app::{AppMessage, TuiMessage},
    app_state::{AppState, describe_file_channel},
    audio_outputs::pair_name,
    combinations::preset_button,
    config::{MidiEventSpec, get_available_ir_files, get_reverb_directory},
    control_learning::find_preset_slot,
    gui_keyboards::KeyboardsUi,
    gui_midi_learn::{LearnTarget, MidiLearnState, draw_midi_learn_modal},
    gui_organ_manager::OrganManagerUi,
    input::MusicCommand,
    organ::Organ,
};

#[allow(dead_code)]
pub struct EguiApp {
    app_state: Arc<Mutex<AppState>>,
    audio_tx: Sender<AppMessage>,
    tui_tx: Sender<TuiMessage>,

    // --- GUI-specific state ---
    selected_stop_index: Option<usize>,
    stop_list_scroll_offset: f32,
    selection_changed_by_key: bool,

    last_mouse_move_repaint: Instant,

    show_preset_save_modal: bool,
    preset_save_slot: usize,
    preset_save_name: String,
    reverb_files: Vec<(String, PathBuf)>,
    reverb_files_read: Instant,
    midi_learn_state: MidiLearnState,

    // Organ Manager
    organ_manager: OrganManagerUi,
    keyboards: KeyboardsUi,
    exit_action: Arc<Mutex<MainLoopAction>>,
    gui_is_running: Arc<AtomicBool>,
}

/// Keeps the beginning and the end of a long name.
fn shorten_file_name(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= 38 {
        return name.to_string();
    }
    let start: String = chars[..12].iter().collect();
    let end: String = chars[chars.len() - 14..].iter().collect();
    format!("{}...{}", start, end)
}

/// Runs the main GUI loop.
pub fn run_gui_loop(
    audio_tx: Sender<AppMessage>,
    tui_tx: Sender<TuiMessage>,
    app_state: Arc<Mutex<AppState>>,
    organ: Arc<Organ>,
    gui_ctx_tx: Sender<egui::Context>,
    reverb_files: Vec<(String, PathBuf)>,
    gui_is_running: Arc<AtomicBool>,
    exit_action: Arc<Mutex<MainLoopAction>>,
) -> Result<MainLoopAction> {
    let selected_stop_index = if !organ.stops.is_empty() {
        Some(0)
    } else {
        None
    };

    let egui_app = EguiApp {
        app_state,
        audio_tx,
        tui_tx,
        selected_stop_index,
        stop_list_scroll_offset: 0.0,
        selection_changed_by_key: false,
        last_mouse_move_repaint: Instant::now(),
        show_preset_save_modal: false,
        preset_save_slot: 0,
        preset_save_name: String::new(),
        reverb_files,
        reverb_files_read: Instant::now(),
        midi_learn_state: MidiLearnState::default(),
        organ_manager: OrganManagerUi::new(),
        keyboards: KeyboardsUi::default(),
        exit_action: exit_action.clone(),
        gui_is_running,
    };

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([800.0, 600.0]),
        ..Default::default()
    };

    let window_title = t!("gui.app_title_fmt", name = organ.name);

    eframe::run_native(
        &window_title,
        native_options,
        Box::new(move |cc| {
            // Extract the Context and send it back to main logic thread
            let _ = gui_ctx_tx.send(cc.egui_ctx.clone());

            Ok::<Box<dyn App>, Box<dyn std::error::Error + Send + Sync>>(Box::new(egui_app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("Eframe error: {}", e))?;

    let action = exit_action.lock().unwrap().clone();
    Ok(action)
}

const MOUSE_DEBOUNCE_DELAY: Duration = Duration::from_millis(100);

impl App for EguiApp {
    /// Also runs while the window is hidden, unlike `ui`.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut Frame) {
        // Organ Switching via Trigger
        if !self.organ_manager.visible && !self.midi_learn_state.is_open {
            // Check for any recent MIDI event (SysEx or Note) that matches a known organ trigger
            let event_opt = {
                let mut state = self.app_state.lock().unwrap();
                let evt = state.last_midi_event_received.take();
                // Also check for legacy SysEx field just in case
                let legacy_sysex = state.last_sysex.take();
                (evt, legacy_sysex)
            };

            let current_id = &self.app_state.lock().unwrap().organ_id;

            if let (Some((event, _time)), _) = event_opt {
                if self.organ_manager.is_learning() {
                    // We are learning inside the organ manager UI
                } else {
                    // Not learning, check if this triggers an organ load
                    if let Some(path) = self.organ_manager.find_organ_by_trigger(&event, current_id)
                    {
                        *self.exit_action.lock().unwrap() =
                            MainLoopAction::ReloadOrgan { file: path };
                        self.gui_is_running.store(false, Ordering::SeqCst);
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            } else if let (_, Some(sysex)) = event_opt {
                // Fallback for SysEx if it came through the old path (unlikely with new code, but safe)
                let event = MidiEventSpec::SysEx(sysex);
                if let Some(path) = self.organ_manager.find_organ_by_trigger(&event, current_id) {
                    *self.exit_action.lock().unwrap() = MainLoopAction::ReloadOrgan { file: path };
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut Frame) {
        let ctx = &ui.ctx().clone();
        // Mouse Debouncing Logic
        let input = ctx.input(|i| i.clone());
        // Check if the pointer exists (hovering) AND if it moved (delta is non-zero)
        let mouse_moved =
            input.pointer.hover_pos().is_some() && input.pointer.delta() != egui::Vec2::ZERO;

        if mouse_moved {
            let now = Instant::now();
            if now.duration_since(self.last_mouse_move_repaint) >= MOUSE_DEBOUNCE_DELAY {
                // Repaint immediately if debounce time has passed
                ctx.request_repaint();
                self.last_mouse_move_repaint = now;
            } else {
                // If debounce time hasn't passed, ask to repaint after the remaining time
                let remaining_time = MOUSE_DEBOUNCE_DELAY
                    .saturating_sub(now.duration_since(self.last_mouse_move_repaint));
                ctx.request_repaint_after(remaining_time);
            }
        }

        let (organ, stop_channels, midi_log, presets, active_notes) = {
            let app_state = self.app_state.lock().unwrap();
            (
                app_state.organ.clone(),
                app_state.stop_channels.clone(),
                app_state.midi_log.clone(),
                app_state.list_function_keys(),
                app_state.active_midi_notes.clone(),
            )
        };

        let mut active_notes_display: HashMap<u8, Vec<u8>> = HashMap::new();

        // The key is now a tuple: (_key_channel, note)
        // We ignore the key_channel here because we can get it from played_note.channel,
        // or just use the one from the tuple.
        for ((_key_channel, note), played_note) in &active_notes {
            active_notes_display
                .entry(*note)
                .or_default()
                .push(played_note.channel);
        }

        // Sort channels to ensure consistent color stacking (e.g. Channel 1 always above Channel 3)
        for channels in active_notes_display.values_mut() {
            channels.sort();
        }

        if !self.show_preset_save_modal {
            let input = ctx.input(|i| i.clone());

            // --- Keyboard Music Input---
            for event in &input.events {
                if let egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    ..
                } = event
                {
                    if *repeat {
                        continue;
                    } // Ignore key repeats for music

                    // Map the key
                    let command = {
                        let state = self.app_state.lock().unwrap();
                        state.keyboard_layout.map_egui(*key)
                    };

                    // Execute
                    match command {
                        MusicCommand::OctaveUp if *pressed => {
                            self.app_state.lock().unwrap().octave_offset += 1;
                        }
                        MusicCommand::OctaveDown if *pressed => {
                            self.app_state.lock().unwrap().octave_offset -= 1;
                        }
                        MusicCommand::PlayNote(semitone) => {
                            let mut state = self.app_state.lock().unwrap();
                            let note = state.get_keyboard_midi_note(semitone);
                            let velocity = if *pressed { 100 } else { 0 };

                            state.handle_keyboard_note(note, velocity, &self.audio_tx);
                        }
                        _ => {} // Ignore None or non-music keys
                    }
                }
            }

            // --- Learned keys, and the function keys for the first combinations ---
            let is_typing = ctx.memory(|m| m.focused().is_some());
            for event in &input.events {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } = event
                else {
                    continue;
                };
                let slot = find_preset_slot(*key);
                if let Some(slot) = slot.filter(|_| modifiers.shift) {
                    self.preset_save_slot = slot;
                    self.preset_save_name = presets[slot].as_ref().map_or_else(
                        || t!("gui.default_preset_name_fmt", num = slot + 1).to_string(),
                        |name| name.clone(),
                    );
                    self.show_preset_save_modal = true;
                } else if slot.is_some() || (!is_typing && modifiers.is_none()) {
                    let mut app_state = self.app_state.lock().unwrap();
                    if let Err(e) = app_state.press_key(*key, &self.audio_tx) {
                        app_state
                            .add_midi_log(t!("errors.recall_preset_fail", err = e).to_string());
                    }
                }
            }
            // Gain: + / -
            if input.key_pressed(egui::Key::Plus) || input.key_pressed(egui::Key::Equals) {
                self.app_state
                    .lock()
                    .unwrap()
                    .modify_gain(0.05, &self.audio_tx);
            }
            if input.key_pressed(egui::Key::Minus) {
                self.app_state
                    .lock()
                    .unwrap()
                    .modify_gain(-0.05, &self.audio_tx);
            }

            // Polyphony: [ / ]
            if input.key_pressed(egui::Key::OpenBracket) {
                self.app_state
                    .lock()
                    .unwrap()
                    .modify_polyphony(-16, &self.audio_tx);
            }
            if input.key_pressed(egui::Key::CloseBracket) {
                self.app_state
                    .lock()
                    .unwrap()
                    .modify_polyphony(16, &self.audio_tx);
            }
            // Panic key: P
            if input.key_pressed(egui::Key::P) {
                let mut app_state = self.app_state.lock().unwrap();
                if let Err(e) = app_state.stop_all_notes(&self.audio_tx) {
                    log::error!("ERROR sending AllNotesOff: {}", e);
                }
            }

            // Arrow key navigation
            if !organ.stops.is_empty() {
                let num_stops = organ.stops.len();
                // Default to 0 if nothing is selected, to allow keys to "start" selection
                let mut current_idx = self.selected_stop_index.unwrap_or(0);
                let mut changed = false;

                let num_cols = 3;
                let items_per_column = (num_stops + num_cols - 1) / num_cols;

                if input.key_pressed(egui::Key::ArrowDown) {
                    current_idx = (current_idx + 1) % num_stops;
                    changed = true;
                } else if input.key_pressed(egui::Key::ArrowUp) {
                    current_idx = (current_idx + num_stops - 1) % num_stops;
                    changed = true;
                } else if input.key_pressed(egui::Key::ArrowLeft) {
                    current_idx = current_idx.saturating_sub(items_per_column);
                    changed = true;
                } else if input.key_pressed(egui::Key::ArrowRight) {
                    // Move to the next column (clamps to last item)
                    let new_idx = current_idx + items_per_column;
                    current_idx = new_idx.min(num_stops - 1);
                    changed = true;
                }

                if changed {
                    self.selected_stop_index = Some(current_idx);
                    self.selection_changed_by_key = true; // Flag for scroll view
                }
            }

            // Enter and number key toggling (for selected stop)
            if let Some(stop_idx) = self.selected_stop_index {
                // With the focus on a widget, Enter belongs to that widget
                if input.key_pressed(egui::Key::Enter) && ctx.memory(|m| m.focused().is_none()) {
                    let mut app_state = self.app_state.lock().unwrap();
                    let active = !app_state.is_stop_on(stop_idx);
                    if let Err(e) = app_state.set_stop_active(stop_idx, active, &self.audio_tx) {
                        app_state.add_midi_log(format!("ERROR: {}", e));
                    }
                }

                let mut channel_to_toggle: Option<u8> = None;

                if input.key_pressed(egui::Key::Num1) {
                    channel_to_toggle = Some(0);
                }
                if input.key_pressed(egui::Key::Num2) {
                    channel_to_toggle = Some(1);
                }
                if input.key_pressed(egui::Key::Num3) {
                    channel_to_toggle = Some(2);
                }
                if input.key_pressed(egui::Key::Num4) {
                    channel_to_toggle = Some(3);
                }
                if input.key_pressed(egui::Key::Num5) {
                    channel_to_toggle = Some(4);
                }
                if input.key_pressed(egui::Key::Num6) {
                    channel_to_toggle = Some(5);
                }
                if input.key_pressed(egui::Key::Num7) {
                    channel_to_toggle = Some(6);
                }
                if input.key_pressed(egui::Key::Num8) {
                    channel_to_toggle = Some(7);
                }
                if input.key_pressed(egui::Key::Num9) {
                    channel_to_toggle = Some(8);
                }
                if input.key_pressed(egui::Key::Num0) {
                    channel_to_toggle = Some(9);
                }
                // Stops with a keyboard are only on or off
                let has_keyboards = self.app_state.lock().unwrap().organ.has_keyboards();
                if let Some(channel) = channel_to_toggle.filter(|_| !has_keyboards) {
                    // Replicate the toggle logic from the button click
                    let mut app_state = self.app_state.lock().unwrap();
                    if let Err(e) = app_state.toggle_stop_channel(stop_idx, channel, &self.audio_tx)
                    {
                        app_state.add_midi_log(format!("ERROR: {}", e));
                    }
                }
            }
        }

        // Draw the UI (no more mode switching)
        self.draw_main_app_ui(
            ui,
            &midi_log,
            &active_notes_display,
            organ.clone(),
            stop_channels.clone(),
            &presets,
        );

        // Draw modals if needed
        self.draw_preset_save_modal(ctx);
        draw_midi_learn_modal(ctx, self.app_state.clone(), &mut self.midi_learn_state);

        self.organ_manager
            .show(ctx, &self.exit_action, self.app_state.clone());
        self.keyboards.show(ctx, &self.app_state);
    }

    // Handle quit request
    fn on_exit(&mut self, _glow_ctx: Option<&eframe::glow::Context>) {
        self.gui_is_running.store(false, Ordering::SeqCst);
        if let Err(e) = self.audio_tx.send(AppMessage::Quit) {
            eprintln!("Failed to send Quit message on close: {}", e);
        }
    }
}

// --- UI Drawing Implementations ---

impl EguiApp {
    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn draw_main_app_ui(
        &mut self,
        ui: &mut egui::Ui,
        midi_log: &VecDeque<std::string::String>,
        active_notes: &HashMap<u8, Vec<u8>>,
        organ: Arc<Organ>,
        stop_channels: HashMap<usize, BTreeSet<u8>>,
        presets: &[Option<String>; 12],
    ) {
        self.draw_footer(ui);
        self.draw_preset_panel(ui, presets, organ.clone());
        self.draw_log_and_midi_indicator_panel(ui, midi_log, active_notes);

        // Determine background based on theme
        let is_dark = ui.visuals().dark_mode;
        let panel_fill = if is_dark {
            egui::Color32::from_rgb(30, 30, 30) // Dark gray
        } else {
            ui.visuals().panel_fill // Standard light mode background
        };

        let panel_frame = egui::Frame {
            fill: panel_fill,
            inner_margin: egui::Margin::same(10),
            ..Default::default()
        };

        egui::CentralPanel::default()
            .frame(panel_frame)
            .show(ui, |ui| {
                ui.heading(egui::RichText::new(organ.name.clone()).heading().strong());
                ui.separator();

                self.draw_stop_controls(ui, organ.clone());

                ui.separator();

                let scroll = egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .vertical_scroll_offset(self.stop_list_scroll_offset);

                let scroll_out = scroll.show(ui, |ui| {
                    self.draw_stop_list_columns(ui, organ.clone(), stop_channels.clone());
                });
                self.stop_list_scroll_offset = scroll_out.state.clamped_offset().y;
            });
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn draw_footer(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("footer").show(ui, |ui| {
            ui.horizontal(|ui| {
                // Narrow buttons, otherwise the two sides overlap in a small window.
                ui.spacing_mut().button_padding = egui::vec2(4.0, 1.0);

                // Theme Toggle Button
                let is_dark = ui.visuals().dark_mode;
                let theme_icon = if is_dark { "☀" } else { "🌙" };

                if ui.button(theme_icon).clicked() {
                    if is_dark {
                        ui.ctx().set_visuals(egui::Visuals::light());
                    } else {
                        ui.ctx().set_visuals(egui::Visuals::dark());
                    }
                }

                ui.separator();
                ui.separator();
                ui.label(t!("gui.footer_tip"));

                ui.separator();
                if ui.button(t!("organ_manager.button")).clicked() {
                    self.organ_manager.open();
                }
                if ui.button(t!("keyboards.title")).clicked() {
                    self.keyboards.visible = !self.keyboards.visible;
                }

                // Right-aligned controls
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(5.0);
                    ui.separator();
                    ui.add_space(5.0);

                    let (is_rec_midi, is_rec_audio, format) = {
                        let state = self.app_state.lock().unwrap();
                        (
                            state.is_recording_midi,
                            state.is_recording_audio,
                            state.recording_format.name(),
                        )
                    };

                    // Use theme's default widget background instead of fixed gray(60)
                    let default_btn_color = ui.visuals().widgets.inactive.bg_fill;

                    // Audio Record Button
                    let audio_btn_text = if is_rec_audio {
                        t!("gui.rec_wav_stop", format = format)
                    } else {
                        t!("gui.rec_wav_start", format = format)
                    };
                    let audio_btn = egui::Button::new(audio_btn_text).fill(if is_rec_audio {
                        egui::Color32::RED
                    } else {
                        default_btn_color
                    });

                    if ui.add(audio_btn).clicked() {
                        let mut state = self.app_state.lock().unwrap();
                        state.set_audio_recording(!is_rec_audio, &self.audio_tx);
                    }

                    ui.add_space(5.0);

                    // MIDI Record Button
                    let midi_btn_text = if is_rec_midi {
                        t!("gui.rec_midi_stop")
                    } else {
                        t!("gui.rec_midi_start")
                    };
                    let midi_btn = egui::Button::new(midi_btn_text).fill(if is_rec_midi {
                        egui::Color32::RED
                    } else {
                        default_btn_color
                    });

                    if ui.add(midi_btn).clicked() {
                        let mut state = self.app_state.lock().unwrap();
                        state.set_midi_recording(!is_rec_midi, &self.audio_tx);
                    }

                    if is_rec_midi || is_rec_audio {
                        ui.add_space(5.0);
                        ui.label(
                            egui::RichText::new(t!("gui.recording_active"))
                                .color(egui::Color32::RED)
                                .strong(),
                        );
                    }
                });
            });
        });
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn draw_preset_panel(
        &mut self,
        ui: &mut egui::Ui,
        presets: &[Option<String>; 12],
        organ: Arc<Organ>,
    ) {
        egui::Panel::right("preset_panel")
            .default_size(250.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("sidebar_main_scroll") // Unique ID helps egui track scroll position
                    .show(ui, |ui| {
                        ui.heading(t!("gui.presets_heading"));
                        ui.add_space(5.0);

                        let spacing = ui.spacing().item_spacing.x;
                        let btn_size = egui::vec2(
                            (ui.available_width() - spacing) / 2.0, 
                            20.0
                        );

                        // Set may have been pressed on another device
                        if self.app_state.lock().unwrap().is_setting {
                            let hint = t!("web.combination_set_hint");
                            ui.colored_label(egui::Color32::ORANGE, hint);
                        } else {
                            ui.label(t!("gui.recall_label"));
                        }

                        egui::Grid::new("preset_recall_grid")
                            .num_columns(2)
                            .spacing([spacing, 5.0])
                            .show(ui, |ui| {
                                for i in 0..12 {
                                    let (text, is_loaded) = presets[i].as_ref().map_or_else(
                                        || (format!("F{}", i + 1), false),
                                        |name| (format!("F{}: {}", i + 1, name), true),
                                    );

                                    let btn = ui.add_sized(btn_size, egui::Button::new(text));
                                    
                                    // Left Click: Recall
                                    if btn.clicked() {
                                        let mut app_state = self.app_state.lock().unwrap();
                                        if is_loaded || app_state.is_setting {
                                            if let Err(e) = app_state.press_button(preset_button(i), &self.audio_tx) {
                                                app_state.add_midi_log(
                                                    t!("errors.recall_preset_fail", err = e).to_string(),
                                                );
                                            }
                                        }
                                    }
                                    
                                    // Right Click: Learn
                                    if btn.secondary_clicked() {
                                        self.midi_learn_state.is_open = true;
                                        self.midi_learn_state.target = LearnTarget::Preset(i);
                                        self.midi_learn_state.target_name = format!("Preset F{}", i + 1);
                                        self.midi_learn_state.learning_slot = None;
                                    }
                                    
                                    if (i + 1) % 2 == 0 {
                                        ui.end_row();
                                    }
                                }
                            });
                
                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(10.0);

                        ui.label(t!("gui.save_label"));
                        egui::Grid::new("preset_save_grid")
                            .num_columns(2)
                            .spacing([spacing, 5.0])
                            .show(ui, |ui| {
                                for i in 0..12 {
                                    let text = format!("F{}", i + 1);
                                    if ui.add_sized(btn_size, egui::Button::new(text)).clicked() {
                                        self.preset_save_slot = i;
                                        self.preset_save_name = presets[i].as_ref().map_or_else(
                                            || t!("gui.default_preset_name_fmt", num = i + 1).to_string(),
                                            |name| name.clone(),
                                        );
                                        self.show_preset_save_modal = true;
                                    }
                                    if (i + 1) % 2 == 0 {
                                        ui.end_row();
                                    }
                                }
                            });

                        self.draw_couplers(ui, &organ);
                        self.draw_swell_pedals(ui, &organ);

                        ui.separator();
                        ui.heading(t!("gui.tremulants_heading"));
                        ui.add_space(5.0);

                        let mut trem_ids: Vec<_> = organ.tremulants.keys().collect();
                        trem_ids.sort();

                        if trem_ids.is_empty() {
                            ui.label(egui::RichText::new(t!("gui.no_tremulants")).weak());
                        } else {
                            egui::Grid::new("tremulant_grid")
                                .num_columns(2)
                                .spacing([spacing, 5.0])
                                .show(ui, |ui| {
                                    for (i, trem_id) in trem_ids.iter().enumerate() {
                                        let trem = &organ.tremulants[*trem_id];
                                        let is_active = self
                                            .app_state
                                            .lock()
                                            .unwrap()
                                            .active_tremulants
                                            .contains(*trem_id);

                                        let button_text = if is_active {
                                            egui::RichText::new(&trem.name).color(egui::Color32::GREEN)
                                        } else {
                                            egui::RichText::new(&trem.name)
                                        };

                                        let btn = ui.add_sized(btn_size, egui::Button::new(button_text));
                                        
                                        // Left Click: Toggle
                                        if btn.clicked() {
                                            let mut state = self.app_state.lock().unwrap();
                                            state.set_tremulant_active(
                                                trem_id.to_string(),
                                                !is_active,
                                                &self.audio_tx,
                                            );
                                        }
                                        
                                        // Right Click: Learn
                                        if btn.secondary_clicked() {
                                            self.midi_learn_state.is_open = true;
                                            self.midi_learn_state.target = LearnTarget::Tremulant(trem_id.to_string());
                                            self.midi_learn_state.target_name = trem.name.clone();
                                            self.midi_learn_state.learning_slot = None;
                                        }
                                        
                                        if (i + 1) % 2 == 0 {
                                            ui.end_row();
                                        }
                                    }
                                });
                        }
                    
                        ui.separator();
                        ui.heading(t!("gui.audio_settings_heading"));
                        ui.add_space(5.0);

                        // Get current values
                        let (mut gain, polyphony, reverb_file, mut reverb_mix) = {
                            let state = self.app_state.lock().unwrap();
                        (state.gain, state.polyphony, state.reverb_file.clone(), state.reverb_mix)
                        };

                        ui.label(t!("gui.reverb_label"));
                        if self.reverb_files.is_empty() && self.reverb_files_read.elapsed() > Duration::from_secs(2) {
                            self.reverb_files = get_available_ir_files();
                            self.reverb_files_read = Instant::now();
                        }
                        let has_reverbs = !self.reverb_files.is_empty() || reverb_file.is_some();
                        if !has_reverbs {
                            ui.label(egui::RichText::new(t!("web.reverb_empty")).small().weak());
                            if let Ok(dir) = get_reverb_directory() {
                                ui.label(egui::RichText::new(dir.display().to_string()).small());
                            }
                        }
                        let chosen = self.reverb_files.iter().find(|(_, path)| Some(path) == reverb_file.as_ref());
                        let current_name: String = chosen
                            .map(|(n, _)| n.clone())
                            .unwrap_or_else(|| t!("gui.no_reverb").to_string());

                        if has_reverbs {
                        egui::ComboBox::from_id_salt("runtime_reverb_combo")
                            .width(ui.available_width()) 
                            .selected_text(current_name)
                            .show_ui(ui, |ui| {
                                if ui.selectable_label(reverb_file.is_none(), t!("gui.no_reverb")).clicked() {
                                    self.app_state.lock().unwrap().choose_reverb(None, &self.audio_tx);
                                }

                                for (name, path) in &self.reverb_files {
                                    if ui.selectable_label(reverb_file.as_ref() == Some(path), name).clicked() {
                                        self.app_state.lock().unwrap().choose_reverb(Some(path.clone()), &self.audio_tx);
                                    }
                                }
                            });
                        }

                        ui.add_space(10.0);

                        // Update the style locally for this frame.
                        // Leave room for the value text (e.g. "1.00"). If it doesn't fit, the panel
                        // grows a little in every frame.
                        let spacing = ui.spacing();
                        let value_width = spacing.item_spacing.x
                            + spacing.interact_size.x
                            + 2.0 * spacing.button_padding.x;
                        ui.spacing_mut().slider_width = ui.available_width() - value_width;

                        if has_reverbs {
                            ui.label(t!("gui.reverb_mix_label"));
                        }
                        if has_reverbs && ui.add(egui::Slider::new(&mut reverb_mix, 0.0..=1.0).show_value(true)).changed() {
                            let mut state = self.app_state.lock().unwrap();
                            state.reverb_mix = reverb_mix;
                            let _ = self.audio_tx.send(AppMessage::SetReverbWetDry(reverb_mix));
                            state.persist_settings();
                        }

                        ui.add_space(10.0);

                        ui.label(t!("gui.master_gain_label"));
                        if ui.add(egui::Slider::new(&mut gain, 0.0..=2.0).show_value(true)).changed() {
                            let mut state = self.app_state.lock().unwrap();
                            state.gain = gain;
                            let _ = self.audio_tx.send(AppMessage::SetGain(gain));
                            state.persist_settings();
                        }

                        ui.label(egui::RichText::new(t!("gui.gain_keys_hint")).small().weak());

                        ui.add_space(10.0);

                        self.draw_microphones(ui);

                        // --- Polyphony Control ---
                        ui.horizontal(|ui| {
                            // Label on the left, with toolip
                            ui.label(t!("gui.polyphony_label"))
                                .on_hover_text(t!("gui.polyphony_keys_hint"));

                            // Push everything else to the right
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let poly_btn_size = egui::vec2(25.0, 20.0);
                                if ui.add_sized(poly_btn_size, egui::Button::new("+")).clicked() {
                                    self.app_state.lock().unwrap().modify_polyphony(16, &self.audio_tx);
                                }
                                ui.label(egui::RichText::new(format!("{}", polyphony)).strong());
                                if ui.add_sized(poly_btn_size, egui::Button::new("-")).clicked() {
                                    self.app_state.lock().unwrap().modify_polyphony(-16, &self.audio_tx);
                                }
                            });
                        });

                        ui.separator();
                
                        // --- MIDI File Player Section ---
                        ui.heading(t!("gui.midi_player_label"));
                        ui.add_space(5.0);

                        let (is_playing, has_file, filename_display, progress, curr_sec, total_sec) = {
                            let state = self.app_state.lock().unwrap();
                            let raw_name = state.midi_file_path.as_ref()
                                .and_then(|p| p.file_name())
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| t!("gui.midi_player_nofile").to_string());
                            
                            let display = shorten_file_name(&raw_name);
                            
                            (state.is_midi_file_playing, state.midi_file_path.is_some(), display, state.midi_playback_progress, state.midi_current_time_secs, state.midi_total_time_secs)
                        };

                        // Button row
                        ui.horizontal(|ui| {
                            let spacing = ui.spacing().item_spacing.x;
                            let num_buttons = 4.0;
                            // Calculate precise width for even buttons
                            let btn_width = (ui.available_width() - ((num_buttons - 1.0) * spacing)) / num_buttons; 
                            let ctrl_btn_size = egui::vec2(btn_width, 25.0); 

                            // Open file browser
                            if ui.add_sized(ctrl_btn_size, egui::Button::new("📂")).on_hover_text(t!("config.picker_midi")).clicked() {
                                if let Some(path) = rfd::FileDialog::new().add_filter("MIDI", &["mid", "midi"]).pick_file() {
                                    let info = crate::midi_file::read_midi_file(&path);
                                    let mut state = self.app_state.lock().unwrap();
                                    let opened = info.and_then(|info| state.open_midi_file(path, info, &self.audio_tx));
                                    if let Err(e) = opened {
                                        state.add_midi_log(format!("Error opening MIDI: {:#}", e));
                                    }
                                }
                            }

                            // Rewind button
                            if ui.add_enabled_ui(is_playing, |ui| {
                                ui.add_sized(ctrl_btn_size, egui::Button::new("⏪"))
                            }).inner.on_hover_text(t!("gui.midi_player_rewind")).clicked() {
                                let _ = self.app_state.lock().unwrap().skip_midi_file(-15, &self.audio_tx);
                            }

                            // Play / Stop button
                            if is_playing {
                                if ui.add_sized(ctrl_btn_size, egui::Button::new("⏹").fill(egui::Color32::RED)).on_hover_text(t!("gui.midi_player_stop")).clicked() {
                                    let _ = self.app_state.lock().unwrap().stop_midi_file(&self.audio_tx);
                                }
                            } else {
                                // We use add_enabled so the button looks disabled if no file is selected
                                ui.add_enabled_ui(has_file, |ui| {
                                    if ui.add_sized(ctrl_btn_size, egui::Button::new("▶")).on_hover_text(t!("gui.midi_player_play")).clicked() {
                                        let mut state = self.app_state.lock().unwrap();
                                        if let Err(e) = state.play_midi_file(&self.tui_tx) {
                                            state.add_midi_log(format!("Error playing MIDI: {}", e));
                                        }
                                    }
                                });
                            }

                            // Seek foward button
                            if ui.add_enabled_ui(is_playing, |ui| {
                                ui.add_sized(ctrl_btn_size, egui::Button::new("⏩"))
                            }).inner.on_hover_text(t!("gui.midi_player_fastforward")).clicked() {
                                let _ = self.app_state.lock().unwrap().skip_midi_file(15, &self.audio_tx);
                            }
                        });

                        ui.add_space(5.0);
                        
                        // Progress bar
                        let progress_bar = egui::ProgressBar::new(progress)
                            .animate(false) // Animate if playing
                            .corner_radius(0.0)
                            .desired_height(15.0); // Slightly taller target

                        let response = ui.add(progress_bar);
                        
                        // Add interaction to the progress bar rect
                        let interact = ui.interact(response.rect, response.id, egui::Sense::click());
                        
                        // Change cursor to pointer to indicate clickability
                        if interact.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }

                        if interact.clicked() {
                            // Calculate click percentage
                            if let Some(hover_pos) = interact.hover_pos() {
                                let rect = response.rect;
                                // Clamp ensure we don't go out of bounds if clicked on the very edge
                                let ratio = ((hover_pos.x - rect.min.x) / rect.width()).clamp(0.0, 1.0);
                                
                                let position = (ratio * total_sec as f32) as u32;
                                let _ = self.app_state.lock().unwrap().seek_midi_file(position, &self.audio_tx);
                            }
                        }

                        // Time & Filename Display
                        let format_time = |s: u32| format!("{:02}:{:02}", s / 60, s % 60);
                        ui.add_space(2.0);
                        ui.vertical_centered(|ui| {
                            // Time
                            ui.label(egui::RichText::new(format!("{} / {}", format_time(curr_sec), format_time(total_sec)))
                            .small().strong());
                            // Filename
                            ui.label(egui::RichText::new(filename_display).weak().italics());
                        });
                        self.draw_file_channels(ui);

                        ui.separator();


                        // --- Underrun Indicator ---
                        let is_underrun = {
                            let state = self.app_state.lock().unwrap();
                            if let Some(last) = state.last_underrun {
                            // Light up if underrun happened in the last 200ms
                                last.elapsed() < Duration::from_millis(200)
                            } else {
                                false
                            }
                        };

                        let (active_voice_count, polyphony, cpu_load) = {
                            let state = self.app_state.lock().unwrap();
                            (state.active_voice_count, state.polyphony, state.cpu_load)
                        };

                        let status_btn_size = egui::vec2(ui.available_width(), 30.0);

                        if is_underrun {
                            ui.add_sized(status_btn_size, egui::Button::new(
                            egui::RichText::new(t!("gui.underrun_alert")).color(egui::Color32::WHITE).strong(),
                            ).fill(egui::Color32::RED));
                        } else {
                            // Use the theme's faint background or noninteractive fill
                            let bg = ui.visuals().widgets.noninteractive.bg_fill;
                            ui.add_sized(status_btn_size, egui::Button::new(
                                egui::RichText::new(t!("gui.voices_fmt", voices = active_voice_count, poly = polyphony)).strong(),
                            ).fill(bg).frame(true)); 
                        }

                        ui.add_space(5.0);
                        ui.separator();

                        // --- CPU Load Bar ---
                        ui.label(t!("gui.cpu_load_fmt", load = format!("{:.1}", cpu_load * 100.0)));

                        let load_color = if cpu_load < 0.5 {
                            egui::Color32::GREEN
                        } else if cpu_load < 0.9 {
                            egui::Color32::YELLOW
                        } else {
                            egui::Color32::RED
                        };

                        ui.add(egui::ProgressBar::new(cpu_load).fill(load_color).animate(false));
                    }
                );
            });
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn draw_stop_controls(&mut self, ui: &mut egui::Ui, organ: Arc<Organ>) {
        ui.horizontal(|ui| {
            ui.label(t!("gui.selected_stop_label"));
            if let Some(idx) = self.selected_stop_index {
                let stop = &organ.stops[idx];
                ui.label(egui::RichText::new(&stop.name).strong());

                let has_channels = !organ.has_keyboards();
                if has_channels && ui.button(t!("gui.btn_all_channels")).clicked() {
                    let mut app_state = self.app_state.lock().unwrap();
                    if let Err(e) = app_state.select_all_channels_for_stop(idx, &self.audio_tx) {
                        app_state.add_midi_log(format!("ERROR: {}", e));
                    }
                }
                if has_channels && ui.button(t!("gui.btn_no_channels")).clicked() {
                    let mut app_state = self.app_state.lock().unwrap();
                    if let Err(e) = app_state.select_none_channels_for_stop(idx, &self.audio_tx) {
                        app_state.add_midi_log(format!("ERROR: {}", e));
                    }
                }
            } else {
                ui.label(egui::RichText::new(t!("gui.no_selection")).italics());
            }

            ui.separator();

            if ui
                .button(t!("gui.btn_panic"))
                .on_hover_text(t!("gui.panic_tooltip"))
                .clicked()
            {
                let mut app_state = self.app_state.lock().unwrap();
                if let Err(e) = app_state.stop_all_notes(&self.audio_tx) {
                    app_state.add_midi_log(format!("ERROR: {}", e));
                }
            }
        });
    }

    /// Lets the user choose which keyboard plays each channel of the MIDI file.
    fn draw_file_channels(&self, ui: &mut egui::Ui) {
        let mut state = self.app_state.lock().unwrap();
        let keyboards = state.get_keyboards();
        let mut change = None;
        for (channel, route) in state.list_file_channels() {
            ui.add(egui::Label::new(describe_file_channel(&channel)).truncate());
            let choices = keyboards
                .iter()
                .map(|(c, name, _)| (Some(*c), name.clone()));
            let off = (None, t!("keyboards.file_off").to_string());
            let choices: Vec<_> = choices.chain([off]).collect();
            let chosen = choices.iter().find(|(choice, _)| *choice == route);
            egui::ComboBox::from_id_salt(("midi_file_channel", channel.channel))
                .width(ui.available_width())
                .selected_text(chosen.map_or("", |(_, name)| name))
                .show_ui(ui, |ui| {
                    for (choice, name) in &choices {
                        if ui.selectable_label(*choice == route, name).clicked() {
                            change = Some((channel.channel, *choice));
                        }
                    }
                });
        }
        if let Some((channel, route)) = change {
            if let Err(e) = state.set_file_route(channel, route) {
                state.add_midi_log(format!("ERROR: {}", e));
            }
        }
    }

    /// How loud each of the places is where the pipes were recorded
    fn draw_microphones(&self, ui: &mut egui::Ui) {
        let mut app_state = self.app_state.lock().unwrap();
        let organ = Arc::clone(&app_state.organ);
        if organ.microphones.is_empty() {
            return;
        }
        let pair_count = app_state.output_pair_count;
        ui.horizontal(|ui| {
            ui.label(t!("gui.microphones_label"));
            let levels = app_state.microphone_levels.iter();
            let is_default = levels.eq(organ.microphones.iter().map(|m| &m.default_level));
            let reset = egui::Button::new(t!("web.microphones_reset"));
            if ui.add_enabled(!is_default, reset).clicked() {
                if let Err(e) = app_state.reset_microphone_levels(&self.audio_tx) {
                    app_state.add_midi_log(format!("ERROR: {}", e));
                }
            }
        });
        for (index, microphone) in organ.microphones.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(&microphone.name);
                if pair_count < 2 {
                    return;
                }
                let current = app_state.microphone_pair(index);
                let mut pair = current;
                egui::ComboBox::from_id_salt(("microphone_pair", index))
                    .selected_text(pair_name(pair))
                    .width(60.0)
                    .show_ui(ui, |ui| {
                        for other in 0..pair_count {
                            ui.selectable_value(&mut pair, other, pair_name(other));
                        }
                    });
                if pair != current {
                    if let Err(e) = app_state.set_microphone_pair(index, pair, &self.audio_tx) {
                        app_state.add_midi_log(format!("ERROR: {}", e));
                    }
                }
                if ui.button(t!("web.outputs_test")).clicked() {
                    let _ = self.audio_tx.send(AppMessage::TestOutputPair(pair));
                }
            });
            let mut level = app_state.microphone_levels[index];
            let slider = egui::Slider::new(&mut level, 0..=127)
                .custom_formatter(|level, _| format!("{:.0}%", level / 1.27))
                .custom_parser(|text| {
                    let percent: f64 = text.trim_end_matches('%').trim().parse().ok()?;
                    Some(percent * 1.27)
                });
            if ui.add(slider).changed() {
                if let Err(e) = app_state.set_microphone_level(index, level, &self.audio_tx) {
                    app_state.add_midi_log(format!("ERROR: {}", e));
                }
            }
        }
        ui.add_space(10.0);
    }

    fn draw_swell_pedals(&self, ui: &mut egui::Ui, organ: &Organ) {
        if organ.enclosures.is_empty() {
            return;
        }
        ui.separator();
        let mut app_state = self.app_state.lock().unwrap();
        for index in 0..organ.enclosures.len() {
            ui.label(organ.enclosure_label(index));
            let mut position = app_state.enclosure_positions[index];
            let slider = egui::Slider::new(&mut position, 0..=127).show_value(false);
            if ui.add(slider).changed() {
                if let Err(e) = app_state.set_enclosure_position(index, position, &self.audio_tx) {
                    app_state.add_midi_log(format!("ERROR: {}", e));
                }
            }
        }
    }

    fn draw_couplers(&self, ui: &mut egui::Ui, organ: &Organ) {
        let couplers = organ.list_couplers();
        if couplers.is_empty() {
            return;
        }
        ui.separator();
        ui.heading(t!("gui.couplers_heading"));
        ui.add_space(5.0);

        let mut app_state = self.app_state.lock().unwrap();
        for keyboard in couplers.chunk_by(|a, b| a.0 == b.0) {
            ui.label(organ.keyboard_name(&keyboard[0].1.manual_id));
            ui.horizontal_wrapped(|ui| {
                for (_, coupler) in keyboard {
                    let mut is_on = app_state.active_couplers.contains(&coupler.id_str);
                    let label = organ.coupler_label(coupler);
                    if ui.toggle_value(&mut is_on, label).changed() {
                        if let Err(e) =
                            app_state.set_coupler_active(&coupler.id_str, is_on, &self.audio_tx)
                        {
                            app_state.add_midi_log(format!("ERROR: {}", e));
                        }
                    }
                }
            });
        }
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn draw_stop_list_columns(
        &mut self,
        ui: &mut egui::Ui,
        organ: Arc<Organ>,
        stop_channels: HashMap<usize, BTreeSet<u8>>,
    ) {
        let num_cols = 3;
        let has_keyboards = organ.has_keyboards();
        let stops: Vec<_> = organ.stops.clone();
        let stops_count = stops.len();
        if stops_count == 0 {
            ui.label(t!("gui.no_stops_loaded"));
            return;
        }

        // Theme-aware colors for text and backgrounds
        let visuals = ui.visuals().clone();
        let active_text_color = if visuals.dark_mode {
            egui::Color32::from_rgb(100, 255, 100) // Bright green for dark mode
        } else {
            egui::Color32::from_rgb(0, 120, 0) // Dark forest green for light mode
        };

        // Calculate how many stops go in each column
        let items_per_column = (stops_count + num_cols - 1) / num_cols;

        // Create 3 resizable layout columns
        ui.columns(num_cols, |cols| {
            for (col_idx, ui) in cols.iter_mut().enumerate() {
                // Calculate the range of stops for this specific column
                let start_idx = col_idx * items_per_column;
                let end_idx = (start_idx + items_per_column).min(stops_count);

                if start_idx >= end_idx {
                    continue;
                }

                // Render all stops for this column
                for i in start_idx..end_idx {
                    let is_selected = self.selected_stop_index == Some(i);
                    let active_channels = stop_channels.get(&i).cloned().unwrap_or_default();
                    let is_active = !active_channels.is_empty();
                    let stop = &stops[i];

                    ui.vertical(|ui| {
                        // --- Stop Name ---
                        let mut label_text = egui::RichText::new(&stop.name)
                            .size(18.0)
                            .heading()
                            .strong();

                        if is_active && !is_selected {
                            label_text = label_text.color(active_text_color);
                        }

                        let response = ui
                            .horizontal(|ui| {
                                // Long names would run into the next column
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                                let mut is_on = organ.is_stop_on(stop, &active_channels);
                                if ui.checkbox(&mut is_on, "").changed() {
                                    let mut app_state = self.app_state.lock().unwrap();
                                    if let Err(e) =
                                        app_state.set_stop_active(i, is_on, &self.audio_tx)
                                    {
                                        app_state.add_midi_log(format!("ERROR: {}", e));
                                    }
                                }
                                ui.selectable_label(is_selected, label_text)
                            })
                            .inner;
                        // ... (interaction logic remains the same)
                        if response.clicked() {
                            self.selected_stop_index = Some(i);
                            // User clicked, don't auto-scroll
                            self.selection_changed_by_key = false;
                            self.midi_learn_state.is_open = true;
                            self.midi_learn_state.target = LearnTarget::Stop(i); // Use Enum
                            self.midi_learn_state.target_name = stop.name.clone(); // Use target_name
                            self.midi_learn_state.learning_slot = None;
                        }

                        // Auto-scroll if selection changed by key
                        if is_selected && self.selection_changed_by_key {
                            response.scroll_to_me(Some(egui::Align::Center));
                        }

                        if has_keyboards {
                            return;
                        }
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            let available_width = ui.available_width();
                            let spacing = ui.spacing().item_spacing.x;

                            // We want to fit 16 buttons.
                            // Let's assume a minimum comfortable button width (e.g., 20px) plus spacing.
                            // 16 buttons * 20px + 15 spaces * 4px ≈ 380px.
                            // If we have less than that, we wrap to 2 rows.

                            // Calculate required width for 16 buttons in one row
                            let min_btn_width = 20.0;
                            let required_width_single_row =
                                (16.0 * min_btn_width) + (18.0 * spacing);
                            let is_wide = available_width > (required_width_single_row + 10.0);
                            let buttons_per_row = if is_wide { 16.0 } else { 8.0 };
                            let btn_width = (available_width - ((buttons_per_row - 1.0) * spacing))
                                / buttons_per_row;
                            let btn_size = egui::vec2(btn_width, 20.0);

                            let draw_btn = |ui: &mut egui::Ui, chan: u8| {
                                let is_on = active_channels.contains(&chan);
                                let text = egui::RichText::new((chan + 1).to_string()).strong();

                                // Button will automatically use theme primary colors when .selected(true)
                                if ui
                                    .add_sized(btn_size, egui::Button::new(text).selected(is_on))
                                    .clicked()
                                {
                                    let mut app_state = self.app_state.lock().unwrap();
                                    if let Err(e) =
                                        app_state.toggle_stop_channel(i, chan, &self.audio_tx)
                                    {
                                        app_state.add_midi_log(format!("ERROR: {}", e));
                                    }
                                }
                            };

                            if is_wide {
                                // Wide screen: One single row of 16 buttons (No gap in middle)
                                ui.horizontal(|ui| {
                                    for c in 0..16 {
                                        draw_btn(ui, c);
                                    }
                                });
                            } else {
                                // Narrow screen: Two stacked rows of 8 buttons
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        for c in 0..8 {
                                            draw_btn(ui, c);
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        for c in 8..16 {
                                            draw_btn(ui, c);
                                        }
                                    });
                                });
                            }
                        });
                    });
                    ui.add_space(4.0);
                }
            }
        });

        // Reset the key-scroll flag after drawing
        self.selection_changed_by_key = false;
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn draw_log_and_midi_indicator_panel(
        &mut self,
        ui: &mut egui::Ui,
        midi_log: &std::collections::VecDeque<String>,
        active_notes: &HashMap<u8, Vec<u8>>,
    ) {
        const LOG_WIDTH: f32 = 300.0;
        let visuals = ui.visuals().clone();

        egui::Panel::bottom("bottom_panel")
            .resizable(true)
            .default_size(100.0)
            .show(ui, |ui| {
                let full_rect = ui.available_rect_before_wrap();
                let split_x = (full_rect.left() + LOG_WIDTH).min(full_rect.right());
                let (log_rect, indicator_rect) = full_rect.split_left_right_at_x(split_x);

                // Column 0: Log
                ui.scope_builder(
                    UiBuilder {
                        max_rect: Some(log_rect),
                        ..Default::default()
                    },
                    |ui| {
                        // Use the theme's 'extreme' background for the log area to make it look like a terminal/text box
                        egui::Frame::canvas(ui.style())
                            .fill(visuals.panel_fill)
                            .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .stick_to_bottom(true)
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        for msg in midi_log {
                                            ui.label(egui::RichText::new(msg));
                                        }
                                    });
                            });
                    },
                );

                // MIDI Activity Indicator Area
                ui.scope_builder(
                    UiBuilder {
                        max_rect: Some(indicator_rect),
                        ..Default::default()
                    },
                    |ui| {
                        ui.vertical(|ui| {
                            let keyboards = {
                                let state = self.app_state.lock().unwrap();
                                let is_known = state.organ.has_keyboards();
                                is_known.then(|| state.get_keyboards()).unwrap_or_default()
                            };
                            ui.horizontal(|ui| {
                                ui.heading(t!("gui.midi_activity_heading"));
                                for (channel, name, _) in &keyboards {
                                    ui.colored_label(Self::get_channel_color(*channel), "■");
                                    ui.label(name);
                                }
                            });
                            self.draw_midi_indicator(ui, active_notes, keyboards.is_empty());
                        });
                    },
                );
            });
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn draw_midi_indicator(
        &self,
        ui: &mut egui::Ui,
        active_notes: &HashMap<u8, Vec<u8>>,
        show_channels: bool,
    ) {
        const PIANO_LOW_NOTE: u8 = 21; // A0
        const PIANO_HIGH_NOTE: u8 = 108; // C8
        const BLACK_KEY_MODS: [u8; 5] = [1, 3, 6, 8, 10]; // C#, D#, F#, G#, A#

        let desired_size = egui::vec2(ui.available_width(), 65.0);
        let (response, painter) = ui.allocate_painter(desired_size, egui::Sense::hover());
        let rect = response.rect;

        // Define the area strictly for keys (top 50px)
        let keys_area = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), 50.0));

        let note_range = (PIANO_HIGH_NOTE - PIANO_LOW_NOTE + 1) as f32;
        let key_width = keys_area.width() / note_range;

        for note in PIANO_LOW_NOTE..=PIANO_HIGH_NOTE {
            let note_mod = note % 12;
            let is_black_key = BLACK_KEY_MODS.contains(&note_mod);

            let x_start = egui::remap(
                note as f64,
                PIANO_LOW_NOTE as f64..=(PIANO_HIGH_NOTE + 1) as f64,
                keys_area.left() as f64..=keys_area.right() as f64,
            ) as f32;

            let key_rect =
                egui::Rect::from_x_y_ranges(x_start..=(x_start + key_width), keys_area.y_range());

            // Draw Background
            let base_color = if is_black_key {
                egui::Color32::from_gray(50)
            } else {
                egui::Color32::from_gray(100)
            };

            painter.add(egui::Shape::Rect(egui::epaint::RectShape::new(
                key_rect,
                egui::CornerRadius::ZERO,
                base_color,
                Stroke::new(1.0_f32, egui::Color32::BLACK),
                egui::StrokeKind::Middle,
            )));

            // Draw Active Slices & Channel Numbers
            if let Some(channels) = active_notes.get(&note) {
                let count = channels.len();
                if count > 0 {
                    let slice_height = key_rect.height() / count as f32;

                    for (i, &channel) in channels.iter().enumerate() {
                        let active_color = Self::get_channel_color(channel);

                        let y_start = key_rect.top() + (i as f32 * slice_height);
                        let slice_rect = egui::Rect::from_min_size(
                            egui::pos2(key_rect.left(), y_start),
                            egui::vec2(key_rect.width(), slice_height),
                        );

                        // Draw Color Slice
                        painter.add(egui::Shape::Rect(egui::epaint::RectShape::new(
                            slice_rect,
                            egui::CornerRadius::ZERO,
                            active_color,
                            Stroke::new(0.5_f32, egui::Color32::BLACK),
                            egui::StrokeKind::Middle,
                        )));

                        // Only draw channel number if the slice is tall enough to be readable (> 10px)
                        if show_channels && slice_height > 10.0 {
                            // Calculate contrast color: if background is bright, use black text
                            let brightness = (active_color.r() as u32
                                + active_color.g() as u32
                                + active_color.b() as u32)
                                / 3;
                            let text_color = if brightness > 128 {
                                egui::Color32::BLACK
                            } else {
                                egui::Color32::WHITE
                            };

                            painter.text(
                                slice_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                (channel + 1).to_string(),
                                egui::FontId::proportional(10.0), // Small font to fit key width
                                text_color,
                            );
                        }
                    }
                }
            }

            // Draw Octave Labels below the keys
            if !is_black_key && note_mod == 0 {
                let octave = (note / 12) - 1;
                let note_label = format!("C{}", octave);

                // Position text below the key rect
                let pos = egui::pos2(key_rect.center().x, keys_area.bottom() + 8.0);

                painter.text(
                    pos,
                    egui::Align2::CENTER_CENTER,
                    note_label,
                    egui::FontId::proportional(10.0),
                    egui::Color32::from_gray(180), // Softer gray for labels
                );
            }
        }
    }

    /// Renders a modal window for saving a preset.
    fn draw_preset_save_modal(&mut self, ctx: &egui::Context) {
        if !self.show_preset_save_modal {
            return;
        }

        let mut is_open = self.show_preset_save_modal;
        let slot_display = self.preset_save_slot + 1;

        egui::Window::new(t!("gui.save_preset_title_fmt", num = slot_display))
            .open(&mut is_open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(t!("gui.enter_name_prompt"));

                    let text_edit =
                        egui::TextEdit::singleline(&mut self.preset_save_name).desired_width(250.0);
                    let response = ui.add(text_edit);

                    // Only request focus if the name is empty (fresh open)
                    // (Prevents focus stealing that makes buttons unclickable)
                    if self.preset_save_name.is_empty() && !response.has_focus() {
                        response.request_focus();
                    }

                    // Handle Keys
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.show_preset_save_modal = false;
                    }

                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        if ui.button(t!("gui.btn_cancel")).clicked() {
                            self.show_preset_save_modal = false;
                        }

                        // Check for 'Enter' key OR 'Save' click
                        let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let save_clicked = ui.button(t!("gui.btn_save")).clicked();

                        if save_clicked || enter_pressed {
                            if !self.preset_save_name.is_empty() {
                                self.app_state.lock().unwrap().save_combination(
                                    self.preset_save_slot as u16 + 1,
                                    Some(self.preset_save_name.clone()),
                                );
                                self.show_preset_save_modal = false;
                            }
                        }
                    });
                });
            });

        // Sync the internal state if the user clicked the window's 'X' button
        if !is_open {
            self.show_preset_save_modal = false;
        }
    }

    /// helper function inside impl EguiApp or as a standalone function
    fn get_channel_color(channel: u8) -> egui::Color32 {
        match channel {
            0 => egui::Color32::from_rgb(255, 0, 0),     // Red
            1 => egui::Color32::from_rgb(255, 165, 0),   // Orange
            2 => egui::Color32::from_rgb(255, 255, 0),   // Yellow
            3 => egui::Color32::from_rgb(0, 255, 0),     // Lime Green
            4 => egui::Color32::from_rgb(0, 255, 255),   // Cyan
            5 => egui::Color32::from_rgb(0, 0, 255),     // Blue
            6 => egui::Color32::from_rgb(128, 0, 128),   // Purple
            7 => egui::Color32::from_rgb(255, 0, 255),   // Magenta
            8 => egui::Color32::from_rgb(255, 192, 203), // Pink
            9 => egui::Color32::from_rgb(139, 69, 19),   // Brown
            10..=15 => egui::Color32::from_gray(180),    // Light Gray for higher channels
            _ => egui::Color32::WHITE,                   // Fallback
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_names_with_any_letters() {
        assert_eq!(shorten_file_name("Präludium.mid"), "Präludium.mid");
        let name = "J.S. Bach Präludium und Fuge in Es-Dur BWV 552 (große Fassung).mid";
        assert_eq!(shorten_file_name(name), "J.S. Bach Pr...e Fassung).mid");
        let umlauts = "ä".repeat(40);
        assert_eq!(shorten_file_name(&umlauts).chars().count(), 29);
    }
}
