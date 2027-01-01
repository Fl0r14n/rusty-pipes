use anyhow::{Context, Result, anyhow};
use bytemuck::{cast_slice, cast_slice_mut};
use rayon::prelude::*;
use rust_i18n::t;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::SystemTime;

use crate::wav::read_sample_info;
use crate::wav_converter;
use crate::wav_converter::SampleMetadata;

use crate::console_settings::ConsoleSettings;
use crate::organ_cache;
use crate::organ_flac::{self, FlacSample};
use crate::organ_grandorgue;
use crate::organ_hauptwerk;
use crate::organ_library;
use crate::combinations::Combination;
use crate::crescendo::AddedPedal;
use crate::organ_knobs::{Knob, find_columns};
use crate::stop_sound::{SoundProbe, pick_probes};

/// Top-level structure for the entire organ definition.
#[derive(Debug, Default)]
pub struct Organ {
    pub name: String,
    pub stops: Vec<Stop>,
    pub ranks: HashMap<String, Rank>, // Keyed by rank ID (e.g., "013")
    pub windchest_groups: HashMap<String, WindchestGroup>, // Keyed by group ID (e.g. "001")
    pub tremulants: HashMap<String, Tremulant>, // Keyed by tremulant ID (e.g. "001")
    pub manuals: Vec<Manual>,         // Sorted by ID, the pedal comes first
    pub couplers: Vec<Coupler>,
    pub enclosures: Vec<Enclosure>,
    /// Where the pipes were recorded, if the player can mix several places
    pub microphones: Vec<Microphone>,
    /// The generals on the console, as they are labelled there
    pub general_labels: Vec<String>,
    /// The crescendo pedals as the builder has set them, which the player can change
    pub crescendos: Vec<AddedPedal>,
    /// The registrations for the last generals until others are saved there
    pub fixed_combinations: Vec<Combination>,
    pub switches: HashMap<String, Switch>, // Keyed by switch ID (e.g. "001")
    pub base_path: PathBuf,                // The directory containing the .organ file
    pub cache_path: PathBuf,               // The directory for cached converted samples
    pub sample_cache: Option<HashMap<PathBuf, Arc<Vec<f32>>>>, // Cache for loaded samples
    pub metadata_cache: Option<HashMap<PathBuf, Arc<SampleMetadata>>>, // Cache for loop points etc.
}

/// Represents a single stop (a button on the TUI).
#[derive(Debug, Clone, Default)]
pub struct Stop {
    pub name: String,
    pub id_str: String,        // e.g., "013"
    pub rank_ids: Vec<String>, // IDs of ranks it triggers
    /// Division/register prefix for grouping (e.g. "HW", "SW", "P").
    /// Empty when the organ format doesn't carry division metadata.
    pub division_id: String,
    /// The keyboard this stop belongs to, if the organ definition says so.
    pub manual_id: Option<String>,
    /// How the console turns this stop on.
    pub control: SwitchLogic,
    /// True for the mechanical noise of the keys, which isn't a speaking stop.
    pub is_key_noise: bool,
    /// Where the console shows it, if the organ definition says so.
    pub knob: Option<Knob>,
    /// Column of knobs on the console among those of its keyboard, see `find_columns`.
    pub column: Option<u16>,
}

/// Represents a keyboard of the console, including the pedal.
#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct Manual {
    pub name: String,
    pub id_str: String, // e.g., "001"
    pub is_pedal: bool,
    pub first_midi_note: u8,
    pub key_count: usize,
    pub divisional_count: u8, // On the console
    /// Added by the player, after those of the organ.
    pub is_added: bool,
    /// Only keeps the channel of an added one free.
    pub is_removed: bool,
    /// Stops of other keyboards (by index) that an added one plays.
    pub picked_stops: BTreeSet<usize>,
}

impl Manual {
    /// The lowest key and the number of keys. The usual ones if the organ definition
    /// doesn't tell the number.
    pub fn key_range(&self) -> (u8, usize) {
        match (self.key_count, self.is_pedal) {
            (0, true) => (36, 32),
            (0, false) => (36, 61),
            (key_count, _) => (self.first_midi_note, key_count),
        }
    }
}

/// Represents a coupler, which plays the keys of one manual on another one.
#[derive(Debug, Clone)]
pub struct Coupler {
    pub name: String,
    pub id_str: String,
    pub manual_id: String,             // The manual that is played
    pub destination_manual_id: String, // The manual that sounds as well
    pub key_shift: i32,                // In keys, e.g. 12 for a super octave coupler
    pub unison_off: bool,              // Silences the manual's own stops instead of coupling
    pub kind: CouplerKind,
    pub couples_through: CoupleThrough,
    pub first_midi_note: u8, // First key that it acts on
    pub key_count: usize,
    pub control: SwitchLogic,
}

impl Default for Coupler {
    fn default() -> Self {
        Self {
            name: String::new(),
            id_str: String::new(),
            manual_id: String::new(),
            destination_manual_id: String::new(),
            key_shift: 0,
            unison_off: false,
            kind: CouplerKind::default(),
            couples_through: CoupleThrough::default(),
            first_midi_note: 0,
            key_count: 128,
            control: SwitchLogic::default(),
        }
    }
}

/// Which of the pressed keys a coupler passes on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CouplerKind {
    #[default]
    Normal,
    Bass,   // Only the lowest key
    Melody, // Only the highest key
}

/// Which couplers of the destination manual also act on the coupled keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoupleThrough {
    pub unison_intermanual: bool,
    pub upward_intermanual: bool,
    pub downward_intermanual: bool,
    pub upward_intramanual: bool,
    pub downward_intramanual: bool,
}

/// Represents a swell pedal, which changes the volume of its windchest groups.
#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct Enclosure {
    pub name: String,
    pub id_str: String,
    pub min_level_percent: u8, // Volume left when the pedal is fully closed
    pub is_added: bool,        // A crescendo of the player, which has no effect on the volume
}

impl Enclosure {
    /// Returns the volume for the position of the pedal, 0 is closed and 127 open.
    pub fn volume_at(&self, position: u8) -> f32 {
        let closed = f32::from(self.min_level_percent.min(100)) / 100.0;
        closed + (1.0 - closed) * f32::from(position.min(127)) / 127.0
    }
}

/// Represents a switch of the console, e.g. a drawstop knob.
#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct Switch {
    pub name: String,
    pub id_str: String,
    pub control: SwitchLogic,
}

/// How a stop, coupler or switch gets its on/off state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchLogic {
    /// Operated by the player.
    Input { default_on: bool },
    /// Follows other switches.
    Follows {
        function: SwitchFunction,
        switch_ids: Vec<String>,
    },
}

impl Default for SwitchLogic {
    fn default() -> Self {
        SwitchLogic::Input { default_on: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchFunction {
    And,
    Or,
    Not,
    Nand,
    Nor,
    Xor,
}

/// Represents a rank (a set of pipes).
#[allow(dead_code)]
#[derive(Debug, Default)]
pub struct Rank {
    pub name: String,
    pub id_str: String,      // e.g., "013"
    pub division_id: String, // e.g., "SW"
    pub first_midi_note: u8,
    pub pipe_count: usize,
    pub gain_db: f32,
    pub tracker_delay_ms: u32,
    pub windchest_group_id: Option<String>, // Link to a WindchestGroup
    pub enclosures: Arc<[usize]>,           // Indices of the swell pedals that change its volume
    pub microphone: Option<usize>,          // Index of the microphones that recorded it
    /// Keyed by MIDI note number (e.g., 36)
    pub pipes: HashMap<u8, Pipe>,
    pub is_percussive: bool,
    /// Of the lowest pipe in feet, if the organ definition says so
    pub length: Option<f32>,
    /// To find out how the rank sounds
    pub probes: Arc<[SoundProbe]>,
}

impl Rank {
    /// Whether these keys play all pipes of the rank, each at its own note.
    pub fn is_whole(&self, note_of_key: &BTreeMap<u8, u8>) -> bool {
        note_of_key.len() == self.pipes.len() && note_of_key.iter().all(|(key, note)| key == note)
    }

    /// Returns a rank for a stop that plays only some of the pipes, or plays them with other keys.
    pub fn borrow_pipes(&self, id_str: String, note_of_key: &BTreeMap<u8, u8>) -> Rank {
        let to_pipe = |(key, note): (&u8, &u8)| Some((*key, self.pipes.get(note)?.clone()));
        let pipes: HashMap<u8, Pipe> = note_of_key.iter().filter_map(to_pipe).collect();
        // The same pipes sound like a 4' if the keys are an octave lower
        let shift = f32::from(find_usual_shift(note_of_key));
        Rank {
            name: self.name.clone(),
            id_str,
            division_id: self.division_id.clone(),
            first_midi_note: pipes.keys().min().copied().unwrap_or(0),
            pipe_count: pipes.len(),
            windchest_group_id: self.windchest_group_id.clone(),
            enclosures: Arc::clone(&self.enclosures),
            pipes,
            length: self.length.map(|length| length * 2f32.powf(shift / 12.0)),
            probes: Default::default(),
            ..*self
        }
    }
}

/// How many keys most pipes are played above their own one. Some differ, such as a lowest octave
/// that repeats the one above.
fn find_usual_shift(note_of_key: &BTreeMap<u8, u8>) -> i16 {
    let mut counts: BTreeMap<i16, usize> = BTreeMap::new();
    for (key, note) in note_of_key {
        *counts
            .entry(i16::from(*key) - i16::from(*note))
            .or_default() += 1;
    }
    let most = counts.into_iter().max_by_key(|(_, count)| *count);
    most.map_or(0, |(shift, _)| shift)
}

/// The length in feet for a harmonic number of an organ definition, which counts from 64'.
pub fn parse_length(harmonic_number: &str) -> Option<f32> {
    let number: f32 = harmonic_number.trim().parse().ok()?;
    (number > 0.0).then(|| 64.0 / number)
}

/// The microphones of one place, such as close to the pipes or in the back of the church.
/// Each place has its own ranks with the same pipes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Microphone {
    pub name: String,
    pub id_str: String,
    /// From 0 to 127
    pub default_level: u8,
}

impl Microphone {
    pub fn volume_at(level: u8) -> f32 {
        level.min(127) as f32 / 127.0
    }
}

/// Represents a Windchest Group (defines shared tremulants/enclosures).
#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct WindchestGroup {
    pub name: String,
    pub id_str: String,
    pub tremulant_ids: Vec<String>, // IDs of tremulants attached to this group
    pub enclosure_ids: Vec<String>, // IDs of swell pedals acting on this group
}

/// Represents a Tremulant definitions.
#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct Tremulant {
    pub name: String,
    pub id_str: String,
    pub period: f32, // Period in ms
    pub start_rate: f32,
    pub stop_rate: f32,
    pub amp_mod_depth: f32,      // Amplitude modulation depth
    pub switch_ids: Vec<String>, // Switches that activate this tremulant
    /// Ranks that were also recorded with it
    pub recorded_rank_ids: HashSet<String>,
}

/// Tells the pipes of an organ apart. A copy has the same ID, because it is the same pipe, played
/// by another stop or key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PipeId(u32);

impl PipeId {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// Represents a single pipe with its attack and release samples.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct Pipe {
    pub id: PipeId,
    pub attack_sample_path: PathBuf,
    pub gain_db: f32,
    pub pitch_tuning_cents: f32,
    pub releases: Vec<ReleaseSample>,
    pub preloaded_bytes: Option<Arc<PreloadedSample>>,
    /// Sounds instead while the tremulant is on
    pub with_tremulant: Option<Box<TremulantRecording>>,
}

/// A pipe that was also recorded while a tremulant shook its wind.
#[derive(Debug, Clone)]
pub struct TremulantRecording {
    /// Any of them makes it sound
    pub tremulant_ids: Vec<String>,
    pub pipe: Pipe,
}

impl Pipe {
    fn list_sample_paths(&self, paths: &mut HashSet<PathBuf>) {
        paths.insert(self.attack_sample_path.clone());
        paths.extend(self.releases.iter().map(|release| release.path.clone()));
        if let Some(recording) = &self.with_tremulant {
            recording.pipe.list_sample_paths(paths);
        }
    }

    fn assign_preloaded_samples(&mut self, samples: &HashMap<PathBuf, Arc<PreloadedSample>>) {
        self.preloaded_bytes = samples.get(&self.attack_sample_path).cloned();
        for release in &mut self.releases {
            release.preloaded_bytes = samples.get(&release.path).cloned();
        }
        if let Some(recording) = &mut self.with_tremulant {
            recording.pipe.assign_preloaded_samples(samples);
        }
    }
}

#[cfg(test)]
impl Pipe {
    pub fn new_test(note: u8) -> Self {
        Self {
            id: PipeId::new(),
            attack_sample_path: format!("missing {}", note).into(),
            gain_db: 0.0,
            pitch_tuning_cents: 0.0,
            releases: Vec::new(),
            preloaded_bytes: None,
            with_tremulant: None,
        }
    }
}

/// Represents a release sample and its trigger condition.
#[derive(Debug, Clone)]
pub struct ReleaseSample {
    pub path: PathBuf,
    /// Max key press time in ms. -1 means "default".
    pub max_key_press_time_ms: i64,
    pub preloaded_bytes: Option<Arc<PreloadedSample>>,
}

/// The start of a sample is always converted to stereo when it is preloaded
const PRELOADED_CHANNELS: usize = 2;

/// The part of a sample that is kept in memory, shared by all voices that play it.
/// This is either the start of the sample or all of it.
pub struct PreloadedSample {
    /// Interleaved samples
    data: Arc<Vec<f32>>,
    /// The whole sample as FLAC, if `data` is only the start of it and the rest isn't
    /// streamed from disk
    compressed: Option<Arc<FlacSample>>,
    channels: usize,
    /// Length of the whole sample
    total_frames: usize,
    /// First frame of the loop and first frame after it
    loop_range: Option<(usize, usize)>,
}

impl PreloadedSample {
    pub fn new(
        data: Arc<Vec<f32>>,
        channels: usize,
        total_frames: usize,
        loop_info: Option<(u32, u32)>,
    ) -> Self {
        Self {
            data,
            compressed: None,
            channels: channels.max(1),
            total_frames,
            loop_range: valid_loop_range(loop_info, total_frames),
        }
    }

    /// Creates a sample that is completely in memory, but only its start is uncompressed.
    pub fn new_compressed(
        head: Vec<f32>,
        flac: Arc<FlacSample>,
        total_frames: usize,
        loop_info: Option<(u32, u32)>,
    ) -> Self {
        let mut sample = Self::new(Arc::new(head), PRELOADED_CHANNELS, total_frames, loop_info);
        if !sample.is_complete(false) {
            sample.compressed = Some(flac);
        }
        sample
    }

    pub fn compressed(&self) -> Option<&Arc<FlacSample>> {
        self.compressed.as_ref()
    }

    pub fn loop_range(&self) -> Option<(usize, usize)> {
        self.loop_range
    }

    /// Size in bytes
    pub fn size_in_memory(&self) -> usize {
        size_of_val(self.data.as_slice()) + self.compressed.as_ref().map_or(0, |c| c.size_in_memory())
    }

    pub fn frames_in_memory(&self) -> usize {
        self.data.len() / self.channels
    }

    /// The frame where playback ends or jumps back to the start of the loop
    fn end_frame(&self, is_looping: bool) -> usize {
        match self.loop_range {
            Some((_, loop_end)) if is_looping => loop_end,
            _ => self.total_frames,
        }
    }

    /// True if the sample can be played without a loader thread.
    pub fn is_complete(&self, is_looping: bool) -> bool {
        self.frames_in_memory() >= self.end_frame(is_looping)
    }

    /// Number of frames that can be read from the given position on.
    pub fn frames_after(&self, position: usize, is_looping: bool) -> usize {
        if is_looping && self.loop_range.is_some() && self.is_complete(true) {
            usize::MAX
        } else {
            self.frames_in_memory()
                .min(self.end_frame(is_looping))
                .saturating_sub(position)
        }
    }

    /// Appends up to `frames` stereo frames to `out` and advances the position.
    pub fn read(
        &self,
        position: &mut usize,
        is_looping: bool,
        mut frames: usize,
        out: &mut Vec<f32>,
    ) {
        let end = self.frames_in_memory().min(self.end_frame(is_looping));
        while frames > 0 {
            if *position >= end {
                match self.loop_range {
                    Some((loop_start, _)) if is_looping && self.is_complete(true) => {
                        *position = loop_start
                    }
                    _ => return,
                }
            }
            let count = frames.min(end - *position);
            let source = &self.data[*position * self.channels..(*position + count) * self.channels];
            if self.channels == 2 {
                out.extend_from_slice(source);
            } else {
                // Mono is played on both sides, and only the first two of more channels are used
                for frame in source.chunks_exact(self.channels) {
                    out.extend([frame[0], frame[1.min(self.channels - 1)]]);
                }
            }
            *position += count;
            frames -= count;
        }
    }
}

impl std::fmt::Debug for PreloadedSample {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Leaves out the audio data
        f.debug_struct("PreloadedSample")
            .field("frames_in_memory", &self.frames_in_memory())
            .field("total_frames", &self.total_frames)
            .field("loop_range", &self.loop_range)
            .finish_non_exhaustive()
    }
}

/// Converts loop points from a file to a range of frames, if they fit the sample.
pub fn valid_loop_range(
    loop_info: Option<(u32, u32)>,
    total_frames: usize,
) -> Option<(usize, usize)> {
    let (start, end) = loop_info?;
    let start = start as usize;
    let end = if end == 0 { total_frames } else { end as usize };
    (start < end && end <= total_frames).then_some((start, end))
}

/// Internal struct to track unique conversion jobs for parallel processing
#[derive(Hash, Eq, PartialEq, Clone, Debug)]
pub struct ConversionTask {
    pub relative_path: PathBuf,
    // We store cents as an integer (x100) to allow hashing/equality checks
    pub tuning_cents_int: i32,
    pub to_16bit: bool,
}

impl Organ {
    /// The virtual MIDI channel that plays the keyboard this stop belongs to, if
    /// the organ definition names one. Keyboards are on the channels in their order.
    pub fn channel_of_stop(&self, stop: &Stop) -> Option<u8> {
        self.channel_of_manual(stop.manual_id.as_ref()?)
    }

    /// The virtual MIDI channel that plays a keyboard. More than 16 can't be played.
    pub fn channel_of_manual(&self, manual_id: &str) -> Option<u8> {
        self.list_keyboards()
            .find(|(_, manual)| manual.id_str == manual_id)
            .map(|(channel, _)| channel)
    }

    /// The keyboards that can be played with their channels. More than 16 can't.
    pub fn list_keyboards(&self) -> impl Iterator<Item = (u8, &Manual)> {
        let keyboards = (0..16).zip(&self.manuals);
        keyboards.filter(|(_, manual)| !manual.is_removed)
    }

    /// A copy for the console with the manuals and pedals that the player has added. It has no pipes,
    /// only the sound engine needs them.
    pub fn with_console_settings(&self, settings: &ConsoleSettings) -> Self {
        let own_manuals = self.manuals.iter().filter(|m| !m.is_added).cloned();
        let own_enclosures = self.enclosures.iter().filter(|e| !e.is_added).cloned();
        let ranks = self.ranks.iter().map(|(id, rank)| {
            let rank = Rank {
                name: rank.name.clone(),
                id_str: rank.id_str.clone(),
                division_id: rank.division_id.clone(),
                windchest_group_id: rank.windchest_group_id.clone(),
                enclosures: Arc::clone(&rank.enclosures),
                pipes: HashMap::new(),
                probes: Arc::clone(&rank.probes),
                ..*rank
            };
            (id.clone(), rank)
        });
        Self {
            name: self.name.clone(),
            stops: self.stops.clone(),
            ranks: ranks.collect(),
            windchest_groups: self.windchest_groups.clone(),
            tremulants: self.tremulants.clone(),
            manuals: own_manuals.chain(settings.to_manuals(self)).collect(),
            couplers: self.couplers.clone(),
            enclosures: own_enclosures.chain(settings.to_enclosures()).collect(),
            microphones: self.microphones.clone(),
            general_labels: self.general_labels.clone(),
            crescendos: self.crescendos.clone(),
            fixed_combinations: self.fixed_combinations.clone(),
            switches: self.switches.clone(),
            base_path: self.base_path.clone(),
            cache_path: self.cache_path.clone(),
            sample_cache: None,
            metadata_cache: None,
        }
    }

    /// Whether the organ definition says which keyboards its stops belong to. Stops
    /// are then on or off for their keyboard, and channels aren't shown.
    pub fn has_keyboards(&self) -> bool {
        self.stops.iter().any(|s| self.channel_of_stop(s).is_some())
    }

    /// The steps of a crescendo pedal as the builder has set them, if it came with the organ.
    pub fn find_crescendo(&self, id: &str) -> Option<&AddedPedal> {
        self.crescendos.iter().find(|pedal| pedal.id == id)
    }

    /// The virtual MIDI channel of the keyboard to play if none was chosen.
    pub fn channel_of_first_manual(&self) -> u8 {
        let manual = self.list_keyboards().find(|(_, m)| !m.is_pedal);
        manual.map_or(0, |(channel, _)| channel)
    }

    /// The channels a stop can be switched for. If keyboards are known, that's its own one
    /// first and then the added ones that play it.
    pub fn list_stop_channels(&self, index: usize) -> Vec<u8> {
        if !self.has_keyboards() {
            return (0..16).collect();
        }
        let own = self.stops.get(index).and_then(|s| self.channel_of_stop(s));
        let own = own.unwrap_or_else(|| self.channel_of_first_manual());
        let added = self.list_keyboards();
        let added = added.filter(|(_, manual)| manual.picked_stops.contains(&index));
        std::iter::once(own).chain(added.map(|(c, _)| c)).collect()
    }

    /// Finds the columns in which the console shows the stops.
    fn arrange_stops(&mut self) {
        let knobs: Vec<_> = self.stops.iter().map(|stop| stop.knob).collect();
        let keyboard_of = |stop: &Stop| stop.manual_id.clone().unwrap_or(stop.division_id.clone());
        let keyboards: Vec<String> = self.stops.iter().map(keyboard_of).collect();
        let keyboards: Vec<&str> = keyboards.iter().map(String::as_str).collect();
        let columns = find_columns(&knobs, &keyboards);
        for (stop, column) in self.stops.iter_mut().zip(columns) {
            stop.column = column;
        }
    }

    /// The channels that really play a stop. It can only be played on its own keyboard and
    /// the added ones that it was picked for, or on any channel if no keyboards are known.
    pub fn resolve_stop_channels(&self, index: usize, channels: &BTreeSet<u8>) -> BTreeSet<u8> {
        if !self.has_keyboards() {
            return channels.clone();
        }
        let is_added = |c: u8| self.manuals.get(c as usize).is_some_and(|m| m.is_added);
        let playable = self.list_stop_channels(index);
        let can_play = |c: &u8| playable.contains(c);
        let resolved: BTreeSet<u8> = channels.iter().copied().filter(can_play).collect();
        // Older versions could switch it for any channel
        if resolved.is_empty() && channels.iter().any(|&c| !is_added(c)) {
            return BTreeSet::from([playable[0]]);
        }
        resolved
    }

    /// Finds the swell pedals of each rank through its windchest group.
    pub fn link_enclosures(&mut self) {
        let mut enclosures_by_rank: HashMap<String, Arc<[usize]>> = HashMap::new();
        for (id, rank) in &self.ranks {
            let Some(group) = self.find_windchest_group(rank) else {
                continue;
            };
            let enclosures = (0..self.enclosures.len())
                .filter(|&index| group.enclosure_ids.contains(&self.enclosures[index].id_str))
                .collect();
            enclosures_by_rank.insert(id.clone(), enclosures);
        }
        for (id, enclosures) in enclosures_by_rank {
            if let Some(rank) = self.ranks.get_mut(&id) {
                rank.enclosures = enclosures;
            }
        }
    }

    pub fn find_enclosure(&self, id: &str) -> Option<usize> {
        self.enclosures.iter().position(|e| e.id_str == id)
    }

    /// The channels of the keyboards that have stops behind a swell pedal.
    pub fn list_enclosure_channels(&self, index: usize) -> BTreeSet<u8> {
        self.list_channels_with(|rank| rank.enclosures.contains(&index))
    }

    /// The channels of the keyboards that have stops with ranks like these.
    fn list_channels_with(&self, is_wanted: impl Fn(&Rank) -> bool) -> BTreeSet<u8> {
        let has_rank = |stop: &&Stop| {
            let mut ranks = stop.rank_ids.iter().filter_map(|id| self.ranks.get(id));
            !stop.is_key_noise && ranks.any(&is_wanted)
        };
        let stops = self.stops.iter().filter(has_rank);
        stops.filter_map(|s| self.channel_of_stop(s)).collect()
    }

    /// The keyboard whose stops a tremulant changes. None if it isn't known or there are several.
    pub fn find_tremulant_manual(&self, id: &str) -> Option<&Manual> {
        let channels = self.list_channels_with(|rank| {
            let group = self.find_windchest_group(rank);
            let tremulant = self.tremulants.get(id);
            group.is_some_and(|group| group.tremulant_ids.iter().any(|other| other == id))
                || tremulant.is_some_and(|t| t.recorded_rank_ids.contains(&rank.id_str))
        });
        match channels.len() {
            1 => self.manuals.get(*channels.first()? as usize),
            _ => None,
        }
    }

    /// Ranks sometimes name their group without the leading zeros.
    fn find_windchest_group(&self, rank: &Rank) -> Option<&WindchestGroup> {
        let without_zeros = |id: &str| id.trim_start_matches('0').to_string();
        let id = without_zeros(rank.windchest_group_id.as_deref()?);
        let mut groups = self.windchest_groups.iter();
        groups
            .find(|(other, _)| without_zeros(other) == id)
            .map(|(_, group)| group)
    }

    /// Names a swell pedal after its keyboards, unless that isn't clear.
    pub fn enclosure_label(&self, index: usize) -> String {
        let channels = self.list_enclosure_channels(index);
        let is_shared = (0..self.enclosures.len())
            .any(|other| other != index && self.list_enclosure_channels(other) == channels);
        if channels.is_empty() || is_shared {
            return self.enclosures[index].name.clone();
        }
        let keyboards: Vec<_> = channels
            .iter()
            .map(|&channel| self.keyboard_name(&self.manuals[channel as usize].id_str))
            .collect();
        format!("{}: {}", t!("gui.swell_pedal"), keyboards.join(", "))
    }

    /// The name of a keyboard without the number that some organs put in front.
    pub fn keyboard_name<'a>(&'a self, manual_id: &'a str) -> &'a str {
        let manual = self.manuals.iter().find(|m| m.id_str == manual_id);
        let name = manual.map_or(manual_id, |m| m.name.as_str());
        match name.split_once('.') {
            Some((number, rest))
                if !rest.trim().is_empty() && number.chars().all(|c| c.is_ascii_digit()) =>
            {
                rest.trim()
            }
            _ => name,
        }
    }

    /// What a coupler adds to its keyboard, e.g. "+ Swell 4'". The names in the
    /// organ definition can be as short as "Coupler 1".
    pub fn coupler_label(&self, coupler: &Coupler) -> String {
        if coupler.unison_off {
            return t!("gui.coupler_unison_off").to_string();
        }
        let shift = match coupler.key_shift {
            0 => String::new(),
            12 => " 4'".to_string(),
            -12 => " 16'".to_string(),
            keys => format!(" {:+}", keys),
        };
        let kind = match coupler.kind {
            CouplerKind::Normal => String::new(),
            CouplerKind::Bass => format!(" ({})", t!("gui.coupler_bass")),
            CouplerKind::Melody => format!(" ({})", t!("gui.coupler_melody")),
        };
        let keyboard = self.keyboard_name(&coupler.destination_manual_id);
        format!("+ {keyboard}{shift}{kind}")
    }

    /// The couplers that can be played with their channel, in the order of the keyboards.
    pub fn list_couplers(&self) -> Vec<(u8, &Coupler)> {
        let mut couplers: Vec<_> = self
            .couplers
            .iter()
            .filter(|c| c.unison_off || self.channel_of_manual(&c.destination_manual_id).is_some())
            .filter_map(|c| Some((self.channel_of_manual(&c.manual_id)?, c)))
            .collect();
        couplers.sort_by_key(|(channel, _)| *channel);
        couplers
    }

    /// Whether a stop sounds on its own keyboard. If that isn't known, any channel counts.
    pub fn is_stop_on(&self, stop: &Stop, active_channels: &BTreeSet<u8>) -> bool {
        match self.channel_of_stop(stop) {
            Some(channel) => active_channels.contains(&channel),
            None if self.has_keyboards() => {
                active_channels.contains(&self.channel_of_first_manual())
            }
            None => !active_channels.is_empty(),
        }
    }

    fn name_unnamed_manuals(&mut self) {
        let mut number = 0;
        for manual in &mut self.manuals {
            if !manual.is_pedal {
                number += 1;
            }
            if !manual.name.trim().is_empty() {
                continue;
            }
            manual.name = if manual.is_pedal {
                t!("gui.default_pedal_name").to_string()
            } else {
                t!("gui.default_manual_name_fmt", num = number).to_string()
            };
        }
    }

    /// Loads and parses an organ file (either .organ or .Organ_Hauptwerk_xml).
    /// This function dispatches to the correct parser based on the file extension.
    ///
    /// `max_preload_ram_mb`: The maximum amount of RAM (in MB) to dedicate to preloading attack transients.
    pub fn load(
        path: &Path,
        convert_to_16_bit: bool,
        pre_cache: bool,
        compress_precache: bool,
        original_tuning: bool,
        target_sample_rate: u32,
        progress_tx: Option<mpsc::Sender<(f32, String)>>,
        max_preload_ram_mb: usize,
    ) -> Result<Self> {
        let extension = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        let loader_tx = progress_tx.clone();

        // Dispatch to specific loader modules
        let mut organ = if extension == "organ" {
            organ_grandorgue::load_grandorgue_dir(
                path,
                convert_to_16_bit,
                original_tuning,
                target_sample_rate,
                &loader_tx,
            )?
        } else if extension == "orgue" {
            organ_grandorgue::load_grandorgue_zip(
                path,
                convert_to_16_bit,
                original_tuning,
                target_sample_rate,
                &loader_tx,
            )?
        } else if extension == "Organ_Hauptwerk_xml" || extension == "xml" {
            organ_hauptwerk::load_hauptwerk(
                path,
                convert_to_16_bit,
                false,
                original_tuning,
                target_sample_rate,
                &loader_tx,
            )?
        } else {
            return Err(anyhow!("Unsupported organ file format: {:?}", path));
        };

        let organ_id = &organ_library::register_organ(path);
        organ.name_unnamed_manuals();
        organ.arrange_stops();
        for rank in organ.ranks.values_mut() {
            rank.probes = pick_probes(rank, target_sample_rate).into();
        }

        if compress_precache && !pre_cache {
            log::info!("[Organ] Compression is ignored, as pre-caching is off.");
        }
        if pre_cache && compress_precache {
            log::info!("[Organ] Pre-caching compressed samples. This may take a moment...");
            organ.precache_compressed(organ_id, target_sample_rate, &progress_tx);
        } else if pre_cache {
            log::info!("[Organ] Pre-caching mode enabled. This may take a moment...");

            // Initialize the caches
            organ.sample_cache = Some(HashMap::new());
            organ.metadata_cache = Some(HashMap::new());

            // Run the parallel loader
            organ.run_parallel_precache(target_sample_rate, progress_tx)?;
        } else {
            // Dynamically calculate frame count based on RAM budget
            organ.preload_attack_samples(
                organ_id,
                target_sample_rate,
                progress_tx,
                max_preload_ram_mb,
                original_tuning,
                convert_to_16_bit,
            )?;
        }
        Ok(organ)
    }

    /// Normalizes a path to an absolute path without resolving symlinks.
    pub fn normalize_path_preserve_symlinks(path: &Path) -> Result<PathBuf> {
        if path.is_absolute() {
            Ok(path.to_path_buf())
        } else {
            // Join with current directory to make absolute, but do NOT call canonicalize()
            Ok(std::env::current_dir()?.join(path))
        }
    }

    /// Helper that converts bytes to a string, trying UTF-8 first, then falling back to Latin-1.
    /// Without the byte order mark, because the INI reader would miss the section after it.
    pub fn bytes_to_string_tolerant(bytes: Vec<u8>) -> String {
        match String::from_utf8(bytes) {
            Ok(s) => s.trim_start_matches('\u{feff}').to_string(),
            Err(e) => {
                // Recover the bytes from the error
                let bytes = e.into_bytes();
                // Manual ISO-8859-1 decoding: bytes map 1:1 to chars
                bytes.into_iter().map(|b| b as char).collect()
            }
        }
    }

    pub fn try_infer_midi_note_from_filename(path_str: &str) -> Option<f32> {
        let path = Path::new(path_str);
        let stem = path.file_stem().and_then(|s| s.to_str())?;
        let note_str = stem.split('-').next()?;
        match note_str.parse::<u8>() {
            Ok(midi_note) => Some(midi_note as f32),
            Err(_) => None,
        }
    }

    /// Helper to execute a set of unique audio conversion tasks in parallel
    pub fn process_tasks_parallel(
        base_path: &Path,
        cache_path: &Path,
        tasks: HashSet<ConversionTask>,
        target_sample_rate: u32,
        progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    ) -> Result<()> {
        let task_list: Vec<ConversionTask> = tasks.into_iter().collect();
        let total = task_list.len();
        if total == 0 {
            return Ok(());
        }

        log::info!("Processing {} unique audio samples in parallel...", total);
        let completed = AtomicUsize::new(0);

        task_list.par_iter().for_each(|task| {
            let cents = task.tuning_cents_int as f32 / 100.0;

            match wav_converter::process_sample_file(
                &task.relative_path,
                base_path,
                cache_path,
                cents,
                task.to_16bit,
                target_sample_rate,
            ) {
                Ok(_) => {}
                Err(e) => {
                    log::error!(
                        "Failed to process audio file {:?}: {}",
                        task.relative_path,
                        e
                    );
                }
            }

            if let Some(tx) = progress_tx {
                let current = completed.fetch_add(1, Ordering::Relaxed) + 1;
                if current % 5 == 0 || current == total {
                    let progress = current as f32 / total as f32;
                    let _ = tx.send((progress, t!("gui.progress_processing").to_string()));
                }
            }
        });

        Ok(())
    }

    /// Tries to load the consolidated cache from disk.
    /// Returns None if file doesn't exist, has invalid header, or frame count mismatches.
    fn load_transient_cache(
        &self,
        path: &Path,
        expected_frames: usize,
        expected_original_tuning: bool,
        expected_sample_rate: u32,
        expected_16bit: bool,
        progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    ) -> Option<HashMap<PathBuf, Arc<PreloadedSample>>> {
        let file = fs::File::open(path).ok()?;
        let mut reader = BufReader::with_capacity(1_024 * 1_024, file);

        // Validate Magic Header
        let mut magic = [0u8; 4];
        if reader.read_exact(&mut magic).is_err() || &magic != b"TRN2" {
            log::warn!("[Cache] Cache file corrupted or invalid format.");
            return None;
        }

        // Validate Frame Count
        let mut frames_buf = [0u8; 8];
        reader.read_exact(&mut frames_buf).ok()?;
        let stored_frames = u64::from_le_bytes(frames_buf) as usize;

        if stored_frames != expected_frames {
            log::info!(
                "[Cache] RAM settings changed (old: {}, new: {}). Invalidating cache.",
                stored_frames,
                expected_frames
            );
            return None;
        }

        // Validate Tuning Setting
        let mut bool_buf = [0u8; 1];
        if reader.read_exact(&mut bool_buf).is_err() {
            return None;
        }
        let stored_tuning = bool_buf[0] != 0;

        if stored_tuning != expected_original_tuning {
            log::info!("[Cache] Tuning setting changed. Invalidating.");
            return None;
        }

        // Validate Sample Rate (New)
        let mut sr_buf = [0u8; 4];
        if reader.read_exact(&mut sr_buf).is_err() {
            return None;
        }
        let stored_sr = u32::from_le_bytes(sr_buf);

        if stored_sr != expected_sample_rate {
            log::info!(
                "[Cache] Sample rate changed (old: {}, new: {}). Invalidating.",
                stored_sr,
                expected_sample_rate
            );
            return None;
        }

        // Validate 16-bit Setting (New)
        if reader.read_exact(&mut bool_buf).is_err() {
            return None;
        }
        let stored_16bit = bool_buf[0] != 0;

        if stored_16bit != expected_16bit {
            log::info!("[Cache] 16-bit conversion setting changed. Invalidating.");
            return None;
        }

        // Read Item Count
        let mut count_buf = [0u8; 8];
        reader.read_exact(&mut count_buf).ok()?;
        let total_count = u64::from_le_bytes(count_buf) as usize;

        log::info!(
            "[Cache] Fast-loading {} samples from cache file...",
            total_count
        );

        let mut map = HashMap::with_capacity(total_count);
        let mut path_buffer = Vec::new();

        for i in 0..total_count {
            // Read Path Length
            let mut len_buf = [0u8; 8];
            if reader.read_exact(&mut len_buf).is_err() {
                break;
            }
            let path_len = u64::from_le_bytes(len_buf) as usize;

            // Read Path String
            path_buffer.resize(path_len, 0);
            if reader.read_exact(&mut path_buffer).is_err() {
                break;
            }

            // Use lossy utf8 conversion to avoid crashing on random bytes
            let path_str = String::from_utf8_lossy(&path_buffer).to_string();
            let path = PathBuf::from(path_str);

            // Read Sample Length and Loop (an empty range means no loop)
            let mut info_buf = [0u8; 24];
            if reader.read_exact(&mut info_buf).is_err() {
                break;
            }
            let info: Vec<usize> = info_buf
                .chunks_exact(8)
                .map(|bytes| u64::from_le_bytes(bytes.try_into().unwrap()) as usize)
                .collect();
            let (total_frames, loop_start, loop_end) = (info[0], info[1], info[2]);

            // Read Data Length (number of f32s)
            if reader.read_exact(&mut len_buf).is_err() {
                break;
            }
            let data_len = u64::from_le_bytes(len_buf) as usize;

            // Allocate the memory as f32s (ensures correct alignment)
            let mut samples = vec![0.0f32; data_len];

            // Safely cast the f32 slice to a mutable u8 slice
            // bytemuck checks that f32 is "Pod" (Plain Old Data) and safe to write bytes into.
            let byte_slice: &mut [u8] = cast_slice_mut(&mut samples);

            // Read directly from file into the vector's memory
            if reader.read_exact(byte_slice).is_err() {
                break;
            }

            let sample = PreloadedSample {
                data: Arc::new(samples),
                compressed: None,
                channels: PRELOADED_CHANNELS,
                total_frames,
                loop_range: (loop_start < loop_end).then_some((loop_start, loop_end)),
            };
            map.insert(path, Arc::new(sample));

            if let Some(tx) = progress_tx {
                if i % 1000 == 0 || i == total_count - 1 {
                    let progress = i as f32 / total_count as f32;
                    let _ = tx.send((progress, t!("gui.progress_cache_read").to_string()));
                }
            }
        }

        if map.len() != total_count {
            log::warn!("[Cache] Truncated cache file. Rebuilding.");
            return None;
        }

        Some(map)
    }

    /// Writes the loaded chunks to a single binary file.
    fn save_transient_cache(
        &self,
        path: &Path,
        data: &HashMap<PathBuf, Arc<PreloadedSample>>,
        frames_per_sample: usize,
        original_tuning: bool,
        sample_rate: u32,
        to_16bit: bool,
        read_since: SystemTime,
        progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    ) -> Result<()> {
        let file = fs::File::create(path)?;
        let mut writer = BufWriter::with_capacity(1_024 * 1_024, file);

        // Write Magic Header
        writer.write_all(b"TRN2")?;
        // Write Frames Per Sample
        writer.write_all(&(frames_per_sample as u64).to_le_bytes())?;

        // Config: Tuning (1 byte)
        writer.write_all(&[if original_tuning { 1u8 } else { 0u8 }])?;

        // Config: Sample Rate (4 bytes)
        writer.write_all(&sample_rate.to_le_bytes())?;

        // Config: 16-bit (1 byte)
        writer.write_all(&[if to_16bit { 1u8 } else { 0u8 }])?;

        // Write Item Count
        let total_count = data.len();
        writer.write_all(&(total_count as u64).to_le_bytes())?;

        let mut i = 0;
        for (path_buf, sample) in data {
            let samples = sample.data.as_slice();
            let path_str = path_buf.to_string_lossy();
            let path_bytes = path_str.as_bytes();
            writer.write_all(&(path_bytes.len() as u64).to_le_bytes())?;
            writer.write_all(path_bytes)?;

            let (loop_start, loop_end) = sample.loop_range.unwrap_or((0, 0));
            for value in [sample.total_frames, loop_start, loop_end] {
                writer.write_all(&(value as u64).to_le_bytes())?;
            }

            writer.write_all(&(samples.len() as u64).to_le_bytes())?;

            // Safely cast the f32 slice to a u8 slice for writing
            let byte_slice: &[u8] = cast_slice(samples);
            writer.write_all(byte_slice)?;

            if let Some(tx) = progress_tx {
                i += 1;
                if i % 1000 == 0 || i == total_count {
                    let progress = i as f32 / total_count as f32;
                    let _ = tx.send((progress, t!("gui.progress_cache_write").to_string()));
                }
            }
        }

        writer.flush()?;
        organ_cache::set_made_time(writer.get_ref(), read_since);
        log::info!(
            "[Cache] Wrote {} samples to transient cache at {:?}",
            total_count,
            path
        );
        Ok(())
    }

    fn preload_attack_samples(
        &mut self,
        organ_id: &str,
        target_sample_rate: u32,
        progress_tx: Option<mpsc::Sender<(f32, String)>>,
        max_preload_ram_mb: usize,
        original_tuning: bool,
        convert_to_16bit: bool,
    ) -> Result<()> {
        let read_since = SystemTime::now();
        log::info!(
            "[Cache] Calculating pre-load budget based on {} MB limit...",
            max_preload_ram_mb
        );

        // Collect all paths that need loading
        let unique_paths: Vec<PathBuf> = self.get_all_unique_sample_paths().into_iter().collect();
        let total_files = unique_paths.len();

        if total_files == 0 {
            log::debug!("[Cache] No samples found to preload.");
            return Ok(());
        }

        // Calculate frames per file based on RAM budget
        // Total bytes available
        let total_bytes_budget = max_preload_ram_mb as usize * 1024 * 1024;

        // Bytes available per unique file
        let bytes_per_file = total_bytes_budget / total_files;

        // Size of one f32 sample
        let bytes_per_float = std::mem::size_of::<f32>();

        // Heuristic: Assume Stereo (2 channels) to be safe.
        // If files are mono, we simply load less duration than we could have, but we won't crash RAM.
        // If files are stereo, we hit the target exactly.
        let bytes_per_frame = bytes_per_float * PRELOADED_CHANNELS;

        let frames_to_preload = bytes_per_file / bytes_per_frame;

        // Convert to milliseconds for logging (just for user info)
        let ms_preload = (frames_to_preload as f32 / target_sample_rate as f32) * 1000.0;

        log::info!(
            "[Cache] Found {} unique samples. RAM Budget: {} MB.",
            total_files,
            max_preload_ram_mb
        );
        log::info!(
            "[Cache] Allocation: ~{} bytes/file -> Preloading {} frames (~{:.1} ms) per sample.",
            bytes_per_file,
            frames_to_preload,
            ms_preload
        );

        if frames_to_preload == 0 {
            log::warn!("[Cache] RAM budget is too low to preload any meaningful data per file.");
            return Ok(());
        }

        // Check transient cache first
        let mut chunks_map: HashMap<PathBuf, Arc<PreloadedSample>> = HashMap::new();
        let cache_path_result = organ_cache::prepare_preload_file(organ_id, &self.name);

        if let Ok(cache_path) = &cache_path_result {
            if cache_path.exists() {
                if let Some(cached_data) = self.load_transient_cache(
                    cache_path,
                    frames_to_preload,
                    original_tuning,
                    target_sample_rate,
                    convert_to_16bit,
                    &progress_tx,
                ) {
                    if let Some(tx) = &progress_tx {
                        let _ = tx.send((1.0, t!("gui.progress_cache_done").to_string()));
                    }
                    chunks_map = cached_data;
                }
            }
        }

        // The cache may come from another organ, or have the paths from before the samples were
        // moved. Those entries have to go first, the RAM is only enough for one set. The same goes
        // for samples that were replaced.
        let needed: HashSet<&PathBuf> = unique_paths.iter().collect();
        chunks_map.retain(|path, _| {
            let is_current = |cache: &PathBuf| organ_cache::is_up_to_date(cache, path);
            needed.contains(path) && cache_path_result.as_ref().is_ok_and(is_current)
        });

        // Load the wav files that aren't in the cache
        let missing: Vec<&PathBuf> = unique_paths
            .iter()
            .filter(|path| !chunks_map.contains_key(*path))
            .collect();
        if !missing.is_empty() {
            // Load them in parallel
            let loaded_count = AtomicUsize::new(0);
            let new_chunks: HashMap<PathBuf, Arc<PreloadedSample>> = missing
                .par_iter()
                .filter_map(|&path| {
                    // Load just the start using a helper from wav_converter
                    let sample = wav_converter::load_sample_head(
                        path,
                        target_sample_rate,
                        frames_to_preload,
                    )
                    .and_then(|data| {
                        let (total_frames, loop_info) = read_sample_info(path)?;
                        Ok(PreloadedSample::new(
                            Arc::new(data),
                            PRELOADED_CHANNELS,
                            total_frames,
                            loop_info,
                        ))
                    });
                    match sample {
                        Ok(sample) => {
                            let current = loaded_count.fetch_add(1, Ordering::Relaxed);
                            if let Some(tx) = &progress_tx {
                                if current % 50 == 0 {
                                    let _ = tx.send((
                                        current as f32 / missing.len() as f32,
                                        t!("gui.progress_load_transients").to_string(),
                                    ));
                                }
                            }
                            Some((path.clone(), Arc::new(sample)))
                        }
                        Err(e) => {
                            log::warn!("Failed to preload {:?}: {}", path, e);
                            None
                        }
                    }
                })
                .collect();

            // Save to cache for next time
            if !new_chunks.is_empty() {
                chunks_map.extend(new_chunks);
                if let Ok(cache_path) = &cache_path_result
                    && let Err(e) = self.save_transient_cache(
                        cache_path,
                        &chunks_map,
                        frames_to_preload,
                        original_tuning,
                        target_sample_rate,
                        convert_to_16bit,
                        read_since,
                        &progress_tx,
                    )
                {
                    log::error!("Failed to save transient cache: {}", e);
                }
            }
        }

        // Assign the loaded chunks back to the pipes
        self.assign_preloaded_samples(&chunks_map);

        log::info!(
            "[Cache] Successfully pre-loaded {} attack headers.",
            chunks_map.len()
        );
        Ok(())
    }

    /// Gives all pipes access to their preloaded samples.
    fn assign_preloaded_samples(&mut self, samples: &HashMap<PathBuf, Arc<PreloadedSample>>) {
        for rank in self.ranks.values_mut() {
            for pipe in rank.pipes.values_mut() {
                pipe.assign_preloaded_samples(samples);
            }
        }
    }

    fn get_all_unique_sample_paths(&self) -> HashSet<PathBuf> {
        let mut paths = HashSet::new();
        for rank in self.ranks.values() {
            for pipe in rank.pipes.values() {
                pipe.list_sample_paths(&mut paths);
            }
        }
        paths
    }

    /// Runs the pre-caching in parallel after the organ struct is built.
    fn precache_compressed(
        &mut self,
        organ_id: &str,
        target_sample_rate: u32,
        progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    ) {
        let paths: Vec<PathBuf> = self.get_all_unique_sample_paths().into_iter().collect();
        let cache_path = organ_cache::prepare_preload_file(organ_id, &self.name)
            .map(|path| path.with_extension("flac.bin"))
            .inspect_err(|e| log::warn!("[Cache] No place for compressed samples: {}", e))
            .ok();
        let samples = organ_flac::load_samples(
            &paths,
            target_sample_rate,
            cache_path.as_deref(),
            progress_tx,
        );
        self.assign_preloaded_samples(&samples);
    }

    fn run_parallel_precache(
        &mut self,
        target_sample_rate: u32,
        progress_tx: Option<mpsc::Sender<(f32, String)>>,
    ) -> Result<()> {
        let paths_to_load: Vec<PathBuf> = self.get_all_unique_sample_paths().into_iter().collect();
        let total_samples = paths_to_load.len();
        if total_samples == 0 {
            log::warn!("[Cache] Pre-cache enabled, but no sample paths were found.");
            return Ok(());
        }

        let loaded_sample_count = AtomicUsize::new(0);
        log::info!("[Cache] Loading {} unique samples...", total_samples);

        let results: Vec<Result<(PathBuf, Arc<Vec<f32>>, Arc<SampleMetadata>)>> = paths_to_load
            .par_iter()
            .map(|path| {
                // This closure runs on a different thread
                let (samples, metadata) =
                    wav_converter::load_sample_as_f32(path, target_sample_rate)
                        .with_context(|| format!("Failed to load sample {:?}", path))?;

                // Report progress atomically
                let count = loaded_sample_count.fetch_add(1, Ordering::SeqCst) + 1;
                if let Some(tx) = &progress_tx {
                    let progress = count as f32 / total_samples as f32;
                    // Only update every few files
                    if count % 10 == 0 || count == total_samples {
                        let _ = tx.send((progress, t!("gui.progress_load_ram").to_string()));
                    }
                }
                Ok((path.clone(), Arc::new(samples), Arc::new(metadata)))
            })
            .collect();

        let mut preloaded = HashMap::with_capacity(total_samples);
        let sample_cache = self.sample_cache.as_mut().unwrap();
        let metadata_cache = self.metadata_cache.as_mut().unwrap();

        for result in results {
            if let Ok((path, samples, metadata)) = result {
                let channels = metadata.channel_count.max(1) as usize;
                let sample = PreloadedSample::new(
                    samples.clone(),
                    channels,
                    samples.len() / channels,
                    metadata.loop_info,
                );
                preloaded.insert(path.clone(), Arc::new(sample));
                sample_cache.insert(path.clone(), samples);
                metadata_cache.insert(path, metadata);
            }
        }
        self.assign_preloaded_samples(&preloaded);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::MidiEventSpec;
    use crate::midi_control::MidiControlMap;

    #[test]
    fn a_stop_is_played_on_the_channel_of_its_keyboard() {
        let manual = |id: &str| Manual {
            id_str: id.to_string(),
            ..Default::default()
        };
        let stop = |manual_id: Option<&str>| Stop {
            manual_id: manual_id.map(str::to_string),
            ..Default::default()
        };
        // Without a pedal the numbers start at 001
        let organ = Organ {
            manuals: vec![manual("001"), manual("002")],
            ..Default::default()
        };
        assert_eq!(organ.channel_of_stop(&stop(Some("001"))), Some(0));
        assert_eq!(organ.channel_of_stop(&stop(Some("002"))), Some(1));
        assert_eq!(organ.channel_of_stop(&stop(Some("003"))), None);
        assert_eq!(organ.channel_of_stop(&stop(None)), None);
    }

    #[test]
    fn keyboards_without_a_name_get_one() {
        let manual = |name: &str, is_pedal: bool| Manual {
            name: name.to_string(),
            is_pedal,
            ..Default::default()
        };
        let mut organ = Organ {
            manuals: vec![manual("", true), manual("Great", false), manual(" ", false)],
            ..Default::default()
        };
        organ.name_unnamed_manuals();
        let names: Vec<_> = organ.manuals.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Pedal", "Great", "Manual 2"]);
    }

    #[test]
    fn a_closed_swell_box_is_quieter() {
        let enclosure = Enclosure {
            min_level_percent: 60,
            ..Default::default()
        };
        assert_eq!(enclosure.volume_at(127), 1.0);
        assert_eq!(enclosure.volume_at(0), 0.6);
        assert!((0.79..0.81).contains(&enclosure.volume_at(64)));
    }

    #[test]
    fn a_stop_is_only_on_if_its_own_keyboard_plays_it() {
        let organ = Organ {
            manuals: ["000", "001"]
                .map(|id| Manual {
                    id_str: id.to_string(),
                    ..Default::default()
                })
                .to_vec(),
            ..Default::default()
        };
        let great = Stop {
            manual_id: Some("001".to_string()),
            ..Default::default()
        };
        assert!(organ.is_stop_on(&great, &BTreeSet::from([0, 1])));
        assert!(!organ.is_stop_on(&great, &BTreeSet::from([0])));
        // Without known keyboards any channel counts
        assert!(organ.is_stop_on(&Stop::default(), &BTreeSet::from([0])));
        assert!(!organ.is_stop_on(&Stop::default(), &BTreeSet::new()));
    }

    #[test]
    fn stops_are_only_played_on_their_own_keyboard() {
        let manual = |id: &str, is_pedal| Manual {
            id_str: id.to_string(),
            is_pedal,
            ..Default::default()
        };
        let stop = |id: Option<&str>| Stop {
            manual_id: id.map(str::to_string),
            ..Default::default()
        };
        let mut organ = Organ {
            manuals: vec![manual("P", true), manual("I", false), manual("II", false)],
            stops: vec![stop(Some("II")), stop(None)],
            ..Default::default()
        };
        let pressed = BTreeSet::from([0, 5]);
        assert!(organ.has_keyboards());
        assert_eq!(organ.channel_of_first_manual(), 1);
        assert_eq!(
            organ.resolve_stop_channels(0, &pressed),
            BTreeSet::from([2])
        );
        assert!(organ.resolve_stop_channels(0, &BTreeSet::new()).is_empty());
        // Without a keyboard it belongs to the first manual
        assert_eq!(
            organ.resolve_stop_channels(1, &pressed),
            BTreeSet::from([1])
        );
        assert!(organ.is_stop_on(&organ.stops[1], &BTreeSet::from([1])));
        assert!(!organ.is_stop_on(&organ.stops[1], &BTreeSet::from([2])));
        assert_eq!(organ.list_stop_channels(0), [2]);
        assert_eq!(organ.list_stop_channels(1), [1]);

        // Controls that were learned for other channels
        let mut controls = MidiControlMap::new();
        let event = MidiEventSpec::SysEx(vec![1]);
        controls.learn_stop(0, 4, event.clone(), true);
        controls.move_stops_to_keyboards(&organ);
        assert_eq!(controls.stops[&0].keys().collect::<Vec<_>>(), [&2]);
        assert_eq!(controls.check_event(&event).len(), 1);

        organ.manuals.clear();
        assert!(!organ.has_keyboards());
        assert_eq!(organ.channel_of_first_manual(), 0);
        assert_eq!(organ.resolve_stop_channels(0, &pressed), pressed);
        assert_eq!(organ.list_stop_channels(0).len(), 16);
    }

    #[test]
    fn keyboards_without_a_key_count_get_a_usual_range() {
        let mut manual = Manual {
            first_midi_note: 24,
            key_count: 54,
            ..Default::default()
        };
        assert_eq!(manual.key_range(), (24, 54));
        manual.key_count = 0;
        assert_eq!(manual.key_range(), (36, 61));
        manual.is_pedal = true;
        assert_eq!(manual.key_range(), (36, 32));
    }

    #[test]
    fn ignores_a_repeated_octave_for_the_length() {
        let repeated: BTreeMap<u8, u8> = (36..=96)
            .map(|k| (k, k.max(48) + 12 * u8::from(k < 48)))
            .collect();
        assert_eq!(find_usual_shift(&repeated), 0);
        let lower: BTreeMap<u8, u8> = (48..=67).map(|key| (key, key - 12)).collect();
        assert_eq!(find_usual_shift(&lower), 12);
    }
}
