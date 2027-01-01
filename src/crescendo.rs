use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::organ::Organ;
use crate::organ_state::SavedStop;

pub const MAX_STEPS: u8 = 60;

/// A crescendo pedal that the player has added to the organ. The further it is open, the
/// later the step that plays together with the stops that are on.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct AddedPedal {
    pub id: String,
    pub name: String,
    pub step_count: u8,
    /// Of the organ, to find the stops again if its definition has changed
    pub stop_count: usize,
    pub stops: Vec<CrescendoStop>,
    /// The steps with each coupler, by its ID
    pub couplers: BTreeMap<String, BTreeSet<u8>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CrescendoStop {
    /// Without channels it is played on its own keyboard, otherwise on added ones
    #[serde(flatten)]
    pub stop: SavedStop,
    /// Those in which it sounds, from 1
    pub steps: BTreeSet<u8>,
}

/// A stop by its index, with the channel of the added manual that plays it. None is its own
/// keyboard. Organs that don't list their keyboards use the channels for all of them.
pub type CrescendoKey = (usize, Option<u8>);

impl Default for AddedPedal {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            step_count: 10,
            stop_count: 0,
            stops: Vec::new(),
            couplers: BTreeMap::new(),
        }
    }
}

/// Switches a stop from one step on, until it has been the same anyway.
fn switch_from(steps: &mut BTreeSet<u8>, from: u8, active: bool, step_count: u8) {
    for step in from..=step_count {
        let is_changed = match active {
            true => steps.insert(step),
            false => steps.remove(&step),
        };
        if !is_changed {
            break;
        }
    }
}

impl CrescendoStop {
    fn key(&self) -> CrescendoKey {
        (self.stop.index, self.stop.channels.first().copied())
    }
}

impl AddedPedal {
    /// The step for a position, or none while the pedal is closed.
    pub fn find_step(&self, position: u8) -> Option<u8> {
        let step = (u16::from(position.min(127)) * u16::from(self.step_count)).div_ceil(127);
        (step > 0).then_some(step as u8)
    }

    /// The position that is as far as a step goes.
    pub fn position_of(&self, step: u8) -> u8 {
        let step = u16::from(step.min(self.step_count));
        (step * 127 / u16::from(self.step_count.max(1))) as u8
    }

    /// The stops with their steps. Those that the organ doesn't have anymore are left out.
    pub fn list_stops(&self, organ: &Organ) -> Vec<(CrescendoKey, &BTreeSet<u8>)> {
        let find = |row: &CrescendoStop| row.stop.find_in(organ, self.stop_count);
        let rows = self.stops.iter();
        rows.filter_map(|row| Some(((find(row)?, row.key().1), &row.steps)))
            .collect()
    }

    /// Has to be called before a stop is changed, because the indices are only valid for the
    /// organ that they were saved for.
    fn move_to(&mut self, organ: &Organ) {
        let saved_count = std::mem::replace(&mut self.stop_count, organ.stops.len());
        self.stops.retain_mut(|row| {
            let index = row.stop.find_in(organ, saved_count);
            row.stop.index = index.unwrap_or_default();
            index.is_some()
        });
    }

    /// Finds the row of a stop, or adds an empty one.
    fn add_stop(&mut self, organ: &Organ, key: CrescendoKey) -> usize {
        if let Some(position) = self.stops.iter().position(|row| row.key() == key) {
            return position;
        }
        let (index, channel) = key;
        self.stops.push(CrescendoStop {
            stop: SavedStop {
                index,
                name: organ.stops[index].name.clone(),
                channels: channel.into_iter().collect(),
            },
            steps: BTreeSet::new(),
        });
        self.stops.len() - 1
    }

    pub fn set_stop(&mut self, organ: &Organ, key: CrescendoKey, step: u8, active: bool) {
        self.move_to(organ);
        let position = self.add_stop(organ, key);
        let steps = &mut self.stops[position].steps;
        switch_from(steps, step, active, self.step_count);
        if steps.is_empty() {
            self.stops.remove(position);
        }
    }

    pub fn set_coupler(&mut self, id: &str, step: u8, active: bool) {
        let steps = self.couplers.entry(id.to_string()).or_default();
        switch_from(steps, step, active, self.step_count);
        if steps.is_empty() {
            self.couplers.remove(id);
        }
    }

    /// Makes a step sound like the stops and couplers that are given, together with the steps
    /// after it that were the same. Later ones that differ were set on purpose and stay.
    pub fn take(
        &mut self,
        organ: &Organ,
        step: u8,
        stops: &BTreeSet<CrescendoKey>,
        couplers: &BTreeSet<String>,
    ) {
        self.move_to(organ);
        let last = (step..=self.step_count)
            .take_while(|&other| self.is_same_step(step, other))
            .last()
            .unwrap_or(step);
        let replace = |steps: &mut BTreeSet<u8>, active: bool| match active {
            true => steps.extend(step..=last),
            false => steps.retain(|other| !(step..=last).contains(other)),
        };
        for &key in stops {
            self.add_stop(organ, key);
        }
        self.stops.retain_mut(|row| {
            let is_taken = stops.contains(&row.key());
            replace(&mut row.steps, is_taken);
            !row.steps.is_empty()
        });
        for id in couplers {
            self.couplers.entry(id.clone()).or_default();
        }
        self.couplers.retain(|id, steps| {
            replace(steps, couplers.contains(id));
            !steps.is_empty()
        });
    }

    /// Replaces everything by stops that play from a step on, by their index.
    pub fn fill(&mut self, organ: &Organ, stops: &[(usize, u8)]) {
        self.stops.clear();
        self.couplers.clear();
        for &(index, step) in stops {
            self.set_stop(organ, (index, None), step, true);
        }
    }

    /// Takes over the steps of another pedal. The name stays.
    pub fn copy_steps(&mut self, other: &AddedPedal) {
        *self = AddedPedal {
            id: std::mem::take(&mut self.id),
            name: std::mem::take(&mut self.name),
            ..other.clone()
        };
    }

    /// Whether both play the same in every step.
    pub fn has_same_steps(&self, other: &AddedPedal, organ: &Organ) -> bool {
        let sorted = |pedal: &AddedPedal| -> BTreeMap<CrescendoKey, BTreeSet<u8>> {
            let stops = pedal.list_stops(organ).into_iter();
            stops.map(|(key, steps)| (key, steps.clone())).collect()
        };
        self.step_count == other.step_count
            && self.couplers == other.couplers
            && sorted(self) == sorted(other)
    }

    fn is_same_step(&self, a: u8, b: u8) -> bool {
        let stops = self.stops.iter().map(|row| &row.steps);
        stops
            .chain(self.couplers.values())
            .all(|steps| steps.contains(&a) == steps.contains(&b))
    }

    /// New steps sound like the last one.
    pub fn set_step_count(&mut self, count: u8) {
        let last = std::mem::replace(&mut self.step_count, count);
        let resize = |steps: &mut BTreeSet<u8>| {
            if steps.contains(&last) {
                steps.extend(last..=count);
            }
            steps.retain(|&step| step <= count);
            !steps.is_empty()
        };
        self.stops.retain_mut(|row| resize(&mut row.steps));
        self.couplers.retain(|_, steps| resize(steps));
    }

    /// Forgets the stops of an added manual, except those that it still plays.
    pub fn retain_stops_of(&mut self, organ: &Organ, channel: u8, played: &BTreeSet<usize>) {
        self.move_to(organ);
        self.stops.retain(|row| {
            let (index, other) = row.key();
            other != Some(channel) || played.contains(&index)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::Stop;

    fn organ_with(names: &[&str]) -> Organ {
        let stop = |name: &&str| Stop {
            name: name.to_string(),
            ..Default::default()
        };
        Organ {
            stops: names.iter().map(stop).collect(),
            ..Default::default()
        }
    }

    fn steps_of(pedal: &AddedPedal, organ: &Organ, key: CrescendoKey) -> Vec<u8> {
        let stops = pedal.list_stops(organ);
        let found = stops.into_iter().find(|(other, _)| *other == key);
        found.map_or(Vec::new(), |(_, steps)| Vec::from_iter(steps.clone()))
    }

    fn pedal_with(step_count: u8) -> AddedPedal {
        AddedPedal {
            step_count,
            ..Default::default()
        }
    }

    #[test]
    fn reaches_every_step_by_its_position() {
        for step_count in 1..=MAX_STEPS {
            let pedal = AddedPedal {
                step_count,
                ..Default::default()
            };
            assert_eq!(pedal.position_of(0), 0);
            for step in 1..=step_count {
                assert_eq!(pedal.find_step(pedal.position_of(step)), Some(step));
            }
            assert_eq!(pedal.position_of(step_count + 1), 127);
        }
    }

    #[test]
    fn the_way_of_the_pedal_is_divided_into_its_steps() {
        let pedal = pedal_with(3);
        let found = [0, 1, 42, 43, 84, 85, 127].map(|position| pedal.find_step(position));
        let (a, b, c) = (Some(1), Some(2), Some(3));
        assert_eq!(found, [None, a, a, b, b, c, c]);
    }

    #[test]
    fn a_stop_sounds_from_a_step_until_it_is_switched_off() {
        let organ = organ_with(&["Principal"]);
        let mut pedal = pedal_with(5);
        let key = (0, None);
        for (step, active, expected) in [
            (3, true, vec![3, 4, 5]),
            (5, false, vec![3, 4]),
            (1, true, vec![1, 2, 3, 4]),
            (3, true, vec![1, 2, 3, 4]),
            (2, false, vec![1]),
            (4, true, vec![1, 4, 5]),
            (1, false, vec![4, 5]),
        ] {
            pedal.set_stop(&organ, key, step, active);
            assert_eq!(steps_of(&pedal, &organ, key), expected);
        }
        pedal.set_stop(&organ, key, 4, false);
        assert!(pedal.stops.is_empty());
    }

    #[test]
    fn takes_the_drawn_stops_into_a_step() {
        let organ = organ_with(&["Principal", "Octave"]);
        let mut pedal = pedal_with(4);
        let (principal, octave) = ((0, None), (1, Some(4)));
        let couplers = BTreeSet::from(["1".to_string()]);
        pedal.take(&organ, 1, &BTreeSet::from([principal]), &BTreeSet::new());
        pedal.take(&organ, 3, &BTreeSet::from([principal, octave]), &couplers);
        assert_eq!(steps_of(&pedal, &organ, principal), [1, 2, 3, 4]);
        assert_eq!(steps_of(&pedal, &organ, octave), [3, 4]);
        assert_eq!(pedal.couplers["1"], BTreeSet::from([3, 4]));
        // What was taken into later steps stays
        pedal.take(&organ, 2, &BTreeSet::from([octave]), &BTreeSet::new());
        assert_eq!(steps_of(&pedal, &organ, principal), [1, 3, 4]);
        assert_eq!(steps_of(&pedal, &organ, octave), [2, 3, 4]);
        assert_eq!(pedal.couplers["1"], BTreeSet::from([3, 4]));
        pedal.take(&organ, 3, &BTreeSet::new(), &BTreeSet::new());
        assert_eq!(steps_of(&pedal, &organ, principal), [1]);
        assert!(pedal.couplers.is_empty());
        pedal.retain_stops_of(&organ, 4, &BTreeSet::new());
        assert_eq!(pedal.list_stops(&organ).len(), 1);
    }

    #[test]
    fn keeps_the_stops_of_a_manual_in_a_changed_organ() {
        let mut pedal = pedal_with(2);
        let key = |index| (index, Some(4));
        pedal.set_stop(&organ_with(&["Principal", "Octave"]), key(1), 1, true);
        let organ = organ_with(&["Flute", "Principal", "Octave"]);
        pedal.retain_stops_of(&organ, 4, &BTreeSet::from([2]));
        assert_eq!(steps_of(&pedal, &organ, key(2)), [1, 2]);
        pedal.retain_stops_of(&organ, 4, &BTreeSet::from([1]));
        assert!(pedal.stops.is_empty());
    }

    #[test]
    fn more_steps_sound_like_the_last_one() {
        let organ = organ_with(&["Principal", "Octave"]);
        let mut pedal = pedal_with(3);
        pedal.set_stop(&organ, (0, None), 3, true);
        pedal.set_stop(&organ, (1, None), 1, true);
        pedal.set_stop(&organ, (1, None), 2, false);
        pedal.set_step_count(5);
        assert_eq!(steps_of(&pedal, &organ, (0, None)), [3, 4, 5]);
        assert_eq!(steps_of(&pedal, &organ, (1, None)), [1]);
        pedal.set_step_count(2);
        assert_eq!(pedal.list_stops(&organ).len(), 1);
    }

    #[test]
    fn finds_its_stops_again_in_a_changed_organ() {
        let mut pedal = pedal_with(2);
        let old = organ_with(&["Principal", "Octave"]);
        pedal.set_stop(&old, (0, None), 1, true);
        pedal.set_stop(&old, (1, None), 2, true);
        let json = serde_json::to_string(&pedal).unwrap();
        let mut pedal: AddedPedal = serde_json::from_str(&json).unwrap();
        let organ = organ_with(&["Flute", "Trumpet", "Octave"]);
        assert_eq!(steps_of(&pedal, &organ, (2, None)), [2]);
        pedal.set_stop(&organ, (0, None), 1, true);
        assert_eq!(steps_of(&pedal, &organ, (2, None)), [2]);
        assert_eq!(steps_of(&pedal, &organ, (0, None)), [1, 2]);
        assert_eq!(pedal.stops.len(), 2);
    }

    #[test]
    fn gets_the_steps_of_the_organ_back() {
        let organ = organ_with(&["Flute", "Trumpet"]);
        let mut default = pedal_with(4);
        default.set_stop(&organ, (1, None), 3, true);
        default.set_stop(&organ, (0, None), 1, true);
        default.set_coupler("c1", 2, true);
        let mut pedal = AddedPedal {
            name: "Mine".to_string(),
            ..default.clone()
        };
        assert!(pedal.has_same_steps(&default, &organ));

        pedal.fill(&organ, &[(0, 2)]);
        pedal.set_step_count(6);
        assert!(!pedal.has_same_steps(&default, &organ));
        pedal.copy_steps(&default);
        assert!(pedal.has_same_steps(&default, &organ));
        assert_eq!((pedal.name.as_str(), pedal.step_count), ("Mine", 4));

        // Taken out and added again, which changes the order of the rows
        pedal.set_stop(&organ, (1, None), 3, false);
        pedal.set_stop(&organ, (1, None), 3, true);
        assert!(pedal.has_same_steps(&default, &organ));
    }
}
