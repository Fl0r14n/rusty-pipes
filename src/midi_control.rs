use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::PathBuf;
use utoipa::ToSchema;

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

impl StopChannelControl {
    /// One event for both can only mean the other state.
    fn is_toggled_by(&self, event: &MidiEventSpec) -> bool {
        self.enable_event.as_ref() == Some(event) && self.disable_event.as_ref() == Some(event)
    }
}

/// A button of the combinations with the MIDI event that presses it.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LearnedButton {
    pub button: ConsoleButton,
    pub event: MidiEventSpec,
}

/// Something on the console that a MIDI event or a key can switch or press.
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Control {
    /// A stop, for the keyboard with this channel
    Stop {
        index: usize,
        channel: u8,
    },
    Tremulant {
        id: String,
    },
    Button {
        button: ConsoleButton,
    },
}

/// A control with the key of the computer that presses it.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LearnedKey {
    pub control: Control,
    pub key: String,
}

/// Everything that presses a control.
#[derive(Clone, Debug, PartialEq)]
pub struct LearnedControl {
    pub control: Control,
    /// Two if one switches it on and the other one off
    pub events: Vec<MidiEventSpec>,
    pub key: Option<String>,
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
    /// Switches it to the other state
    Toggle(Control),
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
    pub keys: Vec<LearnedKey>,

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
            keys: Vec::new(),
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
        self.keys.retain(|learned| match &learned.control {
            Control::Stop { channel, .. } => *channel != internal_channel,
            Control::Button {
                button: ConsoleButton::Divisional { keyboard, .. },
            } => keyboard != keyboard_id,
            _ => true,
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

    /// Forgets the stops that an added manual can't play any more.
    pub fn retain_stops_of(&mut self, internal_channel: u8, stops: &BTreeSet<usize>) {
        for (index, controls) in &mut self.stops {
            if !stops.contains(index) {
                controls.remove(&internal_channel);
            }
        }
        self.keys.retain(|learned| match &learned.control {
            Control::Stop { index, channel } => {
                *channel != internal_channel || stops.contains(index)
            }
            _ => true,
        });
    }

    /// Lists all controls that something was learned for.
    pub fn list_controls(&self) -> Vec<LearnedControl> {
        let stops = self.stops.iter().flat_map(|(&index, controls)| {
            let channels = controls.keys();
            channels.map(move |&channel| Control::Stop { index, channel })
        });
        let tremulants = self.tremulants.keys();
        let tremulants = tremulants.map(|id| Control::Tremulant { id: id.clone() });
        let buttons = self.buttons.iter().map(|learned| Control::Button {
            button: learned.button.clone(),
        });
        let mut controls: Vec<Control> = stops.chain(tremulants).chain(buttons).collect();
        for learned in &self.keys {
            if !controls.contains(&learned.control) {
                controls.push(learned.control.clone());
            }
        }
        let learned = controls.into_iter().map(|control| LearnedControl {
            events: self.list_events(&control),
            key: self.find_key(&control).map(str::to_string),
            control,
        });
        learned
            .filter(|learned| !learned.events.is_empty() || learned.key.is_some())
            .collect()
    }

    fn list_events(&self, control: &Control) -> Vec<MidiEventSpec> {
        let pair = match control {
            Control::Stop { index, channel } => self.stops.get(index).and_then(|c| c.get(channel)),
            Control::Tremulant { id } => self.tremulants.get(id),
            Control::Button { button } => {
                return self
                    .find_button_event(button)
                    .cloned()
                    .into_iter()
                    .collect();
            }
        };
        let Some(pair) = pair else {
            return Vec::new();
        };
        let mut events: Vec<_> = [&pair.enable_event, &pair.disable_event]
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        events.dedup();
        events
    }

    fn find_key(&self, control: &Control) -> Option<&str> {
        let mut keys = self.keys.iter();
        Some(&keys.find(|learned| learned.control == *control)?.key)
    }

    pub fn find_control_of_key(&self, key: &str) -> Option<&Control> {
        let mut keys = self.keys.iter();
        Some(&keys.find(|learned| learned.key == key)?.control)
    }

    pub fn list_controls_of_event(&self, event: &MidiEventSpec) -> Vec<Control> {
        let controls = self.list_controls().into_iter();
        controls
            .filter(|learned| learned.events.iter().any(|e| e.is_same_button(event)))
            .map(|learned| learned.control)
            .collect()
    }

    /// Lets the event press this control and nothing else.
    pub fn learn_event(&mut self, control: Control, event: MidiEventSpec) {
        let stops = self.stops.values_mut().flat_map(HashMap::values_mut);
        for pair in stops.chain(self.tremulants.values_mut()) {
            for slot in [&mut pair.enable_event, &mut pair.disable_event] {
                if slot.as_ref().is_some_and(|e| e.is_same_button(&event)) {
                    *slot = None;
                }
            }
        }
        self.buttons
            .retain(|learned| !learned.event.is_same_button(&event));

        let pair = match control {
            Control::Stop { index, channel } => self
                .stops
                .entry(index)
                .or_default()
                .entry(channel)
                .or_default(),
            Control::Tremulant { id } => self.tremulants.entry(id).or_default(),
            Control::Button { button } => return self.learn_button(button, event),
        };
        // The same event for both switches to the other state
        pair.enable_event = Some(event.clone());
        pair.disable_event = Some(event);
    }

    /// Lets the key press this control and nothing else.
    pub fn learn_key(&mut self, control: Control, key: &str) {
        self.clear_key(&control);
        self.keys.retain(|learned| learned.key != key);
        let key = key.to_string();
        self.keys.push(LearnedKey { control, key });
    }

    pub fn clear_events(&mut self, control: &Control) {
        match control {
            Control::Stop { index, channel } => self.clear_stop(*index, *channel),
            Control::Tremulant { id } => self.clear_tremulant(id),
            Control::Button { button } => self.clear_button(button),
        }
    }

    pub fn clear_key(&mut self, control: &Control) {
        self.keys.retain(|learned| learned.control != *control);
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
                if control.is_toggled_by(incoming) {
                    actions.push(ControlAction::Toggle(Control::Stop {
                        index: *stop_idx,
                        channel: *internal_channel,
                    }));
                    continue;
                }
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
            if control.is_toggled_by(incoming) {
                actions.push(ControlAction::Toggle(Control::Tremulant {
                    id: trem_id.clone(),
                }));
                continue;
            }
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

    fn note(note: u8) -> MidiEventSpec {
        MidiEventSpec::Note {
            channel: 0,
            note,
            is_note_off: false,
        }
    }

    #[test]
    fn a_learned_event_switches_a_stop_to_the_other_state() {
        let mut map = MidiControlMap::default();
        let stop = Control::Stop {
            index: 3,
            channel: 1,
        };
        map.learn_event(stop.clone(), note(36));
        let actions = map.check_event(&note(36));
        assert_eq!(actions, [ControlAction::Toggle(stop.clone())]);
        assert_eq!(map.list_controls()[0].events, [note(36)]);
    }

    #[test]
    fn separate_events_still_switch_a_stop_on_and_off() {
        let mut map = MidiControlMap::default();
        map.learn_stop(3, 1, note(36), true);
        map.learn_stop(3, 1, note(37), false);
        let set = |active| ControlAction::SetStop {
            index: 3,
            internal_channel: 1,
            active,
        };
        assert_eq!(map.check_event(&note(36)), [set(true)]);
        assert_eq!(map.check_event(&note(37)), [set(false)]);
        assert_eq!(map.list_controls()[0].events, [note(36), note(37)]);
    }

    #[test]
    fn an_input_only_presses_what_it_was_learned_for_last() {
        let mut map = MidiControlMap::default();
        let stop = Control::Stop {
            index: 3,
            channel: 1,
        };
        let button = Control::Button {
            button: ConsoleButton::Set,
        };
        map.learn_event(stop.clone(), note(36));
        map.learn_key(stop.clone(), "F1");
        map.learn_event(button.clone(), note(36));
        map.learn_key(button.clone(), "F1");
        assert_eq!(map.list_controls_of_event(&note(36)), [button.clone()]);
        assert_eq!(map.find_control_of_key("F1"), Some(&button));
        assert_eq!(map.list_controls().len(), 1);

        map.clear_events(&button);
        assert_eq!(map.list_controls()[0].key.as_deref(), Some("F1"));
        map.clear_key(&button);
        assert!(map.list_controls().is_empty());
    }

    #[test]
    fn letting_a_button_go_does_nothing_for_the_stop_that_had_it_before() {
        let release = MidiEventSpec::Note {
            channel: 0,
            note: 36,
            is_note_off: true,
        };
        let mut map = MidiControlMap::default();
        map.learn_stop(3, 1, note(36), true);
        map.learn_stop(3, 1, release.clone(), false);
        map.learn_stop(4, 1, release.clone(), false);
        assert_eq!(map.list_controls_of_event(&note(36)).len(), 2);
        let stop = Control::Stop {
            index: 5,
            channel: 1,
        };
        map.learn_event(stop.clone(), note(36));
        assert_eq!(map.check_event(&release), []);
        assert_eq!(map.list_controls_of_event(&note(36)), [stop]);
    }

    #[test]
    fn keys_of_a_removed_manual_are_forgotten() {
        let mut map = MidiControlMap::default();
        let stop = |index| Control::Stop { index, channel: 5 };
        map.learn_key(stop(1), "F1");
        map.learn_key(stop(2), "F2");
        map.retain_stops_of(5, &BTreeSet::from([2]));
        assert_eq!(map.keys.len(), 1);
        map.remove_keyboard(5, "added");
        assert!(map.keys.is_empty());
    }
}
