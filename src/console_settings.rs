use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use crate::organ::{Enclosure, Manual, Organ};
use crate::organ_state::SavedStop;

/// A manual that the player has added to the organ. It plays stops of the other keyboards.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct AddedManual {
    pub name: String,
    pub stop_count: usize,
    pub stops: Vec<SavedStop>,
}

/// A crescendo pedal that the player has added to the organ. The further it is open, the
/// later the step that plays together with the stops that are on.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct AddedPedal {
    pub id: String,
    pub name: String,
    /// Numbers of combinations
    pub steps: Vec<u16>,
}

impl AddedPedal {
    /// The combination for a position, or none while the pedal is closed.
    pub fn find_step(&self, position: u8) -> Option<u16> {
        let step = (usize::from(position.min(127)) * self.steps.len()).div_ceil(127);
        self.steps.get(step.checked_sub(1)?).copied()
    }
}

/// What the player has changed about the console of an organ.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct ConsoleSettings {
    /// A removed one leaves a gap, because the channels of the others must not change.
    pub added: Vec<Option<AddedManual>>,
    /// IDs of the manuals from the lowest to the highest one. Empty if they are where the
    /// organ has them. Only for the eye, the channels stay.
    pub order: Vec<String>,
    pub pedals: Vec<AddedPedal>,
    /// IDs of the swell pedals and added ones from left to right, empty for the usual order
    pub pedal_order: Vec<String>,
}

impl AddedManual {
    pub fn set_stops(&mut self, stops: &BTreeSet<usize>, organ: &Organ) {
        self.stop_count = organ.stops.len();
        let to_saved = |&index: &usize| {
            Some(SavedStop {
                index,
                name: organ.stops.get(index)?.name.clone(),
                channels: BTreeSet::new(),
            })
        };
        self.stops = stops.iter().filter_map(to_saved).collect();
    }
}

impl ConsoleSettings {
    /// The keyboards for the end of the organ's own ones.
    pub fn to_manuals(&self, organ: &Organ) -> Vec<Manual> {
        let to_manual = |(slot, added): (usize, &Option<AddedManual>)| {
            let find = |stop: &SavedStop| stop.find_in(organ, added.as_ref()?.stop_count);
            Manual {
                name: added.as_ref().map(|a| a.name.clone()).unwrap_or_default(),
                id_str: format!("added{}", slot + 1),
                is_added: true,
                is_removed: added.is_none(),
                picked_stops: added
                    .iter()
                    .flat_map(|a| &a.stops)
                    .filter_map(find)
                    .collect(),
                ..Default::default()
            }
        };
        self.added.iter().enumerate().map(to_manual).collect()
    }

    /// Returns the place of the new manual, which is the first gap if there is one.
    pub fn add(&mut self, manual: AddedManual) -> usize {
        let gap = self.added.iter().position(Option::is_none);
        let slot = gap.unwrap_or(self.added.len());
        self.added.resize(self.added.len().max(slot + 1), None);
        self.added[slot] = Some(manual);
        slot
    }

    /// The channels of all manuals without the pedal, from the lowest to the highest one.
    /// Those without a place are on top.
    pub fn list_from_below(&self, organ: &Organ) -> Vec<u8> {
        let manuals = organ.list_keyboards().filter(|(_, m)| !m.is_pedal);
        let place_of = |manual: &Manual| self.order.iter().position(|id| *id == manual.id_str);
        let mut placed: Vec<_> = manuals
            .map(|(channel, manual)| (place_of(manual).unwrap_or(usize::MAX), channel))
            .collect();
        placed.sort_unstable();
        placed.into_iter().map(|(_, channel)| channel).collect()
    }

    /// The pedals for the end of the organ's own ones.
    pub fn to_enclosures(&self) -> impl Iterator<Item = Enclosure> + '_ {
        self.pedals.iter().map(|pedal| Enclosure {
            name: pedal.name.clone(),
            id_str: pedal.id.clone(),
            is_added: true,
            ..Default::default()
        })
    }

    /// Returns the ID of the new pedal.
    pub fn add_pedal(&mut self, name: String) -> String {
        let ids: HashSet<_> = self.pedals.iter().map(|pedal| &pedal.id).collect();
        let mut free = (1..).map(|number| format!("crescendo{}", number));
        let id = free.find(|id| !ids.contains(id)).unwrap_or_default();
        self.pedals.push(AddedPedal {
            id: id.clone(),
            name,
            steps: Vec::new(),
        });
        id
    }

    /// The indices of the pedals from left to right. Those without a place are at the end.
    pub fn list_pedals(&self, organ: &Organ) -> Vec<usize> {
        let place_of = |id: &str| self.pedal_order.iter().position(|other| other == id);
        let mut indices: Vec<_> = (0..organ.enclosures.len()).collect();
        indices.sort_by_key(|&i| place_of(&organ.enclosures[i].id_str).unwrap_or(usize::MAX));
        indices
    }

    /// Returns false unless every pedal is in the list once. An empty list brings back the
    /// usual order.
    pub fn set_pedal_order(&mut self, ids: Vec<String>, organ: &Organ) -> bool {
        let usual: Vec<_> = organ.enclosures.iter().map(|e| e.id_str.clone()).collect();
        let is_complete = ids.len() == usual.len() && usual.iter().all(|id| ids.contains(id));
        if !ids.is_empty() && !is_complete {
            return false;
        }
        self.pedal_order = if ids == usual { Vec::new() } else { ids };
        true
    }

    /// Returns false unless every manual is in the list once. An empty list brings back the
    /// order of the organ.
    pub fn set_order(&mut self, channels: &[u8], organ: &Organ) -> bool {
        let usual = Self::default().list_from_below(organ);
        let mut sorted = channels.to_vec();
        sorted.sort_unstable();
        if !channels.is_empty() && sorted != usual {
            return false;
        }
        self.order.clear();
        if channels != usual {
            let id_of = |&channel: &u8| organ.manuals[channel as usize].id_str.clone();
            self.order.extend(channels.iter().map(id_of));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::Stop;

    fn organ_with(settings: &ConsoleSettings) -> Organ {
        let manual = |id: &str| Manual {
            id_str: id.to_string(),
            ..Default::default()
        };
        let stop = |name: &str, manual: &str| Stop {
            name: name.to_string(),
            manual_id: Some(manual.to_string()),
            ..Default::default()
        };
        let organ = Organ {
            manuals: vec![manual("000"), manual("001")],
            stops: vec![stop("Subbass", "000"), stop("Principal", "001")],
            ..Default::default()
        };
        organ.with_console_settings(settings)
    }

    fn manual_with(stops: &[usize]) -> AddedManual {
        let mut manual = AddedManual::default();
        let stops = stops.iter().copied().collect();
        manual.set_stops(&stops, &organ_with(&ConsoleSettings::default()));
        manual
    }

    fn settings_with(added: Vec<Option<AddedManual>>) -> ConsoleSettings {
        ConsoleSettings {
            added,
            ..Default::default()
        }
    }

    #[test]
    fn a_crescendo_divides_the_way_of_the_pedal_into_its_steps() {
        let pedal = AddedPedal {
            steps: vec![5, 7, 9],
            ..Default::default()
        };
        let found: Vec<_> = [0, 1, 42, 43, 84, 85, 127]
            .map(|position| pedal.find_step(position))
            .to_vec();
        let (a, b, c) = (Some(5), Some(7), Some(9));
        assert_eq!(found, [None, a, a, b, b, c, c]);
        assert_eq!(AddedPedal::default().find_step(127), None);
    }

    #[test]
    fn added_pedals_are_on_the_right_until_they_are_moved() {
        let mut settings = ConsoleSettings::default();
        let mut own = organ_with(&settings);
        own.enclosures.push(Enclosure {
            id_str: "001".into(),
            ..Default::default()
        });
        assert_eq!(settings.add_pedal("A".into()), "crescendo1");
        assert_eq!(settings.add_pedal("B".into()), "crescendo2");
        settings.pedals.remove(0);
        assert_eq!(settings.add_pedal("C".into()), "crescendo1");
        let organ = own.with_console_settings(&settings);
        // Made again from the result, which must not add them twice
        let organ = organ.with_console_settings(&settings);
        assert_eq!(organ.enclosures.len(), 3);
        assert_eq!(settings.list_pedals(&organ), [0, 1, 2]);
        let ids = |ids: [&str; 3]| ids.map(String::from).to_vec();
        assert!(settings.set_pedal_order(ids(["crescendo1", "001", "crescendo2"]), &organ));
        assert_eq!(settings.list_pedals(&organ), [2, 0, 1]);
        assert!(!settings.set_pedal_order(ids(["001", "001", "crescendo1"]), &organ));
        assert!(settings.set_pedal_order(Vec::new(), &organ));
        assert_eq!(settings.list_pedals(&organ), [0, 1, 2]);
    }

    #[test]
    fn manuals_can_be_placed_anywhere() {
        let mut settings = settings_with(vec![Some(manual_with(&[]))]);
        let mut organ = organ_with(&settings);
        organ.manuals[0].is_pedal = true;
        assert_eq!(settings.list_from_below(&organ), [1, 2]);
        assert!(settings.set_order(&[2, 1], &organ));
        assert_eq!(settings.list_from_below(&organ), [2, 1]);
        // The channels don't change
        assert_eq!(organ.channel_of_manual("added1"), Some(2));
        for wrong in [&[1][..], &[1, 1], &[0, 1, 2]] {
            assert!(!settings.set_order(wrong, &organ));
        }

        settings.add(AddedManual::default());
        let mut organ = organ_with(&settings);
        organ.manuals[0].is_pedal = true;
        assert_eq!(settings.list_from_below(&organ), [2, 1, 3]);
        assert!(settings.set_order(&[1, 2, 3], &organ) && settings.order.is_empty());
        assert!(settings.set_order(&[3, 2, 1], &organ) && settings.set_order(&[], &organ));
        assert_eq!(settings.list_from_below(&organ), [1, 2, 3]);
    }

    #[test]
    fn picked_stops_play_on_both_keyboards() {
        let organ = organ_with(&settings_with(vec![Some(manual_with(&[1]))]));
        assert_eq!(organ.list_stop_channels(0), [0]);
        assert_eq!(organ.list_stop_channels(1), [1, 2]);
        let resolve = |index, channels: &[u8]| {
            let channels = channels.iter().copied().collect();
            Vec::from_iter(organ.resolve_stop_channels(index, &channels))
        };
        assert_eq!(resolve(1, &[2]), [2]);
        assert_eq!(resolve(1, &[1, 2]), [1, 2]);
        // It isn't picked, and must not sound on its own keyboard instead
        assert!(resolve(0, &[2]).is_empty());
        // Saved by a version without keyboards
        assert_eq!(resolve(1, &[7]), [1]);
        assert_eq!(resolve(1, &[0, 2]), [2]);
    }

    #[test]
    fn a_removed_manual_leaves_the_channels_of_the_others() {
        let mut settings = settings_with(vec![None, Some(manual_with(&[1]))]);
        let organ = organ_with(&settings);
        let channels: Vec<_> = organ.list_keyboards().map(|(channel, _)| channel).collect();
        assert_eq!(channels, [0, 1, 3]);
        assert_eq!(organ.channel_of_manual("added1"), None);
        assert_eq!(organ.channel_of_manual("added2"), Some(3));
        assert_eq!(organ.list_stop_channels(0), [0]);
        assert_eq!(settings.add(AddedManual::default()), 0);
        assert_eq!(settings.add(AddedManual::default()), 2);
    }
}
