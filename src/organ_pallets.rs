use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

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

/// What has to be on for a switch to be on. Nothing if it always is.
#[derive(Default, Clone, Copy, PartialEq, Eq, Hash)]
struct Need<'a> {
    stop: Option<StopOfDivision<'a>>,
    key: Option<Key<'a>>,
    /// By its ID
    tremulant: Option<&'a str>,
}

/// The switches between the keys and the pipes of a Hauptwerk organ. Some organs have no
/// list of the ranks of their stops, but open each pipe with a switch of its own.
#[derive(Default)]
pub struct Pallets<'a> {
    /// By the switch that they turn on
    pub links: HashMap<&'a str, Vec<Link<'a>>>,
    pub stops: HashMap<&'a str, Vec<StopOfDivision<'a>>>,
    pub keys: HashMap<&'a str, Vec<Key<'a>>>,
    /// Switches that are only on while one of these tremulants is on, with their IDs
    pub tremulants: HashMap<&'a str, Vec<&'a str>>,
    /// Switches that are on unless the player turns them off
    pub always_on: HashSet<&'a str>,
}

impl<'a> Pallets<'a> {
    pub fn search<'p>(&'p self) -> PlayerSearch<'p, 'a> {
        PlayerSearch {
            pallets: self,
            path: Vec::new(),
            finished: HashMap::new(),
        }
    }
}

/// Finds who opens a pipe. Many pipes share switches, so it remembers what it has found.
pub struct PlayerSearch<'p, 'a> {
    pallets: &'p Pallets<'a>,
    /// The switches that led to the current one, as links can form a circle
    path: Vec<&'a str>,
    finished: HashMap<&'a str, Rc<HashSet<Need<'a>>>>,
}

impl<'a> PlayerSearch<'_, 'a> {
    /// The stops with their keys that open the pipe of a switch.
    pub fn find_players(&mut self, switch_id: &'a str) -> Vec<(&'a str, u8)> {
        self.find_players_with(switch_id, |need| need.tremulant.is_none())
    }

    /// The same for pipes that only sound while a tremulant is on, with its ID.
    pub fn find_tremulant_players(&mut self, switch_id: &'a str) -> Vec<((&'a str, u8), &'a str)> {
        let always = self.find_players(switch_id);
        let (needs, _) = self.find_needs(switch_id);
        let mut tremulants: Vec<&str> = needs.iter().filter_map(|need| need.tremulant).collect();
        tremulants.sort_unstable();
        tremulants.dedup();
        let mut found = Vec::new();
        for id in tremulants {
            let players = self.find_players_with(switch_id, |need| need.tremulant == Some(id));
            let players = players
                .into_iter()
                .filter(|player| !always.contains(player));
            found.extend(players.map(|player| (player, id)));
        }
        found
    }

    fn find_players_with(
        &mut self,
        switch_id: &'a str,
        is_wanted: impl Fn(&Need<'a>) -> bool,
    ) -> Vec<(&'a str, u8)> {
        let (needs, _) = self.find_needs(switch_id);
        let to_player = |need: &Need<'a>| match (need.stop, need.key) {
            // A stop has the keys of its division, others come from couplers
            (Some((stop_id, stop_division)), Some((division, note)))
                if stop_division == division =>
            {
                Some((stop_id, note))
            }
            _ => None,
        };
        let needs = needs.iter().filter(|need| is_wanted(need));
        let mut players: Vec<_> = needs.filter_map(to_player).collect();
        players.sort_unstable();
        players.dedup();
        players
    }

    /// Each need alone is enough to turn the switch on. Also returns the first place in the path
    /// that a circle leads back to. The needs are not complete if it is before this switch.
    fn find_needs(&mut self, switch_id: &'a str) -> (Rc<HashSet<Need<'a>>>, usize) {
        if let Some(needs) = self.finished.get(switch_id) {
            return (Rc::clone(needs), usize::MAX);
        }
        if let Some(place) = self.path.iter().position(|id| *id == switch_id) {
            return (Rc::default(), place);
        }
        let pallets = self.pallets;
        let stops = pallets.stops.get(switch_id).into_iter().flatten();
        let keys = pallets.keys.get(switch_id).into_iter().flatten();
        let of_stop = |stop: &StopOfDivision<'a>| Need {
            stop: Some(*stop),
            ..Default::default()
        };
        let of_key = |key: &Key<'a>| Need {
            key: Some(*key),
            ..Default::default()
        };
        let of_tremulant = |id: &&'a str| Need {
            tremulant: Some(*id),
            ..Default::default()
        };
        let mut needs: HashSet<Need> = stops.map(of_stop).collect();
        needs.extend(keys.map(of_key));
        let tremulants = pallets.tremulants.get(switch_id).into_iter().flatten();
        needs.extend(tremulants.map(of_tremulant));
        let is_end = !needs.is_empty();
        if pallets.always_on.contains(switch_id) && !is_end {
            needs.insert(Need::default());
        }

        let own_place = self.path.len();
        let mut circle = usize::MAX;
        self.path.push(switch_id);
        let links = pallets.links.get(switch_id).filter(|_| !is_end);
        for link in links.into_iter().flatten() {
            let (of_source, place) = self.find_needs(link.source);
            circle = circle.min(place);
            let Some(condition) = link.condition else {
                needs.extend(of_source.iter());
                continue;
            };
            let (of_condition, place) = self.find_needs(condition);
            circle = circle.min(place);
            for source in of_source.iter() {
                needs.extend(of_condition.iter().filter_map(|need| join(*source, *need)));
            }
        }
        self.path.pop();

        let needs = Rc::new(needs);
        if circle < own_place {
            return (needs, circle);
        }
        self.finished.insert(switch_id, Rc::clone(&needs));
        (needs, usize::MAX)
    }
}

/// None if they need two different stops, keys or tremulants.
fn join<'a>(a: Need<'a>, b: Need<'a>) -> Option<Need<'a>> {
    fn fits<T: PartialEq>(a: Option<T>, b: Option<T>) -> bool {
        a.is_none() || b.is_none() || a == b
    }
    let fits_all = fits(a.stop, b.stop) && fits(a.key, b.key) && fits(a.tremulant, b.tremulant);
    fits_all.then(|| Need {
        stop: a.stop.or(b.stop),
        key: a.key.or(b.key),
        tremulant: a.tremulant.or(b.tremulant),
    })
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
        assert_eq!(
            pallets.search().find_players("pipe"),
            [("1", 48), ("2", 36)]
        );
        assert_eq!(pallets.search().find_players("noise"), []);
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
        assert_eq!(pallets.search().find_players("pipe"), [("1", 60)]);
        assert_eq!(pallets.search().find_players("trem pipe"), []);
    }

    #[test]
    fn finds_pipes_that_need_a_tremulant() {
        let mut pallets = pallets();
        pallets.tremulants.insert("shaking", vec!["1"]);
        pallets.always_on.insert("still");
        pallets.links = HashMap::from([
            ("route", vec![link("key c1", "8'")]),
            ("still pipe", vec![link("route", "still")]),
            ("trem pipe", vec![link("route", "shaking")]),
            (
                "any pipe",
                vec![link("route", "still"), link("route", "shaking")],
            ),
        ]);
        let mut search = pallets.search();
        assert_eq!(search.find_players("still pipe"), [("1", 48)]);
        assert_eq!(search.find_tremulant_players("still pipe"), []);
        assert_eq!(search.find_players("trem pipe"), []);
        let found = search.find_tremulant_players("trem pipe");
        assert_eq!(found, [(("1", 48), "1")]);
        assert_eq!(search.find_players("any pipe"), [("1", 48)]);
        assert_eq!(search.find_tremulant_players("any pipe"), []);
    }

    #[test]
    fn finds_all_players_behind_a_circle() {
        let mut pallets = pallets();
        pallets.links = HashMap::from([
            ("a", vec![link("b", ""), link("key c1", "8'")]),
            ("b", vec![link("a", ""), link("key c2", "8'")]),
        ]);
        // What the first search has remembered must not hide anything from the second one
        let mut search = pallets.search();
        assert_eq!(search.find_players("a"), [("1", 48), ("1", 60)]);
        assert_eq!(search.find_players("b"), [("1", 48), ("1", 60)]);
    }

    #[test]
    fn copes_with_many_routes() {
        let names: Vec<String> = (0..60).map(|layer| layer.to_string()).collect();
        let mut pallets = pallets();
        let both = |to: &'static str| vec![link(to, ""), link(to, "8'")];
        pallets.links.insert("0", both("key c1"));
        let names: &'static [String] = names.leak();
        for pair in names.windows(2) {
            pallets.links.insert(&pair[1], both(&pair[0]));
        }
        assert_eq!(pallets.search().find_players("59"), [("1", 48)]);
    }

    #[test]
    fn knows_both_stops_of_a_switch() {
        let mut pallets = pallets();
        let links = vec![link("key c1", "both"), link("pedal c0", "both")];
        pallets.links = HashMap::from([("pipe", links)]);
        assert_eq!(
            pallets.search().find_players("pipe"),
            [("3", 48), ("4", 36)]
        );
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
