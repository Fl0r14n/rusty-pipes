use crate::{
    app::{AppMessage, TuiMessage, WsMessage},
    combinations::{Combination, Combinations, ConsoleButton, MAX_NUMBER, TypedNumber},
    config::{LcdDisplayConfig, MidiDeviceConfig, MidiEventSpec, load_settings, save_settings},
    input::KeyboardLayout,
    midi,
    midi_control::{ControlAction, MidiControlMap},
    midi_file::{
        FileChannel, MidiFileInfo, SharedFileRoutes, get_recording_routes, get_unchanged_routes,
        suggest_file_routes,
    },
    midi_keyboards::{KeyboardInput, PedalInput, SharedKeyboardRouter},
    midi_recorder::MidiRecorder,
    organ::{Coupler, Organ, SwitchLogic},
    organ_couplers::{SoundingPipes, find_wanted_pipes},
    organ_state::{BackgroundWriter, OrganState, SavedStop, get_organ_file_path, load_json},
};

use tokio::sync::{broadcast, watch};

use anyhow::{Result, anyhow};
use midir::{MidiInput, MidiInputConnection, MidiInputPort, MidiOutputConnection};
use rust_i18n::t;
use serde::Deserialize;
use std::{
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
    pub combinations: Combinations,
    /// The number that was called or saved last
    pub current_combination: Option<u16>,
    /// The last divisional of each keyboard, by the ID of the keyboard
    pub current_divisionals: BTreeMap<String, u8>,
    /// As the web page knows it
    changed_buttons: ChangedButtons,
    /// Whether the next button saves instead of calling
    pub is_setting: bool,
    pub typed_number: TypedNumber,
    combinations_writer: BackgroundWriter<Combinations>,
    pub gain: f32,
    pub polyphony: usize,
    pub last_underrun: Option<Instant>, // Store when the last buffer underrun occurred
    pub active_voice_count: usize,
    pub cpu_load: f32,
    pub keyboard_layout: KeyboardLayout,
    pub octave_offset: i8, // Octave offset for computer keyboard input
    pub reverb_mix: f32,
    pub selected_reverb_index: Option<usize>,
    /// IDs of the couplers that are on
    pub active_couplers: BTreeSet<String>,
    sounding_pipes: SoundingPipes,
    /// Position of each swell pedal of the organ, 0 is closed and 127 open
    pub enclosure_positions: Vec<u8>,
    /// Set of currently active tremulant IDs
    pub active_tremulants: BTreeSet<String>,
    pub is_recording_midi: bool,
    /// Start of the recording that runs, the first one if there are two
    pub recording_since: Option<Instant>,
    pub is_recording_audio: bool,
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
        let combinations_path = get_organ_file_path(organ_id, "combinations");
        let combinations =
            load_json(&combinations_path).unwrap_or_else(|| Self::load_presets(organ_id, &organ));
        let mut midi_control_map = MidiControlMap::load(organ_id, &organ.name);
        midi_control_map.move_stops_to_keyboards(&organ);
        let keyboard_router = SharedKeyboardRouter::default();
        let enclosure_positions = vec![127; organ.enclosures.len()];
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
            combinations,
            current_combination: None,
            current_divisionals: BTreeMap::new(),
            changed_buttons: ChangedButtons::default(),
            is_setting: false,
            typed_number: TypedNumber::default(),
            combinations_writer: BackgroundWriter::start(combinations_path),
            gain,
            polyphony,
            last_underrun: None,
            active_voice_count: 0,
            cpu_load: 0.0,
            keyboard_layout,
            octave_offset: 0,
            reverb_mix: 0.0,
            selected_reverb_index: None,
            active_couplers: BTreeSet::new(),
            sounding_pipes: SoundingPipes::default(),
            enclosure_positions,
            active_tremulants: BTreeSet::new(),
            is_recording_midi: false,
            recording_since: None,
            is_recording_audio: false,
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
        for id in saved.tremulants {
            if self.organ.tremulants.contains_key(&id) {
                self.set_tremulant_active(id, true, audio_tx);
            }
        }
        Ok(())
    }

    /// Has to be called after every change of the stops, couplers or tremulants.
    fn save_organ_state(&mut self) {
        self.organ_state_writer.save(self.capture_state(None));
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
            .filter(|(index, _)| self.is_stop_of(*index, keyboard))
            .map(|(index, channels)| (index, organ.resolve_stop_channels(index, channels)))
            .collect();
        let active_stops = self.stop_channels.iter();
        let active_stops: BTreeMap<usize, BTreeSet<u8>> = active_stops
            .filter(|(index, channels)| !channels.is_empty() && self.is_stop_of(**index, keyboard))
            .map(|(&index, channels)| (index, channels.clone()))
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

    /// Whether a stop belongs to the keyboard. Without one, all stops do.
    fn is_stop_of(&self, stop_index: usize, keyboard: Option<u8>) -> bool {
        keyboard.is_none_or(|channel| self.organ.list_stop_channels(stop_index).contains(&channel))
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
            .filter(|(index, channels)| !channels.is_empty() && self.is_stop_of(**index, keyboard))
            .filter_map(|(&index, channels)| {
                Some(SavedStop {
                    index,
                    name: self.organ.stops.get(index)?.name.clone(),
                    channels: channels.clone(),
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
        stop_channels.retain(|&index, _| !self.is_stop_of(index, keyboard));
        for stop in &saved.stops {
            let Some(index) = stop.find_in(&organ, saved.stop_count) else {
                log::warn!("Could not find the saved stop '{}'", stop.name);
                continue;
            };
            if self.is_stop_of(index, keyboard) {
                let channels = organ.resolve_stop_channels(index, &stop.channels);
                stop_channels.insert(index, channels);
            }
        }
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
        // Snapshot the fields we want to persist, then perform load+save off-thread.
        // Callers typically hold the AppState mutex while invoking this; doing disk I/O
        // synchronously here would block the audio thread, REST handlers, and the UI.
        let gain = self.gain;
        let polyphony = self.polyphony;
        let lcd_displays = self.lcd_displays.clone();

        std::thread::spawn(move || {
            let mut settings = load_settings().unwrap_or_default();
            settings.gain = gain;
            settings.polyphony = polyphony;
            settings.lcd_displays = lcd_displays;
            if let Err(e) = save_settings(&settings) {
                log::error!("Failed to persist settings: {}", e);
            }
        });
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
            // --- Raw MIDI events ---
            TuiMessage::MidiNoteOn(note, vel, channel, control_channel) => {
                // Create Spec
                let spec = MidiEventSpec::Note {
                    channel: control_channel,
                    note,
                    is_note_off: false,
                };

                // MIDI control learning / Organ switching detection
                self.last_midi_event_received = Some((spec.clone(), Instant::now()));

                // Check if this triggers any stop changes
                let actions = self.midi_control_map.check_event(&spec);
                for action in actions {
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
                        ControlAction::PressButton(button) => {
                            self.press_learned_button(button, audio_tx);
                        }
                    }
                }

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

                // MIDI control learning / Organ switching detection
                self.last_midi_event_received = Some((spec.clone(), Instant::now()));

                // Check if this triggers any stop changes
                let actions = self.midi_control_map.check_event(&spec);
                for action in actions {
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
                        ControlAction::PressButton(button) => {
                            self.press_learned_button(button, audio_tx);
                        }
                    }
                }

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

                // Store for "Learn" UI and Organ Switching
                self.last_midi_event_received = Some((spec.clone(), Instant::now()));
                self.last_sysex = Some(data); // Kept for legacy if needed

                // Check if this SysEx triggers any stop changes (e.g. Stop Toggle via SysEx)
                let actions = self.midi_control_map.check_event(&spec);
                for action in actions {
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
                        ControlAction::PressButton(button) => {
                            self.press_learned_button(button, audio_tx);
                        }
                    }
                }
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
        (0..16)
            .zip(&self.organ.manuals)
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

    fn release_key(&mut self, channel: u8, note: u8, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let held = self.channel_active_notes.get_mut(&channel);
        if held.is_some_and(|notes| notes.remove(&note).is_some()) {
            self.publish_held_notes();
            self.update_sound(audio_tx)?;
        }
        Ok(())
    }

    /// Starts and ends pipes until exactly those sound that the held keys play.
    /// Has to be called after every change of the keys, stops or couplers.
    fn update_sound(&mut self, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let wanted = find_wanted_pipes(
            &self.organ,
            &self.stop_channels,
            &self.active_couplers,
            &self.channel_active_notes,
        );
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
        audio_tx.send(AppMessage::SetEnclosureVolume(index, volume))?;
        self.ws_broadcast(WsMessage::EnclosureChanged {
            id: enclosure.id_str.clone(),
            position,
        });
        self.save_organ_state();
        Ok(())
    }

    pub fn set_stop_channel_state(
        &mut self,
        stop_index: usize,
        channel: u8,
        active: bool,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let own = self.organ.stops.get(stop_index);
        let own = own.and_then(|stop| self.organ.channel_of_stop(stop));
        let channel = own.unwrap_or(channel);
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
        if !active {
            return self.select_none_channels_for_stop(stop_index, audio_tx);
        }
        let channel = self.organ.channel_of_first_manual();
        self.set_stop_channel_state(stop_index, channel, true, audio_tx)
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
            AppMessage::StartAudioRecording
        } else {
            AppMessage::StopAudioRecording
        });
        self.update_recording_start();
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
        let held = self.channel_active_notes.iter();
        held.filter(|(_, notes)| !notes.is_empty())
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
        let keyboard_count = self.organ.manuals.len().min(16);
        if route.is_some_and(|route| route as usize >= keyboard_count) {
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

    /// Does what the button does on a real organ. Set stays on until something is saved.
    /// An error must not keep the caller from handling the note that pressed the button.
    fn press_learned_button(&mut self, button: ConsoleButton, audio_tx: &Sender<AppMessage>) {
        let label = button.to_string();
        if let Err(e) = self.press_button(button, audio_tx) {
            self.add_midi_log(format!("{}: {}", label, e));
        }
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
