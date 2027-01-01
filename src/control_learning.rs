use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use rust_i18n::t;
use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    app::{AppMessage, WsMessage},
    app_state::AppState,
    combinations::{ConsoleButton, preset_button},
    config::{MidiEventSpec, load_organ_library},
    input::KeyRefusal,
    midi_control::Control,
};

const LEARN_TIMEOUT: Duration = Duration::from_secs(30);

/// What can press a control: a button on a MIDI device or a key of the computer.
#[derive(Debug, Clone, PartialEq)]
pub enum ControlInput {
    Event(MidiEventSpec),
    Key(egui::Key),
}

impl ControlInput {
    fn describe(&self) -> String {
        match self {
            Self::Event(event) => event.describe(),
            Self::Key(key) => key.name().to_string(),
        }
    }
}

/// A control that waits for the input that will press it.
#[derive(Debug)]
pub struct ControlLearning {
    control: Control,
    started_at: Instant,
    /// Presses other controls already, so the player has to confirm it
    conflict: Option<ControlInput>,
}

#[derive(Serialize, ToSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LearningState {
    Waiting,
    Learned,
    /// The input is used already, and is only taken after a confirmation
    Conflict,
    /// The input can't be used, another one is still waited for
    Refused,
    TimedOut,
    Cancelled,
}

impl AppState {
    /// Returns the control as it is saved, or nothing if the organ doesn't have it.
    pub fn resolve_control(&self, control: Control) -> Option<Control> {
        let is_known = match &control {
            Control::Stop { index, channel } => {
                *index < self.organ.stops.len() && *channel < 16 // Number of MIDI channels
            }
            Control::Tremulant { id } => self.organ.tremulants.contains_key(id),
            Control::Button {
                button: ConsoleButton::Coupler { id },
            } => self.organ.couplers.iter().any(|c| c.id_str == *id),
            Control::Button { .. } => true,
        };
        is_known.then(|| match control {
            Control::Stop { index, channel } => Control::Stop {
                index,
                channel: self.find_playable_channel(index, channel),
            },
            other => other,
        })
    }

    pub fn start_control_learning(&mut self, control: Control) {
        if self.web_learn_session.take().is_some() {
            self.ws_broadcast(WsMessage::MidiLearn {
                state: "idle".into(),
                target_name: None,
                event_description: None,
            });
        }
        self.report_learning(&control, LearningState::Waiting, None, None);
        self.control_learning = Some(ControlLearning {
            control,
            started_at: Instant::now(),
            conflict: None,
        });
    }

    /// Other web pages can learn something else in the meantime, which has to go on.
    pub fn cancel_learning_of(&mut self, control: &Control) {
        let learning = self.control_learning.as_ref();
        if learning.is_some_and(|learning| learning.control == *control) {
            self.cancel_control_learning();
        }
    }

    pub fn is_learning_control(&self) -> bool {
        self.control_learning.is_some()
    }

    pub fn cancel_control_learning(&mut self) {
        if let Some(learning) = self.control_learning.take() {
            self.report_learning(&learning.control, LearningState::Cancelled, None, None);
        }
    }

    pub fn expire_control_learning(&mut self) {
        let is_over = |l: &mut ControlLearning| l.started_at.elapsed() > LEARN_TIMEOUT;
        if let Some(learning) = self.control_learning.take_if(is_over) {
            self.report_learning(&learning.control, LearningState::TimedOut, None, None);
        }
    }

    /// Returns true if the event was pressed for a control that is being learned. Then it
    /// must not do anything else.
    pub fn learn_control_event(&mut self, event: &MidiEventSpec) -> bool {
        let learning = self.control_learning.as_ref();
        let is_waiting = learning.is_some_and(|learning| learning.conflict.is_none());
        if !is_waiting || event.is_release() {
            return false;
        }
        self.learn_input(ControlInput::Event(event.clone()));
        true
    }

    /// Takes a key for the control that is being learned, by its name.
    pub fn learn_control_key(&mut self, name: &str) -> Result<()> {
        ensure!(self.is_learning_control(), "Nothing is being learned");
        match egui::Key::from_name(name) {
            Some(key) => self.learn_input(ControlInput::Key(key)),
            None => self.refuse(
                name.to_string(),
                t!("web.learn_refused_unknown").to_string(),
            ),
        }
        Ok(())
    }

    /// Takes the input although it pressed something else until now.
    pub fn confirm_control_learning(&mut self) -> Result<()> {
        let learning = self.control_learning.as_mut();
        let input = learning.and_then(|learning| learning.conflict.take());
        let input = input.ok_or_else(|| anyhow::anyhow!("There is nothing to confirm"))?;
        self.save_input(input);
        Ok(())
    }

    fn learn_input(&mut self, input: ControlInput) {
        let description = input.describe();
        if let Some(reason) = self.find_refusal(&input) {
            self.refuse(description, reason);
            return;
        }
        let used_by = self.describe_users(&input);
        let Some(learning) = &mut self.control_learning else {
            return;
        };
        if used_by.is_empty() {
            self.save_input(input);
            return;
        }
        learning.conflict = Some(input);
        learning.started_at = Instant::now();
        let control = learning.control.clone();
        let used_by = used_by.join(", ");
        let state = LearningState::Conflict;
        self.report_learning(&control, state, Some(description), Some(used_by));
    }

    fn refuse(&self, input: String, reason: String) {
        if let Some(learning) = &self.control_learning {
            let state = LearningState::Refused;
            self.report_learning(&learning.control, state, Some(input), Some(reason));
        }
    }

    fn save_input(&mut self, input: ControlInput) {
        let Some(ControlLearning { control, .. }) = self.control_learning.take() else {
            return;
        };
        let description = input.describe();
        let name = self.describe_control(&control);
        let learned = control.clone();
        match input {
            ControlInput::Event(event) => self.midi_control_map.learn_event(learned, event),
            ControlInput::Key(key) => self.midi_control_map.learn_key(learned, key.name()),
        }
        self.save_controls();
        self.add_midi_log(format!("{} -> {}", description, name));
        self.report_learning(&control, LearningState::Learned, Some(description), None);
    }

    /// Why an input can't be used at all.
    fn find_refusal(&self, input: &ControlInput) -> Option<String> {
        match input {
            ControlInput::Event(event) => {
                let library = load_organ_library().ok()?;
                let mut organs = library.organs.into_iter().filter(|o| o.id != self.organ_id);
                let organ = organs.find(|o| o.activation_trigger.as_ref() == Some(event))?;
                let event = event.describe();
                let reason = t!(
                    "web.learn_refused_organ_fmt",
                    event = event,
                    name = organ.name
                );
                Some(reason.to_string())
            }
            ControlInput::Key(key) => {
                let name = key.name();
                let reason = match self.keyboard_layout.check_learnable(*key).err()? {
                    KeyRefusal::PlaysNote => t!("web.learn_refused_note_fmt", key = name),
                    KeyRefusal::IsFixed => t!("web.learn_refused_fixed_fmt", key = name),
                };
                Some(reason.to_string())
            }
        }
    }

    /// The names of the other controls that the input presses.
    fn describe_users(&self, input: &ControlInput) -> Vec<String> {
        let map = &self.midi_control_map;
        let mut users = match input {
            ControlInput::Event(event) => map.list_controls_of_event(event),
            ControlInput::Key(key) => match map.find_control_of_key(key.name()) {
                Some(control) => vec![control.clone()],
                None => find_preset_slot(*key)
                    .filter(|slot| self.is_combination_used(*slot as u16 + 1))
                    .map(preset_control)
                    .into_iter()
                    .collect(),
            },
        };
        let learning = self.control_learning.as_ref();
        users.retain(|user| learning.is_none_or(|learning| learning.control != *user));
        users
            .iter()
            .map(|user| self.describe_control(user))
            .collect()
    }

    /// Something is saved there, or the console has a button for it.
    fn is_combination_used(&self, number: u16) -> bool {
        let is_saved = self.combinations.numbered.contains_key(&number);
        is_saved || usize::from(number) <= self.count_generals()
    }

    fn count_generals(&self) -> usize {
        let count = self.combinations.general_count;
        count.map_or(self.organ.general_labels.len(), usize::from)
    }

    pub fn describe_control(&self, control: &Control) -> String {
        let organ = &self.organ;
        match control {
            Control::Stop { index, channel } => {
                let name = organ
                    .stops
                    .get(*index)
                    .map_or("?", |stop| stop.name.as_str());
                let manual = organ.manuals.get(*channel as usize);
                match manual.filter(|_| organ.has_keyboards()) {
                    Some(manual) => format!("{} ({})", name, organ.keyboard_name(&manual.id_str)),
                    None => {
                        let channel = t!("midi_learn.channel_fmt", num = channel + 1);
                        format!("{} ({})", name, channel)
                    }
                }
            }
            Control::Tremulant { id } => {
                let tremulant = organ.tremulants.get(id);
                let name = tremulant.map(|t| t.name.clone());
                name.filter(|name| !name.is_empty()).unwrap_or(id.clone())
            }
            Control::Button { button } => self.describe_button(button),
        }
    }

    fn describe_button(&self, button: &ConsoleButton) -> String {
        match button {
            ConsoleButton::Set => t!("web.combination_set").to_string(),
            ConsoleButton::Previous => t!("web.combination_previous").to_string(),
            ConsoleButton::Next => t!("web.combination_next").to_string(),
            ConsoleButton::Cancel => t!("web.combination_cancel").to_string(),
            ConsoleButton::Number { number } => {
                let labels = &self.organ.general_labels;
                let index = usize::from(*number).saturating_sub(1);
                if index < self.count_generals() {
                    let label = labels.get(index).cloned();
                    let label = label.unwrap_or_else(|| number.to_string());
                    format!("{}: {}", t!("web.generals"), label)
                } else {
                    format!("{}: {}", t!("web.combinations_title"), button)
                }
            }
            ConsoleButton::Divisional { keyboard, number } => {
                format!("{}: {}", self.organ.keyboard_name(keyboard), number)
            }
            ConsoleButton::Coupler { id } => {
                let coupler = self.organ.couplers.iter().find(|c| c.id_str == *id);
                coupler.map_or(id.clone(), |coupler| coupler.name.clone())
            }
            ConsoleButton::Backspace | ConsoleButton::Digit { .. } => button.to_string(),
        }
    }

    /// Switches a stop, coupler or tremulant to the other state, or presses a button.
    pub fn press_control(&mut self, control: Control, audio_tx: &Sender<AppMessage>) -> Result<()> {
        match control {
            Control::Stop { index, channel } => self.toggle_stop_channel(index, channel, audio_tx),
            Control::Tremulant { id } => {
                let active = !self.active_tremulants.contains(&id);
                self.set_tremulant_active(id, active, audio_tx);
                Ok(())
            }
            Control::Button { button } => self.press_button(button, audio_tx),
        }
    }

    /// Presses what was learned for a key. The function keys call the first combinations if
    /// nothing was.
    pub fn press_key(&mut self, key: egui::Key, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let learned = self
            .midi_control_map
            .find_control_of_key(key.name())
            .cloned();
        let control = learned.or_else(|| find_preset_slot(key).map(preset_control));
        control.map_or(Ok(()), |control| self.press_control(control, audio_tx))
    }

    /// Saves what the MIDI events and keys do.
    pub fn save_controls(&mut self) {
        if let Err(e) = self.midi_control_map.save(&self.organ_id) {
            log::error!("Failed to save the learned controls: {}", e);
        }
        self.ws_broadcast(WsMessage::ControlsChanged);
    }

    fn report_learning(
        &self,
        control: &Control,
        state: LearningState,
        input: Option<String>,
        detail: Option<String>,
    ) {
        self.ws_broadcast(WsMessage::ControlLearning {
            control: control.clone(),
            state,
            input,
            detail,
        });
    }
}

/// Tells when a controller is pressed like a button.
#[derive(Debug, Default)]
pub struct ControllerButtons {
    /// By channel and controller
    last_values: HashMap<(u8, u8), u8>,
}

impl ControllerButtons {
    /// A button sends a high value when it is pressed, and most send a low one afterwards. A
    /// pedal sends many values, but only passes the middle once.
    pub fn is_pressed(&mut self, channel: u8, controller: u8, value: u8) -> bool {
        let before = self.last_values.insert((channel, controller), value);
        value >= 64 && before.is_none_or(|before| before < 64 || before == value)
    }
}

pub const PRESET_KEYS: [egui::Key; 12] = [
    egui::Key::F1,
    egui::Key::F2,
    egui::Key::F3,
    egui::Key::F4,
    egui::Key::F5,
    egui::Key::F6,
    egui::Key::F7,
    egui::Key::F8,
    egui::Key::F9,
    egui::Key::F10,
    egui::Key::F11,
    egui::Key::F12,
];

/// The combination that a function key calls if nothing else was learned for it.
pub fn find_preset_slot(key: egui::Key) -> Option<usize> {
    PRESET_KEYS.iter().position(|&other| other == key)
}

fn preset_control(slot: usize) -> Control {
    Control::Button {
        button: preset_button(slot),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pedal_presses_only_once_on_its_way() {
        let mut buttons = ControllerButtons::default();
        let mut press = |value| buttons.is_pressed(0, 80, value);
        let pressed: Vec<u8> = [10, 60, 70, 90, 127, 100, 50, 0, 64]
            .into_iter()
            .filter(|&value| press(value))
            .collect();
        assert_eq!(pressed, [70, 64]);
    }

    #[test]
    fn a_button_that_is_never_let_go_can_be_pressed_again() {
        let mut buttons = ControllerButtons::default();
        assert!(buttons.is_pressed(0, 80, 127));
        assert!(buttons.is_pressed(0, 80, 127));
        assert!(!buttons.is_pressed(0, 80, 0));
    }
}
