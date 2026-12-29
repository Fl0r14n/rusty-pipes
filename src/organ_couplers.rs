use std::collections::{BTreeSet, HashMap, HashSet};

use crate::organ::{Coupler, CouplerKind, Organ};

/// Velocity by MIDI note, for every channel on which keys are held.
pub type HeldKeys = HashMap<u8, HashMap<u8, u8>>;

/// A stop (by index) that plays a MIDI note.
pub type Pipe = (usize, u8);

/// A key that plays the stops of a channel, either held or coupled.
struct KeyPress<'a> {
    channel: u8,
    note: u8,
    velocity: u8,
    via: Option<&'a Coupler>,
}

/// Remembers which pipes sound, so that a pipe that is played by several keys or
/// couplers starts with the first of them and ends with the last one.
#[derive(Debug, Default)]
pub struct SoundingPipes(HashSet<Pipe>);

impl SoundingPipes {
    /// Returns the pipes that have to end, and those that have to start with their velocity.
    pub fn change_to(&mut self, wanted: &HashMap<Pipe, u8>) -> (Vec<Pipe>, Vec<(Pipe, u8)>) {
        let mut ending: Vec<Pipe> = self
            .0
            .iter()
            .copied()
            .filter(|pipe| !wanted.contains_key(pipe))
            .collect();
        let mut starting: Vec<(Pipe, u8)> = wanted
            .iter()
            .filter(|(pipe, _)| !self.0.contains(pipe))
            .map(|(&pipe, &velocity)| (pipe, velocity))
            .collect();
        ending.sort_unstable();
        starting.sort_unstable();
        self.0 = wanted.keys().copied().collect();
        (ending, starting)
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// Returns the pipes that the held keys play, directly or through couplers.
pub fn find_wanted_pipes(
    organ: &Organ,
    stop_channels: &HashMap<usize, BTreeSet<u8>>,
    active_couplers: &BTreeSet<String>,
    held: &HeldKeys,
) -> HashMap<Pipe, u8> {
    let keys = couple_keys(organ, active_couplers, held);
    let mut pipes = HashMap::new();
    for (&stop_index, channels) in stop_channels {
        if stop_index >= organ.stops.len() {
            continue;
        }
        for (&(channel, note), &velocity) in &keys {
            if channels.contains(&channel) {
                let loudest: &mut u8 = pipes.entry((stop_index, note)).or_default();
                *loudest = velocity.max(*loudest);
            }
        }
    }
    pipes
}

/// Returns the velocity of every key that plays, by channel and note. Works like GrandOrgue:
/// whether a coupled key goes on to other couplers is up to the coupler that it came through.
fn couple_keys(
    organ: &Organ,
    active_couplers: &BTreeSet<String>,
    held: &HeldKeys,
) -> HashMap<(u8, u8), u8> {
    let mut couplers = Vec::new();
    let mut silenced = HashSet::new();
    for coupler in &organ.couplers {
        if !active_couplers.contains(&coupler.id_str) {
            continue;
        }
        let Some(source) = organ.channel_of_manual(&coupler.manual_id) else {
            continue;
        };
        if coupler.unison_off {
            silenced.insert(source);
        } else if let Some(target) = organ.channel_of_manual(&coupler.destination_manual_id) {
            couplers.push((source, target, coupler));
        }
    }

    let mut pending: Vec<KeyPress> = Vec::new();
    for (&channel, notes) in held {
        pending.extend(notes.iter().map(|(&note, &velocity)| KeyPress {
            channel,
            note,
            velocity,
            via: None,
        }));
    }
    let mut keys = HashMap::new();
    let mut coupled = HashSet::new();
    // The key that each bass or melody coupler passes on
    let mut outermost: HashMap<usize, (u8, u8)> = HashMap::new();

    while let Some(press) = pending.pop() {
        // Unison off only silences the keys themselves, not what is coupled to them
        if press.via.is_some() || !silenced.contains(&press.channel) {
            let loudest: &mut u8 = keys.entry((press.channel, press.note)).or_default();
            *loudest = press.velocity.max(*loudest);
        }
        for (index, &(source, target, coupler)) in couplers.iter().enumerate() {
            if source != press.channel
                || !coupler.covers(press.note)
                || !press.via.is_none_or(|via| via.passes_on_to(coupler))
            {
                continue;
            }
            let key = (press.note, press.velocity);
            match coupler.kind {
                CouplerKind::Normal => {
                    // Couplers can form a circle
                    if coupled.insert((index, press.note)) {
                        pending.extend(coupler.shift(key, target));
                    }
                }
                CouplerKind::Bass => {
                    let lowest = outermost.entry(index).or_insert(key);
                    *lowest = key.min(*lowest);
                }
                CouplerKind::Melody => {
                    let highest = outermost.entry(index).or_insert(key);
                    *highest = key.max(*highest);
                }
            }
        }
    }

    for (index, key) in outermost {
        let (_, target, coupler) = couplers[index];
        if let Some(press) = coupler.shift(key, target) {
            keys.entry((press.channel, press.note))
                .or_insert(press.velocity);
        }
    }
    keys
}

impl Coupler {
    fn covers(&self, note: u8) -> bool {
        let first = usize::from(self.first_midi_note);
        (first..first + self.key_count).contains(&usize::from(note))
    }

    fn is_intermanual(&self) -> bool {
        self.manual_id != self.destination_manual_id
    }

    /// Whether keys that come through this coupler also go through the next one.
    fn passes_on_to(&self, next: &Coupler) -> bool {
        let through = &self.couples_through;
        match (next.key_shift.signum(), next.is_intermanual()) {
            (0, _) => through.unison_intermanual,
            (1, true) => through.upward_intermanual,
            (1, false) => through.upward_intramanual,
            (_, true) => through.downward_intermanual,
            (_, false) => through.downward_intramanual,
        }
    }

    /// Returns the key that is played on the other manual, if it has that note.
    fn shift(&self, (note, velocity): (u8, u8), channel: u8) -> Option<KeyPress<'_>> {
        let note = u8::try_from(i32::from(note) + self.key_shift).ok()?;
        (note < 128).then_some(KeyPress {
            channel,
            note,
            velocity,
            via: Some(self),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::{CoupleThrough, Manual, Stop};

    const PEDAL: &str = "000";
    const GREAT: &str = "001";
    const SWELL: &str = "002";

    /// Three manuals on the channels 0 to 2 with one stop each, which has the same index.
    fn organ(couplers: Vec<Coupler>) -> Organ {
        let ids = [PEDAL, GREAT, SWELL].map(str::to_string);
        Organ {
            stops: ids
                .iter()
                .map(|id| Stop {
                    manual_id: Some(id.clone()),
                    ..Default::default()
                })
                .collect(),
            manuals: ids
                .into_iter()
                .map(|id_str| Manual {
                    id_str,
                    ..Default::default()
                })
                .collect(),
            couplers,
            ..Default::default()
        }
    }

    fn coupler(id: &str, played: &str, sounding: &str, key_shift: i32) -> Coupler {
        Coupler {
            id_str: id.to_string(),
            manual_id: played.to_string(),
            destination_manual_id: sounding.to_string(),
            key_shift,
            ..Default::default()
        }
    }

    /// Returns the sounding pipes if all stops and couplers are on.
    fn play(organ: &Organ, keys: &[(u8, u8)]) -> Vec<Pipe> {
        let stop_channels = (0..3).map(|i| (i, BTreeSet::from([i as u8]))).collect();
        let active = organ.couplers.iter().map(|c| c.id_str.clone()).collect();
        let mut held = HeldKeys::new();
        for &(channel, note) in keys {
            held.entry(channel).or_default().insert(note, 100);
        }
        let mut pipes: Vec<_> = find_wanted_pipes(organ, &stop_channels, &active, &held)
            .into_keys()
            .collect();
        pipes.sort_unstable();
        pipes
    }

    #[test]
    fn plays_the_coupled_manual_as_well() {
        let organ = organ(vec![coupler("1", GREAT, SWELL, 0)]);
        assert_eq!(play(&organ, &[(1, 60)]), [(1, 60), (2, 60)]);
        // Only in this direction
        assert_eq!(play(&organ, &[(2, 60)]), [(2, 60)]);
        assert_eq!(play(&organ, &[]), []);
    }

    #[test]
    fn couplers_that_are_off_do_nothing() {
        let organ = organ(vec![coupler("1", GREAT, SWELL, 0)]);
        let stop_channels = HashMap::from([(2, BTreeSet::from([2]))]);
        let held = HeldKeys::from([(1, HashMap::from([(60, 100)]))]);
        let find = |active| find_wanted_pipes(&organ, &stop_channels, &active, &held);
        assert!(find(BTreeSet::new()).is_empty());
        assert_eq!(find(BTreeSet::from(["1".into()])), [((2, 60), 100)].into());
    }

    #[test]
    fn a_pipe_ends_with_the_last_key_that_plays_it() {
        let organ = organ(vec![coupler("1", GREAT, SWELL, 0)]);
        let mut sounding = SoundingPipes::default();
        let mut change = |keys: &[(u8, u8)]| {
            let wanted = play(&organ, keys).into_iter().map(|p| (p, 100)).collect();
            let (ending, starting) = sounding.change_to(&wanted);
            (ending, starting.into_iter().map(|(p, _)| p).collect())
        };
        assert_eq!(change(&[(1, 60)]), (vec![], vec![(1, 60), (2, 60)]));
        assert_eq!(change(&[(1, 60), (2, 60)]), (vec![], vec![]));
        assert_eq!(change(&[(2, 60)]), (vec![(1, 60)], vec![]));
        assert_eq!(change(&[]), (vec![(2, 60)], vec![]));
    }

    #[test]
    fn shifts_the_keys_of_octave_couplers() {
        let organ = organ(vec![
            coupler("1", GREAT, GREAT, 12),
            coupler("2", GREAT, SWELL, -12),
        ]);
        assert_eq!(play(&organ, &[(1, 60)]), [(1, 60), (1, 72), (2, 48)]);
        // There is nothing beyond the last MIDI note
        assert_eq!(play(&organ, &[(1, 5)]), [(1, 5), (1, 17)]);
        assert_eq!(play(&organ, &[(1, 120)]), [(1, 120), (2, 108)]);
    }

    #[test]
    fn unison_off_leaves_only_coupled_keys() {
        let mut unison_off = coupler("1", GREAT, GREAT, 0);
        unison_off.unison_off = true;
        let organ = organ(vec![
            unison_off,
            coupler("2", GREAT, GREAT, 12),
            coupler("3", PEDAL, GREAT, 0),
        ]);
        assert_eq!(play(&organ, &[(1, 60)]), [(1, 72)]);
        assert_eq!(play(&organ, &[(0, 40)]), [(0, 40), (1, 40)]);
    }

    #[test]
    fn couplers_only_act_on_coupled_keys_if_the_organ_says_so() {
        let mut to_great = coupler("1", PEDAL, GREAT, 0);
        let to_swell = coupler("2", GREAT, SWELL, 0);
        let separate = organ(vec![to_great.clone(), to_swell.clone()]);
        assert_eq!(play(&separate, &[(0, 40)]), [(0, 40), (1, 40)]);

        to_great.couples_through = CoupleThrough {
            unison_intermanual: true,
            ..Default::default()
        };
        let chained = organ(vec![to_great, to_swell]);
        assert_eq!(play(&chained, &[(0, 40)]), [(0, 40), (1, 40), (2, 40)]);
    }

    #[test]
    fn couplers_in_a_circle_come_to_an_end() {
        let circle = |id, played, sounding| Coupler {
            couples_through: CoupleThrough {
                unison_intermanual: true,
                ..Default::default()
            },
            ..coupler(id, played, sounding, 0)
        };
        let organ = organ(vec![circle("1", GREAT, SWELL), circle("2", SWELL, GREAT)]);
        assert_eq!(play(&organ, &[(1, 60)]), [(1, 60), (2, 60)]);
    }

    #[test]
    fn bass_and_melody_couplers_pass_on_one_key() {
        let mut bass = coupler("1", GREAT, PEDAL, 0);
        bass.kind = CouplerKind::Bass;
        let mut melody = coupler("2", GREAT, SWELL, 0);
        melody.kind = CouplerKind::Melody;
        let organ = organ(vec![bass, melody]);
        let chord = [(1, 60), (1, 64), (1, 67)];
        assert_eq!(
            play(&organ, &chord),
            [(0, 60), (1, 60), (1, 64), (1, 67), (2, 67)]
        );
    }

    #[test]
    fn couples_only_the_keys_in_its_range() {
        let mut short = coupler("1", GREAT, SWELL, 0);
        short.first_midi_note = 36;
        short.key_count = 12;
        let organ = organ(vec![short]);
        assert_eq!(play(&organ, &[(1, 47)]), [(1, 47), (2, 47)]);
        assert_eq!(play(&organ, &[(1, 48)]), [(1, 48)]);
    }
}
