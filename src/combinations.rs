use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{organ::Organ, organ_state::OrganState};

/// The highest number that three digits can call.
pub const MAX_NUMBER: u16 = 999;
/// The most generals, and divisionals of a keyboard.
pub const MAX_BUTTONS: u8 = 20;

/// A saved registration.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Combination {
    pub name: String,
    /// Comes from an older version, which saved only the stops
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub has_only_stops: bool,
    #[serde(flatten)]
    pub state: OrganState,
}

/// The combinations of an organ. Generals are shortcuts to the numbers from 1.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Combinations {
    pub numbered: BTreeMap<u16, Combination>,
    /// Only for the stops and couplers of one keyboard, by the ID of the keyboard and
    /// the number of the button
    pub divisionals: BTreeMap<String, BTreeMap<u8, Combination>>,
    /// Number of buttons if the player has changed it. Otherwise the organ's console decides.
    pub general_count: Option<u8>,
    pub divisional_counts: BTreeMap<String, u8>, // By the ID of the keyboard
    /// The fixed ones of the organ were added, so that changed ones stay as they are
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub has_fixed: bool,
}

/// A button of the console that has to do with combinations.
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConsoleButton {
    /// Saves on the button that is pressed next instead of calling it
    Set,
    Previous,
    Next,
    Cancel,    // Everything off
    Backspace, // Erases the last typed digit
    Digit {
        digit: u8,
    },
    Number {
        number: u16,
    },
    Divisional {
        keyboard: String,
        number: u8,
    },
    /// Switches the coupler on or off
    Coupler {
        id: String,
    },
}

/// The combination that a function key calls.
pub fn preset_button(slot: usize) -> ConsoleButton {
    ConsoleButton::Number {
        number: slot as u16 + 1,
    }
}

impl std::fmt::Display for ConsoleButton {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Digit { digit } => write!(f, "{}", digit),
            Self::Number { number } => write!(f, "{:03}", number),
            Self::Coupler { id } => write!(f, "Coupler {}", id),
            Self::Divisional { keyboard, number } => write!(f, "{} {}", keyboard, number),
            other => write!(f, "{:?}", other),
        }
    }
}

impl Combinations {
    /// Puts the fixed combinations of the organ on the last of its generals once, or behind
    /// them where the player has saved something.
    pub fn add_fixed(&mut self, organ: &Organ) {
        let fixed = &organ.fixed_combinations;
        if self.has_fixed || fixed.is_empty() {
            return;
        }
        let label_count = organ.general_labels.len();
        let mut count = self.general_count.map_or(label_count, usize::from);
        let numbers = (label_count - fixed.len() + 1) as u16..=MAX_NUMBER;
        let free: Vec<u16> = numbers
            .filter(|number| !self.numbered.contains_key(number))
            .take(fixed.len())
            .collect();
        for (number, combination) in free.into_iter().zip(fixed) {
            self.numbered.insert(number, combination.clone());
            count = count.max(number.into());
        }
        if count > label_count || self.general_count.is_some() {
            self.general_count = Some(count.min(MAX_BUTTONS.into()) as u8);
        }
        self.has_fixed = true;
    }

    /// The next saved number, or the first one if there is none before.
    pub fn find_next(&self, current: Option<u16>) -> Option<u16> {
        let is_after = |number: &u16| current.is_none_or(|current| *number > current);
        self.numbered.keys().copied().find(is_after)
    }

    /// The number for a new combination after the current one, or after all if there is none.
    pub fn find_free(&self, current: Option<u16>) -> Option<u16> {
        let last = || self.numbered.keys().next_back().copied();
        let first = current.or_else(last).map_or(1, |number| number + 1);
        let mut numbers = (first..=MAX_NUMBER).chain(1..first.min(MAX_NUMBER));
        numbers.find(|number| !self.numbered.contains_key(number))
    }

    /// Older versions could save a stop for channels without a keyboard. A manual that is added
    /// later would take them over.
    pub fn move_stops_to_keyboards(&mut self, organ: &Organ) {
        for Combination { state, .. } in self.numbered.values_mut() {
            for stop in &mut state.stops {
                let Some(index) = stop.find_in(organ, state.stop_count) else {
                    continue;
                };
                let channels = organ.resolve_stop_channels(index, &stop.channels);
                if !channels.is_empty() {
                    stop.channels = channels;
                }
            }
        }
    }

    /// Forgets everything that belongs to a keyboard.
    pub fn remove_keyboard(&mut self, channel: u8, keyboard_id: &str) {
        self.divisionals.remove(keyboard_id);
        self.divisional_counts.remove(keyboard_id);
        for combination in self.numbered.values_mut() {
            for stop in &mut combination.state.stops {
                stop.channels.remove(&channel);
            }
            combination
                .state
                .stops
                .retain(|stop| !stop.channels.is_empty());
        }
    }

    pub fn find_previous(&self, current: Option<u16>) -> Option<u16> {
        let current = current?;
        self.numbered.range(..current).next_back().map(|(n, _)| *n)
    }
}

/// Collects the digits of a number that is typed on the buttons 0 to 9.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypedNumber(Vec<u8>);

impl TypedNumber {
    /// Returns the number once it has three digits, and starts again.
    pub fn push(&mut self, digit: u8) -> Option<u16> {
        self.0.push(digit.min(9));
        if self.0.len() < 3 {
            return None;
        }
        let digits = std::mem::take(&mut self.0);
        Some(
            digits
                .iter()
                .fold(0, |number, &d| number * 10 + u16::from(d)),
        )
    }

    pub fn erase_last(&mut self) {
        self.0.pop();
    }

    pub fn digits(&self) -> &[u8] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::{
        organ::{Manual, Stop},
        organ_state::SavedStop,
    };

    #[test]
    fn puts_fixed_combinations_where_the_player_has_nothing() {
        let named = |name: &str| Combination {
            name: name.into(),
            ..Default::default()
        };
        let organ = Organ {
            general_labels: vec!["1".into(), "2".into(), "3".into()],
            fixed_combinations: vec![named("Forte"), named("Tutti")],
            ..Default::default()
        };
        let mut fresh = Combinations::default();
        fresh.add_fixed(&organ);
        assert_eq!(fresh.numbered.keys().copied().collect::<Vec<_>>(), [2, 3]);
        assert_eq!(fresh.general_count, None);

        let mut used = Combinations::default();
        used.numbered.insert(3, named("Mine"));
        used.add_fixed(&organ);
        let names: Vec<_> = used.numbered.values().map(|c| &*c.name).collect();
        assert_eq!(names, ["Forte", "Mine", "Tutti"]);
        assert_eq!(used.general_count, Some(4));

        // Deleted ones don't come back
        used.numbered.remove(&2);
        used.add_fixed(&organ);
        assert!(!used.numbered.contains_key(&2));
    }

    #[test]
    fn new_combinations_never_replace_others() {
        let mut saved = Combinations::default();
        assert_eq!(saved.find_free(None), Some(1));
        for number in [1, 2, 4] {
            saved.numbered.insert(number, Combination::default());
        }
        assert_eq!(saved.find_free(None), Some(5));
        assert_eq!(saved.find_free(Some(1)), Some(3));
        assert_eq!(saved.find_free(Some(MAX_NUMBER)), Some(3));
    }

    #[test]
    fn steps_through_the_saved_numbers() {
        let mut combinations = Combinations::default();
        assert_eq!(combinations.find_next(None), None);
        for number in [1, 5, 23] {
            combinations.numbered.insert(number, Combination::default());
        }
        assert_eq!(combinations.find_next(None), Some(1));
        assert_eq!(combinations.find_next(Some(1)), Some(5));
        assert_eq!(combinations.find_next(Some(7)), Some(23));
        assert_eq!(combinations.find_next(Some(23)), None);
        assert_eq!(combinations.find_previous(Some(23)), Some(5));
        assert_eq!(combinations.find_previous(Some(1)), None);
        assert_eq!(combinations.find_previous(None), None);
    }

    #[test]
    fn three_digits_make_a_number() {
        let mut typed = TypedNumber::default();
        assert_eq!((typed.push(0), typed.push(2)), (None, None));
        assert_eq!(typed.digits(), [0, 2]);
        assert_eq!(typed.push(3), Some(23));
        assert!(typed.digits().is_empty());
        assert_eq!([9, 9, 9].map(|d| typed.push(d))[2], Some(MAX_NUMBER));
    }

    #[test]
    fn finds_a_free_number_before_the_last_one() {
        let mut combinations = Combinations::default();
        combinations.numbered.insert(MAX_NUMBER, Combination::default());
        assert_eq!(combinations.find_free(None), Some(1));
        assert_eq!(combinations.find_free(Some(MAX_NUMBER)), Some(1));
        combinations.numbered.insert(1, Combination::default());
        assert_eq!(combinations.find_free(Some(MAX_NUMBER)), Some(2));
    }

    #[test]
    fn stops_of_older_versions_move_to_their_keyboard() {
        let stop = Stop {
            name: "Principal".to_string(),
            manual_id: Some("I".to_string()),
            ..Default::default()
        };
        let organ = Organ {
            manuals: vec![Manual {
                id_str: "I".to_string(),
                ..Default::default()
            }],
            stops: vec![stop],
            ..Default::default()
        };
        let saved = SavedStop {
            index: 0,
            name: "Principal".to_string(),
            channels: BTreeSet::from([4]),
        };
        let mut combinations = Combinations::default();
        let combination = combinations.numbered.entry(1).or_default();
        combination.state.stop_count = 1;
        combination.state.stops.push(saved);
        combinations.move_stops_to_keyboards(&organ);
        let stops = &combinations.numbered[&1].state.stops;
        assert_eq!(stops[0].channels, BTreeSet::from([0]));
    }

    #[test]
    fn combinations_survive_saving() {
        let mut combinations = Combinations::default();
        let combination = Combination {
            name: "Plenum".to_string(),
            has_only_stops: false,
            state: OrganState {
                stop_count: 48,
                enclosures: BTreeMap::from([("001".to_string(), 64)]),
                ..Default::default()
            },
        };
        combinations.numbered.insert(23, combination.clone());
        let manual = combinations.divisionals.entry("001".into()).or_default();
        manual.insert(2, combination);
        let json = serde_json::to_string(&combinations).unwrap();
        assert_eq!(
            serde_json::from_str::<Combinations>(&json).unwrap(),
            combinations
        );
    }
}
