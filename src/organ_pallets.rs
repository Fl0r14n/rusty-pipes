use std::collections::{BTreeMap, HashMap, HashSet};

/// Turns a switch on while the source and the condition are on.
pub struct Link<'a> {
    pub source: &'a str,
    /// None if there is none, or if it has to be off
    pub condition: Option<&'a str>,
}

/// A stop by its ID and the ID of its division, which has its keys.
pub type StopOfDivision<'a> = (&'a str, &'a str);

/// The ID of the division and the MIDI note.
pub type Key<'a> = (&'a str, u8);

/// What has to be on for a switch to be on. Neither if it always is.
type Need<'a> = (Option<StopOfDivision<'a>>, Option<Key<'a>>);

/// The switches between the keys and the pipes of a Hauptwerk organ. Some organs have no
/// list of the ranks of their stops, but open each pipe with a switch of its own.
#[derive(Default)]
pub struct Pallets<'a> {
    /// By the switch that they turn on
    pub links: HashMap<&'a str, Vec<Link<'a>>>,
    pub stops: HashMap<&'a str, Vec<StopOfDivision<'a>>>,
    pub keys: HashMap<&'a str, Vec<Key<'a>>>,
    /// Switches that are on unless the player turns them off
    pub always_on: HashSet<&'a str>,
}

impl<'a> Pallets<'a> {
    /// The stops with their keys that open the pipe of a switch.
    pub fn find_players(&self, switch_id: &'a str) -> Vec<(&'a str, u8)> {
        let needs = self.find_needs(switch_id, &mut Vec::new());
        let to_player = |need: Need<'a>| match need {
            // A stop has the keys of its division, others come from couplers
            (Some((stop_id, stop_division)), Some((division, note)))
                if stop_division == division =>
            {
                Some((stop_id, note))
            }
            _ => None,
        };
        let mut players: Vec<_> = needs.into_iter().filter_map(to_player).collect();
        players.sort_unstable();
        players.dedup();
        players
    }

    /// Each need alone is enough to turn the switch on. `path` has the switches that led here,
    /// as links can form a circle.
    fn find_needs(&self, switch_id: &'a str, path: &mut Vec<&'a str>) -> HashSet<Need<'a>> {
        let stops = self.stops.get(switch_id).into_iter().flatten();
        let keys = self.keys.get(switch_id).into_iter().flatten();
        let mut needs: HashSet<Need> = stops.map(|stop| (Some(*stop), None)).collect();
        needs.extend(keys.map(|key| (None, Some(*key))));
        if !needs.is_empty() || path.contains(&switch_id) {
            return needs;
        }
        if self.always_on.contains(switch_id) {
            needs.insert((None, None));
        }
        path.push(switch_id);
        for link in self.links.get(switch_id).into_iter().flatten() {
            let of_source = self.find_needs(link.source, path);
            if of_source.is_empty() {
                continue;
            }
            let Some(condition) = link.condition else {
                needs.extend(of_source);
                continue;
            };
            let of_condition = self.find_needs(condition, path);
            for source in &of_source {
                needs.extend(of_condition.iter().filter_map(|need| join(*source, *need)));
            }
        }
        path.pop();
        needs
    }
}

/// None if they need two different stops or keys.
fn join<'a>(a: Need<'a>, b: Need<'a>) -> Option<Need<'a>> {
    let fits_stop = a.0.is_none() || b.0.is_none() || a.0 == b.0;
    let fits_key = a.1.is_none() || b.1.is_none() || a.1 == b.1;
    (fits_stop && fits_key).then(|| (a.0.or(b.0), a.1.or(b.1)))
}

/// Which pipe of a rank sounds for each key, as the notes of both. A key can play several pipes,
/// so there is one list for the first pipe of all keys, one for the second and so on.
pub fn split_by_key(notes: &[(u8, u8)]) -> Vec<BTreeMap<u8, u8>> {
    let mut lists: Vec<BTreeMap<u8, u8>> = Vec::new();
    let mut notes = notes.to_vec();
    notes.sort_unstable();
    notes.dedup();
    for (key, note) in notes {
        match lists.iter_mut().find(|list| !list.contains_key(&key)) {
            Some(list) => {
                list.insert(key, note);
            }
            None => lists.push(BTreeMap::from([(key, note)])),
        }
    }
    lists
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link<'a>(source: &'a str, condition: &'a str) -> Link<'a> {
        let condition = Some(condition).filter(|id| !id.is_empty());
        Link { source, condition }
    }

    fn pallets() -> Pallets<'static> {
        Pallets {
            stops: HashMap::from([
                ("8'", vec![("1", "great")]),
                ("16'", vec![("2", "pedal")]),
                ("both", vec![("3", "great"), ("4", "pedal")]),
            ]),
            keys: HashMap::from([
                ("key c1", vec![("great", 48)]),
                ("key c2", vec![("great", 60)]),
                ("pedal c0", vec![("pedal", 36)]),
            ]),
            ..Default::default()
        }
    }

    #[test]
    fn finds_the_stop_and_the_key_of_a_pipe() {
        let mut pallets = pallets();
        pallets.links = HashMap::from([
            // A stop with its own key, and a pedal stop that borrows the pipe
            (
                "pipe",
                vec![link("division c1", "8'"), link("16'", "pedal c0")],
            ),
            // The links form a circle
            ("division c1", vec![link("key c1", ""), link("pipe", "")]),
        ]);
        assert_eq!(pallets.find_players("pipe"), [("1", 48), ("2", 36)]);
        assert_eq!(pallets.find_players("noise"), []);
    }

    #[test]
    fn follows_relays_but_not_what_is_normally_off() {
        let mut pallets = pallets();
        pallets.always_on.insert("blower");
        pallets.links = HashMap::from([
            ("relay", vec![link("8'", "blower")]),
            ("pipe", vec![link("coupled", "relay")]),
            // The octave coupler of the same keyboard
            (
                "coupled",
                vec![link("key c2", ""), link("key c1", "octave coupler")],
            ),
            ("trem pipe", vec![link("pipe", "tremulant")]),
        ]);
        assert_eq!(pallets.find_players("pipe"), [("1", 60)]);
        assert_eq!(pallets.find_players("trem pipe"), []);
    }

    #[test]
    fn knows_both_stops_of_a_switch() {
        let mut pallets = pallets();
        let links = vec![link("key c1", "both"), link("pedal c0", "both")];
        pallets.links = HashMap::from([("pipe", links)]);
        assert_eq!(pallets.find_players("pipe"), [("3", 48), ("4", 36)]);
    }

    #[test]
    fn splits_keys_that_play_two_pipes() {
        let lists = split_by_key(&[(37, 25), (36, 36), (36, 43), (36, 36)]);
        assert_eq!(
            lists,
            [
                BTreeMap::from([(36, 36), (37, 25)]),
                BTreeMap::from([(36, 43)])
            ]
        );
    }
}
