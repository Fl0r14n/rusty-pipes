use actix_files::NamedFile;
use actix_web::dev::ServerHandle;
use actix_web::{App, HttpRequest, HttpResponse, HttpServer, Responder, web};
use anyhow::Context;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use utoipa::{OpenApi, ToSchema};
use utoipa_swagger_ui::SwaggerUi;

use crate::app::{AppMessage, LoadingState, MainLoopAction, TuiMessage, WsMessage};
use crate::app_state::{
    AppState, ConsolePart, HeldNotesSender, WebLearnSession, WebLearnTarget, describe_file_channel,
    describe_pedal_input,
};
use crate::audio::get_supported_sample_rates;
use crate::audio_outputs::pair_name;
use crate::combinations::{ConsoleButton, MAX_BUTTONS, MAX_NUMBER};
use crate::concerts::{Concert, Concerts, Piece, Place, ProgramEntry, Section};
use crate::config::{
    self, ConfigShared, MidiDeviceConfig, MidiEventSpec, MidiMappingMode, OrganProfile,
    get_available_ir_files, get_reverb_directory,
    load_organ_library,
};
use crate::crescendo::MAX_STEPS;
use crate::crescendo_order::rank_stops;
use crate::gui_config::build_runtime_config;
use crate::midi_control::Control;
use crate::midi_file::read_midi_file;
use crate::organ_library::update_organ_library;
use crate::recordings::{
    self, RecordingFormat, RecordingKind, find_recording, get_recordings_dir, list_recordings,
    set_recording_title,
};

/// A handle that controls the lifecycle of the API Server.
/// When this struct is dropped, the server shuts down and the background thread exits.
pub struct ApiServerHandle {
    handle: ServerHandle,
    /// Signals the MIDI-learn ticker thread to exit. Without this, every
    /// call to `start_api_server` (e.g. on organ reload) would leak a new
    /// ticker thread that holds a strong reference to the old `AppState`,
    /// pinning the old organ's sample data in memory.
    ticker_stop: Arc<AtomicBool>,
}

impl Drop for ApiServerHandle {
    fn drop(&mut self) {
        println!("Stopping API Server...");
        // Tell the ticker thread to exit at its next wake-up. It holds a
        // clone of Arc<Mutex<AppState>>, so releasing it is required for
        // the old AppState (and therefore Arc<Organ>) to be freed.
        self.ticker_stop.store(true, Ordering::Release);
        let handle = self.handle.clone();

        // Actix's stop() method is async, but Drop is sync.
        // We spawn a temporary thread with a minimal runtime just to await the stop signal.
        thread::spawn(move || {
            let sys = actix_web::rt::System::new();
            sys.block_on(async {
                // stop(true) means graceful shutdown (finish processing current requests)
                log::info!("Shutting down API server...");
                handle.stop(true).await;
                log::info!("API server shut down complete.");
            });
        });
    }
}

// --- Data Models ---

#[derive(Serialize, Clone, ToSchema)]
pub struct StopStatusResponse {
    /// The internal index of the stop
    index: usize,
    /// The name of the stop (e.g., "Principal 8'")
    name: String,
    /// List of active internal virtual channels (0-15) for this stop
    active_channels: Vec<u8>,
    /// Division (manual) identifier from the underlying organ definition,
    /// e.g. "GO" (Great), "SW" (Swell), "P" (Pedal). Empty if unknown.
    division: String,
    /// Virtual channel (0-15) of the keyboard this stop belongs to. None if the
    /// organ definition doesn't say so.
    channel: Option<u8>,
    /// Name of that keyboard
    keyboard: Option<String>,
    /// True for the mechanical noise of the keys, which isn't a speaking stop.
    is_key_noise: bool,
    /// Column of knobs in which the console shows this stop, among those of its
    /// keyboard. It counts from the player outwards if the console shows both sides.
    /// None if the organ definition doesn't say so.
    column: Option<u16>,
}

#[derive(Serialize, ToSchema)]
pub struct PresetSlotResponse {
    /// 1-based slot number (1..=12)
    slot: u16,
    /// Preset name if occupied; None for empty slots
    name: Option<String>,
    occupied: bool,
    /// True if this slot was the most recently recalled preset.
    is_last_loaded: bool,
}

#[derive(Serialize, ToSchema)]
pub struct CombinationResponse {
    number: u16,
    /// Can be empty
    name: String,
}

#[derive(Serialize, ToSchema)]
pub struct DivisionalsResponse {
    /// ID of the keyboard
    keyboard: String,
    /// Virtual channel (0-15) of the keyboard
    channel: u8,
    /// Number of buttons on the console
    count: u8,
    /// The buttons that have something saved
    saved: Vec<u8>,
    /// The button that was pressed last
    current: Option<u8>,
    /// Whether its stops or couplers were changed since then
    is_changed: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct ButtonCountRequest {
    /// 0 removes the buttons, but not what is saved on them
    count: u8,
}

#[derive(Serialize, ToSchema)]
pub struct CombinationsResponse {
    combinations: Vec<CombinationResponse>,
    divisionals: Vec<DivisionalsResponse>,
    /// The number that was called or saved last
    current: Option<u16>,
    /// Whether its stops, couplers or tremulants were changed since then
    is_changed: bool,
    /// Whether the next button saves instead of calling
    is_setting: bool,
    /// What was typed so far of a number with three digits
    typed_digits: Vec<u8>,
    /// The labels of the generals on the console. The first one calls number 1.
    generals: Vec<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct MidiLearnStartRequest {
    /// "stop", "tremulant", "button", "keyboard", or "enclosure"
    target: String,
    /// Required for "stop"
    stop_index: Option<usize>,
    /// Required for "stop" and "keyboard": virtual channel 0-15
    channel: Option<u8>,
    /// Required for "stop" and "tremulant": true to learn the enable
    /// trigger, false to learn the disable trigger
    is_enable: Option<bool>,
    /// Required for "tremulant"
    tremulant_id: Option<String>,
    /// Required for "button"
    button: Option<ConsoleButton>,
    /// Required for "enclosure"
    enclosure_id: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct KeyboardResponse {
    name: String,
    is_pedal: bool,
    /// Virtual channel (0-15) this keyboard plays
    channel: u8,
    /// MIDI note of its lowest key
    first_note: u8,
    key_count: usize,
    /// MIDI device that plays it. Unset if none is assigned; then it's
    /// played by the devices that are mapped to its channel.
    input_device: Option<String>,
    /// Channel (0-15) the device sends
    input_channel: Option<u8>,
    /// Added by the player, can be changed and removed
    is_added: bool,
    /// Indices of the stops that an added manual plays
    picked_stops: Vec<usize>,
    /// Place among the manuals, 0 is the lowest one. Unset for the pedal.
    place: Option<usize>,
}

#[derive(Deserialize, ToSchema)]
pub struct ManualOrderRequest {
    /// Channels of all manuals from the lowest to the highest one, without the pedal. An
    /// empty list brings back the order of the organ.
    channels: Vec<u8>,
}

#[derive(Deserialize, ToSchema)]
pub struct AddManualRequest {
    name: String,
}

#[derive(Serialize, ToSchema)]
pub struct AddManualResponse {
    channel: u8,
}

#[derive(Deserialize, ToSchema)]
pub struct ChangeManualRequest {
    name: Option<String>,
    /// Indices of all stops that it plays
    stops: Option<BTreeSet<usize>>,
}

#[derive(Serialize, Clone, ToSchema)]
pub struct MidiLearnStatusResponse {
    /// "idle", "waiting", "captured", or "timed_out"
    state: String,
    target_name: Option<String>,
    /// Human-readable description of the captured event, populated once state == "captured"
    event_description: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct ChannelUpdateRequest {
    /// True to enable the stop for this channel, False to disable
    active: bool,
}

#[derive(Serialize, Clone, ToSchema)]
pub struct OrganInfoResponse {
    /// The name of the loaded organ definition
    name: String,
}

#[derive(Serialize, Clone, ToSchema)]
pub struct OrganEntryResponse {
    /// Name of the organ
    name: String,
    /// Path relative to library or absolute path
    path: String,
    /// True for the organ that is currently loaded
    is_current: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct LoadOrganRequest {
    /// The path of the organ to load (must match an entry in the library)
    path: String,
}

#[derive(Deserialize, ToSchema)]
pub struct PresetSaveRequest {
    name: String,
}

#[derive(Deserialize, ToSchema)]
pub struct ValueRequest {
    value: f32,
}

#[derive(Deserialize, ToSchema)]
pub struct ReverbRequest {
    index: i32,
}

#[derive(Deserialize, ToSchema)]
pub struct ReverbMixRequest {
    mix: f32,
}

#[derive(Serialize, Clone, ToSchema)]
pub struct ReverbEntry {
    index: usize,
    name: String,
}

#[derive(Serialize, Clone, ToSchema)]
pub struct AudioSettingsResponse {
    gain: f32,
    polyphony: usize,
    reverb_mix: f32,
    active_reverb_index: Option<usize>,
    /// Where the reverb files belong
    reverb_dir: String,
    is_recording_midi: bool,
    is_recording_audio: bool,
    /// The kind of file for audio recordings
    recording_format: RecordingFormat,
    /// Length of the recording that runs
    recording_secs: Option<u64>,
    /// The places where the pipes were recorded. Empty if there is only one.
    microphones: Vec<MicrophoneResponse>,
    /// Names of the pairs of outputs, such as "1+2"
    output_pairs: Vec<String>,
}

#[derive(Serialize, Clone, ToSchema)]
pub struct MicrophoneResponse {
    id: String,
    name: String,
    /// From 0 to 127
    level: u8,
    /// Level that the organ came with
    default_level: u8,
    /// Index in `output_pairs`
    pair: usize,
}

#[derive(Deserialize, ToSchema)]
pub struct PieceRequest {
    name: String,
    #[serde(default)]
    sections: Vec<Section>,
}

#[derive(Deserialize, ToSchema)]
pub struct AddConcertRequest {
    name: String,
}

#[derive(Deserialize, ToSchema)]
pub struct ConcertRequest {
    name: String,
    program: Vec<ProgramEntry>,
}

#[derive(Deserialize, ToSchema)]
pub struct MicrophoneRequest {
    /// From 0 (silent) to 127
    level: Option<u8>,
    /// Index in `output_pairs`
    pair: Option<usize>,
}

#[derive(Deserialize, ToSchema)]
pub struct RecordingFormatRequest {
    format: RecordingFormat,
}

#[derive(Deserialize, ToSchema)]
pub struct RecordingTitleRequest {
    /// Empty to remove it
    title: String,
}

#[derive(Serialize, ToSchema)]
pub struct RecordingResponse {
    /// File name, which is also the address below `/recordings`
    name: String,
    /// Given by the user
    title: Option<String>,
    path: String,
    /// "midi" or "audio"
    kind: &'static str,
    /// In bytes
    size: u64,
    /// When it ended, in seconds since 1970
    modified: u64,
    /// In seconds, null if the file can't be read
    duration: Option<u32>,
}

#[derive(Serialize, Clone, ToSchema)]
pub struct CouplerResponse {
    id: String,
    /// What it adds to its keyboard, e.g. "+ Swell 4'"
    label: String,
    /// Name in the organ definition
    name: String,
    /// Virtual channel (0-15) and name of the keyboard that it belongs to
    channel: u8,
    keyboard: String,
    active: bool,
}

#[derive(Serialize, ToSchema)]
pub struct MidiFileResponse {
    name: String,
    path: String,
    is_playing: bool,
    /// In seconds
    position: u32,
    /// In seconds
    duration: u32,
    channels: Vec<MidiFileChannelResponse>,
}

#[derive(Serialize, ToSchema)]
pub struct MidiFileChannelResponse {
    /// Channel in the file (0-15)
    channel: u8,
    /// E.g. "Channel 1: 842 notes (Manual I)"
    label: String,
    /// Virtual channel (0-15) of the keyboard that plays it. Unset if it is off.
    keyboard: Option<u8>,
}

#[derive(Deserialize, ToSchema)]
pub struct MidiFileOpenRequest {
    path: String,
}

#[derive(Deserialize, ToSchema)]
pub struct MidiFileSeekRequest {
    /// In seconds
    position: u32,
}

#[derive(Deserialize, ToSchema)]
pub struct MidiFileSkipRequest {
    /// Negative to go back
    seconds: i32,
}

#[derive(Deserialize, ToSchema)]
pub struct MidiFileChannelRequest {
    /// Virtual channel (0-15) of the keyboard, or null for silence
    keyboard: Option<u8>,
}

/// What a crescendo pedal adds to the stops that are on. The steps count from 1 and divide the
/// way of the pedal evenly.
#[derive(Serialize, ToSchema)]
pub struct CrescendoResponse {
    step_count: u8,
    stops: Vec<CrescendoStopResponse>,
    couplers: Vec<CrescendoCouplerResponse>,
    /// Whether the steps are those that the organ came with. Unset if it has none for the pedal.
    is_default: Option<bool>,
}

#[derive(Serialize, ToSchema)]
pub struct CrescendoStopResponse {
    index: usize,
    /// The added manual that plays it. Unset for its own keyboard.
    channel: Option<u8>,
    steps: BTreeSet<u8>,
}

#[derive(Serialize, ToSchema)]
pub struct CrescendoCouplerResponse {
    id: String,
    steps: BTreeSet<u8>,
}

#[derive(Serialize, ToSchema)]
pub struct EnclosureResponse {
    id: String,
    /// Named after its keyboards if possible, e.g. "Swell pedal: Swell"
    label: String,
    /// Name in the organ definition
    name: String,
    /// 0 is closed, 127 open
    position: u8,
    /// Virtual channels (0-15) of the keyboards that have stops behind it
    channels: BTreeSet<u8>,
    /// MIDI device, channel and controller that move it. Unset if none is assigned.
    input: Option<String>,
    /// Only for the crescendo pedals that the player has added
    crescendo: Option<CrescendoResponse>,
    /// Place among the pedals from left to right
    place: usize,
}

#[derive(Deserialize, ToSchema)]
pub struct AddPedalRequest {
    name: String,
}

#[derive(Deserialize, ToSchema)]
pub struct PedalChangeRequest {
    #[serde(default)]
    name: Option<String>,
    /// 1 to 32. New steps sound like the last one.
    #[serde(default)]
    step_count: Option<u8>,
}

/// Names either a stop or a coupler.
#[derive(Deserialize, ToSchema)]
pub struct StepChangeRequest {
    /// Index of the stop
    #[serde(default)]
    stop: Option<usize>,
    /// The added manual that plays the stop. Leave it out for its own keyboard.
    #[serde(default)]
    channel: Option<u8>,
    #[serde(default)]
    coupler: Option<String>,
    active: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct PedalOrderRequest {
    /// IDs of all pedals from left to right. An empty list brings back the usual order.
    ids: Vec<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct EnclosureUpdateRequest {
    /// 0 is closed, 127 open
    position: u8,
}

/// What clients can send over the WebSocket, for everything that changes while
/// the organ is played. Each does the same as its REST endpoint. There is no
/// answer besides the message about the change, or `CommandFailed`.
#[derive(Deserialize, Debug)]
#[serde(tag = "type")]
enum WsCommand {
    SetStop {
        index: usize,
        active: bool,
        /// Without it, the stop is switched for its own keyboard
        channel: Option<u8>,
    },
    SetCoupler {
        id: String,
        active: bool,
    },
    SetTremulant {
        id: String,
        active: bool,
    },
    SetEnclosure {
        id: String,
        position: u8,
    },
    PressButton {
        button: ConsoleButton,
    },
    /// Does the same as the MIDI event or key that was learned for it
    PressControl {
        control: Control,
    },
    /// All keys that this client holds now as (virtual channel, MIDI note). Has to be
    /// repeated while there are any, see `KEYS_TIMEOUT`.
    SetKeys {
        keys: BTreeSet<(u8, u8)>,
    },
    PlayMidiFile,
    StopMidiFile,
    SeekMidiFile {
        position: u32, // In seconds
    },
    SkipMidiFile {
        seconds: i32, // Negative to go back
    },
    Panic,
}

#[derive(Serialize, ToSchema)]
pub struct TremulantResponse {
    id: String,
    name: String,
    /// The keyboard whose stops it changes. Empty if it isn't known or there are several.
    keyboard: Option<String>,
    active: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct TremulantSetRequest {
    active: bool,
}

// --- Shared State ---
//
// The server lives for the entire program lifetime. Its `mode` switches as
// the application transitions Idle → Config → (loading) → Play → (loading) →
// Play …, and each handler short-circuits with 503 when called in the wrong
// mode. WebSocket connections persist across mode changes so the loading
// modal can be driven through every transition.

/// Snapshot of the per-mode context. `Idle` is the boot state, used during
/// transitions and when no organ is loaded.
pub enum Mode {
    Idle,
    Config(Arc<Mutex<ConfigShared>>),
    Play(PlayContext),
}

/// All the play-mode resources captured by play-only handlers. Cloning is
/// cheap because every field is either an `Arc` or an `mpsc::Sender`.
#[derive(Clone)]
pub struct PlayContext {
    pub app_state: Arc<Mutex<AppState>>,
    pub audio_tx: Sender<AppMessage>,
    pub tui_tx: Sender<TuiMessage>,
    pub exit_action: Arc<Mutex<MainLoopAction>>,
    /// As they were last listed
    pub reverb_files: Arc<Mutex<Vec<(String, PathBuf)>>>,
}

pub struct ApiData {
    pub mode: Arc<Mutex<Mode>>,
    pub loading_state: Arc<Mutex<LoadingState>>,
    pub ws_tx: broadcast::Sender<WsMessage>,
    pub notes_tx: HeldNotesSender,
}

fn broadcast(data: &web::Data<ApiData>, msg: WsMessage) {
    let _ = data.ws_tx.send(msg);
}

/// Returns a cheap clone of the play-mode context, or `None` if the server
/// is currently in another mode.
fn get_play(data: &web::Data<ApiData>) -> Option<PlayContext> {
    let mode = data.mode.lock().unwrap();
    match &*mode {
        Mode::Play(ctx) => Some(ctx.clone()),
        _ => None,
    }
}

fn get_config(data: &web::Data<ApiData>) -> Option<Arc<Mutex<ConfigShared>>> {
    let mode = data.mode.lock().unwrap();
    match &*mode {
        Mode::Config(shared) => Some(Arc::clone(shared)),
        _ => None,
    }
}

/// Mode-name for the `/mode` endpoint.
fn current_mode_name(data: &web::Data<ApiData>) -> &'static str {
    let mode = data.mode.lock().unwrap();
    match &*mode {
        Mode::Idle => "idle",
        Mode::Config(_) => "config",
        Mode::Play(_) => "play",
    }
}

macro_rules! require_play {
    ($data:expr) => {
        match get_play(&$data) {
            Some(p) => p,
            None => {
                return HttpResponse::ServiceUnavailable()
                    .body("Server is not currently in play mode");
            }
        }
    };
}

macro_rules! require_config {
    ($data:expr) => {
        match get_config(&$data) {
            Some(c) => c,
            None => {
                return HttpResponse::ServiceUnavailable()
                    .body("Server is not currently in configuration mode");
            }
        }
    };
}

// --- OpenAPI Documentation ---

#[derive(OpenApi)]
#[openapi(
    paths(
        get_organ_info,
        get_organ_library,
        load_organ,
        get_stops,
        panic,
        update_stop,
        update_stop_channel,
        get_presets,
        load_preset,
        save_preset,
        get_combinations,
        press_button,
        set_general_count,
        get_concerts,
        add_piece,
        change_piece,
        remove_piece,
        add_concert,
        change_concert,
        remove_concert,
        start_concert,
        go_to_section,
        end_concert,
        set_divisional_count,
        rename_combination,
        delete_combination,
        get_audio_settings,
        set_gain,
        change_microphone,
        reset_microphones,
        test_outputs,
        set_polyphony,
        start_stop_midi_recording,
        start_stop_audio_recording,
        choose_recording_format,
        get_recordings,
        download_recording,
        rename_recording,
        delete_recording,
        get_reverbs,
        set_reverb,
        set_reverb_mix,
        get_couplers,
        set_coupler,
        get_enclosures,
        get_midi_file,
        open_midi_file,
        close_midi_file,
        play_midi_file,
        stop_midi_file,
        seek_midi_file,
        skip_midi_file,
        set_midi_file_channel,
        set_enclosure,
        add_pedal,
        change_pedal,
        change_step,
        take_step,
        fill_steps,
        reset_steps,
        remove_pedal,
        set_pedal_order,
        clear_enclosure_binding,
        get_tremulants,
        set_tremulant,
        midi_learn_start,
        midi_learn_status,
        midi_learn_cancel,
        clear_stop_binding,
        clear_tremulant_binding,
        clear_button_binding,
        get_controls,
        press_control,
        learn_control,
        learn_control_key,
        confirm_control,
        cancel_control,
        clear_control,
        get_keyboards,
        add_manual,
        set_manual_order,
        change_manual,
        remove_manual,
        clear_keyboard_binding
    ),
    components(
        schemas(
            StopStatusResponse,
            ChannelUpdateRequest,
            OrganInfoResponse,
            OrganEntryResponse,
            LoadOrganRequest,
            PresetSaveRequest,
            PresetSlotResponse,
            CombinationsResponse,
            CombinationResponse,
            DivisionalsResponse,
            ButtonCountRequest,
            ConsoleButton,
            Concerts,
            Concert,
            Piece,
            Section,
            ProgramEntry,
            Place,
            PieceRequest,
            AddConcertRequest,
            ConcertRequest,
            ValueRequest,
            ReverbRequest,
            ReverbMixRequest,
            ReverbEntry,
            AudioSettingsResponse,
            CouplerResponse,
            EnclosureResponse,
            EnclosureUpdateRequest,
            AddPedalRequest,
            PedalChangeRequest,
            PedalOrderRequest,
            TremulantResponse,
            TremulantSetRequest,
            MidiLearnStartRequest,
            MidiLearnStatusResponse,
            Control,
            LearnedControlResponse,
            LearnKeyRequest,
            LearnedPart,
            ClearControlRequest,
            KeyboardResponse,
            AddManualRequest,
            ManualOrderRequest,
            AddManualResponse,
            ChangeManualRequest
        )
    ),
    tags(
        (name = "Rusty Pipes API", description = "Control endpoints for the virtual organ")
    )
)]
struct ApiDoc;

// --- Handlers ---

/// Redirects to the embedded web UI.
#[utoipa::path(get, path = "/", responses((status = 302, description = "Redirect to web UI")))]
async fn index() -> impl Responder {
    HttpResponse::Found()
        .append_header(("Location", "/ui/"))
        .finish()
}

/// Returns the server's current operating mode. The web UI uses this to
/// decide whether to render the configuration view or the play view.
async fn get_mode(data: web::Data<ApiData>) -> impl Responder {
    HttpResponse::Ok().json(serde_json::json!({"mode": current_mode_name(&data)}))
}

/// Returns the active locale and the dictionary of translated strings used
/// by the web UI. Mirrored on the config-mode server.
async fn i18n() -> impl Responder {
    HttpResponse::Ok().json(crate::i18n_web::web_translations())
}

/// Returns information about the currently loaded organ.
#[utoipa::path(
    get, path = "/organ", tag = "General",
    responses((status = 200, body = OrganInfoResponse))
)]
async fn get_organ_info(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    HttpResponse::Ok().json(OrganInfoResponse {
        name: state.organ.name.clone(),
    })
}

/// Returns a list of all organs available in the library.
#[utoipa::path(
    get, path = "/organs", tag = "General",
    responses((status = 200, body = Vec<OrganEntryResponse>))
)]
async fn get_organ_library(data: web::Data<ApiData>) -> impl Responder {
    let current_id = get_play(&data).map(|play| play.app_state.lock().unwrap().organ_id.clone());
    match load_organ_library() {
        Ok(lib) => {
            let response: Vec<OrganEntryResponse> = lib
                .organs
                .iter()
                .map(|p| OrganEntryResponse {
                    name: p.name.clone(),
                    path: p.path.to_string_lossy().to_string(),
                    is_current: current_id.as_ref() == Some(&p.id),
                })
                .collect();
            HttpResponse::Ok().json(response)
        }
        Err(e) => {
            HttpResponse::InternalServerError().body(format!("Failed to load library: {}", e))
        }
    }
}

/// Triggers the application to load a different organ.
/// Note: This will cause the API server to restart shortly after the response is sent.
#[utoipa::path(
    post, path = "/organs/load", tag = "General",
    request_body = LoadOrganRequest,
    responses(
        (status = 200, description = "Reload initiated"),
        (status = 404, description = "Organ not found in library")
    )
)]
async fn load_organ(body: web::Json<LoadOrganRequest>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let target_path_str = &body.path;
    let lib = match load_organ_library() {
        Ok(l) => l,
        Err(e) => return HttpResponse::InternalServerError().body(e.to_string()),
    };

    let found = lib
        .organs
        .iter()
        .find(|o| o.path.to_string_lossy() == *target_path_str);

    if let Some(profile) = found {
        log::info!("API: Requesting reload of organ: {}", profile.name);

        // Now that the API server is long-lived (a single instance covers
        // the entire program lifetime), reloading no longer involves a
        // WebSocket close. The web UI shows the loading modal in response
        // to LoadingProgress events broadcast by the loader thread.

        // Signal the main loop to reload
        *play.exit_action.lock().unwrap() = MainLoopAction::ReloadOrgan {
            file: profile.path.clone(),
        };

        let _ = play.audio_tx.send(AppMessage::Quit);

        HttpResponse::Ok().json(serde_json::json!({"status": "reloading", "organ": profile.name}))
    } else {
        HttpResponse::NotFound().body("Organ path not found in library")
    }
}

/// Executes the MIDI Panic function (All Notes Off).
#[utoipa::path(
    post, path = "/panic", tag = "General",
    responses((status = 200, description = "Panic executed"))
)]
async fn panic(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();

    let _ = state.stop_all_notes(&play.audio_tx);

    state.add_midi_log("API: Executed Panic (All Notes Off)".into());
    HttpResponse::Ok().json(serde_json::json!({"status": "success"}))
}

/// Returns a JSON list of all stops and their currently enabled virtual channels.
#[utoipa::path(
    get, path = "/stops", tag = "Stops",
    responses((status = 200, body = Vec<StopStatusResponse>))
)]
async fn get_stops(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    let mut response_list = Vec::with_capacity(state.organ.stops.len());

    for (i, stop) in state.organ.stops.iter().enumerate() {
        let mut active_channels = state
            .stop_channels
            .get(&i)
            .map(|set| set.iter().cloned().collect::<Vec<u8>>())
            .unwrap_or_default();
        active_channels.sort();

        // Prefer the division recorded on the stop itself (populated by the
        // organ loaders). Fall back to the first rank's division when the
        // stop doesn't carry one, which keeps older code paths working.
        let division = if !stop.division_id.is_empty() {
            stop.division_id.clone()
        } else {
            stop.rank_ids
                .first()
                .and_then(|rid| state.organ.ranks.get(rid))
                .map(|r| r.division_id.clone())
                .unwrap_or_default()
        };

        let channel = state.organ.channel_of_stop(stop);
        let manual_id = stop.manual_id.as_deref().filter(|_| channel.is_some());
        response_list.push(StopStatusResponse {
            index: i,
            name: stop.name.clone(),
            active_channels,
            division,
            channel,
            keyboard: manual_id.map(|id| state.organ.keyboard_name(id).to_string()),
            is_key_noise: stop.is_key_noise,
            column: stop.column,
        });
    }
    HttpResponse::Ok().json(response_list)
}

/// Turns a stop on for the keyboard it belongs to, or off on all channels.
/// If its keyboard isn't known, the first manual plays it.
#[utoipa::path(
    post, path = "/stops/{stop_id}", tag = "Stops",
    request_body = ChannelUpdateRequest,
    params(("stop_id" = usize, Path, description = "Index of the stop")),
    responses(
        (status = 200),
        (status = 404)
    )
)]
async fn update_stop(
    path: web::Path<usize>,
    body: web::Json<ChannelUpdateRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let stop_index = path.into_inner();
    let mut state = play.app_state.lock().unwrap();
    let Some(stop) = state.organ.stops.get(stop_index) else {
        return HttpResponse::NotFound().finish();
    };
    let name = stop.name.clone();

    match state.set_stop_active(stop_index, body.active, &play.audio_tx) {
        Ok(()) => {
            let action = if body.active { "Enabled" } else { "Disabled" };
            state.add_midi_log(format!("API: {} Stop '{}'", action, name));
            HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
        }
        Err(e) => HttpResponse::InternalServerError().body(e.to_string()),
    }
}

/// Enables or disables a specific stop for a specific virtual MIDI channel. If the
/// keyboard of the stop is known, it is always switched for that one instead.
#[utoipa::path(
    post, path = "/stops/{stop_id}/channels/{channel_id}", tag = "Stops",
    request_body = ChannelUpdateRequest,
    params(
        ("stop_id" = usize, Path, description = "Index of the stop"),
        ("channel_id" = u8, Path, description = "Virtual MIDI Channel (0-15)")
    ),
    responses((status = 200), (status = 404), (status = 400))
)]
async fn update_stop_channel(
    path: web::Path<(usize, u8)>,
    body: web::Json<ChannelUpdateRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let (stop_index, channel_id) = path.into_inner();
    if channel_id > 15 {
        return HttpResponse::BadRequest().body("Channel ID > 15");
    }

    let mut state = play.app_state.lock().unwrap();
    if stop_index >= state.organ.stops.len() {
        return HttpResponse::NotFound().finish();
    }

    match state.set_stop_channel_state(stop_index, channel_id, body.active, &play.audio_tx) {
        Ok(_) => {
            let action = if body.active { "Enabled" } else { "Disabled" };
            state.add_midi_log(format!(
                "API: {} Stop {} for Ch {}",
                action,
                stop_index,
                channel_id + 1
            ));
            HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
        }
        Err(e) => HttpResponse::InternalServerError().body(e.to_string()),
    }
}

/// Lists the saved combinations and the state of their buttons.
#[utoipa::path(
    get, path = "/combinations", tag = "Combinations",
    responses((status = 200, body = CombinationsResponse))
)]
async fn get_combinations(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    let saved = &state.combinations;
    let changed = state.find_changed_buttons();
    let keyboards = state.organ.list_keyboards();
    // Without them a divisional wouldn't know its stops
    let keyboards = keyboards.filter(|_| state.organ.has_keyboards());
    let divisionals = keyboards.map(|(channel, manual)| DivisionalsResponse {
        keyboard: manual.id_str.clone(),
        channel,
        count: saved
            .divisional_counts
            .get(&manual.id_str)
            .copied()
            .unwrap_or(manual.divisional_count.min(MAX_BUTTONS)),
        saved: saved
            .divisionals
            .get(&manual.id_str)
            .map(|buttons| buttons.keys().copied().collect())
            .unwrap_or_default(),
        current: state.current_divisionals.get(&manual.id_str).copied(),
        is_changed: changed.divisionals.contains(&manual.id_str),
    });
    let labels = &state.organ.general_labels;
    let general_count = saved.general_count.map_or(labels.len(), usize::from);
    let general_count = general_count.min(MAX_BUTTONS.into());
    let label_of = |i: usize| labels.get(i).cloned().unwrap_or_else(|| (i + 1).to_string());
    HttpResponse::Ok().json(CombinationsResponse {
        combinations: saved
            .numbered
            .iter()
            .map(|(&number, combination)| CombinationResponse {
                number,
                name: combination.name.clone(),
            })
            .collect(),
        divisionals: divisionals.collect(),
        current: state.current_combination,
        is_changed: changed.is_combination,
        is_setting: state.is_setting,
        typed_digits: state.typed_number.digits().to_vec(),
        generals: (0..general_count).map(label_of).collect(),
    })
}

/// Presses a button of the console: of the combinations, or a coupler.
#[utoipa::path(
    post, path = "/buttons/press", tag = "Combinations",
    request_body = ConsoleButton,
    responses((status = 200), (status = 400))
)]
async fn press_button(body: web::Json<ConsoleButton>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    match state.press_button(body.into_inner(), &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({ "status": "success" })),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Returns the pieces, the concerts and the place in the running one.
#[utoipa::path(
    get, path = "/concerts", tag = "Concerts",
    responses((status = 200, body = Concerts))
)]
async fn get_concerts(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    HttpResponse::Ok().json(&play.app_state.lock().unwrap().concerts)
}

/// None if the piece can't be saved like this.
fn check_piece(request: PieceRequest) -> Option<(String, Vec<Section>)> {
    let name = request.name.trim().to_string();
    let is_valid = !name.is_empty() && request.sections.iter().all(|s| s.number <= MAX_NUMBER);
    let to_trimmed = |section: Section| Section {
        name: section.name.trim().to_string(),
        ..section
    };
    is_valid.then(|| (name, request.sections.into_iter().map(to_trimmed).collect()))
}

/// Adds a piece that concerts can link to.
#[utoipa::path(
    post, path = "/pieces", tag = "Concerts",
    request_body = PieceRequest,
    responses((status = 200, description = "ID of the new piece"), (status = 400))
)]
async fn add_piece(body: web::Json<PieceRequest>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let Some((name, sections)) = check_piece(body.into_inner()) else {
        return HttpResponse::BadRequest().body("A piece needs a name and valid numbers");
    };
    let mut state = play.app_state.lock().unwrap();
    let id = state.concerts.add_piece(name, sections);
    state.concerts_changed();
    HttpResponse::Ok().json(serde_json::json!({ "id": id }))
}

/// Changes a piece in all concerts that have it.
#[utoipa::path(
    post, path = "/pieces/{piece_id}", tag = "Concerts",
    request_body = PieceRequest,
    params(("piece_id" = u32, Path)),
    responses((status = 200), (status = 400), (status = 404))
)]
async fn change_piece(
    path: web::Path<u32>,
    body: web::Json<PieceRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let Some((name, sections)) = check_piece(body.into_inner()) else {
        return HttpResponse::BadRequest().body("A piece needs a name and valid numbers");
    };
    let mut state = play.app_state.lock().unwrap();
    let edit = |concerts: &mut Concerts| concerts.change_piece(*path, name, sections);
    match state.edit_concerts(edit, &play.audio_tx) {
        Ok(true) => HttpResponse::Ok().json(serde_json::json!({ "status": "success" })),
        Ok(false) => HttpResponse::NotFound().body("Piece not found"),
        Err(e) => HttpResponse::InternalServerError().body(e.to_string()),
    }
}

/// Removes a piece, also from all concerts. The combinations stay.
#[utoipa::path(
    delete, path = "/pieces/{piece_id}", tag = "Concerts",
    params(("piece_id" = u32, Path)),
    responses((status = 200))
)]
async fn remove_piece(path: web::Path<u32>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    state.concerts.remove_piece(*path);
    state.concerts_changed();
    HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
}

/// Adds a concert.
#[utoipa::path(
    post, path = "/concerts", tag = "Concerts",
    request_body = AddConcertRequest,
    responses((status = 200, description = "ID of the new concert"), (status = 400))
)]
async fn add_concert(
    body: web::Json<AddConcertRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let name = body.name.trim();
    if name.is_empty() {
        return HttpResponse::BadRequest().body("The concert needs a name");
    }
    let mut state = play.app_state.lock().unwrap();
    let id = state.concerts.add_concert(name.to_string());
    state.concerts_changed();
    HttpResponse::Ok().json(serde_json::json!({ "id": id }))
}

/// Changes the name and the program of a concert.
#[utoipa::path(
    post, path = "/concerts/{concert_id}", tag = "Concerts",
    request_body = ConcertRequest,
    params(("concert_id" = u32, Path)),
    responses((status = 200), (status = 400))
)]
async fn change_concert(
    path: web::Path<u32>,
    body: web::Json<ConcertRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let ConcertRequest { name, program } = body.into_inner();
    let name = name.trim().to_string();
    let mut state = play.app_state.lock().unwrap();
    if name.is_empty() || !state.concerts.change_concert(*path, name, program) {
        return HttpResponse::BadRequest().body("A concert needs a name and existing pieces");
    }
    state.concerts_changed();
    HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
}

/// Removes a concert. Its pieces stay.
#[utoipa::path(
    delete, path = "/concerts/{concert_id}", tag = "Concerts",
    params(("concert_id" = u32, Path)),
    responses((status = 200))
)]
async fn remove_concert(path: web::Path<u32>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    state.concerts.remove_concert(*path);
    state.concerts_changed();
    HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
}

/// Starts a concert with its first section.
#[utoipa::path(
    post, path = "/concerts/{concert_id}/start", tag = "Concerts",
    params(("concert_id" = u32, Path)),
    responses((status = 200), (status = 400, description = "It has no sections"))
)]
async fn start_concert(path: web::Path<u32>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    let Some(place) = state.concerts.find_first(*path) else {
        return HttpResponse::BadRequest().body("The concert has no sections");
    };
    match state.go_to_section(place, &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({ "status": "success" })),
        Err(e) => HttpResponse::InternalServerError().body(e.to_string()),
    }
}

/// Goes to a section of a concert, which is then the running one.
#[utoipa::path(
    post, path = "/concert-place", tag = "Concerts",
    request_body = Place,
    responses((status = 200), (status = 400, description = "No such section"))
)]
async fn go_to_section(body: web::Json<Place>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    match state.go_to_section(*body, &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({ "status": "success" })),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Ends the running concert. The stops stay as they are.
#[utoipa::path(
    delete, path = "/concert-place", tag = "Concerts",
    responses((status = 200))
)]
async fn end_concert(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    state.concerts.place = None;
    state.concerts.is_waiting = false;
    state.concerts_changed();
    HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
}

/// Changes the number of generals on the console.
#[utoipa::path(
    post, path = "/combinations/generals", tag = "Combinations",
    request_body = ButtonCountRequest,
    responses((status = 200))
)]
async fn set_general_count(
    body: web::Json<ButtonCountRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    state.combinations.general_count = Some(body.count.min(MAX_BUTTONS));
    state.combinations_changed();
    HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
}

/// Changes the number of divisionals of a keyboard.
#[utoipa::path(
    post, path = "/combinations/divisionals/{keyboard}", tag = "Combinations",
    request_body = ButtonCountRequest,
    params(("keyboard" = String, Path, description = "ID of the keyboard")),
    responses((status = 200), (status = 404))
)]
async fn set_divisional_count(
    path: web::Path<String>,
    body: web::Json<ButtonCountRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    let keyboard = path.into_inner();
    if state.organ.channel_of_manual(&keyboard).is_none() {
        return HttpResponse::NotFound().body("Keyboard not found");
    }
    let count = body.count.min(MAX_BUTTONS);
    state.combinations.divisional_counts.insert(keyboard, count);
    state.combinations_changed();
    HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
}

/// Renames a combination.
#[utoipa::path(
    post, path = "/combinations/{number}", tag = "Combinations",
    request_body = PresetSaveRequest,
    params(("number" = u16, Path, description = "Number of the combination (0-999)")),
    responses((status = 200), (status = 404))
)]
async fn rename_combination(
    path: web::Path<u16>,
    body: web::Json<PresetSaveRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    let Some(combination) = state.combinations.numbered.get_mut(&path) else {
        return HttpResponse::NotFound().body("Combination not found");
    };
    combination.name = body.name.trim().to_string();
    state.combinations_changed();
    HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
}

#[utoipa::path(
    delete, path = "/combinations/{number}", tag = "Combinations",
    params(("number" = u16, Path, description = "Number of the combination (0-999)")),
    responses((status = 200), (status = 404))
)]
async fn delete_combination(path: web::Path<u16>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    if state.combinations.numbered.remove(&path).is_none() {
        return HttpResponse::NotFound().body("Combination not found");
    }
    if state.current_combination == Some(*path) {
        state.current_combination = None;
    }
    state.combinations_changed();
    HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
}

/// Lists the combinations 1 to 12, which older versions called presets.
#[utoipa::path(
    get, path = "/presets", tag = "Combinations",
    responses((status = 200, body = Vec<PresetSlotResponse>))
)]
async fn get_presets(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    let names = state.list_function_keys();
    let presets = (1..).zip(names).map(|(slot, name)| PresetSlotResponse {
        slot,
        occupied: name.is_some(),
        name,
        is_last_loaded: state.current_combination == Some(slot),
    });
    HttpResponse::Ok().json(presets.collect::<Vec<_>>())
}

/// Calls one of the combinations 1 to 12.
#[utoipa::path(
    post, path = "/presets/{slot_id}/load", tag = "Combinations",
    params(("slot_id" = u16, Path, description = "Preset Slot ID (1-12)")),
    responses((status = 200), (status = 404))
)]
async fn load_preset(path: web::Path<u16>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    if !(1..=12).contains(&*path) {
        return HttpResponse::BadRequest().body("Invalid slot");
    }
    let mut state = play.app_state.lock().unwrap();
    match state.call_combination(*path, &play.audio_tx) {
        Ok(true) => HttpResponse::Ok().json(serde_json::json!({ "status": "success" })),
        Ok(false) => HttpResponse::NotFound().body("Preset empty"),
        Err(e) => HttpResponse::InternalServerError().body(e.to_string()),
    }
}

/// Saves the current registration as one of the combinations 1 to 12.
#[utoipa::path(
    post, path = "/presets/{slot_id}/save", tag = "Combinations",
    request_body = PresetSaveRequest,
    params(("slot_id" = u16, Path, description = "Preset Slot ID (1-12)")),
    responses((status = 200))
)]
async fn save_preset(
    path: web::Path<u16>,
    body: web::Json<PresetSaveRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    if !(1..=12).contains(&*path) {
        return HttpResponse::BadRequest().body("Invalid slot");
    }
    let mut state = play.app_state.lock().unwrap();
    state.save_combination(*path, Some(body.into_inner().name));
    HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
}

// --- Audio & Config Handlers ---

/// Get current audio settings.
#[utoipa::path(
    get, path = "/audio/settings", tag = "Audio",
    responses((status = 200, body = AudioSettingsResponse))
)]
async fn get_audio_settings(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    let reverb_files = play.reverb_files.lock().unwrap();
    let microphones = state.organ.microphones.iter().zip(&state.microphone_levels);
    let resp = AudioSettingsResponse {
        gain: state.gain,
        polyphony: state.polyphony,
        reverb_mix: state.reverb_mix,
        active_reverb_index: state
            .reverb_file
            .as_ref()
            .and_then(|file| reverb_files.iter().position(|(_, path)| path == file)),
        reverb_dir: get_reverb_directory()
            .map_or_else(|_| String::new(), |dir| dir.display().to_string()),
        is_recording_midi: state.is_recording_midi,
        is_recording_audio: state.is_recording_audio,
        recording_format: state.recording_format,
        recording_secs: state.recording_since.map(|start| start.elapsed().as_secs()),
        microphones: microphones
            .enumerate()
            .map(|(index, (microphone, &level))| MicrophoneResponse {
                id: microphone.id_str.clone(),
                name: microphone.name.clone(),
                level,
                default_level: microphone.default_level,
                pair: state.microphone_pair(index),
            })
            .collect(),
        output_pairs: (0..state.output_pair_count).map(pair_name).collect(),
    };
    HttpResponse::Ok().json(resp)
}

/// Set Master Gain (0.0 - 2.0).
#[utoipa::path(
    post, path = "/audio/gain", tag = "Audio",
    request_body = ValueRequest,
    responses((status = 200))
)]
async fn set_gain(body: web::Json<ValueRequest>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let gain = {
        let mut state = play.app_state.lock().unwrap();
        state.gain = body.value.clamp(0.0, 2.0);
        let _ = play.audio_tx.send(AppMessage::SetGain(state.gain));
        state.persist_settings();
        state.gain
    };
    broadcast(&data, WsMessage::AudioChanged);
    HttpResponse::Ok().json(serde_json::json!({"status": "success", "gain": gain}))
}

/// Set how loud the recordings of some microphones are, and which outputs play them.
#[utoipa::path(
    post, path = "/audio/microphones/{id}", tag = "Audio",
    params(("id" = String, Path, description = "ID from /audio/settings")),
    request_body = MicrophoneRequest,
    responses((status = 200), (status = 400), (status = 404))
)]
async fn change_microphone(
    path: web::Path<String>,
    body: web::Json<MicrophoneRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    let id = path.into_inner();
    let mut microphones = state.organ.microphones.iter();
    let Some(index) = microphones.position(|microphone| microphone.id_str == id) else {
        return HttpResponse::NotFound().body("Microphones not found");
    };
    if let Some(pair) = body.pair
        && let Err(e) = state.set_microphone_pair(index, pair, &play.audio_tx)
    {
        return HttpResponse::BadRequest().body(e.to_string());
    }
    if let Some(level) = body.level
        && let Err(e) = state.set_microphone_level(index, level, &play.audio_tx)
    {
        return HttpResponse::InternalServerError().body(e.to_string());
    }
    HttpResponse::Ok().json(serde_json::json!({"status": "success"}))
}

/// Set the microphones to the levels that the organ came with.
#[utoipa::path(
    post, path = "/audio/microphones/reset", tag = "Audio",
    responses((status = 200))
)]
async fn reset_microphones(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    match state.reset_microphone_levels(&play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::InternalServerError().body(e.to_string()),
    }
}

/// Play a short sound on a pair of outputs, first left and then right.
#[utoipa::path(
    post, path = "/audio/outputs/{pair}/test", tag = "Audio",
    params(("pair" = usize, Path, description = "Index in `output_pairs` of /audio/settings")),
    responses((status = 200), (status = 404))
)]
async fn test_outputs(path: web::Path<usize>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let pair = path.into_inner();
    if pair >= play.app_state.lock().unwrap().output_pair_count {
        return HttpResponse::NotFound().body("Outputs not found");
    }
    let _ = play.audio_tx.send(AppMessage::TestOutputPair(pair));
    HttpResponse::Ok().json(serde_json::json!({"status": "success"}))
}

/// Set Polyphony limit (minimum 1).
#[utoipa::path(
    post, path = "/audio/polyphony", tag = "Audio",
    request_body = ValueRequest,
    responses((status = 200))
)]
async fn set_polyphony(body: web::Json<ValueRequest>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let polyphony = {
        let mut state = play.app_state.lock().unwrap();
        state.polyphony = (body.value as usize).max(1);
        let _ = play
            .audio_tx
            .send(AppMessage::SetPolyphony(state.polyphony));
        state.persist_settings();
        state.polyphony
    };
    broadcast(&data, WsMessage::AudioChanged);
    HttpResponse::Ok().json(serde_json::json!({"status": "success", "polyphony": polyphony}))
}

/// Start or Stop MIDI Recording.
#[utoipa::path(
    post, path = "/record/midi", tag = "Recording",
    request_body = ChannelUpdateRequest, 
    responses((status = 200))
)]
async fn start_stop_midi_recording(
    body: web::Json<ChannelUpdateRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let active = body.active;
    {
        let mut state = play.app_state.lock().unwrap();
        state.set_midi_recording(active, &play.audio_tx);
        let change = if active { "Started" } else { "Stopped" };
        state.add_midi_log(format!("API: {} MIDI Recording", change));
    }
    HttpResponse::Ok().json(serde_json::json!({"status": "success", "recording_midi": active}))
}

/// Start or Stop Audio Recording, as WAV, FLAC or OGG.
#[utoipa::path(
    post, path = "/record/audio", tag = "Recording",
    request_body = ChannelUpdateRequest, 
    responses((status = 200))
)]
async fn start_stop_audio_recording(
    body: web::Json<ChannelUpdateRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let active = body.active;
    {
        let mut state = play.app_state.lock().unwrap();
        state.set_audio_recording(active, &play.audio_tx);
        let change = if active { "Started" } else { "Stopped" };
        state.add_midi_log(format!("API: {} Audio Recording", change));
    }
    HttpResponse::Ok().json(serde_json::json!({"status": "success", "recording_audio": active}))
}

/// Choose the kind of file for audio recordings. Refused while one is running.
#[utoipa::path(
    post, path = "/record/format", tag = "Recording",
    request_body = RecordingFormatRequest,
    responses((status = 200), (status = 400, description = "A recording is running"))
)]
async fn choose_recording_format(
    body: web::Json<RecordingFormatRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    respond_to(state.set_recording_format(body.format))
}

/// List the recordings, the latest first.
#[utoipa::path(
    get, path = "/recordings", tag = "Recording",
    responses((status = 200, body = Vec<RecordingResponse>))
)]
async fn get_recordings(data: web::Data<ApiData>) -> impl Responder {
    let is_recording_audio =
        get_play(&data).is_some_and(|play| play.app_state.lock().unwrap().is_recording_audio);
    let listed = web::block(|| list_recordings(&get_recordings_dir()?)).await;
    let mut recordings = match listed {
        Ok(Ok(recordings)) => recordings,
        Ok(Err(e)) => return HttpResponse::InternalServerError().body(format!("{:#}", e)),
        Err(e) => return HttpResponse::InternalServerError().body(e.to_string()),
    };
    if is_recording_audio {
        // The latest one is still being written
        if let Some(i) = recordings
            .iter()
            .position(|r| r.kind == RecordingKind::Audio)
        {
            recordings.remove(i);
        }
    }
    let response: Vec<RecordingResponse> = recordings
        .into_iter()
        .map(|r| RecordingResponse {
            path: r.path.to_string_lossy().into_owned(),
            kind: match r.kind {
                RecordingKind::Midi => "midi",
                RecordingKind::Audio => "audio",
            },
            name: r.name,
            title: r.title,
            size: r.size,
            modified: r.modified_secs,
            duration: r.duration_secs,
        })
        .collect();
    HttpResponse::Ok().json(response)
}

/// Download a recording. Supports ranges, so that players can jump.
#[utoipa::path(
    get, path = "/recordings/{name}", tag = "Recording",
    params(("name" = String, Path, description = "File name")),
    responses((status = 200), (status = 404, description = "No such recording"))
)]
async fn download_recording(name: web::Path<String>, request: HttpRequest) -> impl Responder {
    let path = match get_recordings_dir().and_then(|dir| find_recording(&dir, &name)) {
        Ok(path) => path,
        Err(e) => return HttpResponse::NotFound().body(e.to_string()),
    };
    match NamedFile::open(path) {
        // Its file name would win over the title that the page gives the download
        Ok(file) => file.disable_content_disposition().into_response(&request),
        Err(e) => HttpResponse::NotFound().body(e.to_string()),
    }
}

/// Give a recording a title. The file keeps its name.
#[utoipa::path(
    post, path = "/recordings/{name}", tag = "Recording",
    params(("name" = String, Path, description = "File name")),
    request_body = RecordingTitleRequest,
    responses((status = 200), (status = 400, description = "No such recording"))
)]
async fn rename_recording(
    name: web::Path<String>,
    body: web::Json<RecordingTitleRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let renamed =
        get_recordings_dir().and_then(|dir| set_recording_title(&dir, &name, &body.title));
    if renamed.is_ok() {
        broadcast(&data, WsMessage::RecordingsChanged);
    }
    respond_to(renamed)
}

/// Delete a recording for good.
#[utoipa::path(
    delete, path = "/recordings/{name}", tag = "Recording",
    params(("name" = String, Path, description = "File name")),
    responses((status = 200), (status = 404, description = "No such recording"))
)]
async fn delete_recording(name: web::Path<String>, data: web::Data<ApiData>) -> impl Responder {
    let path = match get_recordings_dir().and_then(|dir| find_recording(&dir, &name)) {
        Ok(path) => path,
        Err(e) => return HttpResponse::NotFound().body(e.to_string()),
    };
    if let Some(play) = get_play(&data) {
        let mut state = play.app_state.lock().unwrap();
        let open = state.midi_file_path.as_ref();
        if open.is_some_and(|p| p.canonicalize().ok() == path.canonicalize().ok()) {
            let _ = state.close_midi_file(&play.audio_tx);
        }
    }
    let deleted = get_recordings_dir().and_then(|dir| recordings::delete_recording(&dir, &name));
    if let Err(e) = deleted {
        return HttpResponse::InternalServerError().body(e.to_string());
    }
    broadcast(&data, WsMessage::RecordingsChanged);
    HttpResponse::Ok().json(serde_json::json!({"status": "success"}))
}

/// Get available Impulse Response (Reverb) files.
#[utoipa::path(
    get, path = "/audio/reverbs", tag = "Audio",
    responses((status = 200, body = Vec<ReverbEntry>))
)]
async fn get_reverbs(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut files = get_available_ir_files();
    let active = play.app_state.lock().unwrap().reverb_file.clone();
    // It can be from another folder
    if let Some(path) = active
        && !files.iter().any(|(_, other)| *other == path)
    {
        let name = path.file_stem().unwrap_or_default();
        files.push((name.to_string_lossy().into_owned(), path));
    }
    let list: Vec<ReverbEntry> = files
        .iter()
        .enumerate()
        .map(|(i, (name, _))| ReverbEntry {
            index: i,
            name: name.clone(),
        })
        .collect();
    let previous = std::mem::replace(&mut *play.reverb_files.lock().unwrap(), files.clone());
    if previous != files {
        // The same index may be another file now
        broadcast(&data, WsMessage::ReverbsChanged);
    }
    HttpResponse::Ok().json(list)
}

/// Set active Reverb by index (-1 to disable).
#[utoipa::path(
    post, path = "/audio/reverbs/select", tag = "Audio",
    request_body = ReverbRequest,
    responses((status = 200))
)]
async fn set_reverb(body: web::Json<ReverbRequest>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let idx = body.index;

    if idx < 0 {
        let mut state = play.app_state.lock().unwrap();
        state.choose_reverb(None, &play.audio_tx);
        return HttpResponse::Ok().json(serde_json::json!({"status": "disabled"}));
    }

    let u_idx = idx as usize;
    let chosen = play.reverb_files.lock().unwrap().get(u_idx).cloned();
    let Some((name, path)) = chosen else {
        return HttpResponse::BadRequest().body("Invalid reverb index");
    };
    {
        let mut state = play.app_state.lock().unwrap();
        state.choose_reverb(Some(path.clone()), &play.audio_tx);
        state.add_midi_log(format!("API: Reverb set to '{}'", name));
    }
    HttpResponse::Ok().json(serde_json::json!({"status": "success", "reverb": name}))
}

/// Set Reverb Mix (0.0 - 1.0).
#[utoipa::path(
    post, path = "/audio/reverbs/mix", tag = "Audio",
    request_body = ReverbMixRequest,
    responses((status = 200))
)]
async fn set_reverb_mix(
    body: web::Json<ReverbMixRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mix = {
        let mut state = play.app_state.lock().unwrap();
        state.reverb_mix = body.mix.clamp(0.0, 1.0);
        let _ = play
            .audio_tx
            .send(AppMessage::SetReverbWetDry(state.reverb_mix));
        state.persist_settings();
        state.reverb_mix
    };
    broadcast(&data, WsMessage::AudioChanged);
    HttpResponse::Ok().json(serde_json::json!({"status": "success", "mix": mix}))
}

/// Lists the couplers, in the order of the keyboards that they belong to.
#[utoipa::path(
    get, path = "/couplers", tag = "Stops",
    responses((status = 200, body = Vec<CouplerResponse>))
)]
async fn get_couplers(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    let couplers: Vec<CouplerResponse> = state
        .organ
        .list_couplers()
        .into_iter()
        .map(|(channel, coupler)| CouplerResponse {
            id: coupler.id_str.clone(),
            label: state.organ.coupler_label(coupler),
            name: coupler.name.clone(),
            channel,
            keyboard: state.organ.keyboard_name(&coupler.manual_id).to_string(),
            active: state.active_couplers.contains(&coupler.id_str),
        })
        .collect();
    HttpResponse::Ok().json(couplers)
}

/// Switches a coupler on or off.
#[utoipa::path(
    post, path = "/couplers/{coupler_id}", tag = "Stops",
    request_body = ChannelUpdateRequest,
    params(("coupler_id" = String, Path, description = "Coupler ID")),
    responses((status = 200), (status = 404))
)]
async fn set_coupler(
    path: web::Path<String>,
    body: web::Json<ChannelUpdateRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    match state.set_coupler_active(&path, body.active, &play.audio_tx) {
        Ok(true) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Ok(false) => HttpResponse::NotFound().body("Coupler ID not found"),
        Err(e) => HttpResponse::InternalServerError().body(e.to_string()),
    }
}

/// Lists the swell pedals with their positions.
#[utoipa::path(
    get, path = "/enclosures", tag = "Stops",
    responses((status = 200, body = Vec<EnclosureResponse>))
)]
async fn get_enclosures(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    let organ = &state.organ;
    let pedals = &state.midi_control_map.swell_pedals;
    let order = state.console_settings.list_pedals(organ);
    let crescendo_of = |id: &str| {
        let mut added = state.console_settings.pedals.iter();
        let pedal = added.find(|pedal| pedal.id == id)?;
        let stops = pedal.list_stops(organ).into_iter();
        let couplers = pedal.couplers.iter();
        let default = organ.find_crescendo(id);
        Some(CrescendoResponse {
            step_count: pedal.step_count,
            is_default: default.map(|default| pedal.has_same_steps(default, organ)),
            stops: stops
                .map(|((index, channel), steps)| CrescendoStopResponse {
                    index,
                    channel,
                    steps: steps.clone(),
                })
                .collect(),
            couplers: couplers
                .map(|(id, steps)| CrescendoCouplerResponse {
                    id: id.clone(),
                    steps: steps.clone(),
                })
                .collect(),
        })
    };
    let enclosures: Vec<EnclosureResponse> = organ
        .enclosures
        .iter()
        .enumerate()
        .map(|(index, enclosure)| EnclosureResponse {
            id: enclosure.id_str.clone(),
            label: organ.enclosure_label(index),
            name: enclosure.name.clone(),
            position: state.enclosure_positions[index],
            channels: organ.list_enclosure_channels(index),
            input: pedals.get(&enclosure.id_str).map(describe_pedal_input),
            crescendo: crescendo_of(&enclosure.id_str),
            place: order.iter().position(|&i| i == index).unwrap_or(index),
        })
        .collect();
    HttpResponse::Ok().json(enclosures)
}

/// Moves a swell pedal.
#[utoipa::path(
    post, path = "/enclosures/{enclosure_id}", tag = "Stops",
    request_body = EnclosureUpdateRequest,
    params(("enclosure_id" = String, Path, description = "Enclosure ID")),
    responses((status = 200), (status = 404))
)]
async fn set_enclosure(
    path: web::Path<String>,
    body: web::Json<EnclosureUpdateRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    let Some(index) = state.organ.find_enclosure(&path) else {
        return HttpResponse::NotFound().body("Enclosure not found");
    };
    match state.set_enclosure_position(index, body.position, &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::InternalServerError().body(e.to_string()),
    }
}

/// Adds a crescendo pedal, which adds stops step by step.
#[utoipa::path(
    post, path = "/pedals", tag = "Stops",
    request_body = AddPedalRequest,
    responses((status = 200, description = "ID of the new pedal"), (status = 400))
)]
async fn add_pedal(body: web::Json<AddPedalRequest>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let name = body.name.trim();
    if name.is_empty() {
        return HttpResponse::BadRequest().body("The pedal needs a name");
    }
    let id = play.app_state.lock().unwrap().add_pedal(name.to_string());
    HttpResponse::Ok().json(serde_json::json!({ "id": id }))
}

/// Renames an added pedal or chooses the combinations that it goes through.
#[utoipa::path(
    post, path = "/pedals/{pedal_id}", tag = "Stops",
    request_body = PedalChangeRequest,
    params(("pedal_id" = String, Path, description = "Enclosure ID of the pedal")),
    responses((status = 200), (status = 400))
)]
async fn change_pedal(
    path: web::Path<String>,
    body: web::Json<PedalChangeRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let PedalChangeRequest { name, step_count } = body.into_inner();
    let name = name.map(|name| name.trim().to_string());
    if name.as_ref().is_some_and(String::is_empty) {
        return HttpResponse::BadRequest().body("The pedal needs a name");
    }
    if step_count.is_some_and(|count| !(1..=MAX_STEPS).contains(&count)) {
        return HttpResponse::BadRequest().body(format!("A pedal has 1 to {} steps", MAX_STEPS));
    }
    let mut state = play.app_state.lock().unwrap();
    match state.change_pedal(&path, name, step_count, &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Switches a stop or coupler of a crescendo pedal on or off from a step on: until the end, or
/// until the step from which it already is.
#[utoipa::path(
    post, path = "/pedals/{pedal_id}/steps/{step}", tag = "Stops",
    request_body = StepChangeRequest,
    params(
        ("pedal_id" = String, Path, description = "Enclosure ID of the pedal"),
        ("step" = u8, Path, description = "From 1")
    ),
    responses((status = 200), (status = 400))
)]
async fn change_step(
    path: web::Path<(String, u8)>,
    body: web::Json<StepChangeRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let (id, step) = path.into_inner();
    let change = body.into_inner();
    let tx = &play.audio_tx;
    let mut state = play.app_state.lock().unwrap();
    let result = match (change.stop, change.coupler) {
        (Some(index), None) => {
            state.set_step_stop(&id, step, (index, change.channel), change.active, tx)
        }
        (None, Some(coupler)) => state.set_step_coupler(&id, step, &coupler, change.active, tx),
        _ => return HttpResponse::BadRequest().body("Either stop or coupler is required"),
    };
    match result {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Takes the stops and couplers that are on into a step of a crescendo pedal.
#[utoipa::path(
    post, path = "/pedals/{pedal_id}/steps/{step}/take", tag = "Stops",
    params(
        ("pedal_id" = String, Path, description = "Enclosure ID of the pedal"),
        ("step" = u8, Path, description = "From 1")
    ),
    responses((status = 200), (status = 400))
)]
async fn take_step(path: web::Path<(String, u8)>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let (id, step) = path.into_inner();
    let mut state = play.app_state.lock().unwrap();
    match state.take_step(&id, step, &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Replaces all steps of a crescendo pedal by the stops of the organ from soft to loud. Their
/// samples are measured for it, which takes a moment.
#[utoipa::path(
    post, path = "/pedals/{pedal_id}/fill", tag = "Stops",
    params(("pedal_id" = String, Path, description = "Enclosure ID of the pedal")),
    responses((status = 200), (status = 400))
)]
async fn fill_steps(path: web::Path<String>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let organ = Arc::clone(&play.app_state.lock().unwrap().organ);
    let ranked = match web::block(move || rank_stops(&organ)).await {
        Ok(Ok(ranked)) => ranked,
        Ok(Err(e)) => return HttpResponse::InternalServerError().body(e.to_string()),
        Err(e) => return HttpResponse::InternalServerError().body(e.to_string()),
    };
    if ranked.is_empty() {
        return HttpResponse::BadRequest().body("The stops can't be measured");
    }
    // The organ may have been closed or loaded again in the meantime
    let current = require_play!(data);
    if !Arc::ptr_eq(&current.app_state, &play.app_state) {
        return HttpResponse::Conflict().body("Another organ has been loaded");
    }
    let mut state = play.app_state.lock().unwrap();
    match state.fill_steps(&path, &ranked, &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Gives a crescendo pedal the steps back that the organ came with.
#[utoipa::path(
    post, path = "/pedals/{pedal_id}/reset", tag = "Stops",
    params(("pedal_id" = String, Path, description = "Enclosure ID of the pedal")),
    responses((status = 200), (status = 400))
)]
async fn reset_steps(path: web::Path<String>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    match state.reset_steps(&path, &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Removes an added pedal. Its combinations stay.
#[utoipa::path(
    delete, path = "/pedals/{pedal_id}", tag = "Stops",
    params(("pedal_id" = String, Path, description = "Enclosure ID of the pedal")),
    responses((status = 200), (status = 400))
)]
async fn remove_pedal(path: web::Path<String>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    match state.remove_pedal(&path, &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Places the swell pedals and added ones of the console. Changes only what the page shows.
#[utoipa::path(
    post, path = "/pedals/order", tag = "Stops",
    request_body = PedalOrderRequest,
    responses((status = 200), (status = 400))
)]
async fn set_pedal_order(
    body: web::Json<PedalOrderRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    match state.set_pedal_order(body.into_inner().ids) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Get list of Tremulants and their status.
#[utoipa::path(
    get, path = "/tremulants", tag = "Tremulants",
    responses((status = 200, body = Vec<TremulantResponse>))
)]
async fn get_tremulants(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    let mut list = Vec::new();

    let mut trem_ids: Vec<_> = state.organ.tremulants.keys().collect();
    trem_ids.sort();

    for id in trem_ids {
        let trem = &state.organ.tremulants[id];
        let active = state.active_tremulants.contains(id);
        let manual = state.organ.find_tremulant_manual(id);
        list.push(TremulantResponse {
            id: id.clone(),
            name: trem.name.clone(),
            keyboard: manual.map(|m| state.organ.keyboard_name(&m.id_str).to_string()),
            active,
        });
    }
    HttpResponse::Ok().json(list)
}

/// Enable/Disable a Tremulant by ID.
#[utoipa::path(
    post, path = "/tremulants/{trem_id}", tag = "Tremulants",
    request_body = TremulantSetRequest,
    params(
        ("trem_id" = String, Path, description = "Tremulant ID")
    ),
    responses((status = 200), (status = 404))
)]
async fn set_tremulant(
    path: web::Path<String>,
    body: web::Json<TremulantSetRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let trem_id = path.into_inner();
    let mut state = play.app_state.lock().unwrap();

    if !state.organ.tremulants.contains_key(&trem_id) {
        return HttpResponse::NotFound().body("Tremulant ID not found");
    }

    state.set_tremulant_active(trem_id.clone(), body.active, &play.audio_tx);

    let action = if body.active { "Enabled" } else { "Disabled" };
    state.add_midi_log(format!("API: {} Tremulant '{}'", action, trem_id));

    HttpResponse::Ok().json(serde_json::json!({"status": "success"}))
}

fn describe_event(event: &MidiEventSpec) -> String {
    match event {
        MidiEventSpec::SysEx(bytes) => {
            let hex: Vec<String> = bytes.iter().map(|b| format!("{:02X}", b)).collect();
            format!("SysEx: {}", hex.join(" "))
        }
        other => other.to_string(),
    }
}

const WEB_LEARN_TIMEOUT: Duration = Duration::from_secs(30);

/// Begins a web-driven MIDI learn session. Only one session can be active
/// at a time; starting a new one cancels the previous.
#[utoipa::path(
    post, path = "/midi-learn/start", tag = "MIDI Learn",
    request_body = MidiLearnStartRequest,
    responses((status = 200, body = MidiLearnStatusResponse), (status = 400), (status = 404))
)]
async fn midi_learn_start(
    body: web::Json<MidiLearnStartRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();

    let (target, target_name) = match body.target.as_str() {
        "stop" => {
            let stop_index = match body.stop_index {
                Some(i) => i,
                None => return HttpResponse::BadRequest().body("stop_index is required"),
            };
            let stop_channels = state.organ.list_stop_channels(stop_index);
            let has_keyboards = state.organ.has_keyboards();
            let channel = match body.channel {
                Some(c) if stop_channels.contains(&c) => c,
                _ if has_keyboards => stop_channels[0],
                _ => return HttpResponse::BadRequest().body("channel (0-15) is required"),
            };
            let is_enable = body.is_enable.unwrap_or(true);
            let stop_name = match state.organ.stops.get(stop_index) {
                Some(s) => s.name.clone(),
                None => return HttpResponse::NotFound().body("Stop not found"),
            };
            let action = if is_enable { "Enable" } else { "Disable" };
            let label = if has_keyboards {
                format!("Stop '{}' ({})", stop_name, action)
            } else {
                format!("Stop '{}' Ch{} ({})", stop_name, channel + 1, action)
            };
            (
                WebLearnTarget::Stop {
                    stop_index,
                    channel,
                    is_enable,
                },
                label,
            )
        }
        "tremulant" => {
            let id = match body.tremulant_id.clone() {
                Some(s) => s,
                None => return HttpResponse::BadRequest().body("tremulant_id is required"),
            };
            if !state.organ.tremulants.contains_key(&id) {
                return HttpResponse::NotFound().body("Tremulant not found");
            }
            let is_enable = body.is_enable.unwrap_or(true);
            let label = format!(
                "Tremulant '{}' ({})",
                id,
                if is_enable { "Enable" } else { "Disable" }
            );
            (
                WebLearnTarget::Tremulant { id, is_enable },
                label,
            )
        }
        "button" => {
            let Some(button) = body.button.clone() else {
                return HttpResponse::BadRequest().body("button is required");
            };
            let label = button.to_string();
            (WebLearnTarget::Button(button), label)
        }
        "keyboard" => {
            let mut keyboards = state.organ.list_keyboards();
            let keyboard = keyboards.find(|(channel, _)| Some(*channel) == body.channel);
            let Some((channel, name)) = keyboard.map(|(c, manual)| (c, manual.name.clone())) else {
                return HttpResponse::NotFound().body("Keyboard not found");
            };
            let part = ConsolePart::Keyboard(channel);
            (WebLearnTarget::ConsolePart(part), name)
        }
        "enclosure" => {
            let id = body.enclosure_id.as_deref().unwrap_or_default();
            let Some(index) = state.organ.find_enclosure(id) else {
                return HttpResponse::NotFound().body("Enclosure not found");
            };
            let part = ConsolePart::SwellPedal(index);
            let label = state.organ.enclosure_label(index);
            (WebLearnTarget::ConsolePart(part), label)
        }
        other => {
            return HttpResponse::BadRequest()
                .body(format!("Unknown target type: {}", other));
        }
    };

    state.cancel_control_learning();
    state.web_learn_session = Some(WebLearnSession {
        target,
        target_name: target_name.clone(),
        started_at: Instant::now(),
    });
    drop(state);

    broadcast(
        &data,
        WsMessage::MidiLearn {
            state: "waiting".into(),
            target_name: Some(target_name.clone()),
            event_description: None,
        },
    );

    HttpResponse::Ok().json(MidiLearnStatusResponse {
        state: "waiting".into(),
        target_name: Some(target_name),
        event_description: None,
    })
}

/// Returns the status of the current web MIDI-learn session. If a MIDI event
/// has been received since the session started, the binding is persisted and
/// the session transitions to "captured" before being cleared.
#[utoipa::path(
    get, path = "/midi-learn", tag = "MIDI Learn",
    responses((status = 200, body = MidiLearnStatusResponse))
)]
/// Inspects the active learn session and resolves it if a MIDI event has
/// arrived since the session started, or if the timeout has elapsed. Returns
/// a status response when the session transitioned (captured / timed_out);
/// returns None when nothing changed.
fn tick_learn_session(state: &mut AppState) -> Option<MidiLearnStatusResponse> {
    let session = state.web_learn_session.as_ref()?.clone();

    if session.started_at.elapsed() > WEB_LEARN_TIMEOUT {
        state.web_learn_session = None;
        return Some(MidiLearnStatusResponse {
            state: "timed_out".into(),
            target_name: Some(session.target_name),
            event_description: None,
        });
    }

    if let WebLearnTarget::ConsolePart(part) = session.target {
        if state.is_part_outdated(session.started_at) {
            state.web_learn_session = None;
            return Some(MidiLearnStatusResponse {
                state: "idle".into(),
                target_name: None,
                event_description: None,
            });
        }
        let description = state.assign_played_part(part, session.started_at)?;
        state.web_learn_session = None;
        return Some(MidiLearnStatusResponse {
            state: "captured".into(),
            target_name: Some(session.target_name),
            event_description: Some(description),
        });
    }

    let event = state
        .last_midi_event_received
        .as_ref()
        .filter(|(_, t)| *t > session.started_at)
        .map(|(e, _)| e.clone())?;

    let description = describe_event(&event);
    match &session.target {
        WebLearnTarget::Stop {
            stop_index,
            channel,
            is_enable,
        } => {
            state
                .midi_control_map
                .learn_stop(*stop_index, *channel, event, *is_enable);
        }
        WebLearnTarget::Tremulant { id, is_enable } => {
            state
                .midi_control_map
                .learn_tremulant(id.clone(), event, *is_enable);
        }
        WebLearnTarget::Button(button) => {
            state.midi_control_map.learn_button(button.clone(), event);
        }
        // Handled above, it needs the device instead of the event
        WebLearnTarget::ConsolePart(_) => {}
    }
    state.save_controls();
    state.add_midi_log(format!(
        "Web MIDI Learn: {} -> {}",
        session.target_name, description
    ));
    state.web_learn_session = None;

    Some(MidiLearnStatusResponse {
        state: "captured".into(),
        target_name: Some(session.target_name),
        event_description: Some(description),
    })
}

/// Returns the status of the current web MIDI-learn session. The web client
/// normally receives this via the WebSocket; this endpoint is also useful as
/// a fallback or for non-WS clients.
#[utoipa::path(
    get, path = "/midi-learn", tag = "MIDI Learn",
    responses((status = 200, body = MidiLearnStatusResponse))
)]
async fn midi_learn_status(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let resp = {
        let mut state = play.app_state.lock().unwrap();
        if let Some(transitioned) = tick_learn_session(&mut state) {
            transitioned
        } else if let Some(s) = &state.web_learn_session {
            MidiLearnStatusResponse {
                state: "waiting".into(),
                target_name: Some(s.target_name.clone()),
                event_description: None,
            }
        } else {
            MidiLearnStatusResponse {
                state: "idle".into(),
                target_name: None,
                event_description: None,
            }
        }
    };

    if resp.state == "captured" || resp.state == "timed_out" {
        broadcast(
            &data,
            WsMessage::MidiLearn {
                state: resp.state.clone(),
                target_name: resp.target_name.clone(),
                event_description: resp.event_description.clone(),
            },
        );
    }

    HttpResponse::Ok().json(resp)
}

/// Clears the learned MIDI binding for a stop+channel pair. Removes both
/// enable and disable triggers if present. Idempotent.
#[utoipa::path(
    delete, path = "/midi-bindings/stop/{stop_index}/{channel}", tag = "MIDI Learn",
    params(
        ("stop_index" = usize, Path, description = "Index of the stop"),
        ("channel" = u8, Path, description = "Virtual MIDI Channel (0-15)")
    ),
    responses((status = 200))
)]
async fn clear_stop_binding(
    path: web::Path<(usize, u8)>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let (stop_index, channel) = path.into_inner();
    if channel > 15 {
        return HttpResponse::BadRequest().body("Channel ID > 15");
    }
    let mut state = play.app_state.lock().unwrap();
    let channels = state.organ.list_stop_channels(stop_index);
    let is_playable = channels.contains(&channel);
    let cleared = if is_playable { channel } else { channels[0] };
    state.midi_control_map.clear_stop(stop_index, cleared);
    state.save_controls();
    state.add_midi_log(format!(
        "Cleared MIDI binding for stop {} ch {}",
        stop_index,
        channel + 1
    ));
    HttpResponse::Ok().json(serde_json::json!({"status": "cleared"}))
}

/// Clears the learned MIDI binding for a tremulant.
#[utoipa::path(
    delete, path = "/midi-bindings/tremulant/{trem_id}", tag = "MIDI Learn",
    params(("trem_id" = String, Path, description = "Tremulant ID")),
    responses((status = 200))
)]
async fn clear_tremulant_binding(
    path: web::Path<String>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let trem_id = path.into_inner();
    let mut state = play.app_state.lock().unwrap();
    state.midi_control_map.clear_tremulant(&trem_id);
    state.save_controls();
    state.add_midi_log(format!("Cleared MIDI binding for tremulant '{}'", trem_id));
    HttpResponse::Ok().json(serde_json::json!({"status": "cleared"}))
}

/// Clears the learned MIDI event of a button of the combinations.
#[utoipa::path(
    delete, path = "/midi-bindings/button", tag = "MIDI Learn",
    request_body = ConsoleButton,
    responses((status = 200))
)]
async fn clear_button_binding(
    body: web::Json<ConsoleButton>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    state.midi_control_map.clear_button(&body);
    state.save_controls();
    state.add_midi_log(format!("Cleared MIDI binding for {}", *body));
    HttpResponse::Ok().json(serde_json::json!({"status": "cleared"}))
}

#[derive(Serialize, ToSchema)]
pub struct LearnedControlResponse {
    control: Control,
    /// The MIDI events that press it. If there are two, they switch it on and off.
    events: Vec<String>,
    /// The key of the computer that presses it
    key: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct LearnKeyRequest {
    /// "F1", "A" or "Home", as browsers name them
    key: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LearnedPart {
    Events,
    Key,
}

#[derive(Deserialize, ToSchema)]
pub struct ClearControlRequest {
    control: Control,
    /// Without it, both are cleared
    part: Option<LearnedPart>,
}

/// Lists what was learned for the stops, couplers, tremulants and buttons.
#[utoipa::path(
    get, path = "/controls", tag = "MIDI Learn",
    responses((status = 200, body = Vec<LearnedControlResponse>))
)]
async fn get_controls(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    let controls = state.midi_control_map.list_controls().into_iter();
    let controls = controls.map(|learned| LearnedControlResponse {
        control: learned.control,
        events: learned.events.iter().map(|e| e.describe()).collect(),
        key: learned.key,
    });
    HttpResponse::Ok().json(controls.collect::<Vec<_>>())
}

/// Presses a control: a stop, coupler or tremulant changes to the other state.
#[utoipa::path(
    post, path = "/controls/press", tag = "MIDI Learn",
    request_body = Control,
    responses((status = 200), (status = 400), (status = 404))
)]
async fn press_control(body: web::Json<Control>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    let Some(control) = state.resolve_control(body.into_inner()) else {
        return HttpResponse::NotFound().body("Control not found");
    };
    match state.press_control(control, &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "pressed"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Waits for a MIDI event or a key, and lets it press the control from then on. The progress
/// is sent to the WebSocket clients as `ControlLearning`.
#[utoipa::path(
    post, path = "/controls/learn", tag = "MIDI Learn",
    request_body = Control,
    responses((status = 200), (status = 404))
)]
async fn learn_control(body: web::Json<Control>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    let Some(control) = state.resolve_control(body.into_inner()) else {
        return HttpResponse::NotFound().body("Control not found");
    };
    state.start_control_learning(control);
    HttpResponse::Ok().json(serde_json::json!({"status": "waiting"}))
}

/// A key was pressed for the control that is being learned.
#[utoipa::path(
    post, path = "/controls/learn/key", tag = "MIDI Learn",
    request_body = LearnKeyRequest,
    responses((status = 200), (status = 400))
)]
async fn learn_control_key(
    body: web::Json<LearnKeyRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let result = play.app_state.lock().unwrap().learn_control_key(&body.key);
    match result {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "received"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Takes the MIDI event or key although it is used already, and away from there.
#[utoipa::path(
    post, path = "/controls/learn/confirm", tag = "MIDI Learn",
    responses((status = 200), (status = 400))
)]
async fn confirm_control(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let result = play.app_state.lock().unwrap().confirm_control_learning();
    match result {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "learned"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Stops waiting for a MIDI event or key for this control.
#[utoipa::path(
    post, path = "/controls/learn/cancel", tag = "MIDI Learn",
    request_body = Control,
    responses((status = 200))
)]
async fn cancel_control(body: web::Json<Control>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    if let Some(control) = state.resolve_control(body.into_inner()) {
        state.cancel_learning_of(&control);
    }
    HttpResponse::Ok().json(serde_json::json!({"status": "cancelled"}))
}

/// Forgets the MIDI events of a control, its key, or both.
#[utoipa::path(
    delete, path = "/controls", tag = "MIDI Learn",
    request_body = ClearControlRequest,
    responses((status = 200), (status = 404))
)]
async fn clear_control(
    body: web::Json<ClearControlRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let ClearControlRequest { control, part } = body.into_inner();
    let mut state = play.app_state.lock().unwrap();
    let Some(control) = state.resolve_control(control) else {
        return HttpResponse::NotFound().body("Control not found");
    };
    if !matches!(part, Some(LearnedPart::Key)) {
        state.midi_control_map.clear_events(&control);
    }
    if !matches!(part, Some(LearnedPart::Events)) {
        state.midi_control_map.clear_key(&control);
    }
    state.save_controls();
    HttpResponse::Ok().json(serde_json::json!({"status": "cleared"}))
}

/// Lists the keyboards of the organ with the MIDI devices assigned to them.
#[utoipa::path(
    get, path = "/keyboards", tag = "MIDI Learn",
    responses((status = 200, body = Vec<KeyboardResponse>))
)]
async fn get_keyboards(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    let order = state.console_settings.list_from_below(&state.organ);
    let keyboards: Vec<KeyboardResponse> = state
        .get_keyboards()
        .into_iter()
        .map(|(channel, name, input)| {
            let manual = &state.organ.manuals[channel as usize];
            let (first_note, key_count) = manual.key_range();
            KeyboardResponse {
                name,
                is_pedal: manual.is_pedal,
                first_note,
                key_count,
                channel,
                input_channel: input.as_ref().map(|i| i.channel),
                input_device: input.map(|i| i.device),
                is_added: manual.is_added,
                picked_stops: manual.picked_stops.iter().copied().collect(),
                place: order.iter().position(|&other| other == channel),
            }
        })
        .collect();
    HttpResponse::Ok().json(keyboards)
}

/// Adds a manual that the organ doesn't have. It has no stops at first.
#[utoipa::path(
    post, path = "/keyboards", tag = "MIDI Learn",
    request_body = AddManualRequest,
    responses((status = 200, body = AddManualResponse), (status = 400))
)]
async fn add_manual(body: web::Json<AddManualRequest>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let name = body.name.trim().to_string();
    if name.is_empty() {
        return HttpResponse::BadRequest().body("The manual needs a name");
    }
    match play.app_state.lock().unwrap().add_manual(name) {
        Ok(channel) => HttpResponse::Ok().json(AddManualResponse { channel }),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Places the manuals of the console. Changes only what the page shows.
#[utoipa::path(
    post, path = "/keyboards/order", tag = "MIDI Learn",
    request_body = ManualOrderRequest,
    responses((status = 200), (status = 400))
)]
async fn set_manual_order(
    body: web::Json<ManualOrderRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    match state.set_manual_order(&body.channels) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Renames an added manual or chooses the stops of the organ that it plays.
#[utoipa::path(
    post, path = "/keyboards/{channel}", tag = "MIDI Learn",
    params(("channel" = u8, Path, description = "Channel of the added manual")),
    request_body = ChangeManualRequest,
    responses((status = 200), (status = 400))
)]
async fn change_manual(
    path: web::Path<u8>,
    body: web::Json<ChangeManualRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let ChangeManualRequest { name, stops } = body.into_inner();
    let name = name.map(|name| name.trim().to_string());
    if name.as_ref().is_some_and(|name| name.is_empty()) {
        return HttpResponse::BadRequest().body("The manual needs a name");
    }
    let mut state = play.app_state.lock().unwrap();
    match state.change_manual(path.into_inner(), name, stops, &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Removes an added manual with its divisionals and the keyboard assigned to it.
#[utoipa::path(
    delete, path = "/keyboards/{channel}", tag = "MIDI Learn",
    params(("channel" = u8, Path, description = "Channel of the added manual")),
    responses((status = 200), (status = 400))
)]
async fn remove_manual(path: web::Path<u8>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    match state.remove_manual(path.into_inner(), &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Returns the open MIDI file with the keyboards that play its channels, or null.
#[utoipa::path(
    get, path = "/midi-file", tag = "General",
    responses((status = 200, body = Option<MidiFileResponse>))
)]
async fn get_midi_file(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    let channels = state.list_file_channels().into_iter();
    let channels: Vec<_> = channels
        .map(|(channel, keyboard)| MidiFileChannelResponse {
            channel: channel.channel,
            label: describe_file_channel(&channel),
            keyboard,
        })
        .collect();
    let file = state.midi_file_path.as_ref().map(|path| MidiFileResponse {
        name: state.get_midi_file_name(),
        path: path.to_string_lossy().into_owned(),
        is_playing: state.is_midi_file_playing,
        position: state.midi_current_time_secs,
        duration: state.midi_total_time_secs,
        channels,
    });
    HttpResponse::Ok().json(file)
}

fn respond_to(result: anyhow::Result<()>) -> HttpResponse {
    match result {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(format!("{:#}", e)),
    }
}

/// Closes the MIDI file, also while it is played. The file itself stays.
#[utoipa::path(
    post, path = "/midi-file/close", tag = "General",
    responses((status = 200))
)]
async fn close_midi_file(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    respond_to(state.close_midi_file(&play.audio_tx))
}

/// Opens a MIDI file that is on the computer the organ runs on.
#[utoipa::path(
    post, path = "/midi-file", tag = "General",
    request_body = MidiFileOpenRequest,
    responses((status = 200), (status = 400, description = "Not a readable MIDI file"))
)]
async fn open_midi_file(
    body: web::Json<MidiFileOpenRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let path = PathBuf::from(&body.path);
    let extension = path.extension().map(|e| e.to_ascii_lowercase());
    if !extension.is_some_and(|e| e == "mid" || e == "midi") {
        return HttpResponse::BadRequest().body("Not a MIDI file");
    }
    // Reading can take long, so nothing may wait for it
    let to_read = path.clone();
    let info = match web::block(move || read_midi_file(&to_read)).await {
        Ok(Ok(info)) => info,
        Ok(Err(e)) => return HttpResponse::BadRequest().body(format!("{:#}", e)),
        Err(e) => return HttpResponse::InternalServerError().body(e.to_string()),
    };
    let mut state = play.app_state.lock().unwrap();
    respond_to(state.open_midi_file(path, info, &play.audio_tx))
}

/// Plays the open MIDI file from its beginning.
#[utoipa::path(
    post, path = "/midi-file/play", tag = "General",
    responses((status = 200), (status = 400, description = "No MIDI file is open"))
)]
async fn play_midi_file(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    respond_to(state.play_midi_file(&play.tui_tx))
}

#[utoipa::path(post, path = "/midi-file/stop", tag = "General", responses((status = 200)))]
async fn stop_midi_file(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    respond_to(state.stop_midi_file(&play.audio_tx))
}

/// Jumps to a position in the MIDI file that is played.
#[utoipa::path(
    post, path = "/midi-file/seek", tag = "General",
    request_body = MidiFileSeekRequest,
    responses((status = 200), (status = 400, description = "No MIDI file is played"))
)]
async fn seek_midi_file(
    body: web::Json<MidiFileSeekRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    respond_to(state.seek_midi_file(body.position, &play.audio_tx))
}

/// Jumps back or forward from the current position of the MIDI file that is played.
#[utoipa::path(
    post, path = "/midi-file/skip", tag = "General",
    request_body = MidiFileSkipRequest,
    responses((status = 200), (status = 400, description = "No MIDI file is played"))
)]
async fn skip_midi_file(
    body: web::Json<MidiFileSkipRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    respond_to(state.skip_midi_file(body.seconds, &play.audio_tx))
}

/// Lets a keyboard play a channel of the open MIDI file, or none.
#[utoipa::path(
    post, path = "/midi-file/channels/{channel}", tag = "General",
    request_body = MidiFileChannelRequest,
    params(("channel" = u8, Path, description = "Channel in the file (0-15)")),
    responses((status = 200), (status = 400))
)]
async fn set_midi_file_channel(
    path: web::Path<u8>,
    body: web::Json<MidiFileChannelRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    match state.set_file_route(path.into_inner(), body.keyboard) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Removes the MIDI device assigned to a keyboard. Idempotent.
#[utoipa::path(
    delete, path = "/midi-bindings/keyboard/{channel}", tag = "MIDI Learn",
    params(("channel" = u8, Path, description = "Virtual MIDI Channel (0-15)")),
    responses((status = 200), (status = 400))
)]
async fn clear_keyboard_binding(path: web::Path<u8>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let channel = path.into_inner();
    if channel > 15 {
        return HttpResponse::BadRequest().body("Channel ID > 15");
    }
    let mut state = play.app_state.lock().unwrap();
    state.clear_console_part(ConsolePart::Keyboard(channel));
    HttpResponse::Ok().json(serde_json::json!({"status": "cleared"}))
}

/// Removes the pedal assigned to an enclosure. Idempotent.
#[utoipa::path(
    delete, path = "/midi-bindings/enclosure/{enclosure_id}", tag = "MIDI Learn",
    params(("enclosure_id" = String, Path, description = "Enclosure ID")),
    responses((status = 200), (status = 404))
)]
async fn clear_enclosure_binding(
    path: web::Path<String>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    let Some(index) = state.organ.find_enclosure(&path) else {
        return HttpResponse::NotFound().body("Enclosure not found");
    };
    state.clear_console_part(ConsolePart::SwellPedal(index));
    HttpResponse::Ok().json(serde_json::json!({"status": "cleared"}))
}

/// Cancels any active web MIDI-learn session.
#[utoipa::path(
    post, path = "/midi-learn/cancel", tag = "MIDI Learn",
    responses((status = 200))
)]
async fn midi_learn_cancel(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    {
        let mut state = play.app_state.lock().unwrap();
        state.web_learn_session = None;
    }
    broadcast(
        &data,
        WsMessage::MidiLearn {
            state: "idle".into(),
            target_name: None,
            event_description: None,
        },
    );
    HttpResponse::Ok().json(serde_json::json!({"status": "cancelled"}))
}

// =========================================================================
// CONFIG-MODE HANDLERS
// =========================================================================
// These handlers are mirrors of the former api_config.rs endpoints. Each
// requires the server to be in `Mode::Config(...)`; otherwise it returns
// 503 Service Unavailable.

// --- Config response/request models ---

#[derive(Serialize)]
struct ConfigStateResponse {
    settings: crate::config::AppSettings,
    midi_file: Option<String>,
    available_audio_devices: Vec<String>,
    selected_audio_device_name: Option<String>,
    available_sample_rates: Vec<u32>,
    available_output_counts: Vec<u16>,
    available_ir_files: Vec<ConfigIrFileEntry>,
    system_midi_ports: Vec<ConfigMidiPortEntry>,
    organ_library: Vec<ConfigOrganLibraryEntry>,
    last_used_organ: Option<String>,
    error_msg: Option<String>,
}

#[derive(Serialize)]
struct ConfigIrFileEntry {
    name: String,
    path: String,
}

#[derive(Serialize)]
struct ConfigMidiPortEntry {
    name: String,
}

#[derive(Serialize)]
struct ConfigOrganLibraryEntry {
    name: String,
    path: String,
}

#[derive(Deserialize)]
struct ConfigAudioDeviceRequest {
    name: Option<String>,
}

#[derive(Deserialize)]
struct ConfigSampleRateRequest {
    rate: u32,
}

#[derive(Deserialize)]
struct ConfigOutputsRequest {
    count: u16,
}

#[derive(Deserialize)]
struct ConfigIrFileRequest {
    path: Option<String>,
}

#[derive(Deserialize)]
struct ConfigOrganRequest {
    path: String,
}

#[derive(Deserialize)]
struct ConfigAudioSettingsRequest {
    gain: Option<f32>,
    polyphony: Option<usize>,
    reverb_mix: Option<f32>,
    audio_buffer_frames: Option<usize>,
    max_ram_gb: Option<f32>,
    precache: Option<bool>,
    compress_precache: Option<bool>,
    convert_to_16bit: Option<bool>,
    original_tuning: Option<bool>,
}

#[derive(Deserialize)]
struct ConfigMidiDeviceUpdateRequest {
    name: String,
    enabled: Option<bool>,
    mapping_mode: Option<String>,
    simple_target_channel: Option<u8>,
    complex_mapping: Option<Vec<u8>>,
}

#[derive(Deserialize)]
struct ConfigLocaleRequest {
    locale: String,
}

#[derive(Deserialize)]
struct BrowseQuery {
    path: Option<String>,
    exts: Option<String>,
}

#[derive(Serialize)]
struct BrowseEntry {
    name: String,
    path: String,
    is_dir: bool,
    size: Option<u64>,
}

#[derive(Serialize)]
struct BrowseResponse {
    current_path: String,
    parent_path: Option<String>,
    entries: Vec<BrowseEntry>,
    /// Set when `entries` contains the synthetic list of Windows drive
    /// roots rather than directory contents. The web UI uses this to
    /// label the breadcrumb with a localized "Drives" rather than the
    /// internal sentinel path.
    is_drives_view: bool,
}

/// Sentinel `path` value the client posts back to request the synthetic
/// drives view. It's also returned as `parent_path` for any drive root so
/// the "Up" button gives Windows users a way to switch drives. (Only
/// referenced in `#[cfg(windows)]` code paths, but kept platform-agnostic
/// so the JS contract is identical everywhere.)
#[allow(dead_code)]
const DRIVES_SENTINEL: &str = "::drives";

/// On Windows, the parent of a drive root (e.g. `C:\`) is `None` and
/// would leave the user stuck on that drive. We return the drives sentinel
/// instead so the Up button takes them back to the drive list. On other
/// platforms there's no such concept; `/`'s parent really is `None`.
fn root_navigation_target() -> Option<String> {
    #[cfg(windows)]
    {
        Some(DRIVES_SENTINEL.to_string())
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// `Path::canonicalize` on Windows returns extended-length verbatim paths
/// (e.g. `\\?\C:\Users`). Strip the `\\?\` prefix for nicer display in
/// the breadcrumb and entry list. No-op everywhere else.
fn pretty_path(s: &str) -> String {
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        s.to_string()
    }
}

#[cfg(windows)]
fn list_drive_roots() -> Vec<PathBuf> {
    // Walk A..Z and keep the ones the OS reports as directories. This is
    // simpler than calling `GetLogicalDrives` directly and avoids pulling
    // in winapi just for this.
    let mut drives = Vec::new();
    for c in b'A'..=b'Z' {
        let drive = format!("{}:\\", c as char);
        let path = PathBuf::from(&drive);
        if path.is_dir() {
            drives.push(path);
        }
    }
    drives
}

#[cfg(windows)]
fn drives_browse_response() -> HttpResponse {
    let entries: Vec<BrowseEntry> = list_drive_roots()
        .into_iter()
        .map(|d| {
            // Use the full drive path (e.g. `C:\`) as both the visible name
            // and the navigable path so the next browse request lands on
            // that drive's root directory.
            let s = d.to_string_lossy().to_string();
            BrowseEntry {
                name: s.clone(),
                path: s,
                is_dir: true,
                size: None,
            }
        })
        .collect();
    HttpResponse::Ok().json(BrowseResponse {
        current_path: DRIVES_SENTINEL.to_string(),
        parent_path: None,
        entries,
        is_drives_view: true,
    })
}

#[derive(Deserialize)]
struct AddOrganRequest {
    path: String,
    name: Option<String>,
}

#[derive(Deserialize)]
struct RemoveOrganRequest {
    path: String,
}

// --- Config handlers ---

async fn get_config_state(data: web::Data<ApiData>) -> impl Responder {
    let cfg = require_config!(data);
    let s = cfg.lock().unwrap();
    let st = &s.state;

    let library = load_organ_library().unwrap_or_default();
    let organ_library: Vec<ConfigOrganLibraryEntry> = library
        .organs
        .iter()
        .map(|p: &OrganProfile| ConfigOrganLibraryEntry {
            name: p.name.clone(),
            path: p.path.to_string_lossy().to_string(),
        })
        .collect();

    let last_used_organ = st
        .settings
        .organ_file
        .as_ref()
        .map(|p| p.to_string_lossy().to_string());

    let resp = ConfigStateResponse {
        settings: st.settings.clone(),
        midi_file: st.midi_file.as_ref().map(|p| p.to_string_lossy().to_string()),
        available_audio_devices: st.available_audio_devices.clone(),
        selected_audio_device_name: st.selected_audio_device_name.clone(),
        available_sample_rates: st.available_sample_rates.clone(),
        available_output_counts: st.available_output_counts.clone(),
        available_ir_files: st
            .available_ir_files
            .iter()
            .map(|(name, path)| ConfigIrFileEntry {
                name: name.clone(),
                path: path.to_string_lossy().to_string(),
            })
            .collect(),
        system_midi_ports: st
            .system_midi_ports
            .iter()
            .map(|(_, name)| ConfigMidiPortEntry { name: name.clone() })
            .collect(),
        organ_library,
        last_used_organ,
        error_msg: st.error_msg.clone(),
    };
    HttpResponse::Ok().json(resp)
}

async fn config_set_audio_device(
    body: web::Json<ConfigAudioDeviceRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    let st = &mut s.state;

    if let Some(name) = body.name.clone() {
        if !st.available_audio_devices.contains(&name) {
            return HttpResponse::BadRequest().body("Unknown audio device");
        }
        st.selected_audio_device_name = Some(name);
    } else {
        st.selected_audio_device_name = None;
    }

    if let Ok(rates) = get_supported_sample_rates(st.selected_audio_device_name.clone()) {
        st.available_sample_rates = rates;
        if !st.available_sample_rates.contains(&st.settings.sample_rate) {
            if let Some(&first) = st.available_sample_rates.first() {
                st.settings.sample_rate = first;
            }
        }
    }
    st.refresh_output_counts();
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_set_sample_rate(
    body: web::Json<ConfigSampleRateRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    if !s.state.available_sample_rates.contains(&body.rate) {
        return HttpResponse::BadRequest().body("Unsupported sample rate for selected device");
    }
    s.state.settings.sample_rate = body.rate;
    s.state.refresh_output_counts();
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_set_outputs(
    body: web::Json<ConfigOutputsRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    if !s.state.available_output_counts.contains(&body.count) {
        return HttpResponse::BadRequest().body("The selected device has fewer outputs");
    }
    s.state.settings.output_channels = body.count;
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_set_ir_file(
    body: web::Json<ConfigIrFileRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    let st = &mut s.state;
    match &body.path {
        None => st.settings.ir_file = None,
        Some(p) => {
            let matched = st
                .available_ir_files
                .iter()
                .find(|(_, path)| path.to_string_lossy() == *p)
                .cloned();
            if let Some((_, path)) = matched {
                st.settings.ir_file = Some(path);
            } else {
                let path = PathBuf::from(p);
                if !path.exists() || !path.is_file() {
                    return HttpResponse::BadRequest().body("File not found");
                }
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_lowercase());
                let ok = matches!(ext.as_deref(), Some("wav") | Some("flac") | Some("mp3"));
                if !ok {
                    return HttpResponse::BadRequest().body("Unsupported IR file extension");
                }
                let name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Custom")
                    .to_string();
                if !st.available_ir_files.iter().any(|(_, p2)| p2 == &path) {
                    st.available_ir_files.push((name, path.clone()));
                }
                st.settings.ir_file = Some(path);
            }
        }
    }
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_set_organ(
    body: web::Json<ConfigOrganRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let cfg = require_config!(data);
    let library = match load_organ_library() {
        Ok(l) => l,
        Err(e) => return HttpResponse::InternalServerError().body(e.to_string()),
    };
    let profile = library
        .organs
        .iter()
        .find(|o| o.path.to_string_lossy() == body.path);
    let profile = match profile {
        Some(p) => p,
        None => return HttpResponse::NotFound().body("Organ not in library"),
    };

    let mut s = cfg.lock().unwrap();
    s.state.settings.organ_file = Some(profile.path.clone());
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_set_audio_settings(
    body: web::Json<ConfigAudioSettingsRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    let st = &mut s.state.settings;
    if let Some(v) = body.gain {
        st.gain = v.clamp(0.0, 1.0);
    }
    if let Some(v) = body.polyphony {
        st.polyphony = v.max(1);
    }
    if let Some(v) = body.reverb_mix {
        st.reverb_mix = v.clamp(0.0, 1.0);
    }
    if let Some(v) = body.audio_buffer_frames {
        st.audio_buffer_frames = v.clamp(32, 4096);
    }
    if let Some(v) = body.max_ram_gb {
        st.max_ram_gb = v.max(0.0);
    }
    if let Some(v) = body.precache {
        st.precache = v;
    }
    if let Some(v) = body.compress_precache {
        st.compress_precache = v;
    }
    if let Some(v) = body.convert_to_16bit {
        st.convert_to_16bit = v;
    }
    if let Some(v) = body.original_tuning {
        st.original_tuning = v;
    }
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_update_midi_device(
    body: web::Json<ConfigMidiDeviceUpdateRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    let dev = s
        .state
        .settings
        .midi_devices
        .iter_mut()
        .find(|d| d.name == body.name);
    let dev = match dev {
        Some(d) => d,
        None => {
            s.state.settings.midi_devices.push(MidiDeviceConfig {
                name: body.name.clone(),
                enabled: false,
                ..Default::default()
            });
            s.state.settings.midi_devices.last_mut().unwrap()
        }
    };

    if let Some(v) = body.enabled {
        dev.enabled = v;
    }
    if let Some(mode) = body.mapping_mode.as_deref() {
        match mode {
            "Simple" => dev.mapping_mode = MidiMappingMode::Simple,
            "Complex" => dev.mapping_mode = MidiMappingMode::Complex,
            _ => return HttpResponse::BadRequest().body("mapping_mode must be Simple or Complex"),
        }
    }
    if let Some(ch) = body.simple_target_channel {
        if ch > 15 {
            return HttpResponse::BadRequest().body("simple_target_channel must be 0..=15");
        }
        dev.simple_target_channel = ch;
    }
    if let Some(map) = &body.complex_mapping {
        if map.len() != 16 || map.iter().any(|&c| c > 15) {
            return HttpResponse::BadRequest()
                .body("complex_mapping must be a length-16 array with values 0..=15");
        }
        let mut arr = [0u8; 16];
        arr.copy_from_slice(map);
        dev.complex_mapping = arr;
    }
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_rescan_midi(data: web::Data<ApiData>) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    if let Err(e) = s.rescan_midi_ports() {
        return HttpResponse::InternalServerError().body(e.to_string());
    }
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_start(data: web::Data<ApiData>) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    if s.state.settings.organ_file.is_none() {
        return HttpResponse::BadRequest().body("No organ selected");
    }
    let rc = build_runtime_config(&s.state);
    s.web_start_request = Some(rc);
    s.revision = s.revision.wrapping_add(1);
    HttpResponse::Ok().json(serde_json::json!({"status": "starting"}))
}

async fn config_quit(data: web::Data<ApiData>) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    s.web_quit_request = true;
    s.revision = s.revision.wrapping_add(1);
    HttpResponse::Ok().json(serde_json::json!({"status": "quitting"}))
}

async fn config_set_locale(
    body: web::Json<ConfigLocaleRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    // Locale is a global setting, allowed in either mode for symmetry with
    // the play UI (which currently has no language picker but might later).
    let valid = crate::i18n_web::SUPPORTED_LANGUAGES
        .iter()
        .any(|(code, _, _)| *code == body.locale);
    if !valid {
        return HttpResponse::BadRequest().body("Unsupported locale");
    }
    rust_i18n::set_locale(&body.locale);
    log::info!("Locale switched to {}", body.locale);

    // Persist immediately. The configuration UI's regular save path also
    // includes `locale` when it exits, but we still write here so the
    // setting sticks if the user changes language in play mode (where
    // the config UI's save path never fires) or quits without going
    // through Start. Read-modify-write so we don't clobber other fields.
    let locale = body.locale.clone();
    if let Err(e) = config::change_settings(|settings| settings.locale = Some(locale)) {
        log::warn!("Failed to persist locale: {}", e);
    }

    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok", "locale": body.locale}))
}

async fn config_browse(query: web::Query<BrowseQuery>) -> impl Responder {
    let raw = query
        .path
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());

    // Windows-only: serve the synthetic drives view when the client sends
    // the sentinel path. (`::drives` isn't a valid filesystem path so it
    // can never collide with a real directory.)
    #[cfg(windows)]
    if raw == Some(DRIVES_SENTINEL) {
        return drives_browse_response();
    }

    let path: PathBuf = match raw {
        Some(p) => PathBuf::from(p),
        None => dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")),
    };

    let path = match path.canonicalize() {
        Ok(p) => p,
        Err(e) => {
            return HttpResponse::BadRequest().body(format!("Invalid path: {}", e));
        }
    };

    if !path.is_dir() {
        return HttpResponse::BadRequest().body("Path is not a directory");
    }

    let exts: Option<Vec<String>> = query.exts.as_deref().map(|s| {
        s.split(',')
            .map(|e| e.trim().trim_start_matches('.').to_lowercase())
            .filter(|e| !e.is_empty())
            .collect()
    });

    let mut entries: Vec<BrowseEntry> = Vec::new();
    let read = match std::fs::read_dir(&path) {
        Ok(rd) => rd,
        Err(e) => {
            return HttpResponse::InternalServerError()
                .body(format!("Failed to read directory: {}", e));
        }
    };

    for entry in read.flatten() {
        let entry_path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let metadata = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let is_dir = metadata.is_dir();
        if !is_dir {
            if let Some(ref filter_exts) = exts {
                let ext = entry_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_lowercase());
                let matches = ext.as_ref().is_some_and(|e| filter_exts.contains(e));
                if !matches {
                    continue;
                }
            }
        }
        entries.push(BrowseEntry {
            name,
            path: pretty_path(&entry_path.to_string_lossy()),
            is_dir,
            size: if is_dir { None } else { Some(metadata.len()) },
        });
    }

    entries.sort_by(|a, b| match (a.is_dir, b.is_dir) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    });

    // If the path has no parent (a drive root on Windows, `/` on Unix),
    // fall back to the platform-specific root navigation target — on
    // Windows that's the drives view, on Unix it's just None.
    let parent_path = path
        .parent()
        .map(|p| pretty_path(&p.to_string_lossy()))
        .filter(|s| !s.is_empty())
        .or_else(root_navigation_target);

    HttpResponse::Ok().json(BrowseResponse {
        current_path: pretty_path(&path.to_string_lossy()),
        parent_path,
        entries,
        is_drives_view: false,
    })
}

async fn config_add_organ(
    body: web::Json<AddOrganRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let path = PathBuf::from(&body.path);
    if !path.exists() || !path.is_file() {
        return HttpResponse::BadRequest().body("File not found");
    }
    let name = body.name.clone().filter(|s| !s.trim().is_empty());
    let added = update_organ_library(|library| {
        if library.find(&path).is_some() {
            return false;
        }
        let id = library.register(&path);
        if let (Some(name), Some(organ)) = (name, library.organs.iter_mut().find(|o| o.id == id)) {
            organ.name = name;
        }
        true
    });
    match added {
        Ok(true) => {}
        Ok(false) => return HttpResponse::Conflict().body("Organ already in library"),
        Err(e) => return HttpResponse::InternalServerError().body(e.to_string()),
    }
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_remove_organ(
    body: web::Json<RemoveOrganRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let path = PathBuf::from(&body.path);
    let removed = update_organ_library(|library| {
        let id = library.organs.iter().find(|o| o.path == path)?.id.clone();
        library.remove(&id);
        Some(())
    });
    match removed {
        Ok(Some(())) => {}
        Ok(None) => return HttpResponse::NotFound().body("Organ not found in library"),
        Err(e) => return HttpResponse::InternalServerError().body(e.to_string()),
    }
    // If we're in config mode and the removed organ was the selection,
    // clear it so the user has to make a fresh choice.
    if let Some(cfg) = get_config(&data) {
        let mut s = cfg.lock().unwrap();
        if s.state.settings.organ_file.as_ref() == Some(&path) {
            s.state.settings.organ_file = None;
        }
        s.revision = s.revision.wrapping_add(1);
    }
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

// --- WebSocket ---

/// Browsers let every website open a WebSocket to the organ, but they say which one
/// it was. Other programs don't send an origin.
fn is_own_page(req: &HttpRequest) -> bool {
    let header = |name: &str| req.headers().get(name).and_then(|v| v.to_str().ok());
    let Some(origin) = header("Origin") else {
        return true;
    };
    let origin_host = origin.split_once("://").map(|(_, host)| host);
    let hosts = [header("Host"), header("X-Forwarded-Host")];
    origin_host.is_some() && hosts.contains(&origin_host)
}

/// Keys are released if a client that holds them is silent for longer, e.g. because a tablet
/// has lost its network.
const KEYS_TIMEOUT: Duration = Duration::from_secs(3);

type Keys = BTreeSet<(u8, u8)>;

fn release_keys(data: &web::Data<ApiData>, held_keys: &mut Keys) {
    let held_keys = std::mem::take(held_keys);
    if held_keys.is_empty() {
        return;
    }
    if let Some(play) = get_play(data) {
        let mut state = play.app_state.lock().unwrap();
        if let Err(e) = state.change_keys(&held_keys, &Keys::new(), &play.audio_tx) {
            log::warn!("Could not release the keys of a web client: {:#}", e);
        }
    }
}

/// `held_keys` are those that the same client held before.
fn run_command(data: &web::Data<ApiData>, text: &str, held_keys: &mut Keys) -> anyhow::Result<()> {
    let command = serde_json::from_str(text)?;
    let play = get_play(data).context("No organ is loaded")?;
    let mut state = play.app_state.lock().unwrap();
    let tx = &play.audio_tx;
    match command {
        WsCommand::SetStop {
            index,
            active,
            channel,
        } => {
            anyhow::ensure!(index < state.organ.stops.len(), "Stop not found");
            match channel {
                Some(channel) => {
                    anyhow::ensure!(channel < 16, "Channel ID > 15");
                    state.set_stop_channel_state(index, channel, active, tx)
                }
                None => state.set_stop_active(index, active, tx),
            }
        }
        WsCommand::SetCoupler { id, active } => {
            let is_known = state.set_coupler_active(&id, active, tx)?;
            anyhow::ensure!(is_known, "Coupler not found");
            Ok(())
        }
        WsCommand::SetTremulant { id, active } => {
            let is_known = state.organ.tremulants.contains_key(&id);
            anyhow::ensure!(is_known, "Tremulant not found");
            state.set_tremulant_active(id, active, tx);
            Ok(())
        }
        WsCommand::SetEnclosure { id, position } => {
            let index = state.organ.find_enclosure(&id);
            state.set_enclosure_position(index.context("Enclosure not found")?, position, tx)
        }
        WsCommand::PressButton { button } => state.press_button(button, tx),
        WsCommand::PressControl { control } => {
            let control = state.resolve_control(control);
            state.press_control(control.context("Control not found")?, tx)
        }
        WsCommand::SetKeys { keys } => {
            let channels: Vec<u8> = state.organ.list_keyboards().map(|(c, _)| c).collect();
            let is_key = |&(channel, note): &(u8, u8)| channels.contains(&channel) && note < 128;
            anyhow::ensure!(keys.iter().all(is_key), "Key not found");
            let before = std::mem::replace(held_keys, keys);
            state.change_keys(&before, held_keys, tx)
        }
        WsCommand::PlayMidiFile => state.play_midi_file(&play.tui_tx),
        WsCommand::StopMidiFile => state.stop_midi_file(tx),
        WsCommand::SeekMidiFile { position } => state.seek_midi_file(position, tx),
        WsCommand::SkipMidiFile { seconds } => state.skip_midi_file(seconds, tx),
        WsCommand::Panic => state.stop_all_notes(tx),
    }
}

/// WebSocket endpoint that streams state-change hints to the connected
/// client. Each broadcast message is forwarded as a single JSON text frame.
/// Clients can send a `WsCommand` as a JSON text frame.
async fn ws_handler(
    req: HttpRequest,
    stream: web::Payload,
    data: web::Data<ApiData>,
) -> Result<HttpResponse, actix_web::Error> {
    if !is_own_page(&req) {
        return Ok(HttpResponse::Forbidden().body("Opened by another website"));
    }
    let (response, mut session, mut msg_stream) = actix_ws::handle(&req, stream)?;
    let mut rx = data.ws_tx.subscribe();
    let mut notes_rx = data.notes_tx.subscribe();
    // Keys can already be held
    notes_rx.mark_changed();
    // If a load is in flight, capture a snapshot to send right after Refetch
    // so the freshly-connected client sees the loading modal immediately.
    let initial_loading = {
        let ls = data.loading_state.lock().unwrap();
        if ls.active {
            Some(WsMessage::LoadingProgress {
                percent: ls.percent,
                message: ls.message.clone(),
            })
        } else {
            None
        }
    };

    actix_web::rt::spawn(async move {
        // Immediately tell this client to reload everything. This is the
        // authoritative signal: "the data behind the REST endpoints is
        // whatever the server has now." Sent on every new connection so
        // reconnect-after-mode-change refreshes the UI cleanly.
        if let Ok(json) = serde_json::to_string(&WsMessage::Refetch) {
            if session.text(json).await.is_err() {
                return;
            }
        }
        if let Some(msg) = initial_loading {
            if let Ok(json) = serde_json::to_string(&msg) {
                if session.text(json).await.is_err() {
                    return;
                }
            }
        }

        let mut held_keys = Keys::new();
        let mut last_command = tokio::time::Instant::now();
        loop {
            tokio::select! {
                () = tokio::time::sleep_until(last_command + KEYS_TIMEOUT), if !held_keys.is_empty() => {
                    release_keys(&data, &mut held_keys);
                }
                ws_msg = msg_stream.next() => match ws_msg {
                    Some(Ok(actix_ws::Message::Ping(b))) => {
                        if session.pong(&b).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(actix_ws::Message::Close(reason))) => {
                        let _ = session.close(reason).await;
                        break;
                    }
                    Some(Ok(actix_ws::Message::Text(text))) => {
                        last_command = tokio::time::Instant::now();
                        let answer = match run_command(&data, &text, &mut held_keys) {
                            Ok(()) => WsMessage::CommandDone,
                            Err(e) => {
                                log::warn!("WebSocket command failed: {:#}", e);
                                WsMessage::CommandFailed {
                                    reason: format!("{:#}", e),
                                }
                            }
                        };
                        if let Ok(json) = serde_json::to_string(&answer) {
                            if session.text(json).await.is_err() {
                                break;
                            }
                        }
                    }
                    Some(Err(_)) | None => break,
                    _ => {}
                },
                Ok(()) = notes_rx.changed() => {
                    let notes = notes_rx.borrow_and_update().clone();
                    if let Ok(json) = serde_json::to_string(&WsMessage::NotesChanged { notes }) {
                        if session.text(json).await.is_err() {
                            break;
                        }
                    }
                }
                bcast = rx.recv() => match bcast {
                    Ok(msg) => {
                        // Server lives across mode changes now, so we no
                        // longer treat ServerRestarting specially — the
                        // client just hides the loading modal on
                        // LoadingComplete or on a Refetch.
                        if let Ok(json) = serde_json::to_string(&msg) {
                            if session.text(json).await.is_err() {
                                break;
                            }
                        }
                    }
                    // This client has missed messages that carried state
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if let Ok(json) = serde_json::to_string(&WsMessage::Refetch) {
                            if session.text(json).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                },
            }
        }
        release_keys(&data, &mut held_keys);
    });

    Ok(response)
}

// --- Listen-address discovery ---

/// Returns the list of IP addresses the web UI can be reached at, with
/// loopback (127.0.0.1) first followed by the addresses of every up
/// network interface. Sorted so IPv4 comes before IPv6 within each group.
fn list_listen_addresses() -> Vec<std::net::IpAddr> {
    use std::net::{IpAddr, Ipv4Addr};
    let mut out: Vec<IpAddr> = vec![IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))];
    if let Ok(addrs) = local_ip_address::list_afinet_netifas() {
        let mut iface: Vec<IpAddr> = addrs
            .into_iter()
            .map(|(_name, ip)| ip)
            .filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
            .filter(|ip| match ip {
                // Drop link-local IPv6 (fe80::) — they need a scope id
                // and aren't useful for connecting to the web UI.
                IpAddr::V6(v6) => {
                    let s = v6.segments();
                    !(s[0] & 0xffc0 == 0xfe80)
                }
                IpAddr::V4(_) => true,
            })
            .collect();
        iface.sort_by_key(|ip| match ip {
            IpAddr::V4(_) => 0,
            IpAddr::V6(_) => 1,
        });
        iface.dedup();
        out.extend(iface);
    }
    out
}

/// Format an IP address for inclusion in a URL (wraps IPv6 in brackets).
fn format_host(ip: &std::net::IpAddr) -> String {
    match ip {
        std::net::IpAddr::V4(v4) => v4.to_string(),
        std::net::IpAddr::V6(v6) => format!("[{}]", v6),
    }
}

// --- Embedded Web UI ---

/// The whole web interface in one file, built from `web/` with `bun run build`.
const WEB_UI_HTML: &str = include_str!("../assets/web/index.html");

async fn web_ui_index() -> impl Responder {
    HttpResponse::Ok()
        .content_type("text/html; charset=utf-8")
        .body(WEB_UI_HTML)
}

// --- Server Launcher ---

/// Start the unified API server. The server lives for the entire program
/// lifetime; mode transitions are made by the caller writing into the
/// `mode` mutex (and broadcasting `Refetch` so connected web clients
/// re-discover the new mode).
pub fn start_api_server(
    mode: Arc<Mutex<Mode>>,
    loading_state: Arc<Mutex<LoadingState>>,
    ws_tx: broadcast::Sender<WsMessage>,
    notes_tx: HeldNotesSender,
    port: u16,
) -> ApiServerHandle {
    // Background ticker: detects MIDI-learn captures driven by external MIDI
    // input and broadcasts the transition to web clients. With the unified
    // long-lived server, the ticker also lives for the program lifetime —
    // when the server isn't in play mode it simply finds no app_state and
    // sleeps.
    let ticker_stop = Arc::new(AtomicBool::new(false));
    {
        let ticker_mode = Arc::clone(&mode);
        let ticker_ws = ws_tx.clone();
        let ticker_stop = ticker_stop.clone();
        std::thread::spawn(move || {
            while !ticker_stop.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(100));
                if ticker_stop.load(Ordering::Acquire) {
                    break;
                }
                // Pull a clone of the current play app_state if any, then
                // drop the mode guard before locking app_state so we don't
                // hold both locks at once.
                let app_state = {
                    let mode = ticker_mode.lock().unwrap();
                    match &*mode {
                        Mode::Play(ctx) => Some(Arc::clone(&ctx.app_state)),
                        _ => None,
                    }
                };
                let Some(app_state) = app_state else { continue };
                let resp_opt = {
                    let mut state = app_state.lock().unwrap();
                    state.expire_control_learning();
                    if state.web_learn_session.is_some() {
                        tick_learn_session(&mut state)
                    } else {
                        None
                    }
                };
                if let Some(resp) = resp_opt {
                    let _ = ticker_ws.send(WsMessage::MidiLearn {
                        state: resp.state,
                        target_name: resp.target_name,
                        event_description: resp.event_description,
                    });
                }
            }
            log::info!("[ApiTicker] Stop signal received. Exiting.");
        });
    }

    // Create a channel to send the ServerHandle from the background thread back to here
    let (tx, rx) = mpsc::channel();

    std::thread::spawn(move || {
        let sys = actix_web::rt::System::new();

        let server_data = web::Data::new(ApiData {
            mode,
            loading_state,
            ws_tx,
            notes_tx,
        });

        let openapi = ApiDoc::openapi();

        let server = HttpServer::new(move || {
            App::new()
                .app_data(server_data.clone())
                .service(
                    SwaggerUi::new("/swagger-ui/{_:.*}")
                        .url("/api-docs/openapi.json", openapi.clone()),
                )
                .route("/", web::get().to(index))
                // Embedded Web UI
                .route("/ui", web::get().to(web_ui_index))
                .route("/ui/", web::get().to(web_ui_index))
                // Mode discovery
                .route("/mode", web::get().to(get_mode))
                .route("/i18n", web::get().to(i18n))
                // Live updates
                .route("/ws", web::get().to(ws_handler))
                // General
                .route("/organ", web::get().to(get_organ_info))
                .route("/organs", web::get().to(get_organ_library))
                .route("/organs/load", web::post().to(load_organ))
                .route("/panic", web::post().to(panic))
                // Stops
                .route("/stops", web::get().to(get_stops))
                .route("/stops/{stop_id}", web::post().to(update_stop))
                .route(
                    "/stops/{stop_id}/channels/{channel_id}",
                    web::post().to(update_stop_channel),
                )
                // Combinations
                .route("/presets", web::get().to(get_presets))
                .route("/presets/{slot_id}/load", web::post().to(load_preset))
                .route("/presets/{slot_id}/save", web::post().to(save_preset))
                .route("/combinations", web::get().to(get_combinations))
                .route("/buttons/press", web::post().to(press_button))
                .route("/concerts", web::get().to(get_concerts))
                .route("/concerts", web::post().to(add_concert))
                .route("/concerts/{concert_id}", web::post().to(change_concert))
                .route("/concerts/{concert_id}", web::delete().to(remove_concert))
                .route(
                    "/concerts/{concert_id}/start",
                    web::post().to(start_concert),
                )
                .route("/concert-place", web::post().to(go_to_section))
                .route("/concert-place", web::delete().to(end_concert))
                .route("/pieces", web::post().to(add_piece))
                .route("/pieces/{piece_id}", web::post().to(change_piece))
                .route("/pieces/{piece_id}", web::delete().to(remove_piece))
                .route("/combinations/generals", web::post().to(set_general_count))
                .route(
                    "/combinations/divisionals/{keyboard}",
                    web::post().to(set_divisional_count),
                )
                .route("/combinations/{number}", web::post().to(rename_combination))
                .route(
                    "/combinations/{number}",
                    web::delete().to(delete_combination),
                )
                // Audio
                .route("/audio/settings", web::get().to(get_audio_settings))
                .route("/audio/gain", web::post().to(set_gain))
                .route(
                    "/audio/microphones/reset",
                    web::post().to(reset_microphones),
                )
                .route("/audio/microphones/{id}", web::post().to(change_microphone))
                .route("/audio/outputs/{pair}/test", web::post().to(test_outputs))
                .route("/audio/polyphony", web::post().to(set_polyphony))
                .route("/audio/reverbs", web::get().to(get_reverbs))
                .route("/audio/reverbs/select", web::post().to(set_reverb))
                .route("/audio/reverbs/mix", web::post().to(set_reverb_mix))
                // Recording
                .route("/record/midi", web::post().to(start_stop_midi_recording))
                .route("/record/audio", web::post().to(start_stop_audio_recording))
                .route("/record/format", web::post().to(choose_recording_format))
                .route("/recordings", web::get().to(get_recordings))
                .route("/recordings/{name}", web::get().to(download_recording))
                .route("/recordings/{name}", web::post().to(rename_recording))
                .route("/recordings/{name}", web::delete().to(delete_recording))
                // Tremulants
                .route("/enclosures", web::get().to(get_enclosures))
                .route("/midi-file", web::get().to(get_midi_file))
                .route("/midi-file", web::post().to(open_midi_file))
                .route("/midi-file/close", web::post().to(close_midi_file))
                .route("/midi-file/play", web::post().to(play_midi_file))
                .route("/midi-file/stop", web::post().to(stop_midi_file))
                .route("/midi-file/seek", web::post().to(seek_midi_file))
                .route("/midi-file/skip", web::post().to(skip_midi_file))
                .route(
                    "/midi-file/channels/{channel}",
                    web::post().to(set_midi_file_channel),
                )
                .route("/enclosures/{enclosure_id}", web::post().to(set_enclosure))
                .route("/pedals", web::post().to(add_pedal))
                // Before the one with an ID, which would match, too
                .route("/pedals/order", web::post().to(set_pedal_order))
                .route("/pedals/{pedal_id}", web::post().to(change_pedal))
                .route("/pedals/{pedal_id}", web::delete().to(remove_pedal))
                .route(
                    "/pedals/{pedal_id}/steps/{step}",
                    web::post().to(change_step),
                )
                .route(
                    "/pedals/{pedal_id}/steps/{step}/take",
                    web::post().to(take_step),
                )
                .route("/pedals/{pedal_id}/fill", web::post().to(fill_steps))
                .route("/pedals/{pedal_id}/reset", web::post().to(reset_steps))
                .route(
                    "/midi-bindings/enclosure/{enclosure_id}",
                    web::delete().to(clear_enclosure_binding),
                )
                .route("/couplers", web::get().to(get_couplers))
                .route("/couplers/{coupler_id}", web::post().to(set_coupler))
                .route("/tremulants", web::get().to(get_tremulants))
                .route("/tremulants/{trem_id}", web::post().to(set_tremulant))
                // MIDI Learn (web flow)
                .route("/midi-learn", web::get().to(midi_learn_status))
                .route("/midi-learn/start", web::post().to(midi_learn_start))
                .route("/midi-learn/cancel", web::post().to(midi_learn_cancel))
                .route(
                    "/midi-bindings/stop/{stop_index}/{channel}",
                    web::delete().to(clear_stop_binding),
                )
                .route(
                    "/midi-bindings/tremulant/{trem_id}",
                    web::delete().to(clear_tremulant_binding),
                )
                .route(
                    "/midi-bindings/button",
                    web::delete().to(clear_button_binding),
                )
                .route(
                    "/midi-bindings/keyboard/{channel}",
                    web::delete().to(clear_keyboard_binding),
                )
                .route("/controls", web::get().to(get_controls))
                .route("/controls", web::delete().to(clear_control))
                .route("/controls/press", web::post().to(press_control))
                .route("/controls/learn", web::post().to(learn_control))
                .route("/controls/learn/key", web::post().to(learn_control_key))
                .route("/controls/learn/confirm", web::post().to(confirm_control))
                .route("/controls/learn/cancel", web::post().to(cancel_control))
                .route("/keyboards", web::get().to(get_keyboards))
                .route("/keyboards", web::post().to(add_manual))
                // Before the one with a channel, which would match, too
                .route("/keyboards/order", web::post().to(set_manual_order))
                .route("/keyboards/{channel}", web::post().to(change_manual))
                .route("/keyboards/{channel}", web::delete().to(remove_manual))
                // Config-mode routes (return 503 outside config mode)
                .route("/config", web::get().to(get_config_state))
                .route("/config/audio-device", web::post().to(config_set_audio_device))
                .route("/config/sample-rate", web::post().to(config_set_sample_rate))
                .route("/config/outputs", web::post().to(config_set_outputs))
                .route("/config/ir-file", web::post().to(config_set_ir_file))
                .route("/config/organ", web::post().to(config_set_organ))
                .route(
                    "/config/audio-settings",
                    web::post().to(config_set_audio_settings),
                )
                .route(
                    "/config/midi-device",
                    web::post().to(config_update_midi_device),
                )
                .route("/config/midi/rescan", web::post().to(config_rescan_midi))
                .route("/config/start", web::post().to(config_start))
                .route("/config/quit", web::post().to(config_quit))
                .route("/config/locale", web::post().to(config_set_locale))
                .route("/config/browse", web::get().to(config_browse))
                .route(
                    "/config/library/add-organ",
                    web::post().to(config_add_organ),
                )
                .route(
                    "/config/library/remove-organ",
                    web::post().to(config_remove_organ),
                )
        })
        .bind(("0.0.0.0", port));

        match server {
            Ok(bound_server) => {
                let addrs = list_listen_addresses();
                println!("REST API server listening on port {}.", port);
                println!("Web UI available at:");
                for addr in &addrs {
                    println!("  http://{}:{}/ui/", format_host(addr), port);
                }
                println!("Swagger UI available at:");
                for addr in &addrs {
                    println!("  http://{}:{}/swagger-ui/", format_host(addr), port);
                }
                let server = bound_server.run();
                let handle = server.handle();
                let _ = tx.send(handle);
                if let Err(e) = sys.block_on(server) {
                    eprintln!("API Server Error: {}", e);
                }
            }
            Err(e) => eprintln!("Failed to bind API server to port {}: {}", port, e),
        }
    });
    // Wait for the server to start up and give us the handle
    let handle = rx
        .recv()
        .expect("Failed to start API server or receive handle");

    ApiServerHandle {
        handle,
        ticker_stop,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use actix_web::test::TestRequest;

    #[test]
    fn other_websites_cannot_control_the_organ() {
        let is_allowed = |headers: &[(&'static str, &'static str)]| {
            let request = TestRequest::default();
            let request = headers.iter().fold(request, |r, h| r.insert_header(*h));
            is_own_page(&request.to_http_request())
        };
        let host = ("Host", "organ:8080");
        assert!(is_allowed(&[host, ("Origin", "http://organ:8080")]));
        assert!(is_allowed(&[host]));
        assert!(!is_allowed(&[host, ("Origin", "https://example.com")]));
        assert!(!is_allowed(&[host, ("Origin", "null")]));
        assert!(!is_allowed(&[host, ("Origin", "http://organ:3000")]));
        let proxied = [
            ("Host", "localhost:8080"),
            ("X-Forwarded-Host", "organ.example"),
            ("Origin", "https://organ.example"),
        ];
        assert!(is_allowed(&proxied));
    }
}
