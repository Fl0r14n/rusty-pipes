use anyhow::{Result, ensure};
use midly::{MetaMessage, MidiMessage, Smf, TrackEventKind};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::midi::get_midi_duration_seconds;
use crate::organ::Organ;

/// The internal channel that plays each channel of a MIDI file, or `None` for silence.
pub type FileRoutes = [Option<u8>; 16];

/// Shared with the player, so that changes are heard while a file is played.
pub type SharedFileRoutes = Arc<Mutex<FileRoutes>>;

/// The choices for one file: the internal channel of each channel in the file.
pub type SavedFileRoutes = BTreeMap<u8, Option<u8>>;

/// Every channel plays the internal channel with the same number.
pub fn get_unchanged_routes() -> FileRoutes {
    std::array::from_fn(|channel| Some(channel as u8))
}

/// A channel of a MIDI file that has notes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChannel {
    pub channel: u8,
    /// The name of its track, which can be empty
    pub name: String,
    pub note_count: usize,
    pub lowest_note: u8,
    pub highest_note: u8,
}

/// Marks the files of our own recorder. Their channels are already internal ones.
pub const RECORDING_MARK: &[u8] = b"Recorded with Rusty Pipes";

const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;

pub struct MidiFileInfo {
    pub channels: Vec<FileChannel>,
    /// Whether it was recorded with this app
    pub is_recording: bool,
    pub duration_secs: u32,
}

pub fn read_midi_file(path: &Path) -> Result<MidiFileInfo> {
    // Devices and pipes could be read forever
    let metadata = fs::metadata(path)?;
    ensure!(metadata.is_file(), "Not a file");
    ensure!(metadata.len() <= MAX_FILE_BYTES, "The file is too large");
    let data = fs::read(path)?;
    let smf = Smf::parse(&data)?;
    // Older recordings can only be told by their name
    let has_recording_name = path
        .file_name()
        .is_some_and(|name| name.to_string_lossy().ends_with("_virtual.mid"));
    Ok(MidiFileInfo {
        channels: list_file_channels(&smf),
        is_recording: has_recording_name || has_recording_mark(&smf),
        duration_secs: get_midi_duration_seconds(&smf) as u32,
    })
}

fn has_recording_mark(smf: &Smf) -> bool {
    let mark = TrackEventKind::Meta(MetaMessage::Text(RECORDING_MARK));
    smf.tracks.iter().flatten().any(|event| event.kind == mark)
}

fn list_file_channels(smf: &Smf) -> Vec<FileChannel> {
    let mut channels = BTreeMap::<u8, FileChannel>::new();
    for track in &smf.tracks {
        let name = track.iter().find_map(|event| match event.kind {
            TrackEventKind::Meta(MetaMessage::TrackName(name)) => {
                Some(String::from_utf8_lossy(name).trim().to_string())
            }
            _ => None,
        });
        let used_channels: BTreeSet<u8> = track
            .iter()
            .filter_map(|event| match event.kind {
                TrackEventKind::Midi {
                    channel,
                    message: MidiMessage::NoteOn { .. },
                } => Some(channel.as_int()),
                _ => None,
            })
            .collect();
        // With several channels in one track, its name is the title of the piece
        let name = name
            .filter(|_| used_channels.len() == 1)
            .unwrap_or_default();
        for event in track {
            let TrackEventKind::Midi { channel, message } = event.kind else {
                continue;
            };
            let MidiMessage::NoteOn { key, vel } = message else {
                continue;
            };
            if vel == 0 {
                continue;
            }
            let (channel, note) = (channel.as_int(), key.as_int());
            let entry = channels.entry(channel).or_insert_with(|| FileChannel {
                channel,
                name: name.clone(),
                note_count: 0,
                lowest_note: note,
                highest_note: note,
            });
            entry.note_count += 1;
            entry.lowest_note = entry.lowest_note.min(note);
            entry.highest_note = entry.highest_note.max(note);
        }
    }
    channels.into_values().collect()
}

/// The highest key of a large pedalboard (G4).
const HIGHEST_PEDAL_NOTE: u8 = 67;

fn list_words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// Every channel of a recording goes back to the keyboard it was played on.
pub fn get_recording_routes(organ: &Organ, channels: &[FileChannel]) -> SavedFileRoutes {
    let first_manual = organ.channel_of_first_manual();
    let find_route = |c: u8| match organ.list_keyboards().any(|(channel, _)| channel == c) {
        true => c,
        false => first_manual,
    };
    channels
        .iter()
        .map(|c| (c.channel, Some(find_route(c.channel))))
        .collect()
}

/// Suggests a keyboard for each channel: the one its track is named after, the pedal
/// for the lowest part, and the first manual for everything else.
pub fn suggest_file_routes(organ: &Organ, channels: &[FileChannel]) -> SavedFileRoutes {
    let keyboards: Vec<_> = organ.list_keyboards().collect();
    let pedal = keyboards.iter().find(|(_, manual)| manual.is_pedal);
    let pedal = pedal.map(|(channel, _)| *channel);
    let find_by_name = |channel: &FileChannel| {
        let words = list_words(&channel.name);
        let is_pedal_word = |word: &String| word.starts_with("ped") || word.starts_with("péd");
        if pedal.is_some() && words.iter().any(is_pedal_word) {
            return pedal;
        }
        let named = keyboards.iter().filter_map(|(channel, manual)| {
            let keyboard = list_words(&organ.keyboard_name(&manual.id_str));
            let is_named =
                !keyboard.is_empty() && words.windows(keyboard.len()).any(|w| w == keyboard);
            is_named.then_some((keyboard.len(), *channel))
        });
        named.max().map(|(_, channel)| channel)
    };

    let mut routes: SavedFileRoutes = channels
        .iter()
        .map(|c| (c.channel, find_by_name(c)))
        .collect();
    let has_pedal = routes
        .values()
        .any(|route| pedal.is_some() && *route == pedal);
    let lowest = channels
        .iter()
        .min_by_key(|c| (c.lowest_note, c.highest_note));
    // The lower one of two parts is more likely the left hand
    let may_be_pedal =
        |c: &&FileChannel| channels.len() > 2 && !has_pedal && c.highest_note <= HIGHEST_PEDAL_NOTE;
    if let Some(lowest) = lowest.filter(may_be_pedal) {
        // The pedal is often written once more in another octave
        let is_pedal_part = |c: &&FileChannel| c.note_count == lowest.note_count;
        for part in channels.iter().filter(is_pedal_part) {
            routes
                .entry(part.channel)
                .and_modify(|route| *route = route.or(pedal));
        }
    }
    let first_manual = organ.channel_of_first_manual();
    for route in routes.values_mut() {
        *route = route.or(Some(first_manual));
    }
    routes
}

/// The notes of a file that sound, with the internal channel they were sent to. A note
/// has to end there, even if another keyboard was chosen in the meantime.
#[derive(Default)]
pub struct SoundingFileNotes(HashMap<(u8, u8), u8>);

impl SoundingFileNotes {
    /// Returns the internal channel to end the note on, if it still sounds on another
    /// keyboard, and the one to play it on.
    pub fn start(
        &mut self,
        routes: &SharedFileRoutes,
        channel: u8,
        note: u8,
    ) -> (Option<u8>, Option<u8>) {
        let route = routes.lock().unwrap()[channel as usize & 15];
        let old_route = self.0.get(&(channel, note)).copied();
        let ended = match old_route {
            Some(_) if old_route != route => self.stop(channel, note),
            _ => None,
        };
        if let Some(route) = route {
            self.0.insert((channel, note), route);
        }
        (ended, route)
    }

    /// Returns the internal channel to end the note on, unless another channel of the
    /// file still holds the same key there.
    pub fn stop(&mut self, channel: u8, note: u8) -> Option<u8> {
        let route = self.0.remove(&(channel, note))?;
        let is_held = self.0.iter().any(|(&(_, n), &r)| n == note && r == route);
        (!is_held).then_some(route)
    }

    /// Ends the notes of one channel, or all. Returns (note, internal channel).
    pub fn stop_all(&mut self, channel: Option<u8>) -> Vec<(u8, u8)> {
        let keys: Vec<_> = self.0.keys().copied().collect();
        keys.into_iter()
            .filter(|(c, _)| channel.is_none_or(|channel| channel == *c))
            .filter_map(|(c, note)| Some((note, self.stop(c, note)?)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::Manual;

    fn organ() -> Organ {
        let manual = |id: &str, name: &str, is_pedal| Manual {
            id_str: id.to_string(),
            name: name.to_string(),
            is_pedal,
            ..Default::default()
        };
        Organ {
            manuals: vec![
                manual("0", "1. Pedal", true),
                manual("1", "2. Hauptwerk", false),
                manual("2", "3. Schwellwerk", false),
            ],
            ..Default::default()
        }
    }

    fn part(channel: u8, name: &str, note_count: usize, lowest: u8, highest: u8) -> FileChannel {
        FileChannel {
            channel,
            name: name.to_string(),
            note_count,
            lowest_note: lowest,
            highest_note: highest,
        }
    }

    fn suggest(channels: &[FileChannel]) -> Vec<Option<u8>> {
        suggest_file_routes(&organ(), channels)
            .into_values()
            .collect()
    }

    #[test]
    fn suggests_the_pedal_for_the_lowest_part() {
        let toccata = [
            part(0, "RH:1", 1905, 49, 84),
            part(1, "LH:", 1417, 37, 77),
            part(2, "", 329, 36, 59),
        ];
        assert_eq!(suggest(&toccata), [Some(1), Some(1), Some(0)]);
        let doubled = [
            part(0, "", 629, 54, 83),
            part(2, "", 214, 40, 61),
            part(3, "", 214, 28, 61),
        ];
        assert_eq!(suggest(&doubled), [Some(1), Some(0), Some(0)]);
        assert_eq!(suggest(&[part(4, "", 10, 30, 90)]), [Some(1)]);
    }

    #[test]
    fn suggests_keyboards_by_the_name_of_the_track() {
        let named = [
            part(0, "Schwellwerk", 10, 60, 80),
            part(1, "Pedal", 10, 40, 60),
            part(2, "Left", 10, 36, 80),
        ];
        assert_eq!(suggest(&named), [Some(2), Some(0), Some(1)]);
    }

    #[test]
    fn suggests_the_pedal_only_for_parts_that_fit_it() {
        let hands = [part(0, "Right", 10, 60, 84), part(1, "Left", 10, 40, 64)];
        assert_eq!(suggest(&hands), [Some(1), Some(1)]);
        let high = [
            part(0, "", 10, 60, 84),
            part(1, "", 10, 50, 80),
            part(2, "", 12, 40, 72),
        ];
        assert_eq!(suggest(&high), [Some(1), Some(1), Some(1)]);
    }

    #[test]
    fn compares_whole_words_of_names() {
        let mut organ = organ();
        organ.manuals[1].name = "Manual I".to_string();
        organ.manuals[2].name = "Manual II".to_string();
        let channels = [
            part(0, "Manual II", 10, 60, 80),
            part(1, "Stopped Flute", 10, 60, 80),
            part(2, "Ped.", 10, 36, 60),
        ];
        let routes = suggest_file_routes(&organ, &channels);
        assert_eq!(
            routes.into_values().collect::<Vec<_>>(),
            [Some(2), Some(1), Some(0)]
        );
    }

    #[test]
    fn recordings_go_back_to_their_keyboards() {
        let mut recorder = crate::midi_recorder::MidiRecorder::new("Test".to_string());
        for channel in [0, 2, 9] {
            recorder.record(channel, 0x90, 60, 100);
            recorder.record(channel, 0x80, 60, 0);
        }
        let smf = recorder.create_file();
        assert!(has_recording_mark(&smf));
        let routes = get_recording_routes(&organ(), &list_file_channels(&smf));
        assert_eq!(
            routes,
            BTreeMap::from([(0, Some(0)), (2, Some(2)), (9, Some(1))])
        );
    }

    #[test]
    fn the_title_of_a_piece_is_not_the_name_of_a_part() {
        let mut recorder = crate::midi_recorder::MidiRecorder::new("Test".to_string());
        recorder.record(0, 0x90, 60, 100);
        recorder.record(1, 0x90, 40, 100);
        let mut smf = recorder.create_file();
        smf.tracks[0].insert(
            0,
            midly::TrackEvent {
                delta: 0.into(),
                kind: TrackEventKind::Meta(MetaMessage::TrackName(b"Hauptwerk Fugue")),
            },
        );
        assert!(list_file_channels(&smf).iter().all(|c| c.name.is_empty()));
    }

    #[test]
    fn lists_only_channels_with_notes() {
        let mut data = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x18".to_vec();
        data.extend_from_slice(b"\0\xff\x03\x02RH");
        data.extend_from_slice(&[0, 0xB3, 7, 100, 0, 0x92, 60, 64, 9, 0x92, 60, 0]);
        data.extend_from_slice(&[0, 0xff, 0x2f, 0, 0, 0]);
        data.truncate(22 + 22);
        data[21] = 22;
        let channels = list_file_channels(&Smf::parse(&data).unwrap());
        assert_eq!(channels, [part(2, "RH", 1, 60, 60)]);
    }

    #[test]
    fn notes_end_on_the_keyboard_they_started_on() {
        let routes: SharedFileRoutes = Arc::new(Mutex::new(get_unchanged_routes()));
        let mut notes = SoundingFileNotes::default();
        assert_eq!(notes.start(&routes, 0, 60), (None, Some(0)));
        routes.lock().unwrap()[0] = Some(1);
        assert_eq!(notes.stop(0, 60), Some(0));

        // Both hands on the same key
        assert_eq!(notes.start(&routes, 0, 60), (None, Some(1)));
        assert_eq!(notes.start(&routes, 1, 60), (None, Some(1)));
        assert_eq!(notes.stop(0, 60), None);
        assert_eq!(notes.stop(1, 60), Some(1));

        routes.lock().unwrap()[2] = None;
        assert_eq!(notes.start(&routes, 2, 60), (None, None));
        assert_eq!(notes.stop(2, 60), None);

        // The same note again after another keyboard was chosen
        notes.start(&routes, 0, 70);
        routes.lock().unwrap()[0] = Some(2);
        assert_eq!(notes.start(&routes, 0, 70), (Some(1), Some(2)));
        assert_eq!(notes.stop(0, 70), Some(2));
        routes.lock().unwrap()[0] = Some(1);

        notes.start(&routes, 0, 50);
        notes.start(&routes, 1, 50);
        assert_eq!(notes.stop_all(None), [(50, 1)]);
    }
}
