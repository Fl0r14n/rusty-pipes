use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::PathBuf;

use crate::combinations::ConsoleButton;
use crate::config::MidiEventSpec;
use crate::midi_file::SavedFileRoutes;
use crate::midi_keyboards::{KeyboardInput, KeyboardInputs, PedalInput, PedalInputs};
use crate::organ::Organ;

// Defines how a control (Stop channel or Tremulant) is toggled
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct StopChannelControl {
    pub enable_event: Option<MidiEventSpec>,
    pub disable_event: Option<MidiEventSpec>,
}

/// A button of the combinations with the MIDI event that presses it.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LearnedButton {
    pub button: ConsoleButton,
    pub event: MidiEventSpec,
}

/// Unified action type returned when checking events
#[derive(Debug, PartialEq)]
pub enum ControlAction {
    SetStop {
        index: usize,
        internal_channel: u8,
        active: bool,
    },
    SetTremulant {
        id: String,
        active: bool,
    },
    PressButton(ConsoleButton),
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct MidiControlMap {
    // Map<StopIndex, Map<InternalChannel, Control>>
    pub stops: HashMap<usize, HashMap<u8, StopChannelControl>>,

    // Map<TremulantID, Control>
    #[serde(default)]
    pub tremulants: HashMap<String, StopChannelControl>,

    /// Older versions had 12 presets (0-11), which are now the combinations 1 to 12
    #[serde(default, skip_serializing)]
    presets: HashMap<usize, Option<MidiEventSpec>>,

    #[serde(default)]
    pub buttons: Vec<LearnedButton>,

    #[serde(default)]
    pub keyboards: KeyboardInputs,

    #[serde(default)]
    pub swell_pedals: PedalInputs,

    /// The keyboards chosen for the channels of MIDI files, by the path of the file
    #[serde(default)]
    pub files: BTreeMap<String, SavedFileRoutes>,
}

impl MidiControlMap {
    pub fn new() -> Self {
        Self {
            stops: HashMap::new(),
            tremulants: HashMap::new(),
            presets: HashMap::new(),
            buttons: Vec::new(),
            keyboards: KeyboardInputs::new(),
            swell_pedals: PedalInputs::new(),
            files: BTreeMap::new(),
        }
    }

    pub fn get_file_path(organ_id: &str) -> PathBuf {
        let config_path = confy::get_configuration_file_path("rusty-pipes", "settings")
            .expect("Could not get configuration file path");
        let parent = config_path.parent().expect("Could not get config parent");
        parent.join(format!("{}.midi.json", organ_id))
    }

    /// Older versions used the name of the organ instead of its ID, and another
    /// extension. That one isn't written anymore, because an ID can only differ
    /// from a name by its case, which some file systems ignore.
    pub fn load(organ_id: &str, organ_name: &str) -> Self {
        let mut path = Self::get_file_path(organ_id);
        if !path.exists() {
            let safe_name: String = organ_name
                .chars()
                .map(|x| if x.is_alphanumeric() { x } else { '_' })
                .collect();
            path.set_file_name(format!("{}.midi_map.json", safe_name));
        }
        if path.exists() {
            if let Ok(file) = File::open(&path) {
                let reader = BufReader::new(file);
                if let Ok(map) = serde_json::from_reader::<_, Self>(reader) {
                    return map.move_presets_to_buttons();
                }
            }
        }
        Self::new()
    }

    pub fn save(&self, organ_id: &str) -> Result<()> {
        let path = Self::get_file_path(organ_id);
        let file = File::create(path)?;
        let writer = BufWriter::new(file);
        serde_json::to_writer_pretty(writer, self)?;
        Ok(())
    }

    /// Older versions could learn a stop for any channel. It now has one control, for its
    /// own keyboard.
    pub fn move_stops_to_keyboards(&mut self, organ: &Organ) {
        for (&index, controls) in &mut self.stops {
            if controls.is_empty() || index >= organ.stops.len() {
                continue;
            }
            if !organ.has_keyboards() {
                continue;
            }
            let playable = organ.list_stop_channels(index);
            let own = playable[0];
            let mut channels: Vec<u8> = controls.keys().copied().collect();
            channels.retain(|channel| *channel == own || !playable.contains(channel));
            channels.sort_by_key(|&channel| (channel != own, channel));
            let mut kept = StopChannelControl::default();
            for channel in channels {
                let Some(control) = controls.remove(&channel) else {
                    continue;
                };
                for (slot, event) in [
                    (&mut kept.enable_event, control.enable_event),
                    (&mut kept.disable_event, control.disable_event),
                ] {
                    match (&slot, event) {
                        (None, event) => *slot = event,
                        (Some(used), Some(event)) if *used != event => {
                            log::warn!("Stop {} no longer listens to {}", index, event)
                        }
                        _ => {}
                    }
                }
            }
            controls.insert(own, kept);
        }
    }

    /// Forgets everything that belongs to a keyboard.
    pub fn remove_keyboard(&mut self, internal_channel: u8, keyboard_id: &str) {
        for controls in self.stops.values_mut() {
            controls.remove(&internal_channel);
        }
        self.buttons.retain(|learned| {
            !matches!(&learned.button, ConsoleButton::Divisional { keyboard, .. } if keyboard == keyboard_id)
        });
        self.keyboards.remove(&internal_channel);
        for route in self
            .files
            .values_mut()
            .flat_map(|routes| routes.values_mut())
        {
            *route = route.filter(|&channel| channel != internal_channel);
        }
    }

    pub fn learn_stop(
        &mut self,
        stop_index: usize,
        internal_channel: u8,
        event: MidiEventSpec,
        is_enable_action: bool,
    ) {
        let stop_entry = self.stops.entry(stop_index).or_default();
        let ch_entry = stop_entry.entry(internal_channel).or_default();

        if is_enable_action {
            ch_entry.enable_event = Some(event);
        } else {
            ch_entry.disable_event = Some(event);
        }
    }

    pub fn learn_tremulant(
        &mut self,
        trem_id: String,
        event: MidiEventSpec,
        is_enable_action: bool,
    ) {
        let entry = self.tremulants.entry(trem_id).or_default();
        if is_enable_action {
            entry.enable_event = Some(event);
        } else {
            entry.disable_event = Some(event);
        }
    }

    fn move_presets_to_buttons(mut self) -> Self {
        for (slot, event) in std::mem::take(&mut self.presets) {
            if let Some(event) = event {
                self.learn_button(
                    ConsoleButton::Number {
                        number: slot as u16 + 1,
                    },
                    event,
                );
            }
        }
        self
    }

    pub fn learn_button(&mut self, button: ConsoleButton, event: MidiEventSpec) {
        self.clear_button(&button);
        self.buttons.retain(|learned| learned.event != event);
        self.buttons.push(LearnedButton { button, event });
    }

    pub fn clear_button(&mut self, button: &ConsoleButton) {
        self.buttons.retain(|learned| learned.button != *button);
    }

    pub fn find_button_event(&self, button: &ConsoleButton) -> Option<&MidiEventSpec> {
        let mut buttons = self.buttons.iter();
        Some(&buttons.find(|learned| learned.button == *button)?.event)
    }

    /// An input can only play one keyboard, so it's taken away from any other one.
    /// A pedal only moves the enclosure it was assigned to last.
    pub fn learn_swell_pedal(&mut self, enclosure_id: String, input: PedalInput) {
        self.swell_pedals.retain(|_, assigned| *assigned != input);
        self.swell_pedals.insert(enclosure_id, input);
    }

    pub fn learn_keyboard(&mut self, internal_channel: u8, input: KeyboardInput) {
        self.keyboards.retain(|_, assigned| *assigned != input);
        self.keyboards.insert(internal_channel, input);
    }

    pub fn clear_stop(&mut self, stop_index: usize, internal_channel: u8) {
        if let Some(stop_entry) = self.stops.get_mut(&stop_index) {
            stop_entry.remove(&internal_channel);
        }
    }

    pub fn clear_tremulant(&mut self, trem_id: &str) {
        self.tremulants.remove(trem_id);
    }

    pub fn clear_keyboard(&mut self, internal_channel: u8) {
        self.keyboards.remove(&internal_channel);
    }

    /// Checks incoming MIDI against the map and returns a list of actions to take.
    pub fn check_event(&self, incoming: &MidiEventSpec) -> Vec<ControlAction> {
        let mut actions = Vec::new();

        // Check Stops
        for (stop_idx, channel_map) in &self.stops {
            for (internal_channel, control) in channel_map {
                if let Some(trigger) = &control.enable_event {
                    if trigger == incoming {
                        actions.push(ControlAction::SetStop {
                            index: *stop_idx,
                            internal_channel: *internal_channel,
                            active: true,
                        });
                    }
                }
                if let Some(trigger) = &control.disable_event {
                    if trigger == incoming {
                        actions.push(ControlAction::SetStop {
                            index: *stop_idx,
                            internal_channel: *internal_channel,
                            active: false,
                        });
                    }
                }
            }
        }

        // Check Tremulants
        for (trem_id, control) in &self.tremulants {
            if let Some(trigger) = &control.enable_event {
                if trigger == incoming {
                    actions.push(ControlAction::SetTremulant {
                        id: trem_id.clone(),
                        active: true,
                    });
                }
            }
            if let Some(trigger) = &control.disable_event {
                if trigger == incoming {
                    actions.push(ControlAction::SetTremulant {
                        id: trem_id.clone(),
                        active: false,
                    });
                }
            }
        }

        let buttons = self.buttons.iter();
        let pressed = buttons.filter(|learned| learned.event == *incoming);
        actions.extend(pressed.map(|learned| ControlAction::PressButton(learned.button.clone())));

        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_preset_triggers_call_combinations() {
        let json = r#"{"stops":{},"presets":{"2":{"Note":{"channel":0,"note":36,"is_note_off":false}},"5":null}}"#;
        let map: MidiControlMap = serde_json::from_str(json).unwrap();
        let map = map.move_presets_to_buttons();
        let event = MidiEventSpec::Note {
            channel: 0,
            note: 36,
            is_note_off: false,
        };
        let actions = map.check_event(&event);
        let [ControlAction::PressButton(button)] = actions.as_slice() else {
            panic!("One button should be pressed");
        };
        assert_eq!(*button, ConsoleButton::Number { number: 3 });
        assert_eq!(map.buttons.len(), 1);
    }

    #[test]
    fn learned_stops_move_to_their_keyboards_completely() {
        let manual = |id: &str| crate::organ::Manual {
            id_str: id.to_string(),
            is_pedal: id == "0",
            ..Default::default()
        };
        let stop = |manual_id: Option<&str>| crate::organ::Stop {
            manual_id: manual_id.map(str::to_string),
            ..Default::default()
        };
        let organ = Organ {
            manuals: vec![manual("0"), manual("1"), manual("2")],
            stops: vec![stop(Some("2")), stop(None)],
            ..Default::default()
        };
        let event = |note| {
            Some(MidiEventSpec::Note {
                channel: 0,
                note,
                is_note_off: false,
            })
        };
        let mut map = MidiControlMap::default();
        let control = |enable_event, disable_event| StopChannelControl {
            enable_event,
            disable_event,
        };
        map.stops.insert(
            0,
            HashMap::from([
                (2, control(event(1), None)),
                (0, control(event(2), event(3))),
            ]),
        );
        map.stops
            .insert(1, HashMap::from([(5, control(event(4), None))]));
        map.move_stops_to_keyboards(&organ);

        assert_eq!(map.stops[&0].len(), 1);
        assert_eq!(map.stops[&0][&2].enable_event, event(1));
        assert_eq!(map.stops[&0][&2].disable_event, event(3));
        // A stop without a keyboard belongs to the first manual, as in the learn window
        assert_eq!(map.stops[&1].keys().collect::<Vec<_>>(), [&1]);
    }
}
