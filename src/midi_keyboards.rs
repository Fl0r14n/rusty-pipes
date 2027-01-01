use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::config::stable_midi_name;

/// Where the notes of a real keyboard come from. The channel is the one the
/// device sends, because several keyboards of a console often share one device
/// and only differ in their channel.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct KeyboardInput {
    pub device: String,
    pub channel: u8,
}

impl KeyboardInput {
    pub fn new(port_name: &str, channel: u8) -> Self {
        Self {
            device: stable_midi_name(port_name).to_string(),
            channel,
        }
    }

    fn matches(&self, device: &str, channel: u8) -> bool {
        self.channel == channel && self.device == device
    }
}

/// The assigned input of each keyboard, by the internal channel it plays.
pub type KeyboardInputs = BTreeMap<u8, KeyboardInput>;

/// Where the position of a real swell pedal comes from.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PedalInput {
    pub device: String,
    pub channel: u8,
    pub controller: u8,
}

/// The assigned input of each swell pedal, by the ID of its enclosure.
pub type PedalInputs = BTreeMap<String, PedalInput>;

/// Shared with the MIDI input callbacks, which look up every message here.
#[derive(Default)]
pub struct KeyboardRouter {
    inputs: KeyboardInputs,
    last_key: Option<(KeyboardInput, Instant)>,
    pedals: Vec<(usize, PedalInput)>,
    last_pedal: Option<(PedalInput, Instant)>,
    default_channel: Option<u8>,
}

pub type SharedKeyboardRouter = Arc<Mutex<KeyboardRouter>>;

impl KeyboardRouter {
    pub fn set_inputs(&mut self, inputs: KeyboardInputs) {
        self.inputs = inputs;
    }

    /// The internal channel of inputs that aren't assigned, if their device has no mapping.
    pub fn set_default_channel(&mut self, channel: Option<u8>) {
        self.default_channel = channel;
    }

    pub fn get_default_channel(&self) -> Option<u8> {
        self.default_channel
    }

    /// Each pedal with the index of its enclosure.
    pub fn set_pedals(&mut self, pedals: Vec<(usize, PedalInput)>) {
        self.pedals = pedals;
    }

    /// Remembers the pedal and returns the index of the enclosure it is assigned to.
    pub fn pedal_moved(&mut self, device: &str, channel: u8, controller: u8) -> Option<usize> {
        // Bank and parameter numbers, the fine halves of other controllers and channel
        // modes aren't pedals
        if matches!(controller, 0 | 6 | 32..=63 | 98..=101 | 120..) {
            return None;
        }
        let input = PedalInput {
            device: stable_midi_name(device).to_string(),
            channel,
            controller,
        };
        let pedal = self.pedals.iter().find(|(_, pedal)| *pedal == input);
        let index = pedal.map(|(index, _)| *index);
        self.last_pedal = Some((input, Instant::now()));
        index
    }

    /// Exact pedals send the fine half of their position with another controller.
    pub fn is_fine_half(&self, device: &str, channel: u8, controller: u8) -> bool {
        let device = stable_midi_name(device);
        let mut pedals = self.pedals.iter().map(|(_, pedal)| pedal);
        pedals.any(|pedal| {
            pedal.device == device
                && pedal.channel == channel
                && pedal.controller < 32
                && pedal.controller + 32 == controller
        })
    }

    /// Returns the pedal that was moved last, if that was after `since`.
    pub fn get_pedal_moved_after(&self, since: Instant) -> Option<PedalInput> {
        self.last_pedal
            .as_ref()
            .filter(|(_, time)| *time > since)
            .map(|(input, _)| input.clone())
    }

    /// Returns the internal channel an input is assigned to. `device` is the
    /// name without the port number.
    pub fn get_channel(&self, device: &str, channel: u8) -> Option<u8> {
        self.inputs
            .iter()
            .find(|(_, input)| input.matches(device, channel))
            .map(|(&internal_channel, _)| internal_channel)
    }

    pub fn key_pressed(&mut self, device: &str, channel: u8) {
        self.last_key = Some((KeyboardInput::new(device, channel), Instant::now()));
    }

    /// Returns the keyboard that was played last, if that was after `since`.
    pub fn get_key_pressed_after(&self, since: Instant) -> Option<KeyboardInput> {
        self.last_key
            .as_ref()
            .filter(|(_, time)| *time > since)
            .map(|(input, _)| input.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_enclosure_of_a_pedal() {
        let started = Instant::now();
        let mut router = KeyboardRouter::default();
        assert_eq!(router.pedal_moved("Piano", 0, 11), None);
        let pedal = router.get_pedal_moved_after(started).unwrap();
        router.set_pedals(vec![(1, pedal)]);
        assert_eq!(router.pedal_moved("Piano", 0, 11), Some(1));
        assert!(router.is_fine_half("Piano", 0, 43));
        assert!(!router.is_fine_half("Piano", 0, 44));
        assert!(!router.is_fine_half("Organ", 0, 43));
        assert_eq!(router.pedal_moved("Piano", 0, 64), None);
        assert_eq!(router.pedal_moved("Piano", 1, 11), None);
        assert_eq!(router.pedal_moved("Organ", 0, 11), None);
    }

    #[test]
    fn other_controllers_are_no_pedals() {
        let started = Instant::now();
        let mut router = KeyboardRouter::default();
        router.pedal_moved("Piano", 0, 0);
        router.pedal_moved("Piano", 0, 123);
        assert_eq!(router.get_pedal_moved_after(started), None);
        // A pedal with a fine half
        router.pedal_moved("Piano", 0, 11);
        router.pedal_moved("Piano", 0, 43);
        let pedal = router.get_pedal_moved_after(started).unwrap();
        assert_eq!(pedal.controller, 11);
    }

    #[test]
    fn tells_keyboards_apart_by_device_and_channel() {
        let mut router = KeyboardRouter::default();
        router.set_inputs(BTreeMap::from([
            (0, KeyboardInput::new("Console MIDI 1 20:0", 3)),
            (1, KeyboardInput::new("Console MIDI 1 20:0", 0)),
            (2, KeyboardInput::new("Piano MIDI 1 24:0", 0)),
        ]));
        assert_eq!(router.get_channel("Console MIDI 1", 3), Some(0));
        assert_eq!(router.get_channel("Console MIDI 1", 0), Some(1));
        assert_eq!(router.get_channel("Piano MIDI 1", 0), Some(2));
        assert_eq!(router.get_channel("Piano MIDI 1", 3), None);
    }

    #[test]
    fn only_reports_keys_pressed_after_learning_started() {
        let mut router = KeyboardRouter::default();
        router.key_pressed("Old", 0);
        let since = Instant::now();
        assert_eq!(router.get_key_pressed_after(since), None);
        std::thread::sleep(std::time::Duration::from_millis(2));
        router.key_pressed("Piano", 4);
        assert_eq!(
            router.get_key_pressed_after(since),
            Some(KeyboardInput::new("Piano", 4))
        );
    }
}
