use crate::{
    app::{AppMessage, TuiMessage, WsMessage},
    audio_outputs::default_pair,
    combinations::{Combination, Combinations, ConsoleButton, MAX_NUMBER, TypedNumber},
    concerts::{Concerts, Place},
    config::{LcdDisplayConfig, MidiDeviceConfig, MidiEventSpec, change_settings_later},
    input::KeyboardLayout,
    console_settings::{AddedManual, ConsoleSettings},
    control_learning::{ControlLearning, ControllerButtons},
    crescendo::{AddedPedal, CrescendoKey},
    crescendo_order::{RankedStop, spread},
    midi,
    midi_control::{ControlAction, MidiControlMap},
    midi_file::{
        FileChannel, MidiFileInfo, SharedFileRoutes, get_recording_routes, get_unchanged_routes,
        suggest_file_routes,
    },
    midi_keyboards::{KeyboardInput, PedalInput, SharedKeyboardRouter},
    midi_recorder::MidiRecorder,
    organ::{Coupler, Enclosure, Microphone, Organ, SwitchLogic},
    organ_couplers::{SoundingPipes, find_wanted_pipes},
    organ_state::{BackgroundWriter, OrganState, SavedStop, get_organ_file_path, load_json},
    recordings::RecordingFormat,
};

use tokio::sync::{broadcast, watch};

use anyhow::{Result, anyhow, ensure};
use midir::{MidiInput, MidiInputConnection, MidiInputPort, MidiOutputConnection};
use rust_i18n::t;
use serde::Deserialize;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    sync::{Arc, Mutex, mpsc::Sender},
    time::{Duration, Instant},
};

// --- Shared Constants & Types ---

pub const PRESET_FILE_NAME: &str = "rusty-pipes.presets.json";
/// Older versions had 12 presets, which are now the combinations 1 to 12.
#[derive(Deserialize)]
struct Preset {
    name: String,
    stop_channels: HashMap<usize, BTreeSet<u8>>,
}
type PresetConfig = HashMap<String, [Option<Preset>; 12]>;

pub const MIDI_LOG_CAPACITY: usize = 10; // Max log lines

#[derive(Debug, Clone, PartialEq)]
pub struct PlayedNote {
    pub note: u8,
    pub channel: u8,
    pub start_time: Instant,
    pub end_time: Option<Instant>, // None if still playing
}

// --- Shared MIDI Connection Logic ---

/// Creates a MIDI connection using the specified input and port.
/// This function consumes the `MidiInput` to create the connection.
pub fn connect_to_midi(
    midi_input: MidiInput, // Takes ownership
    port: &MidiInputPort,
    port_name: &str,
    tui_tx: &Sender<TuiMessage>,
    config: MidiDeviceConfig, // New Argument
    shared_midi_recorder: Arc<Mutex<Option<MidiRecorder>>>,
    held_notes: midi::HeldNotes,
    keyboard_router: SharedKeyboardRouter,
) -> Result<MidiInputConnection<()>> {
    // We delegate to the logic in midi.rs, which sets up the callback
    // with the specific channel mapping rules found in `config`.
    midi::connect_to_midi(
        midi_input,
        port,
        port_name,
        tui_tx,
        config,
        shared_midi_recorder,
        held_notes,
        keyboard_router,
    )
}

// --- Shared State Struct ---

/// Holds the shared state for both TUI and GUI.
pub struct AppState {
    pub organ: Arc<Organ>,
    /// Maps stop_index -> set of active MIDI channels (0-9)
    pub stop_channels: HashMap<usize, BTreeSet<u8>>,
    pub midi_log: VecDeque<String>,
    pub error_msg: Option<String>,
    // Currently active notes, mapping midi note -> PlayedNote instance
    pub currently_playing_notes: HashMap<u8, PlayedNote>,
    // Stores active notes keyed by (Channel, Note) to support multi-manual play without collision.
    pub active_midi_notes: HashMap<(u8, u8), PlayedNote>,
    // Notes that have finished playing, but are still within the display window
    pub finished_notes_display: VecDeque<PlayedNote>,
    // Time parameters for the scrolling window
    pub piano_roll_display_duration: Duration,
    /// Maps MIDI Channel (0-15) -> Map of active notes (0-127) -> velocity
    pub channel_active_notes: HashMap<u8, HashMap<u8, u8>>,
    /// The keys (channel, note) that are held on web pages, with the number of pages
    page_keys: BTreeMap<(u8, u8), usize>,
    /// Real keyboards record themselves, before their notes get here
    pub midi_recorder: Arc<Mutex<Option<MidiRecorder>>>,
    pub combinations: Combinations,
    /// The number that was called or saved last
    pub current_combination: Option<u16>,
    pub console_settings: ConsoleSettings,
    console_writer: BackgroundWriter<ConsoleSettings>,
    /// The last divisional of each keyboard, by the ID of the keyboard
    pub current_divisionals: BTreeMap<String, u8>,
    /// As the web page knows it
    changed_buttons: ChangedButtons,
    /// Whether the next button saves instead of calling
    pub is_setting: bool,
    pub typed_number: TypedNumber,
    combinations_writer: BackgroundWriter<Combinations>,
    pub concerts: Concerts,
    concerts_writer: BackgroundWriter<Concerts>,
    pub gain: f32,
    pub polyphony: usize,
    pub last_underrun: Option<Instant>, // Store when the last buffer underrun occurred
    pub active_voice_count: usize,
    pub cpu_load: f32,
    pub keyboard_layout: KeyboardLayout,
    pub octave_offset: i8, // Octave offset for computer keyboard input
    pub reverb_mix: f32,
    pub reverb_file: Option<PathBuf>,
    /// What the player chose, also if the file can't be used right now
    pub reverb_choice: Option<PathBuf>,
    /// IDs of the couplers that are on
    pub active_couplers: BTreeSet<String>,
    sounding_pipes: SoundingPipes,
    /// Position of each swell pedal of the organ, 0 is closed and 127 open
    pub enclosure_positions: Vec<u8>,
    /// Levels of the microphones from 0 to 127
    pub microphone_levels: Vec<u8>,
    /// Chosen pairs of outputs, kept even if the current device doesn't have them
    microphone_pairs: Vec<Option<usize>>,
    /// How many pairs of outputs the audio device has
    pub output_pair_count: usize,
    /// Set of currently active tremulant IDs
    pub active_tremulants: BTreeSet<String>,
    pub is_recording_midi: bool,
    /// Start of the recording that runs, the first one if there are two
    pub recording_since: Option<Instant>,
    pub is_recording_audio: bool,
    /// Of the next audio recording, or of the one that runs
    pub recording_format: RecordingFormat,
    pub midi_control_map: MidiControlMap,
    /// Tells the MIDI inputs which keyboard they play. Always contains the
    /// keyboards of `midi_control_map`.
    pub keyboard_router: SharedKeyboardRouter,
    // Stores the last raw midi event received and when, used by the Learn UI
    pub last_midi_event_received: Option<(MidiEventSpec, Instant)>,
    pub midi_file_path: Option<PathBuf>,
    /// The channels of that file that have notes
    pub midi_file_channels: Vec<FileChannel>,
    pub midi_file_routes: SharedFileRoutes,
    pub is_midi_file_playing: bool,
    pub midi_playback_progress: f32,
    pub midi_file_stop_signal: Arc<AtomicBool>,
    pub midi_current_time_secs: u32,
    pub midi_total_time_secs: u32,

    // LCD Helpers
    pub last_recalled_preset_name: String,
    pub last_stop_change_name: String,

    pub midi_seek_tx: Option<Sender<u32>>, // Sends the position to jump to in seconds
    pub last_sysex: Option<Vec<u8>>, // Kept for legacy compatibility if needed, but MidiEventSpec::SysEx covers this

    // LCD / MIDI Out
    /// Open outputs with the name of their device
    pub midi_out: Vec<(String, MidiOutputConnection)>,
    pub lcd_displays: Vec<LcdDisplayConfig>,

    /// Active MIDI-learn session initiated from the web UI. The REST poll
    /// handler resolves it when a new MIDI event arrives.
    pub web_learn_session: Option<WebLearnSession>,
    /// The control that the web page learns an input for
    pub control_learning: Option<ControlLearning>,
    controller_buttons: ControllerButtons,
    last_part_removal: Option<Instant>,

    /// Broadcast channel used to push state-change hints to connected web
    /// clients. None when no API server is running.
    pub ws_broadcaster: Option<broadcast::Sender<WsMessage>>,
    /// Shows web clients the held keys
    pub notes_tx: Option<HeldNotesSender>,

    /// ID of the organ in the library
    pub organ_id: String,
    /// Saves the registration in the background
    organ_state_writer: BackgroundWriter<OrganState>,
}

/// Keys on a web page have no velocity.
const PAGE_VELOCITY: u8 = 100;

/// A learn session driven by the REST API (web UI).
#[derive(Debug, Clone)]
pub struct WebLearnSession {
    pub target: WebLearnTarget,
    pub target_name: String,
    pub started_at: Instant,
}

#[derive(Debug, Clone)]
pub enum WebLearnTarget {
    Stop {
        stop_index: usize,
        channel: u8,
        is_enable: bool,
    },
    Tremulant {
        id: String,
        is_enable: bool,
    },
    Button(ConsoleButton),
    ConsolePart(ConsolePart),
}

/// A part of the organ's console that a real one can be assigned to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsolePart {
    /// By internal channel
    Keyboard(u8),
    /// By index of the enclosure
    SwellPedal(usize),
}

fn describe_input(device: &str, channel: u8) -> String {
    format!(
        "{}, {}",
        device,
        t!("midi_learn.channel_fmt", num = channel + 1)
    )
}

pub fn describe_pedal_input(input: &PedalInput) -> String {
    let input_name = describe_input(&input.device, input.channel);
    format!("{}, CC {}", input_name, input.controller)
}

pub fn get_preset_file_path() -> PathBuf {
    let config_path = confy::get_configuration_file_path("rusty-pipes", "settings")
        .expect("Could not get configuration file path");
    let preset_dir = config_path
        .parent()
        .expect("Could not get preset directory");
    preset_dir.join(PRESET_FILE_NAME)
}

/// Presets of older versions are saved under the name of the organ. The prefix
/// makes sure that an ID is never mistaken for a name.
fn get_preset_key(organ_id: &str) -> String {
    format!("id:{}", organ_id)
}

fn format_mm_ss(total_seconds: u32) -> String {
    let minutes = total_seconds / 60;
    let seconds = total_seconds % 60;
    format!("{:02}:{:02}", minutes, seconds)
}

/// E.g. "Channel 1: 842 notes (Manual I)"
pub fn describe_file_channel(channel: &FileChannel) -> String {
    let text = t!(
        "keyboards.file_channel_fmt",
        num = channel.channel + 1,
        count = channel.note_count
    );
    if channel.name.is_empty() {
        text.to_string()
    } else {
        format!("{} ({})", text, channel.name)
    }
}

/// The held keys by the channel of their keyboard, for web clients.
pub type HeldNotesSender = Arc<watch::Sender<BTreeMap<u8, BTreeSet<u8>>>>;

fn get_file_key(path: &Path) -> String {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    path.to_string_lossy().into_owned()
}

/// The buttons pressed last whose stops, couplers or tremulants were changed since then.
#[derive(Debug, Default, PartialEq)]
pub struct ChangedButtons {
    pub is_combination: bool,
    pub divisionals: BTreeSet<String>, // IDs of the keyboards
}

/// A swell box is open and a crescendo closed until the pedal is moved.
fn first_position_of(enclosure: &Enclosure) -> u8 {
    if enclosure.is_added { 0 } else { 127 }
}

/// The channels that count for a keyboard, or all of them. None if there aren't any.
fn only_of(channels: &BTreeSet<u8>, keyboard: Option<u8>) -> Option<BTreeSet<u8>> {
    let is_of = |channel: &u8| keyboard.is_none_or(|keyboard| keyboard == *channel);
    let channels: BTreeSet<u8> = channels.iter().copied().filter(is_of).collect();
    (!channels.is_empty()).then_some(channels)
}

/// Whether the stops on a channel have their own steps in a crescendo, because it isn't the own
/// keyboard of the stops.
fn has_own_steps(organ: &Organ, channel: u8) -> bool {
    let manual = organ.manuals.get(usize::from(channel));
    !organ.has_keyboards() || manual.is_some_and(|manual| manual.is_added)
}

fn has_same_knob(coupler: &Coupler, other: &Coupler) -> bool {
    let is_shared = matches!(coupler.control, SwitchLogic::Follows { .. });
    other.id_str == coupler.id_str || (is_shared && other.control == coupler.control)
}

impl AppState {
    pub fn new(
        organ: Arc<Organ>,
        organ_id: &str,
        gain: f32,
        polyphony: usize,
        keyboard_layout: KeyboardLayout,
    ) -> Result<Self> {
        let console_path = get_organ_file_path(organ_id, "console");
        let mut console_settings: ConsoleSettings = load_json(&console_path).unwrap_or_default();
        console_settings.add_crescendos(&organ);
        let organ = match console_settings.added.is_empty() && console_settings.pedals.is_empty() {
            true => organ,
            false => Arc::new(organ.with_console_settings(&console_settings)),
        };
        let concerts_path = get_organ_file_path(organ_id, "concerts");
        let combinations_path = get_organ_file_path(organ_id, "combinations");
        let mut combinations =
            load_json(&combinations_path).unwrap_or_else(|| Self::load_presets(organ_id, &organ));
        combinations.add_fixed(&organ);
        combinations.move_stops_to_keyboards(&organ);
        let mut midi_control_map = MidiControlMap::load(organ_id, &organ.name);
        midi_control_map.move_stops_to_keyboards(&organ);
        let keyboard_router = SharedKeyboardRouter::default();
        let enclosure_positions = organ.enclosures.iter().map(first_position_of).collect();
        let microphones = organ.microphones.iter();
        let microphone_levels: Vec<u8> = microphones.map(|m| m.default_level).collect();
        let microphone_pairs = vec![None; microphone_levels.len()];
        let organ_state_writer = BackgroundWriter::start(OrganState::get_file_path(organ_id));
        let mut midi_log = VecDeque::with_capacity(MIDI_LOG_CAPACITY);
        // Initialize with empty lines
        for _ in 0..MIDI_LOG_CAPACITY - 1 {
            midi_log.push_back("".to_string());
        }

        let state = Self {
            organ,
            stop_channels: HashMap::new(),
            midi_log,
            error_msg: None,
            currently_playing_notes: HashMap::new(),
            active_midi_notes: HashMap::new(),
            finished_notes_display: VecDeque::new(),
            piano_roll_display_duration: Duration::from_secs(1), // Show 1 second of history
            channel_active_notes: HashMap::new(),
            page_keys: BTreeMap::new(),
            midi_recorder: Arc::default(),
            combinations,
            current_combination: None,
            console_settings,
            console_writer: BackgroundWriter::start(console_path),
            current_divisionals: BTreeMap::new(),
            changed_buttons: ChangedButtons::default(),
            is_setting: false,
            typed_number: TypedNumber::default(),
            combinations_writer: BackgroundWriter::start(combinations_path),
            concerts: load_json(&concerts_path).unwrap_or_default(),
            concerts_writer: BackgroundWriter::start(concerts_path),
            gain,
            polyphony,
            last_underrun: None,
            active_voice_count: 0,
            cpu_load: 0.0,
            keyboard_layout,
            octave_offset: 0,
            reverb_mix: 0.0,
            reverb_file: None,
            reverb_choice: None,
            active_couplers: BTreeSet::new(),
            sounding_pipes: SoundingPipes::default(),
            enclosure_positions,
            microphone_levels,
            microphone_pairs,
            output_pair_count: 1,
            active_tremulants: BTreeSet::new(),
            is_recording_midi: false,
            recording_since: None,
            is_recording_audio: false,
            recording_format: RecordingFormat::default(),
            midi_control_map,
            keyboard_router,
            last_midi_event_received: None,
            midi_file_path: None,
            midi_file_channels: Vec::new(),
            midi_file_routes: Arc::new(Mutex::new(get_unchanged_routes())),
            is_midi_file_playing: false,
            midi_playback_progress: 0.0,
            midi_file_stop_signal: Arc::new(AtomicBool::new(false)),
            midi_current_time_secs: 0,
            midi_total_time_secs: 0,
            last_recalled_preset_name: "None".to_string(),
            last_stop_change_name: "None".to_string(),
            midi_seek_tx: None,
            last_sysex: None,
            midi_out: Vec::new(),
            lcd_displays: Vec::new(),
            web_learn_session: None,
            control_learning: None,
            controller_buttons: ControllerButtons::default(),
            last_part_removal: None,
            ws_broadcaster: None,
            notes_tx: None,
            organ_id: organ_id.to_string(),
            organ_state_writer,
        };
        state.update_router();
        Ok(state)
    }

    /// Switches the stops, couplers and tremulants on that were on when this organ was last used.
    pub fn restore_organ_state(&mut self, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let saved = OrganState::load(&OrganState::get_file_path(&self.organ_id));
        // First, as every other change saves the state
        for (index, microphone) in Arc::clone(&self.organ).microphones.iter().enumerate() {
            let pair = saved.microphone_pairs.get(&microphone.id_str).copied();
            self.microphone_pairs[index] = pair;
            if pair.is_some_and(|pair| pair < self.output_pair_count) {
                let pair = self.microphone_pair(index);
                audio_tx.send(AppMessage::SetMicrophonePair(index, pair))?;
            }
        }
        for stop in &saved.stops {
            let Some(index) = stop.find_in(&self.organ, saved.stop_count) else {
                log::warn!("Could not find the saved stop '{}'", stop.name);
                continue;
            };
            for &channel in stop.channels.iter().filter(|&&channel| channel < 16) {
                self.set_stop_channel_state(index, channel, true, audio_tx)?;
            }
        }
        for id in &saved.couplers {
            self.set_coupler_active(id, true, audio_tx)?;
        }
        for (index, enclosure) in Arc::clone(&self.organ).enclosures.iter().enumerate() {
            if let Some(&position) = saved.enclosures.get(&enclosure.id_str) {
                self.set_enclosure_position(index, position, audio_tx)?;
            }
        }
        for (index, microphone) in Arc::clone(&self.organ).microphones.iter().enumerate() {
            if let Some(&level) = saved.microphones.get(&microphone.id_str) {
                self.set_microphone_level(index, level, audio_tx)?;
            }
        }
        for id in saved.tremulants {
            if self.organ.tremulants.contains_key(&id) {
                self.set_tremulant_active(id, true, audio_tx);
            }
        }
        Ok(())
    }

    /// Has to be called after every change of the stops, couplers or tremulants.
    fn save_organ_state(&mut self) {
        let mut state = self.capture_state(None);
        let microphones = self.organ.microphones.iter().zip(&self.microphone_levels);
        state.microphones = microphones
            .map(|(microphone, &level)| (microphone.id_str.clone(), level))
            .collect();
        let microphones = self.organ.microphones.iter().zip(&self.microphone_pairs);
        state.microphone_pairs = microphones
            .filter_map(|(microphone, pair)| Some((microphone.id_str.clone(), (*pair)?)))
            .collect();
        self.organ_state_writer.save(state);
        if self.find_changed_buttons() != self.changed_buttons {
            self.broadcast_combinations();
        }
    }

    fn broadcast_combinations(&mut self) {
        self.changed_buttons = self.find_changed_buttons();
        self.ws_broadcast(WsMessage::CombinationsChanged);
    }

    pub fn find_changed_buttons(&self) -> ChangedButtons {
        let saved = &self.combinations;
        let current = self.current_combination;
        let combination = current.and_then(|number| saved.numbered.get(&number));
        let is_divisional_changed = |keyboard: &String, number: &u8| {
            let channel = self.organ.channel_of_manual(keyboard);
            let divisional = saved.divisionals.get(keyboard).and_then(|d| d.get(number));
            channel.is_some() && divisional.is_some_and(|d| !self.is_as_saved(d, channel))
        };
        let divisionals = self.current_divisionals.iter();
        ChangedButtons {
            is_combination: combination.is_some_and(|c| !self.is_as_saved(c, None)),
            divisionals: divisionals
                .filter(|(keyboard, number)| is_divisional_changed(keyboard, number))
                .map(|(keyboard, _)| keyboard.clone())
                .collect(),
        }
    }

    /// Swell pedals don't count, they move all the time.
    fn is_as_saved(&self, combination: &Combination, keyboard: Option<u8>) -> bool {
        let Combination { state, has_only_stops, .. } = combination;
        let organ = &self.organ;
        let saved_stops: BTreeMap<usize, BTreeSet<u8>> = state
            .stops
            .iter()
            .filter_map(|stop| Some((stop.find_in(organ, state.stop_count)?, &stop.channels)))
            .map(|(index, channels)| (index, organ.resolve_stop_channels(index, channels)))
            .filter_map(|(index, channels)| Some((index, only_of(&channels, keyboard)?)))
            .collect();
        let active_stops = self.stop_channels.iter();
        let active_stops: BTreeMap<usize, BTreeSet<u8>> = active_stops
            .filter_map(|(&index, channels)| Some((index, only_of(channels, keyboard)?)))
            .collect();
        if saved_stops != active_stops {
            return false;
        }
        if *has_only_stops {
            return true;
        }
        let is_known = |id: &&String| organ.couplers.iter().any(|c| c.id_str == **id);
        let saved_couplers = state.couplers.iter().filter(is_known);
        let active_couplers = self.active_couplers.iter();
        let has_same_couplers = saved_couplers
            .filter(|id| self.is_coupler_of(id, keyboard))
            .eq(active_couplers.filter(|id| self.is_coupler_of(id, keyboard)));
        let saved_tremulants = state.tremulants.iter();
        let has_same_tremulants = saved_tremulants
            .filter(|id| organ.tremulants.contains_key(*id))
            .eq(self.active_tremulants.iter());
        has_same_couplers && (keyboard.is_some() || has_same_tremulants)
    }

    /// Couplers with a common knob belong to the keyboard of the first one.
    fn is_coupler_of(&self, coupler_id: &str, keyboard: Option<u8>) -> bool {
        let couplers = &self.organ.couplers;
        let channel_of = |coupler: &Coupler| self.organ.channel_of_manual(&coupler.manual_id);
        let coupler = couplers.iter().find(|c| c.id_str == coupler_id);
        let first = coupler.and_then(|c| couplers.iter().find(|other| has_same_knob(c, other)));
        keyboard.is_none() || first.and_then(channel_of) == keyboard
    }

    /// The registration as it is now, or only the stops and couplers of one keyboard.
    fn capture_state(&self, keyboard: Option<u8>) -> OrganState {
        let mut stops: Vec<SavedStop> = self
            .stop_channels
            .iter()
            .filter_map(|(&index, channels)| {
                Some(SavedStop {
                    index,
                    name: self.organ.stops.get(index)?.name.clone(),
                    channels: only_of(channels, keyboard)?,
                })
            })
            .collect();
        stops.sort_by_key(|stop| stop.index);
        let couplers = self.active_couplers.iter();
        let mut state = OrganState {
            stop_count: self.organ.stops.len(),
            stops,
            couplers: couplers
                .filter(|id| self.is_coupler_of(id, keyboard))
                .cloned()
                .collect(),
            ..Default::default()
        };
        if keyboard.is_none() {
            let enclosures = self.organ.enclosures.iter();
            state.enclosures = enclosures
                .zip(&self.enclosure_positions)
                .filter(|(enclosure, _)| !enclosure.is_added)
                .map(|(enclosure, &position)| (enclosure.id_str.clone(), position))
                .collect();
            state.tremulants = self.active_tremulants.clone();
        }
        state
    }

    /// Switches everything at once to a saved registration, or only the stops and couplers
    /// of one keyboard. Pipes that play before and after it go on without a gap.
    fn apply_state(
        &mut self,
        saved: &OrganState,
        keyboard: Option<u8>,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let organ = Arc::clone(&self.organ);
        let mut stop_channels = std::mem::take(&mut self.stop_channels);
        for channels in stop_channels.values_mut() {
            channels.retain(|&channel| keyboard.is_some_and(|keyboard| keyboard != channel));
        }
        for stop in &saved.stops {
            let Some(index) = stop.find_in(&organ, saved.stop_count) else {
                log::warn!("Could not find the saved stop '{}'", stop.name);
                continue;
            };
            let channels = organ.resolve_stop_channels(index, &stop.channels);
            let channels = only_of(&channels, keyboard).unwrap_or_default();
            stop_channels.entry(index).or_default().extend(channels);
        }
        stop_channels.retain(|_, channels| !channels.is_empty());
        self.stop_channels = stop_channels;

        let is_known = |id: &&String| organ.couplers.iter().any(|c| c.id_str == **id);
        let mut couplers = std::mem::take(&mut self.active_couplers);
        couplers.retain(|id| !self.is_coupler_of(id, keyboard));
        let saved_couplers = saved.couplers.iter().filter(is_known);
        couplers.extend(
            saved_couplers
                .filter(|id| self.is_coupler_of(id, keyboard))
                .cloned(),
        );
        self.active_couplers = couplers;

        if keyboard.is_none() {
            for id in organ.tremulants.keys() {
                let is_active = saved.tremulants.contains(id);
                if is_active != self.active_tremulants.contains(id) {
                    self.set_tremulant_active(id.clone(), is_active, audio_tx);
                }
            }
            for (index, enclosure) in organ.enclosures.iter().enumerate() {
                if let Some(&position) = saved.enclosures.get(&enclosure.id_str) {
                    self.set_enclosure_position(index, position, audio_tx)?;
                }
            }
        }
        self.update_sound(audio_tx)?;
        self.broadcast_stops();
        self.ws_broadcast(WsMessage::CouplersChanged {
            active: self.active_couplers.clone(),
        });
        self.save_organ_state();
        Ok(())
    }

    /// Has to be called before the organ is closed.
    pub fn flush_organ_state(&self) {
        self.organ_state_writer.flush();
        self.combinations_writer.flush();
        self.concerts_writer.flush();
        self.console_writer.flush();
    }

    /// Push a hint to every connected web client. No-op if no broadcaster is
    /// installed. `send` returns Err only when there are no subscribers,
    /// which is fine — the message is simply discarded.
    pub fn ws_broadcast(&self, msg: WsMessage) {
        if let Some(tx) = &self.ws_broadcaster {
            let _ = tx.send(msg);
        }
    }

    fn broadcast_stops(&self) {
        let active_channels = self
            .stop_channels
            .iter()
            .filter(|(_, channels)| !channels.is_empty())
            .map(|(&index, channels)| (index, channels.clone()))
            .collect();
        self.ws_broadcast(WsMessage::StopsChanged { active_channels });
    }

    // Helper to calculate the actual MIDI note
    pub fn get_keyboard_midi_note(&self, semitone: u8) -> u8 {
        // Base C3 = 48
        (48 + (self.octave_offset as i32 * 12)) as u8 + semitone
    }

    pub fn persist_settings(&self) {
        // Callers typically hold the AppState mutex while invoking this; doing disk I/O
        // synchronously here would block the audio thread, REST handlers, and the UI.
        let gain = self.gain;
        let polyphony = self.polyphony;
        let reverb_mix = self.reverb_mix;
        let lcd_displays = self.lcd_displays.clone();
        let recording_format = self.recording_format;

        change_settings_later(move |settings| {
            settings.gain = gain;
            settings.polyphony = polyphony;
            settings.reverb_mix = reverb_mix;
            settings.lcd_displays = lcd_displays;
            settings.recording_format = recording_format;
        });
    }

    /// Chooses the reverb file, or no reverb, and remembers it for the next start.
    pub fn choose_reverb(&mut self, file: Option<PathBuf>, audio_tx: &Sender<AppMessage>) {
        // Without a mix, the chosen reverb would be silent
        if file.is_some() && self.reverb_mix == 0.0 {
            self.reverb_mix = 0.3;
        }
        self.reverb_choice = file.clone();
        self.select_reverb(file.clone(), audio_tx);
        self.persist_settings();
        change_settings_later(move |settings| settings.ir_file = file);
    }

    /// Chooses the reverb file, or no reverb.
    pub fn select_reverb(&mut self, file: Option<PathBuf>, audio_tx: &Sender<AppMessage>) {
        let _ = audio_tx.send(AppMessage::SetReverbIr(file.clone()));
        let _ = audio_tx.send(AppMessage::SetReverbWetDry(self.reverb_mix));
        self.reverb_file = file;
        self.ws_broadcast(WsMessage::AudioChanged);
    }

    pub fn modify_gain(&mut self, delta: f32, audio_tx: &Sender<AppMessage>) {
        self.gain = (self.gain + delta).clamp(0.0, 1.0);
        let _ = audio_tx.send(AppMessage::SetGain(self.gain));
        self.persist_settings();
        self.refresh_lcds();
        self.ws_broadcast(WsMessage::AudioChanged);
    }

    pub fn refresh_lcds(&mut self) {
        log::info!(
            "Refreshing LCDs. Out connections: {}, Configured Displays: {}",
            self.midi_out.len(),
            self.lcd_displays.len()
        );

        // Return early if no connections
        if self.midi_out.is_empty() {
            log::info!("No MIDI output connections, skipping LCD update.");
            return;
        }

        // Retrieve values once
        let organ_name = self.organ.name.clone();

        // Format system status
        let cpu_str = format!("CPU:{:.0}%", self.cpu_load * 100.0);
        let status_str = format!("Ready {}", cpu_str);

        let gain_str = format!("Gain: {:.2}", self.gain);
        let reverb_str = format!("Rev: {:.2}", self.reverb_mix);

        let midi_status = if self.is_midi_file_playing {
            let current = format_mm_ss(self.midi_current_time_secs);
            let total = format_mm_ss(self.midi_total_time_secs);
            format!("{}/{}", current, total)
        } else {
            "Stopped".to_string()
        };

        let last_log = self.midi_log.back().cloned().unwrap_or_default();

        // Loop through displays
        for display in &self.lcd_displays {
            log::debug!("Updating LCD display ID {}", display.id);
            use crate::config::LcdLineType;

            let text_line1 = match display.line1 {
                LcdLineType::Empty => "".to_string(),
                LcdLineType::OrganName => organ_name.clone(),
                LcdLineType::SystemStatus => status_str.clone(),
                LcdLineType::LastPreset => self.last_recalled_preset_name.clone(),
                LcdLineType::LastStopChange => self.last_stop_change_name.clone(),
                LcdLineType::MidiLog => last_log.clone(),
                LcdLineType::Gain => gain_str.clone(),
                LcdLineType::ReverbMix => reverb_str.clone(),
                LcdLineType::MidiPlayerStatus => midi_status.clone(),
            };

            let text_line2 = match display.line2 {
                LcdLineType::Empty => "".to_string(),
                LcdLineType::OrganName => organ_name.clone(),
                LcdLineType::SystemStatus => status_str.clone(),
                LcdLineType::LastPreset => self.last_recalled_preset_name.clone(),
                LcdLineType::LastStopChange => self.last_stop_change_name.clone(),
                LcdLineType::MidiLog => last_log.clone(),
                LcdLineType::Gain => gain_str.clone(),
                LcdLineType::ReverbMix => reverb_str.clone(),
                LcdLineType::MidiPlayerStatus => midi_status.clone(),
            };

            // Send to ALL connected value outputs
            for (_, conn) in &mut self.midi_out {
                midi::send_lcd_sysex(
                    conn,
                    display.id,
                    display.background_color.to_byte(),
                    &text_line1,
                    &text_line2,
                );
            }
        }
    }

    pub fn modify_polyphony(&mut self, delta: i32, audio_tx: &Sender<AppMessage>) {
        let new_val = (self.polyphony as i32 + delta).max(1); // Minimum 1 voice
        self.polyphony = new_val as usize;
        let _ = audio_tx.send(AppMessage::SetPolyphony(self.polyphony));
        self.persist_settings();
        self.refresh_lcds();
        self.ws_broadcast(WsMessage::AudioChanged);
    }

    pub fn set_tremulant_active(
        &mut self,
        trem_id: String,
        active: bool,
        audio_tx: &Sender<AppMessage>,
    ) {
        if active {
            self.active_tremulants.insert(trem_id.clone());
        } else {
            self.active_tremulants.remove(&trem_id);
        }
        let _ = audio_tx.send(AppMessage::SetTremulantActive(trem_id, active));
        self.ws_broadcast(WsMessage::TremulantsChanged);
        self.save_organ_state();
    }

    /// Reads the presets of older versions, which are saved for all organs in one file.
    /// Even older ones used the name of the organ instead of its ID.
    fn load_presets(organ_id: &str, organ: &Organ) -> Combinations {
        let mut config: PresetConfig = load_json(&get_preset_file_path()).unwrap_or_default();
        let presets = config
            .remove(&get_preset_key(organ_id))
            .or_else(|| config.remove(&organ.name));
        let to_combination = |preset: Preset| {
            let stops = preset.stop_channels.into_iter().filter_map(|(index, channels)| {
                let name = organ.stops.get(index)?.name.clone();
                Some(SavedStop { index, name, channels })
            });
            Combination {
                name: preset.name,
                has_only_stops: true,
                state: OrganState {
                    stop_count: organ.stops.len(),
                    stops: stops.filter(|stop| !stop.channels.is_empty()).collect(),
                    ..Default::default()
                },
            }
        };
        let numbered = (1..).zip(presets.into_iter().flatten());
        Combinations {
            numbered: numbered
                .filter_map(|(number, preset)| Some((number, to_combination(preset?))))
                .collect(),
            ..Default::default()
        }
    }

    /// Processes an incoming TuiMessage, updates state, and sends AppMessages.
    /// This is the core message-handling logic for both UIs.
    pub fn handle_tui_message(
        &mut self,
        msg: TuiMessage,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        match msg {
            TuiMessage::ForceClose => {}
            TuiMessage::RecordingSaved(path) => {
                self.add_midi_log(format!("Saved: {}", path.display()));
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                self.ws_broadcast(WsMessage::RecordingsChanged);
                self.ws_broadcast(WsMessage::RecordingDone { name });
            }
            TuiMessage::NothingRecorded => {
                self.add_midi_log("Nothing was played, no recording saved".into());
                self.ws_broadcast(WsMessage::RecordingDone { name: None });
            }
            TuiMessage::AudioRecordingFailed(e) => {
                self.is_recording_audio = false;
                self.update_recording_start();
                self.report_failed_recording(e);
            }
            TuiMessage::RecordingFailed(e) => self.report_failed_recording(e),
            TuiMessage::ReverbFailed(path, reason) => {
                // Another one may have been chosen in the meantime
                if self.reverb_file.as_ref() == Some(&path) {
                    self.reverb_file = None;
                }
                self.add_midi_log(format!("Reverb failed: {}", reason));
                self.ws_broadcast(WsMessage::AudioChanged);
                self.ws_broadcast(WsMessage::ReverbFailed { reason });
            }
            // --- Raw MIDI events ---
            TuiMessage::MidiNoteOn(note, vel, channel, control_channel) => {
                // Create Spec
                let spec = MidiEventSpec::Note {
                    channel: control_channel,
                    note,
                    is_note_off: false,
                };

                self.handle_control_event(spec, audio_tx)?;

                // Track the active note (for visuals/logic)
                self.hold_key(channel, note, vel, audio_tx)?;
            }
            TuiMessage::MidiNoteOff(note, channel, control_channel) => {
                // Create Spec
                let spec = MidiEventSpec::Note {
                    channel: control_channel,
                    note,
                    is_note_off: true,
                };

                self.handle_control_event(spec, audio_tx)?;

                // Stop tracking the active note
                self.release_key(channel, note, audio_tx)?;
            }
            TuiMessage::FileNoteOn(note, vel, channel) => {
                self.hold_key(channel, note, vel, audio_tx)?;
            }
            TuiMessage::FileNoteOff(note, channel) => {
                self.release_key(channel, note, audio_tx)?;
            }
            TuiMessage::MidiSysEx(data) => {
                // Create Spec
                let spec = MidiEventSpec::SysEx(data.clone());

                if !self.is_learning_control() {
                    self.last_sysex = Some(data); // Kept for legacy if needed
                }
                self.handle_control_event(spec, audio_tx)?;
            }
            TuiMessage::MidiController(controller, value, channel) => {
                if self
                    .controller_buttons
                    .is_pressed(channel, controller, value)
                {
                    let spec = MidiEventSpec::Controller {
                        channel,
                        controller,
                    };
                    self.handle_control_event(spec, audio_tx)?;
                }
            }
            TuiMessage::MidiProgram(program, channel) => {
                self.handle_control_event(MidiEventSpec::Program { channel, program }, audio_tx)?;
            }
            TuiMessage::MidiEnclosure(index, position) => {
                self.set_enclosure_position(index, position, audio_tx)?;
            }
            TuiMessage::MidiChannelNotesOff(channel) => {
                // Handle channel-specific all notes off
                self.channel_active_notes.remove(&channel);
                self.publish_held_notes();
                self.update_sound(audio_tx)?;
            }

            // --- Other TUI messages ---
            TuiMessage::CpuLoadUpdate(cpu_load) => self.cpu_load = cpu_load,
            TuiMessage::ActiveVoicesUpdate(count) => self.active_voice_count = count,
            TuiMessage::AudioUnderrun => self.last_underrun = Some(Instant::now()),
            TuiMessage::MidiLog(log) => self.add_midi_log(log),
            TuiMessage::Error(err) => self.error_msg = Some(err),
            TuiMessage::TuiNoteOn(note, channel, start_time) => {
                self.handle_tui_note_on(note, channel, start_time)
            }
            TuiMessage::TuiNoteOff(note, channel, end_time) => {
                self.handle_tui_note_off(note, channel, end_time)
            }
            TuiMessage::TuiAllNotesOff => self.handle_tui_all_notes_off(),
            TuiMessage::MidiProgress(progress_0_to_1, current_time_secs, total_time_secs) => {
                // The last message of a playback can arrive after it was stopped
                if !self.is_midi_file_playing {
                    return Ok(());
                }
                self.midi_playback_progress = progress_0_to_1;
                let is_new_second = self.midi_current_time_secs != current_time_secs;
                self.midi_current_time_secs = current_time_secs;
                self.midi_total_time_secs = total_time_secs;
                if is_new_second {
                    self.broadcast_midi_file_progress();
                }
                // TODO: Throttle LCD updates?
                self.refresh_lcds();
            }
            TuiMessage::MidiSeekChannel(tx) => {
                self.midi_seek_tx = Some(tx);
            }
            TuiMessage::MidiPlaybackFinished => {
                self.is_midi_file_playing = false;
                self.midi_seek_tx = None;
                self.set_midi_file_position(0);
                self.handle_tui_all_notes_off();
            }
        }
        Ok(())
    }

    /// The keyboards of the organ with the channel they are played on, their name
    /// and the real keyboard assigned to them. More than 16 can't be played.
    pub fn get_keyboards(&self) -> Vec<(u8, String, Option<KeyboardInput>)> {
        self.organ
            .list_keyboards()
            .map(|(channel, manual)| {
                let input = self.midi_control_map.keyboards.get(&channel).cloned();
                (
                    channel,
                    self.organ.keyboard_name(&manual.id_str).to_string(),
                    input,
                )
            })
            .collect()
    }

    /// Adds a manual without stops and returns its channel.
    pub fn add_manual(&mut self, name: String) -> Result<u8> {
        if !self.organ.has_keyboards() {
            return Err(anyhow!("The organ doesn't tell which keyboards it has"));
        }
        let own_count = self.organ.manuals.iter().filter(|m| !m.is_added).count();
        let mut settings = self.console_settings.clone();
        let manual = AddedManual {
            name,
            ..Default::default()
        };
        let channel = own_count + settings.add(manual);
        if channel >= 16 {
            return Err(anyhow!("An organ can't have more than 16 keyboards"));
        }
        self.console_settings = settings;
        // The files may still use its channel for other keyboards, see `move_stops_to_keyboards`
        self.combinations_writer.save(self.combinations.clone());
        self.save_organ_state();
        self.manuals_changed();
        Ok(channel as u8)
    }

    fn find_added_manual(&mut self, channel: u8) -> Result<&mut Option<AddedManual>> {
        let own_count = self.organ.manuals.iter().filter(|m| !m.is_added).count();
        let slot = usize::from(channel).checked_sub(own_count);
        slot.and_then(|slot| self.console_settings.added.get_mut(slot))
            .filter(|manual| manual.is_some())
            .ok_or_else(|| anyhow!("Only manuals that were added can be changed"))
    }

    /// Changes the name of an added manual, or the stops that it can play.
    pub fn change_manual(
        &mut self,
        channel: u8,
        name: Option<String>,
        stops: Option<BTreeSet<usize>>,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let organ = Arc::clone(&self.organ);
        let manual = self.find_added_manual(channel)?.as_mut();
        let manual = manual.expect("the manual was just found");
        if let Some(name) = name {
            manual.name = name;
        }
        if let Some(stops) = &stops {
            manual.set_stops(stops, &organ);
            for (index, channels) in &mut self.stop_channels {
                if !stops.contains(index) {
                    channels.remove(&channel);
                }
            }
            self.midi_control_map.retain_stops_of(channel, stops);
            for pedal in &mut self.console_settings.pedals {
                pedal.retain_stops_of(&organ, channel, stops);
            }
        }
        self.manuals_changed();
        self.update_sound(audio_tx)?;
        self.broadcast_stops();
        self.save_organ_state();
        Ok(())
    }

    /// Removes an added manual with everything that was saved for it.
    pub fn remove_manual(&mut self, channel: u8, audio_tx: &Sender<AppMessage>) -> Result<()> {
        *self.find_added_manual(channel)? = None;
        let organ = Arc::clone(&self.organ);
        let id = organ.manuals[channel as usize].id_str.clone();
        for channels in self.stop_channels.values_mut() {
            channels.remove(&channel);
        }
        self.console_settings.order.retain(|other| *other != id);
        for pedal in &mut self.console_settings.pedals {
            pedal.retain_stops_of(&organ, channel, &BTreeSet::new());
        }
        self.combinations.remove_keyboard(channel, &id);
        self.midi_control_map.remove_keyboard(channel, &id);
        self.current_divisionals.remove(&id);
        for route in self.midi_file_routes.lock().unwrap().iter_mut() {
            *route = route.filter(|&other| other != channel);
        }
        self.channel_active_notes.remove(&channel);
        self.page_keys.retain(|&(other, _), _| other != channel);
        self.last_part_removal = Some(Instant::now());
        self.publish_held_notes();
        self.manuals_changed();
        self.update_sound(audio_tx)?;
        self.broadcast_stops();
        self.save_organ_state();
        self.combinations_changed();
        self.ws_broadcast(WsMessage::MidiFileChanged);
        Ok(())
    }

    /// Places the manuals on the page. Takes their channels from the lowest to the highest one,
    /// or none for the order of the organ.
    pub fn set_manual_order(&mut self, channels: &[u8]) -> Result<()> {
        if !self.console_settings.set_order(channels, &self.organ) {
            return Err(anyhow!("Every manual has to be in the list once"));
        }
        self.console_writer.save(self.console_settings.clone());
        self.ws_broadcast(WsMessage::KeyboardsChanged);
        Ok(())
    }

    /// Adds a crescendo pedal without steps and returns its ID.
    pub fn add_pedal(&mut self, name: String) -> String {
        let id = self.console_settings.add_pedal(name);
        self.console_changed();
        id
    }

    /// Changes the name of an added pedal, or the number of its steps.
    pub fn change_pedal(
        &mut self,
        id: &str,
        name: Option<String>,
        step_count: Option<u8>,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let pedal = self.find_added_pedal(id)?;
        if let Some(name) = name {
            pedal.name = name;
        }
        if let Some(count) = step_count {
            pedal.set_step_count(count);
        }
        self.console_changed();
        self.update_sound(audio_tx)
    }

    fn find_added_pedal(&mut self, id: &str) -> Result<&mut AddedPedal> {
        let mut pedals = self.console_settings.pedals.iter_mut();
        pedals
            .find(|pedal| pedal.id == id)
            .ok_or_else(|| anyhow!("Only pedals that were added can be changed"))
    }

    fn check_step(pedal: &AddedPedal, step: u8) -> Result<()> {
        match (1..=pedal.step_count).contains(&step) {
            true => Ok(()),
            false => Err(anyhow!("The pedal has no step {}", step)),
        }
    }

    /// Switches a stop of a crescendo pedal from a step on, see `AddedPedal`.
    pub fn set_step_stop(
        &mut self,
        id: &str,
        step: u8,
        key: CrescendoKey,
        active: bool,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let organ = Arc::clone(&self.organ);
        let (index, channel) = key;
        let is_playable =
            |c| has_own_steps(&organ, c) && organ.list_stop_channels(index).contains(&c);
        if index >= organ.stops.len() || channel.is_some_and(|c| !is_playable(c)) {
            return Err(anyhow!("Stop not found"));
        }
        let pedal = self.find_added_pedal(id)?;
        Self::check_step(pedal, step)?;
        pedal.set_stop(&organ, key, step, active);
        self.steps_changed(audio_tx)
    }

    /// The same for a coupler, together with those that the organ puts on the same knob.
    pub fn set_step_coupler(
        &mut self,
        id: &str,
        step: u8,
        coupler_id: &str,
        active: bool,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let organ = Arc::clone(&self.organ);
        let coupler = organ.couplers.iter().find(|c| c.id_str == coupler_id);
        let coupler = coupler.ok_or_else(|| anyhow!("Coupler not found"))?;
        let pedal = self.find_added_pedal(id)?;
        Self::check_step(pedal, step)?;
        for other in organ.couplers.iter().filter(|c| has_same_knob(coupler, c)) {
            pedal.set_coupler(&other.id_str, step, active);
        }
        self.steps_changed(audio_tx)
    }

    /// Takes the stops and couplers that are on into a step of a crescendo pedal.
    pub fn take_step(&mut self, id: &str, step: u8, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let organ = Arc::clone(&self.organ);
        let couplers = self.active_couplers.clone();
        let to_key = |index: usize, c: u8| (index, has_own_steps(&organ, c).then_some(c));
        // The noise of the keys isn't a part of the registration
        let stops = self.stop_channels.iter();
        let stops = stops.filter(|(index, _)| !organ.stops[**index].is_key_noise);
        let stops = stops.flat_map(|(&index, channels)| channels.iter().map(move |&c| (index, c)));
        let stops = stops.map(|(index, c)| to_key(index, c)).collect();
        let pedal = self.find_added_pedal(id)?;
        Self::check_step(pedal, step)?;
        pedal.take(&organ, step, &stops, &couplers);
        self.steps_changed(audio_tx)
    }

    /// Replaces the steps of a crescendo pedal by all stops, see `crescendo_order::rank_stops`.
    pub fn fill_steps(
        &mut self,
        id: &str,
        ranked: &[RankedStop],
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let organ = Arc::clone(&self.organ);
        let pedal = self.find_added_pedal(id)?;
        pedal.fill(&organ, &spread(ranked, pedal.step_count));
        self.steps_changed(audio_tx)
    }

    /// Gives a crescendo pedal of the organ the steps back that its builder has set.
    pub fn reset_steps(&mut self, id: &str, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let organ = Arc::clone(&self.organ);
        let default = organ.find_crescendo(id);
        let default = default.ok_or_else(|| anyhow!("The organ has no steps for this pedal"))?;
        self.find_added_pedal(id)?.copy_steps(default);
        self.steps_changed(audio_tx)
    }

    fn steps_changed(&mut self, audio_tx: &Sender<AppMessage>) -> Result<()> {
        self.console_writer.save(self.console_settings.clone());
        self.ws_broadcast(WsMessage::KeyboardsChanged);
        self.update_sound(audio_tx)
    }

    pub fn remove_pedal(&mut self, id: &str, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let pedals = &mut self.console_settings.pedals;
        let count = pedals.len();
        pedals.retain(|pedal| pedal.id != id);
        if pedals.len() == count {
            return Err(anyhow!("Only pedals that were added can be removed"));
        }
        self.console_settings
            .pedal_order
            .retain(|other| other != id);
        self.midi_control_map.swell_pedals.remove(id);
        self.last_part_removal = Some(Instant::now());
        self.console_changed();
        self.update_sound(audio_tx)
    }

    /// Places the pedals on the page from left to right, or in the usual order without IDs.
    pub fn set_pedal_order(&mut self, ids: Vec<String>) -> Result<()> {
        if !self.console_settings.set_pedal_order(ids, &self.organ) {
            return Err(anyhow!("Every pedal has to be in the list once"));
        }
        self.console_writer.save(self.console_settings.clone());
        self.ws_broadcast(WsMessage::KeyboardsChanged);
        Ok(())
    }

    /// Has to be called after every change of the added manuals and pedals.
    fn console_changed(&mut self) {
        let organ = self.organ.with_console_settings(&self.console_settings);
        let positions = organ.enclosures.iter().map(|enclosure| {
            let before = self.organ.find_enclosure(&enclosure.id_str);
            before.map_or(first_position_of(enclosure), |i| {
                self.enclosure_positions[i]
            })
        });
        self.enclosure_positions = positions.collect();
        self.organ = Arc::new(organ);
        self.console_writer.save(self.console_settings.clone());
        self.keyboards_changed();
    }

    fn manuals_changed(&mut self) {
        self.console_changed();
        // They have a row of divisionals
        self.broadcast_combinations();
    }

    /// Assigns the real keyboard on which a key was pressed after `since`, if there is one.
    fn assign_pressed_keyboard(&mut self, channel: u8, since: Instant) -> Option<KeyboardInput> {
        let input = self
            .keyboard_router
            .lock()
            .unwrap()
            .get_key_pressed_after(since)?;
        self.assign_keyboard(channel, input.clone());
        Some(input)
    }

    /// Lets a real keyboard play the keyboard on `channel`.
    fn assign_keyboard(&mut self, channel: u8, input: KeyboardInput) {
        self.add_midi_log(format!(
            "Keyboard Ch {}: {} (Ch {})",
            channel + 1,
            input.device,
            input.channel + 1
        ));
        self.midi_control_map.learn_keyboard(channel, input);
        self.keyboards_changed();
    }

    /// The parts of the console that a real one can be assigned to, with their name
    /// and what is assigned.
    pub fn list_console_parts(&self) -> Vec<(ConsolePart, String, Option<String>)> {
        let keyboards = self
            .get_keyboards()
            .into_iter()
            .map(|(channel, name, input)| {
                let input = input.map(|i| describe_input(&i.device, i.channel));
                (ConsolePart::Keyboard(channel), name, input)
            });
        let pedals = self.organ.enclosures.iter().enumerate().map(|(index, e)| {
            let input = self.midi_control_map.swell_pedals.get(&e.id_str);
            let input = input.map(describe_pedal_input);
            let name = self.organ.enclosure_label(index);
            (ConsolePart::SwellPedal(index), name, input)
        });
        keyboards.chain(pedals).collect()
    }

    /// Whether a manual or pedal was removed since then. A `ConsolePart` that waits for the
    /// real one may now be another one or none.
    pub fn is_part_outdated(&self, since: Instant) -> bool {
        self.last_part_removal
            .is_some_and(|removal| removal > since)
    }

    /// Assigns the real keyboard or pedal that was played after `since`, if there is
    /// one, and returns its description.
    pub fn assign_played_part(&mut self, part: ConsolePart, since: Instant) -> Option<String> {
        match part {
            ConsolePart::Keyboard(channel) => self
                .assign_pressed_keyboard(channel, since)
                .map(|input| describe_input(&input.device, input.channel)),
            ConsolePart::SwellPedal(index) => {
                let router = self.keyboard_router.lock().unwrap();
                let input = router.get_pedal_moved_after(since)?;
                drop(router);
                let id = self.organ.enclosures.get(index)?.id_str.clone();
                let description = describe_pedal_input(&input);
                let label = self.organ.enclosure_label(index);
                self.add_midi_log(format!("{}: {}", label, description));
                self.midi_control_map.learn_swell_pedal(id, input);
                self.keyboards_changed();
                Some(description)
            }
        }
    }

    pub fn clear_console_part(&mut self, part: ConsolePart) {
        match part {
            ConsolePart::Keyboard(channel) => self.midi_control_map.clear_keyboard(channel),
            ConsolePart::SwellPedal(index) => {
                if let Some(enclosure) = self.organ.enclosures.get(index) {
                    self.midi_control_map.swell_pedals.remove(&enclosure.id_str);
                }
            }
        }
        self.keyboards_changed();
    }

    fn update_router(&self) {
        let map = &self.midi_control_map;
        let enclosures = self.organ.enclosures.iter().enumerate();
        let pedals = enclosures
            .filter_map(|(index, e)| Some((index, map.swell_pedals.get(&e.id_str)?.clone())))
            .collect();
        let mut router = self.keyboard_router.lock().unwrap();
        router.set_inputs(map.keyboards.clone());
        router.set_pedals(pedals);
        let first_manual = self.organ.channel_of_first_manual();
        router.set_default_channel(self.organ.has_keyboards().then_some(first_manual));
    }

    fn keyboards_changed(&mut self) {
        self.update_router();
        if let Err(e) = self.midi_control_map.save(&self.organ_id) {
            log::error!("Failed to save the keyboards: {}", e);
        }
        self.ws_broadcast(WsMessage::KeyboardsChanged);
    }

    pub fn get_stop_activity_label(&self, active: bool) -> String {
        if active {
            "*".to_string()
        } else {
            " ".to_string()
        }
    }

    fn hold_key(
        &mut self,
        channel: u8,
        note: u8,
        velocity: u8,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        // A key that is already held has lost its release and starts again
        self.release_key(channel, note, audio_tx)?;
        self.channel_active_notes
            .entry(channel)
            .or_default()
            .insert(note, velocity);
        self.publish_held_notes();
        self.update_sound(audio_tx)
    }

    /// Plays the keys of a web client, given by their channel and note.
    pub fn change_keys(
        &mut self,
        before: &BTreeSet<(u8, u8)>,
        after: &BTreeSet<(u8, u8)>,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        for &(channel, note) in before.difference(after) {
            // It's missing if all notes were stopped in the meantime
            let Some(count) = self.page_keys.get_mut(&(channel, note)) else {
                continue;
            };
            *count -= 1;
            if *count == 0 {
                self.page_keys.remove(&(channel, note));
                self.record_key(channel, note, 0);
            }
        }
        for &(channel, note) in after.difference(before) {
            let count = self.page_keys.entry((channel, note)).or_default();
            *count += 1;
            if *count == 1 {
                self.record_key(channel, note, PAGE_VELOCITY);
            }
        }
        self.publish_held_notes();
        self.update_sound(audio_tx)
    }

    /// A velocity of 0 releases the key.
    fn record_key(&self, channel: u8, note: u8, velocity: u8) {
        let status = if velocity > 0 { 0x90 } else { 0x80 };
        if let Some(recorder) = self.midi_recorder.lock().unwrap().as_mut() {
            recorder.record(channel, status, note, velocity);
        }
    }

    /// The keys that are held on real keyboards, by the MIDI file or on web pages.
    fn held_keys(&self) -> Cow<'_, HashMap<u8, HashMap<u8, u8>>> {
        let mut held = Cow::Borrowed(&self.channel_active_notes);
        for &(channel, note) in self.page_keys.keys() {
            let notes = held.to_mut().entry(channel).or_default();
            notes.entry(note).or_insert(PAGE_VELOCITY);
        }
        held
    }

    fn release_key(&mut self, channel: u8, note: u8, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let held = self.channel_active_notes.get_mut(&channel);
        if held.is_some_and(|notes| notes.remove(&note).is_some()) {
            self.publish_held_notes();
            self.update_sound(audio_tx)?;
        }
        Ok(())
    }

    /// The crescendo pedals that are open, with their steps.
    fn list_open_pedals(&self) -> Vec<(&AddedPedal, u8)> {
        let find_step = |pedal: &AddedPedal| {
            let index = self.organ.find_enclosure(&pedal.id)?;
            pedal.find_step(self.enclosure_positions[index])
        };
        let pedals = self.console_settings.pedals.iter();
        pedals
            .filter_map(|pedal| Some((pedal, find_step(pedal)?)))
            .collect()
    }

    /// The stops and couplers that are on, together with those of the pedals.
    fn add_steps(
        &self,
        pedals: &[(&AddedPedal, u8)],
    ) -> (HashMap<usize, BTreeSet<u8>>, BTreeSet<String>) {
        let mut stop_channels = self.stop_channels.clone();
        let mut couplers = self.active_couplers.clone();
        for (pedal, step) in pedals {
            for ((index, channel), steps) in pedal.list_stops(&self.organ) {
                if !steps.contains(step) {
                    continue;
                }
                let playable = self.organ.list_stop_channels(index);
                let channels = stop_channels.entry(index).or_default();
                match channel {
                    Some(channel) => channels.extend(playable.iter().filter(|c| **c == channel)),
                    None if self.organ.has_keyboards() => channels.extend(playable.first()),
                    None => channels.extend(playable),
                }
            }
            let is_playing = |(_, steps): &(&String, &BTreeSet<u8>)| steps.contains(step);
            let playing = pedal.couplers.iter().filter(is_playing);
            couplers.extend(playing.map(|(id, _)| id.clone()));
        }
        (stop_channels, couplers)
    }

    /// Starts and ends pipes until exactly those sound that the held keys play.
    /// Has to be called after every change of the keys, stops or couplers.
    fn update_sound(&mut self, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let (stop_channels, couplers) = match self.list_open_pedals().as_slice() {
            [] => (
                Cow::Borrowed(&self.stop_channels),
                Cow::Borrowed(&self.active_couplers),
            ),
            pedals => {
                let (stop_channels, couplers) = self.add_steps(pedals);
                (Cow::Owned(stop_channels), Cow::Owned(couplers))
            }
        };
        let wanted = find_wanted_pipes(&self.organ, &stop_channels, &couplers, &self.held_keys());
        let (ending, starting) = self.sounding_pipes.change_to(&wanted);
        let name_of = |stop_index: usize| self.organ.stops[stop_index].name.clone();
        for (stop_index, note) in ending {
            audio_tx.send(AppMessage::NoteOff(note, name_of(stop_index)))?;
        }
        for ((stop_index, note), velocity) in starting {
            audio_tx.send(AppMessage::NoteOn(note, velocity, name_of(stop_index)))?;
        }
        Ok(())
    }

    /// Silences the organ. Keys that are still held have to be pressed again.
    pub fn stop_all_notes(&mut self, audio_tx: &Sender<AppMessage>) -> Result<()> {
        self.channel_active_notes.clear();
        self.page_keys.clear();
        self.publish_held_notes();
        self.sounding_pipes.clear();
        audio_tx.send(AppMessage::AllNotesOff)?;
        Ok(())
    }

    /// Switches a coupler, together with those that the organ puts on the same knob.
    /// Returns false if there is no such coupler.
    pub fn set_coupler_active(
        &mut self,
        coupler_id: &str,
        active: bool,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<bool> {
        let couplers = &self.organ.couplers;
        let Some(coupler) = couplers.iter().find(|c| c.id_str == coupler_id) else {
            return Ok(false);
        };
        for other in couplers {
            if !has_same_knob(coupler, other) {
                continue;
            }
            if active {
                self.active_couplers.insert(other.id_str.clone());
            } else {
                self.active_couplers.remove(&other.id_str);
            }
        }
        self.update_sound(audio_tx)?;
        self.ws_broadcast(WsMessage::CouplersChanged {
            active: self.active_couplers.clone(),
        });
        self.save_organ_state();
        Ok(true)
    }

    /// Moves a swell pedal of the organ. 0 is closed and 127 open.
    pub fn set_enclosure_position(
        &mut self,
        index: usize,
        position: u8,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let position = position.min(127);
        let Some(enclosure) = self.organ.enclosures.get(index) else {
            return Ok(());
        };
        if self.enclosure_positions[index] == position {
            return Ok(());
        }
        self.enclosure_positions[index] = position;
        let volume = enclosure.volume_at(position);
        let is_crescendo = enclosure.is_added;
        self.ws_broadcast(WsMessage::EnclosureChanged {
            id: enclosure.id_str.clone(),
            position,
        });
        if is_crescendo {
            return self.update_sound(audio_tx);
        }
        // The sound engine only knows the pedals of the organ, which come first
        audio_tx.send(AppMessage::SetEnclosureVolume(index, volume))?;
        self.save_organ_state();
        Ok(())
    }

    /// Changes how loud the recordings of some microphones are. 0 is silent and 127 the loudest.
    pub fn set_microphone_level(
        &mut self,
        index: usize,
        level: u8,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let level = level.min(127);
        let Some(current) = self.microphone_levels.get_mut(index) else {
            return Ok(());
        };
        if *current != level {
            *current = level;
            let volume = Microphone::volume_at(level);
            audio_tx.send(AppMessage::SetMicrophoneVolume(index, volume))?;
            self.ws_broadcast(WsMessage::AudioChanged);
            self.save_organ_state();
        }
        Ok(())
    }

    /// Sets the microphones to the levels that the organ came with. Their outputs stay, as those
    /// depend on the speakers.
    pub fn reset_microphone_levels(&mut self, audio_tx: &Sender<AppMessage>) -> Result<()> {
        for (index, microphone) in Arc::clone(&self.organ).microphones.iter().enumerate() {
            self.set_microphone_level(index, microphone.default_level, audio_tx)?;
        }
        Ok(())
    }

    /// The pair of outputs that plays what these microphones recorded.
    pub fn microphone_pair(&self, index: usize) -> usize {
        let chosen = self.microphone_pairs.get(index).copied().flatten();
        chosen
            .filter(|pair| *pair < self.output_pair_count)
            .unwrap_or_else(|| default_pair(index, self.output_pair_count))
    }

    pub fn set_microphone_pair(
        &mut self,
        index: usize,
        pair: usize,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        if pair >= self.output_pair_count {
            return Err(anyhow!("The audio device has no such outputs"));
        }
        let Some(chosen) = self.microphone_pairs.get_mut(index) else {
            return Ok(());
        };
        *chosen = Some(pair);
        audio_tx.send(AppMessage::SetMicrophonePair(index, pair))?;
        self.ws_broadcast(WsMessage::AudioChanged);
        self.save_organ_state();
        Ok(())
    }

    /// The channel itself if the stop can be played on it, or else that of its own keyboard.
    pub fn find_playable_channel(&self, stop_index: usize, channel: u8) -> u8 {
        let playable = self.organ.list_stop_channels(stop_index);
        match playable.contains(&channel) {
            true => channel,
            false => playable[0],
        }
    }

    pub fn set_stop_channel_state(
        &mut self,
        stop_index: usize,
        channel: u8,
        active: bool,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let channel = self.find_playable_channel(stop_index, channel);
        let channels = self.stop_channels.entry(stop_index).or_default();
        if active {
            channels.insert(channel);
        } else {
            channels.remove(&channel);
        }
        self.update_sound(audio_tx)?;

        // Update LCD info
        if let Some(stop) = self.organ.stops.get(stop_index) {
            self.last_stop_change_name = self.get_stop_activity_label(active) + &stop.name.clone();
        }
        self.refresh_lcds();
        self.broadcast_stops();
        self.save_organ_state();

        Ok(())
    }

    /// Simulates a MIDI event from the computer keyboard, which plays the first manual.
    /// handles audio dispatching and visual state updates.
    pub fn handle_keyboard_note(&mut self, note: u8, velocity: u8, audio_tx: &Sender<AppMessage>) {
        let channel = self.organ.channel_of_first_manual();
        let now = Instant::now();
        let note_name = crate::midi::midi_note_to_name(note); // Ensure this helper is public in midi.rs

        if velocity > 0 {
            // --- NOTE ON ---

            let played_note = crate::app_state::PlayedNote {
                note,
                channel,
                start_time: now,
                end_time: None,
            };

            self.currently_playing_notes
                .insert(note, played_note.clone());
            self.active_midi_notes.insert((channel, note), played_note);

            // Update Log
            self.add_midi_log(format!("Key On: {} (Vel {})", note_name, velocity));

            self.record_key(channel, note, velocity);
            let _ = self.hold_key(channel, note, velocity, audio_tx);
        } else {
            // --- NOTE OFF ---

            // Update Visuals (Piano Roll)
            if let Some(played_note) = self.currently_playing_notes.remove(&note) {
                // Move to finished notes for the "trail" effect
                let mut finished = played_note;
                finished.end_time = Some(now);
                self.finished_notes_display.push_back(finished);
            }

            self.active_midi_notes.remove(&(channel, note));

            // Update Log
            self.add_midi_log(format!("Key Off: {}", note_name));

            self.record_key(channel, note, 0);
            let _ = self.release_key(channel, note, audio_tx);
        }
    }

    /// Toggles a specific channel (0-9) for the specified stop.
    pub fn toggle_stop_channel(
        &mut self,
        stop_index: usize,
        channel: u8,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let channel = self.find_playable_channel(stop_index, channel);
        let channels = self.stop_channels.get(&stop_index);
        let is_active = channels.is_some_and(|channels| channels.contains(&channel));
        self.set_stop_channel_state(stop_index, channel, !is_active, audio_tx)
    }

    /// Activates all channels for the specified stop.
    pub fn select_all_channels_for_stop(
        &mut self,
        stop_index: usize,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let all = (0..16).collect();
        let channels = self.organ.resolve_stop_channels(stop_index, &all);
        self.stop_channels.insert(stop_index, channels);
        self.update_sound(audio_tx)?;

        // Update LCD info
        if let Some(stop) = self.organ.stops.get(stop_index) {
            self.last_stop_change_name = self.get_stop_activity_label(true) + &stop.name.clone();
        }
        self.refresh_lcds();
        self.broadcast_stops();
        self.save_organ_state();

        Ok(())
    }

    /// Deactivates all channels for the specified stop.
    pub fn select_none_channels_for_stop(
        &mut self,
        stop_index: usize,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        self.stop_channels.remove(&stop_index);
        self.update_sound(audio_tx)?;

        // Update LCD info
        if let Some(stop) = self.organ.stops.get(stop_index) {
            self.last_stop_change_name = self.get_stop_activity_label(false) + &stop.name.clone();
        }
        self.refresh_lcds();
        self.broadcast_stops();
        self.save_organ_state();

        Ok(())
    }

    /// Turns a stop on for the keyboard it belongs to, or off on all channels.
    /// If its keyboard isn't known, the first manual plays it.
    pub fn set_stop_active(
        &mut self,
        stop_index: usize,
        active: bool,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        if !active && !self.organ.has_keyboards() {
            return self.select_none_channels_for_stop(stop_index, audio_tx);
        }
        let own = match self.organ.has_keyboards() {
            true => self.organ.list_stop_channels(stop_index)[0],
            false => self.organ.channel_of_first_manual(),
        };
        self.set_stop_channel_state(stop_index, own, active, audio_tx)
    }

    pub fn is_stop_on(&self, stop_index: usize) -> bool {
        self.organ
            .stops
            .get(stop_index)
            .zip(self.stop_channels.get(&stop_index))
            .is_some_and(|(stop, channels)| self.organ.is_stop_on(stop, channels))
    }

    pub fn add_midi_log(&mut self, msg: String) {
        if self.midi_log.len() == MIDI_LOG_CAPACITY {
            self.midi_log.pop_front();
        }
        self.midi_log.push_back(msg);
        self.refresh_lcds();
    }

    pub fn handle_tui_note_on(&mut self, note: u8, channel: u8, start_time: Instant) {
        let played_note = PlayedNote {
            note,
            channel,
            start_time,
            end_time: None,
        };
        self.currently_playing_notes
            .insert(note, played_note.clone());
        self.active_midi_notes.insert((channel, note), played_note);
    }

    pub fn handle_tui_note_off(&mut self, note: u8, channel: u8, end_time: Instant) {
        let mut found = None;
        let mut to_reinsert = Vec::new();

        if let Some(mut played_note) = self.active_midi_notes.remove(&(channel, note)) {
            played_note.end_time = Some(end_time);
            self.finished_notes_display.push_back(played_note);
        }

        for (n, mut played_note) in self.currently_playing_notes.drain() {
            if n == note && played_note.channel == channel && found.is_none() {
                played_note.end_time = Some(end_time);
                self.finished_notes_display.push_back(played_note);
                found = Some(n);
            } else {
                to_reinsert.push((n, played_note));
            }
        }

        for (n, played_note) in to_reinsert {
            self.currently_playing_notes.insert(n, played_note);
        }
    }

    pub fn handle_tui_all_notes_off(&mut self) {
        let now = Instant::now();
        self.active_midi_notes.clear();
        for (_, mut played_note) in self.currently_playing_notes.drain() {
            played_note.end_time = Some(now);
            self.finished_notes_display.push_back(played_note);
        }
    }

    /// Chooses the MIDI file to play and the keyboards for its channels: those of the
    /// last time, or else a suggestion.
    pub fn open_midi_file(
        &mut self,
        path: PathBuf,
        info: MidiFileInfo,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let MidiFileInfo {
            channels,
            is_recording,
            duration_secs,
        } = info;
        if self.is_midi_file_playing {
            self.stop_midi_file(audio_tx)?;
        }
        self.midi_file_channels = channels;
        self.midi_total_time_secs = duration_secs;
        let mut routes = get_unchanged_routes();
        if self.organ.has_keyboards() {
            let mut chosen = if is_recording {
                get_recording_routes(&self.organ, &self.midi_file_channels)
            } else {
                suggest_file_routes(&self.organ, &self.midi_file_channels)
            };
            let saved = self.midi_control_map.files.get(&get_file_key(&path));
            chosen.extend(saved.into_iter().flatten());
            for (channel, route) in chosen {
                if let Some(entry) = routes.get_mut(channel as usize) {
                    *entry = route.filter(|&r| r < 16);
                }
            }
        }
        *self.midi_file_routes.lock().unwrap() = routes;
        self.midi_file_path = Some(path);
        self.ws_broadcast(WsMessage::MidiFileChanged);
        Ok(())
    }

    /// Plays the open MIDI file from its beginning.
    pub fn play_midi_file(&mut self, tui_tx: &Sender<TuiMessage>) -> Result<()> {
        if self.is_midi_file_playing {
            return Ok(());
        }
        let path = self.midi_file_path.clone();
        let path = path.ok_or_else(|| anyhow!("No MIDI file is open"))?;
        // The thread of the last playback may only notice later that it has to stop
        self.midi_file_stop_signal = Arc::default();
        crate::midi::play_midi_file(
            path,
            tui_tx.clone(),
            self.midi_file_stop_signal.clone(),
            self.midi_file_routes.clone(),
        )?;
        self.is_midi_file_playing = true;
        self.set_midi_file_position(0);
        Ok(())
    }

    pub fn close_midi_file(&mut self, audio_tx: &Sender<AppMessage>) -> Result<()> {
        if self.is_midi_file_playing {
            self.stop_midi_file(audio_tx)?;
        }
        self.midi_file_path = None;
        self.midi_file_channels.clear();
        self.midi_total_time_secs = 0;
        self.ws_broadcast(WsMessage::MidiFileChanged);
        Ok(())
    }

    pub fn stop_midi_file(&mut self, audio_tx: &Sender<AppMessage>) -> Result<()> {
        self.midi_file_stop_signal.store(true, Ordering::Relaxed);
        self.midi_seek_tx = None;
        self.is_midi_file_playing = false;
        self.set_midi_file_position(0);
        self.handle_tui_all_notes_off();
        self.stop_all_notes(audio_tx)
    }

    /// Jumps to a position in the file that is played.
    pub fn seek_midi_file(&mut self, seconds: u32, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let seek_tx = self.midi_seek_tx.clone();
        let seek_tx = seek_tx.filter(|_| self.is_midi_file_playing);
        let seek_tx = seek_tx.ok_or_else(|| anyhow!("No MIDI file is played"))?;
        let seconds = seconds.min(self.midi_total_time_secs);
        seek_tx.send(seconds)?;
        self.set_midi_file_position(seconds);
        // Silence notes before jumping
        self.stop_all_notes(audio_tx)
    }

    /// Jumps back or forward from the current position.
    pub fn skip_midi_file(&mut self, seconds: i32, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let position = self.midi_current_time_secs.saturating_add_signed(seconds);
        self.seek_midi_file(position, audio_tx)
    }

    fn set_midi_file_position(&mut self, seconds: u32) {
        self.midi_current_time_secs = seconds;
        self.midi_playback_progress = seconds as f32 / self.midi_total_time_secs.max(1) as f32;
        self.broadcast_midi_file_progress();
    }

    pub fn set_midi_recording(&mut self, active: bool, audio_tx: &Sender<AppMessage>) {
        self.is_recording_midi = active;
        let _ = audio_tx.send(if active {
            AppMessage::StartMidiRecording
        } else {
            AppMessage::StopMidiRecording
        });
        self.update_recording_start();
    }

    pub fn set_audio_recording(&mut self, active: bool, audio_tx: &Sender<AppMessage>) {
        // A second start would cut the recording that runs
        if active && self.is_recording_audio {
            return;
        }
        self.is_recording_audio = active;
        let _ = audio_tx.send(if active {
            AppMessage::StartAudioRecording(self.recording_format)
        } else {
            AppMessage::StopAudioRecording
        });
        self.update_recording_start();
    }

    /// Chooses the kind of file for the next audio recording.
    pub fn set_recording_format(&mut self, format: RecordingFormat) -> Result<()> {
        ensure!(!self.is_recording_audio, "A recording is running");
        self.recording_format = format;
        self.persist_settings();
        self.ws_broadcast(WsMessage::AudioChanged);
        Ok(())
    }

    fn report_failed_recording(&mut self, reason: String) {
        log::error!("Recording failed: {}", reason);
        self.add_midi_log(format!("Recording failed: {}", reason));
        self.error_msg = Some(format!("Rec Error: {}", reason));
        self.ws_broadcast(WsMessage::RecordingFailed { reason });
    }

    fn update_recording_start(&mut self) {
        self.recording_since = if self.is_recording_midi || self.is_recording_audio {
            self.recording_since.or_else(|| Some(Instant::now()))
        } else {
            None
        };
        self.ws_broadcast(WsMessage::AudioChanged);
    }

    fn broadcast_midi_file_progress(&self) {
        self.ws_broadcast(WsMessage::MidiFileProgress {
            is_playing: self.is_midi_file_playing,
            position: self.midi_current_time_secs,
            duration: self.midi_total_time_secs,
        });
    }

    /// The held keys by the channel of their keyboard.
    pub fn list_held_notes(&self) -> BTreeMap<u8, BTreeSet<u8>> {
        let held = self.held_keys();
        held.iter()
            .filter(|(_, notes)| !notes.is_empty())
            .map(|(&channel, notes)| (channel, notes.keys().copied().collect()))
            .collect()
    }

    /// Clients that can't keep up skip to the latest keys, so this needs no throttling.
    fn publish_held_notes(&self) {
        if let Some(notes_tx) = &self.notes_tx {
            notes_tx.send_replace(self.list_held_notes());
        }
    }

    /// The channels of the MIDI file with the keyboards that play them. Empty if the organ
    /// doesn't list its keyboards, because the channels then can't be told apart.
    pub fn list_file_channels(&self) -> Vec<(FileChannel, Option<u8>)> {
        if !self.organ.has_keyboards() {
            return Vec::new();
        }
        let routes = *self.midi_file_routes.lock().unwrap();
        let channels = self.midi_file_channels.iter();
        channels
            .map(|c| (c.clone(), routes[c.channel as usize]))
            .collect()
    }

    pub fn get_midi_file_name(&self) -> String {
        let name = self.midi_file_path.as_ref().and_then(|p| p.file_name());
        name.map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    }

    /// Lets a keyboard play a channel of the MIDI file, or none.
    pub fn set_file_route(&mut self, channel: u8, route: Option<u8>) -> Result<()> {
        let path = self.midi_file_path.as_ref();
        let key = get_file_key(path.ok_or_else(|| anyhow!("No MIDI file is open"))?);
        if !self.midi_file_channels.iter().any(|c| c.channel == channel) {
            return Err(anyhow!("The MIDI file has no notes on this channel"));
        }
        let is_keyboard = |route| self.organ.list_keyboards().any(|(c, _)| c == route);
        if route.is_some_and(|route| !is_keyboard(route)) {
            return Err(anyhow!("Keyboard not found"));
        }
        self.midi_file_routes.lock().unwrap()[channel as usize] = route;
        let files = &mut self.midi_control_map.files;
        files.entry(key).or_default().insert(channel, route);
        let saved = self.midi_control_map.save(&self.organ_id);
        self.ws_broadcast(WsMessage::MidiFileChanged);
        saved
    }

    /// The names of the combinations 1 to 12, which are on the function keys.
    pub fn list_function_keys(&self) -> [Option<String>; 12] {
        std::array::from_fn(|i| {
            let combination = self.combinations.numbered.get(&(i as u16 + 1))?;
            let name = combination.name.clone();
            let default_name = || t!("gui.default_preset_name_fmt", num = i + 1).to_string();
            Some(Some(name).filter(|n| !n.is_empty()).unwrap_or_else(default_name))
        })
    }

    pub fn combinations_changed(&mut self) {
        self.combinations_writer.save(self.combinations.clone());
        self.broadcast_combinations();
    }

    /// Saves the registration as it is now. Without a name, an existing one is kept.
    pub fn save_combination(&mut self, number: u16, name: Option<String>) {
        let state = self.capture_state(None);
        let combination = self.combinations.numbered.entry(number).or_default();
        combination.state = state;
        combination.has_only_stops = false;
        if let Some(name) = name {
            combination.name = name;
        }
        self.current_combination = Some(number);
        self.add_midi_log(format!("Combination {:03} saved", number));
        self.combinations_changed();
        self.refresh_lcds();
    }

    /// Returns false if nothing is saved under this number.
    pub fn call_combination(&mut self, number: u16, tx: &Sender<AppMessage>) -> Result<bool> {
        let Some(mut combination) = self.combinations.numbered.get(&number).cloned() else {
            self.add_midi_log(format!("Combination {:03} is empty", number));
            return Ok(false);
        };
        if combination.has_only_stops {
            combination.state.couplers = self.active_couplers.clone();
            combination.state.tremulants = self.active_tremulants.clone();
        }
        self.apply_state(&combination.state, None, tx)?;
        self.current_combination = Some(number);
        self.current_divisionals.clear();
        self.last_recalled_preset_name = format!("{:03} {}", number, combination.name);
        self.add_midi_log(format!("Combination {:03} {}", number, combination.name));
        self.broadcast_combinations();
        self.refresh_lcds();
        Ok(true)
    }

    fn press_divisional(
        &mut self,
        keyboard: String,
        number: u8,
        is_setting: bool,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let channel = self.organ.channel_of_manual(&keyboard);
        let channel = channel.ok_or_else(|| anyhow!("Keyboard not found"))?;
        let divisionals = self.combinations.divisionals.get(&keyboard);
        if is_setting {
            let state = self.capture_state(Some(channel));
            let divisionals = self.combinations.divisionals.entry(keyboard.clone());
            divisionals.or_default().entry(number).or_default().state = state;
            self.combinations_changed();
        } else if let Some(saved) = divisionals.and_then(|saved| saved.get(&number)).cloned() {
            self.apply_state(&saved.state, Some(channel), audio_tx)?;
        } else {
            return Ok(());
        }
        self.current_divisionals.insert(keyboard, number);
        Ok(())
    }

    fn press_number(
        &mut self,
        number: u16,
        is_setting: bool,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        if number > MAX_NUMBER {
            return Err(anyhow!("Combinations end at {}", MAX_NUMBER));
        }
        if is_setting {
            self.save_combination(number, None);
        } else {
            self.call_combination(number, audio_tx)?;
        }
        Ok(())
    }

    /// Does what was learned for the event, or learns it.
    fn handle_control_event(
        &mut self,
        event: MidiEventSpec,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        if self.learn_control_event(&event) {
            return Ok(());
        }
        // For the learn windows and the triggers that load an organ
        self.last_midi_event_received = Some((event.clone(), Instant::now()));
        for action in self.midi_control_map.check_event(&event) {
            match action {
                ControlAction::SetStop {
                    index,
                    internal_channel,
                    active,
                } => {
                    self.set_stop_channel_state(index, internal_channel, active, audio_tx)?;
                }
                ControlAction::SetTremulant { id, active } => {
                    self.set_tremulant_active(id, active, audio_tx);
                }
                ControlAction::Toggle(control) => self.press_control(control, audio_tx)?,
                ControlAction::PressButton(button) => self.press_learned_button(button, audio_tx),
            }
        }
        Ok(())
    }

    /// Does what the button does on a real organ. Set stays on until something is saved.
    /// An error must not keep the caller from handling the note that pressed the button.
    fn press_learned_button(&mut self, button: ConsoleButton, audio_tx: &Sender<AppMessage>) {
        let label = button.to_string();
        if let Err(e) = self.press_button(button, audio_tx) {
            self.add_midi_log(format!("{}: {}", label, e));
        }
    }

    /// Changes the pieces and concerts. If the current section gets another number, it is called.
    pub fn edit_concerts<T>(
        &mut self,
        edit: impl FnOnce(&mut Concerts) -> T,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<T> {
        let find_current = |concerts: &Concerts| {
            let place = concerts.place.filter(|_| !concerts.is_waiting)?;
            Some((place, concerts.find_section(place)?.number))
        };
        let before = find_current(&self.concerts);
        let result = edit(&mut self.concerts);
        self.concerts_changed();
        if let (Some(before), Some(after)) = (before, find_current(&self.concerts))
            && before.0 == after.0
            && before.1 != after.1
        {
            self.call_combination(after.1, audio_tx)?;
        }
        Ok(result)
    }

    /// Has to be called after every change of the pieces and concerts.
    pub fn concerts_changed(&mut self) {
        self.concerts_writer.save(self.concerts.clone());
        self.ws_broadcast(WsMessage::ConcertsChanged);
    }

    /// Calls the combination of a section. From then on "Next" follows the program.
    pub fn go_to_section(&mut self, place: Place, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let section = self.concerts.find_section(place);
        let number = section.ok_or_else(|| anyhow!("No such section"))?.number;
        self.concerts.place = Some(place);
        self.concerts.is_waiting = false;
        self.concerts_changed();
        self.is_setting = false;
        self.typed_number = TypedNumber::default();
        let result = self.call_combination(number, audio_tx);
        // Also if the combination is empty, "Set" is off now
        self.broadcast_combinations();
        result.map(|_| ())
    }

    pub fn press_button(
        &mut self,
        button: ConsoleButton,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        if let ConsoleButton::Coupler { id } = &button {
            let is_active = self.active_couplers.contains(id);
            self.set_coupler_active(id, !is_active, audio_tx)?;
            return Ok(());
        }
        let result = self.press_combination_button(button, audio_tx);
        // Also after an error, the press has ended "Set"
        self.broadcast_combinations();
        result
    }

    fn press_combination_button(
        &mut self,
        button: ConsoleButton,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        use ConsoleButton::*;
        let was_setting = std::mem::take(&mut self.is_setting);
        let typed = std::mem::take(&mut self.typed_number);
        match button {
            Set => self.is_setting = !was_setting,
            Digit { digit } => {
                self.typed_number = typed;
                match self.typed_number.push(digit) {
                    Some(number) => self.press_number(number, was_setting, audio_tx)?,
                    None => self.is_setting = was_setting,
                }
            }
            Backspace => {
                self.typed_number = typed;
                self.typed_number.erase_last();
                self.is_setting = was_setting;
            }
            Number { number } => self.press_number(number, was_setting, audio_tx)?,
            Next if was_setting => {
                let free = self.combinations.find_free(self.current_combination);
                let free = free.ok_or_else(|| anyhow!("No free number is left"))?;
                self.save_combination(free, None);
            }
            Next | Previous if self.concerts.place.is_some() => {
                if let Some(place) = self.concerts.find_neighbour(button == Next) {
                    self.go_to_section(place, audio_tx)?;
                }
            }
            Next => {
                if let Some(number) = self.combinations.find_next(self.current_combination) {
                    self.call_combination(number, audio_tx)?;
                }
            }
            Previous => {
                if let Some(number) = self.combinations.find_previous(self.current_combination) {
                    self.call_combination(number, audio_tx)?;
                }
            }
            Divisional { keyboard, number } => {
                self.press_divisional(keyboard, number, was_setting, audio_tx)?;
            }
            // Only leaves what was started
            Cancel if was_setting || !typed.digits().is_empty() => {}
            Cancel => {
                self.apply_state(&OrganState::default(), None, audio_tx)?;
                self.current_combination = None;
                self.current_divisionals.clear();
            }
            Coupler { .. } => {}
        }
        Ok(())
    }

    pub fn update_piano_roll_state(&mut self) {
        let now = Instant::now();

        // Remove notes that are entirely off-screen
        let oldest_time_to_display = now
            .checked_sub(self.piano_roll_display_duration)
            .unwrap_or(Instant::now()); // Safely get the boundary

        while let Some(front_note) = self.finished_notes_display.front() {
            // A note is off-screen if its end_time is older than the oldest_time_to_display
            let is_off_screen = front_note.end_time.map_or(
                false, // Still playing (shouldn't be in this queue, but handle defensively)
                |et| et < oldest_time_to_display, // Finished, and ended too long ago
            );

            if is_off_screen {
                self.finished_notes_display.pop_front();
            } else {
                break; // Stop when we find a note that's still on screen
            }
        }
    }
}
