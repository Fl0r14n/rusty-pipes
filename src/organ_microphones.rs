use std::collections::{BTreeSet, HashMap, HashSet};

use crate::organ::{Microphone, Rank};
use crate::organ_combinations::{XmlControl, strip_number};

/// Finds the volume control on the console that tells the place of each rank, as an index.
/// It is the one that the most ranks follow, but not all ranks of a stop, as those of the whole
/// organ or of a keyboard do. `sources` has the controls that another one follows, and
/// `controls_of_rank` those that scale its pipes.
pub fn find_groups<'a>(
    controls: &'a [XmlControl],
    sources: &HashMap<&'a str, Vec<&'a str>>,
    controls_of_rank: &HashMap<&'a str, HashSet<&'a str>>,
    ranks_of_stops: &[Vec<&str>],
) -> HashMap<String, usize> {
    let index_of: HashMap<&str, usize> = controls.iter().map(|c| &*c.id).zip(0..).collect();
    let find_visible = |start: &HashSet<&'a str>| -> BTreeSet<usize> {
        let mut waiting: Vec<&str> = start.iter().copied().collect();
        let mut seen = HashSet::new();
        let mut visible = BTreeSet::new();
        while let Some(id) = waiting.pop() {
            if !seen.insert(id) {
                continue;
            }
            match index_of.get(id) {
                Some(&index) if controls[index].clickable == "Y" => {
                    visible.insert(index);
                }
                _ => waiting.extend(sources.get(id).into_iter().flatten()),
            }
        }
        visible
    };
    let visible_of: HashMap<&str, BTreeSet<usize>> = controls_of_rank
        .iter()
        .map(|(rank_id, start)| (*rank_id, find_visible(start)))
        .collect();

    let mut rank_counts: HashMap<usize, usize> = HashMap::new();
    for &index in visible_of.values().flatten() {
        *rank_counts.entry(index).or_default() += 1;
    }
    let mut telling: HashSet<usize> = HashSet::new();
    for ranks in ranks_of_stops {
        let of_ranks: Vec<_> = ranks.iter().filter_map(|id| visible_of.get(id)).collect();
        let is_shared = |index: &usize| of_ranks.iter().all(|visible| visible.contains(index));
        let all = of_ranks.iter().copied().flatten();
        telling.extend(all.filter(|index| !is_shared(index)));
    }
    let to_group = |(rank_id, visible): (&&str, &BTreeSet<usize>)| {
        let order = |index: &&usize| (rank_counts[index], std::cmp::Reverse(**index));
        let of_place = visible.iter().filter(|index| telling.contains(index));
        Some((rank_id.to_string(), *of_place.max_by_key(order)?))
    };
    visible_of.iter().filter_map(to_group).collect()
}

/// The places that the player can mix, because a stop has ranks from several of them.
/// Changes the groups of the ranks to indices of the result.
pub fn take_microphones<'a>(
    controls: &[XmlControl],
    ranks_of_stops: impl Iterator<Item = &'a Vec<String>>,
    ranks: &mut HashMap<String, Rank>,
) -> Vec<Microphone> {
    let mut used: BTreeSet<usize> = BTreeSet::new();
    for ids in ranks_of_stops {
        let of_stop = ids.iter().filter_map(|id| ranks.get(id)?.microphone);
        let of_stop: BTreeSet<usize> = of_stop.collect();
        if of_stop.len() > 1 {
            used.extend(of_stop);
        }
    }
    for rank in ranks.values_mut() {
        let place = |group| used.iter().position(|other| *other == group);
        rank.microphone = rank.microphone.and_then(place);
    }
    let used: Vec<&XmlControl> = used.iter().map(|&index| &controls[index]).collect();
    let names = strip_common_words(used.iter().map(|c| strip_number(&c.name)).collect());
    let to_microphone = |(control, name): (&&XmlControl, String)| Microphone {
        name,
        id_str: control.id.clone(),
        default_level: control.default_value.parse().unwrap_or(127).min(127),
    };
    used.iter().zip(names).map(to_microphone).collect()
}

/// "AudioGroup Close" and "AudioGroup Rear" are "Close" and "Rear".
fn strip_common_words(names: Vec<&str>) -> Vec<String> {
    let words: Vec<Vec<&str>> = names
        .iter()
        .map(|n| n.split_whitespace().collect())
        .collect();
    let shortest = words.iter().map(Vec::len).min().unwrap_or(0);
    let is_common = |place: &usize| words.iter().all(|name| name[*place] == words[0][*place]);
    let count = (0..shortest.saturating_sub(1))
        .take_while(is_common)
        .count();
    words.iter().map(|name| name[count..].join(" ")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(id: &str, name: &str, clickable: &str) -> XmlControl {
        XmlControl {
            id: id.into(),
            name: name.into(),
            clickable: clickable.into(),
            default_value: "89".into(),
        }
    }

    #[test]
    fn finds_the_places_that_a_stop_was_recorded_in() {
        let controls = [
            control("great", "Great", "Y"),
            control("close", "05. AudioGroup Close", "Y"),
            control("rear", "06. AudioGroup Rear", "Y"),
            control("mixed 1", "Mixed 1", "N"),
            control("mixed 2", "Mixed 2", "N"),
            control("all", "Master volume", "Y"),
        ];
        // The links of presets form a circle
        let sources = HashMap::from([
            ("mixed 1", vec!["great", "close", "mixed 2"]),
            ("mixed 2", vec!["mixed 1"]),
        ]);
        let controls_of_rank = HashMap::from([
            ("1", HashSet::from(["mixed 1", "all"])),
            ("2", HashSet::from(["rear", "all"])),
            ("3", HashSet::from(["close", "all"])),
            ("4", HashSet::from(["unknown"])),
        ]);
        let ranks_of_stops = [vec!["1", "2"], vec!["3"], vec!["4"]];
        let groups = find_groups(&controls, &sources, &controls_of_rank, &ranks_of_stops);
        assert_eq!(
            groups,
            HashMap::from([("1".into(), 1), ("2".into(), 2), ("3".into(), 1)])
        );

        let to_rank = |id: &str| {
            let rank = Rank {
                microphone: groups.get(id).copied(),
                ..Default::default()
            };
            (id.to_string(), rank)
        };
        let mut ranks = HashMap::from(["1", "2", "3", "4"].map(to_rank));
        let one_place = [vec!["1".to_string()], vec!["2".to_string()]];
        let microphones = take_microphones(&controls, one_place.iter(), &mut ranks);
        assert_eq!(microphones, []);
        assert_eq!(ranks["2"].microphone, None);

        let mut ranks = HashMap::from(["1", "2", "3", "4"].map(to_rank));
        let stops = [vec!["1".to_string(), "2".to_string()]];
        let microphones = take_microphones(&controls, stops.iter(), &mut ranks);
        let names: Vec<_> = microphones.iter().map(|m| (&*m.name, &*m.id_str)).collect();
        assert_eq!(names, [("Close", "close"), ("Rear", "rear")]);
        assert_eq!(microphones[0].default_level, 89);
        let places = ["1", "2", "3", "4"].map(|id| ranks[id].microphone);
        assert_eq!(places, [Some(0), Some(1), Some(0), None]);
    }

    #[test]
    fn keeps_a_word_of_each_name() {
        let names = strip_common_words(vec!["Level", "Level Rear"]);
        assert_eq!(names, ["Level", "Level Rear"]);
        assert_eq!(strip_common_words(Vec::new()), Vec::<String>::new());
    }
}
