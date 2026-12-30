use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use serde::Deserialize;

use crate::combinations::Combination;
use crate::crescendo::{AddedPedal, MAX_STEPS};
use crate::organ::{Organ, SwitchLogic};
use crate::organ_state::{OrganState, SavedStop};

const FIXED: &str = "2"; // Called by a button of the console
const CRESCENDO: &str = "4"; // A step of a crescendo pedal

/// A registration in a Hauptwerk organ definition.
#[derive(Debug, Deserialize)]
pub struct XmlCombination {
    #[serde(rename = "CombinationID", default)]
    id: String,
    #[serde(rename = "Name", default)]
    name: String,
    #[serde(rename = "CombinationTypeCode", default)]
    type_code: String,
    #[serde(rename = "ActivatingSwitchID", default)]
    switch_id: String,
    #[serde(rename = "AllowsCapture", default)]
    allows_capture: String,
    #[serde(rename = "CanDisengageControlledSwitches", default)]
    can_turn_off: String,
}

/// One switch that a combination turns on or off.
#[derive(Debug, Deserialize)]
pub struct XmlCombinationElement {
    #[serde(rename = "CombinationID", default)]
    combination_id: String,
    #[serde(rename = "ControlledSwitchID", default)]
    switch_id: String,
    #[serde(rename = "InitialStoredStateIsEngaged", default)]
    is_on: String,
}

#[derive(Debug, Default, Deserialize)]
pub struct XmlControl {
    #[serde(rename = "ControlID", default)]
    pub id: String,
    #[serde(rename = "Name", default)]
    pub name: String,
    #[serde(rename = "Clickable", default)]
    pub clickable: String,
    #[serde(rename = "DefaultValue", default)]
    pub default_value: String,
}

/// The switch that a control turns on from a value on.
pub struct Stage<'a> {
    pub control_id: &'a str,
    pub value: &'a str,
    pub switch_id: &'a str,
}

#[derive(Debug, Clone, PartialEq)]
enum Target {
    Stop(usize),
    Coupler(String),
}

/// The stops and couplers that are on in a combination.
type Registration = (BTreeSet<usize>, BTreeSet<String>);

pub struct CombinationReader<'a> {
    organ: &'a Organ,
    combinations: &'a [XmlCombination],
    registrations: HashMap<&'a str, Registration>,
    /// The stops that a combination turns on or off. It leaves the others alone.
    controlled: HashMap<&'a str, BTreeSet<usize>>,
}

impl<'a> CombinationReader<'a> {
    /// `switch_of_stop` is by the ID of the stop, `links` are the switches that follow others.
    pub fn new(
        organ: &'a Organ,
        combinations: &'a [XmlCombination],
        elements: &'a [XmlCombinationElement],
        switch_of_stop: &HashMap<String, String>,
        links: &HashMap<&str, Vec<&str>>,
    ) -> Self {
        let mut targets: HashMap<&str, Vec<Target>> = HashMap::new();
        for (index, stop) in organ.stops.iter().enumerate() {
            if let Some(switch_id) = switch_of_stop.get(&stop.id_str) {
                let target = Target::Stop(index);
                targets.entry(switch_id).or_default().push(target);
            }
        }
        for coupler in &organ.couplers {
            if let SwitchLogic::Follows { switch_ids, .. } = &coupler.control {
                for switch_id in switch_ids {
                    let target = Target::Coupler(coupler.id_str.clone());
                    targets.entry(switch_id).or_default().push(target);
                }
            }
        }

        let mut found: HashMap<&str, Vec<Target>> = HashMap::new();
        let mut registrations: HashMap<&str, Registration> = HashMap::new();
        let mut controlled: HashMap<&str, BTreeSet<usize>> = HashMap::new();
        for element in elements {
            let switch_id = element.switch_id.as_str();
            let reached = found
                .entry(switch_id)
                .or_insert_with(|| find_targets(switch_id, &targets, links));
            let stops = reached.iter().filter_map(|target| match target {
                Target::Stop(index) => Some(*index),
                Target::Coupler(_) => None,
            });
            let id = element.combination_id.as_str();
            controlled.entry(id).or_default().extend(stops);
            if element.is_on != "Y" {
                continue;
            }
            let registration = registrations.entry(id).or_default();
            for target in reached.iter() {
                match target {
                    Target::Stop(index) => registration.0.insert(*index),
                    Target::Coupler(id) => registration.1.insert(id.clone()),
                };
            }
        }
        Self {
            organ,
            combinations,
            registrations,
            controlled,
        }
    }

    /// The crescendo pedals of the organ with everything that its builder has set.
    pub fn read_crescendos(&self, stages: &[Stage], controls: &[XmlControl]) -> Vec<AddedPedal> {
        let steps = self
            .combinations
            .iter()
            .filter(|c| c.type_code == CRESCENDO);
        let mut steps_of_switch: HashMap<&str, Vec<&XmlCombination>> = HashMap::new();
        for step in steps {
            let steps = steps_of_switch.entry(&step.switch_id).or_default();
            steps.push(step);
        }
        let to_pedal = |control: &XmlControl| {
            let mut found: Vec<_> = stages
                .iter()
                .filter(|stage| stage.control_id == control.id)
                .filter_map(|stage| {
                    let value: f32 = stage.value.parse().ok()?;
                    let mut registration = Registration::default();
                    for step in steps_of_switch.get(stage.switch_id)? {
                        let (stops, couplers) = self.registration_of(step);
                        registration.0.extend(stops);
                        registration.1.extend(couplers);
                    }
                    Some((value, registration))
                })
                .collect();
            found.sort_by(|a, b| a.0.total_cmp(&b.0));
            if found.iter().all(|(_, registration)| is_empty(registration)) {
                return None;
            }
            let registrations = to_even_steps(found);
            let mut pedal = AddedPedal {
                id: format!("control{}", control.id),
                name: strip_number(&control.name).to_string(),
                step_count: registrations.len() as u8,
                ..Default::default()
            };
            for (step, (stops, couplers)) in (1..).zip(&registrations) {
                let stops = stops.iter().map(|&index| (index, None)).collect();
                pedal.take(self.organ, step, &stops, couplers);
            }
            Some(pedal)
        };
        controls.iter().filter_map(to_pedal).collect()
    }

    /// Those that the console has a button for and that can't be changed there, such as "Tutti".
    pub fn read_fixed(&self) -> Vec<Combination> {
        let speaking = self.organ.stops.iter().enumerate();
        let speaking: BTreeSet<usize> = speaking
            .filter(|(_, stop)| !stop.is_key_noise)
            .map(|(index, _)| index)
            .collect();
        // Combinations here always replace what is on, so one that adds to it can't be taken over
        let is_fixed = |c: &&XmlCombination| {
            let controlled = self.controlled.get(c.id.as_str());
            c.type_code == FIXED
                && c.allows_capture == "N"
                && c.can_turn_off != "N"
                && controlled.is_some_and(|stops| stops.is_superset(&speaking))
        };
        let fixed = self.combinations.iter().filter(is_fixed);
        fixed
            .map(|combination| (combination, self.registration_of(combination)))
            .filter(|(_, registration)| !is_empty(registration))
            .map(|(combination, (stops, couplers))| Combination {
                name: strip_number(&combination.name).to_string(),
                state: OrganState {
                    stop_count: self.organ.stops.len(),
                    stops: stops
                        .into_iter()
                        .map(|index| self.to_saved_stop(index))
                        .collect(),
                    couplers,
                    ..Default::default()
                },
                ..Default::default()
            })
            .collect()
    }

    fn registration_of(&self, combination: &XmlCombination) -> Registration {
        let registration = self.registrations.get(combination.id.as_str());
        registration.cloned().unwrap_or_default()
    }

    fn to_saved_stop(&self, index: usize) -> SavedStop {
        let channels = self.organ.list_stop_channels(index).into_iter();
        // The first one is its keyboard, if they are known
        let count = if self.organ.has_keyboards() { 1 } else { 16 };
        SavedStop {
            index,
            name: self.organ.stops[index].name.clone(),
            channels: channels.take(count).collect(),
        }
    }
}

fn is_empty((stops, couplers): &Registration) -> bool {
    stops.is_empty() && couplers.is_empty()
}

/// The steps of a pedal divide its way evenly. Stages that don't are spread over as many steps
/// as possible, so that each begins about where the builder has set it.
fn to_even_steps(mut stages: Vec<(f32, Registration)>) -> Vec<Registration> {
    let ends = stages
        .iter()
        .map(|(value, _)| *value)
        .skip(1)
        .chain([127.0]);
    let gaps: Vec<f32> = stages
        .iter()
        .zip(ends)
        .map(|((v, _), end)| end - v)
        .collect();
    let (last_gap, gaps) = gaps.split_last().unwrap_or((&0.0, &[]));
    let widest = gaps.iter().copied().fold(0.0, f32::max);
    let narrowest = gaps.iter().copied().fold(127.0, f32::min);
    let starts_low = stages.first().is_some_and(|(value, _)| *value <= widest);
    let is_even = widest - narrowest <= 2.0 && *last_gap <= widest + 2.0 && starts_low;
    // Nothing plays while the pedal is closed, which isn't a step here
    if is_even && is_empty(&stages[0].1) {
        stages.remove(0);
    }
    if is_even && stages.len() <= usize::from(MAX_STEPS) {
        return stages
            .into_iter()
            .map(|(_, registration)| registration)
            .collect();
    }
    let registration_at = |step: u8| {
        let position = 127.0 * f32::from(step) / f32::from(MAX_STEPS);
        let stage = stages.iter().rev().find(|(value, _)| *value <= position);
        stage
            .map(|(_, registration)| registration.clone())
            .unwrap_or_default()
    };
    (1..=MAX_STEPS).map(registration_at).collect()
}

/// Removes the number of a list, as in "04. Crescendo pedal".
pub fn strip_number(name: &str) -> &str {
    match name.split_once(". ") {
        Some((number, rest)) if number.starts_with(|c: char| c.is_ascii_digit()) => rest.trim(),
        _ => name.trim(),
    }
}

/// What a switch turns on through others that follow it.
fn find_targets<'a>(
    switch_id: &'a str,
    targets: &HashMap<&str, Vec<Target>>,
    links: &HashMap<&'a str, Vec<&'a str>>,
) -> Vec<Target> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut waiting = VecDeque::from([switch_id]);
    while let Some(id) = waiting.pop_front() {
        if !seen.insert(id) {
            continue;
        }
        found.extend(targets.get(id).into_iter().flatten().cloned());
        waiting.extend(links.get(id).into_iter().flatten());
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::{Coupler, Manual, Stop, SwitchFunction};

    fn organ() -> Organ {
        let stop = |id: &str| Stop {
            name: format!("Stop {id}"),
            id_str: id.into(),
            manual_id: Some("1".into()),
            ..Default::default()
        };
        Organ {
            manuals: vec![Manual {
                id_str: "1".into(),
                ..Default::default()
            }],
            stops: vec![stop("7"), stop("8")],
            couplers: vec![Coupler {
                id_str: "II-I".into(),
                control: SwitchLogic::Follows {
                    function: SwitchFunction::And,
                    switch_ids: vec!["90".into()],
                },
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn combination(id: &str, type_code: &str, name: &str) -> XmlCombination {
        XmlCombination {
            id: id.into(),
            name: name.into(),
            type_code: type_code.into(),
            switch_id: format!("call {id}"),
            allows_capture: "N".into(),
            can_turn_off: "Y".into(),
        }
    }

    fn element(combination_id: &str, switch_id: &str, is_on: &str) -> XmlCombinationElement {
        XmlCombinationElement {
            combination_id: combination_id.into(),
            switch_id: switch_id.into(),
            is_on: is_on.into(),
        }
    }

    #[test]
    fn finds_stops_and_couplers_through_the_switches_that_follow() {
        let organ = organ();
        let mut changeable = combination("22", FIXED, "Free");
        changeable.allows_capture = "Y".into();
        let combinations = [
            combination("10", CRESCENDO, "Step 0"),
            combination("11", CRESCENDO, "Step 1"),
            combination("12", CRESCENDO, "Step 2"),
            combination("20", FIXED, "5. Tutti"),
            combination("21", FIXED, "Empty"),
            changeable,
            combination("23", FIXED, "Only one stop"),
        ];
        let elements = [
            element("10", "1", "N"),
            element("11", "1", "Y"),
            element("12", "1", "Y"),
            element("12", "2", "Y"),
            element("20", "1", "Y"),
            element("20", "2", "Y"),
            element("20", "3", "N"),
            element("22", "1", "Y"),
            element("22", "3", "N"),
            element("23", "1", "Y"),
        ];
        let switch_of_stop = [("7", "70"), ("8", "80")].map(|(a, b)| (a.into(), b.into()));
        // 1 turns on the stop 7 through 5, and 2 the coupler. The links form a circle.
        let links = [
            ("1", vec!["5"]),
            ("5", vec!["70", "1"]),
            ("2", vec!["90"]),
            ("3", vec!["80"]),
        ];
        let (switch_of_stop, links) = (switch_of_stop.into(), links.into());
        let reader =
            CombinationReader::new(&organ, &combinations, &elements, &switch_of_stop, &links);

        let stage = |value, switch_id| Stage {
            control_id: "5",
            value,
            switch_id,
        };
        // Not in the order of the file, but of the pedal
        let stages = [
            stage("100", "call 12"),
            stage("0", "call 10"),
            stage("50", "call 11"),
        ];
        let controls = [("4", "Swell"), ("5", "04. Crescendo pedal")];
        let controls = controls.map(|(id, name)| XmlControl {
            id: id.into(),
            name: name.into(),
            ..Default::default()
        });
        let pedals = reader.read_crescendos(&stages, &controls);
        assert_eq!(pedals.len(), 1);
        assert_eq!(
            (&*pedals[0].name, pedals[0].step_count),
            ("Crescendo pedal", 2)
        );
        let stops = pedals[0].list_stops(&organ);
        assert_eq!(stops, [((0, None), &BTreeSet::from([1, 2]))]);
        assert_eq!(pedals[0].couplers["II-I"], BTreeSet::from([2]));

        let fixed = reader.read_fixed();
        assert_eq!(fixed.len(), 1);
        assert_eq!(fixed[0].name, "Tutti");
        assert_eq!(fixed[0].state.stops[0].channels, BTreeSet::from([0]));
        assert_eq!(fixed[0].state.couplers, BTreeSet::from(["II-I".into()]));
    }

    #[test]
    fn keeps_the_places_and_the_end_of_uneven_or_long_crescendos() {
        let stage = |value: f32, index: usize| (value, (BTreeSet::from([index]), BTreeSet::new()));
        let none = |value: f32| (value, Registration::default());
        let to_stops = |stages| -> Vec<Option<usize>> {
            let steps = to_even_steps(stages).into_iter();
            steps.map(|(stops, _)| stops.first().copied()).collect()
        };
        let even = vec![none(0.0), stage(42.0, 1), stage(85.0, 2), stage(127.0, 3)];
        assert_eq!(to_stops(even), [Some(1), Some(2), Some(3)]);

        let uneven = to_stops(vec![
            none(0.0),
            stage(64.0, 1),
            stage(96.0, 2),
            stage(127.0, 3),
        ]);
        assert_eq!(uneven.len(), 60);
        assert_eq!((uneven[29], uneven[30]), (None, Some(1)));
        assert_eq!((uneven[58], uneven[59]), (Some(2), Some(3)));

        let long = to_stops((0..=100).map(|i| stage(i as f32 * 1.27, i)).collect());
        assert_eq!((long.len(), long[59]), (60, Some(100)));
    }
}
