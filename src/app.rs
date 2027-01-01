use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::Instant;

use crate::{
    control_learning::LearningState, midi_control::Control, recordings::RecordingFormat,
};

/// Change hints broadcast to connected web clients. The server sends a hint
/// and the client refetches the relevant REST endpoint, unless the message
/// carries the new state itself. The REST API stays authoritative.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum WsMessage {
    /// Carries the new state, so that clients don't need to fetch it. Stops
    /// that aren't listed are off.
    StopsChanged {
        active_channels: BTreeMap<usize, BTreeSet<u8>>, // Keyed by stop index
    },
    CouplersChanged {
        active: BTreeSet<String>, // IDs of the couplers that are on
    },
    EnclosureChanged {
        id: String,
        position: u8, // 0 is closed, 127 open
    },
    /// Another MIDI file or other keyboards for its channels
    MidiFileChanged,
    /// The keys that are held, by the channel of their keyboard. Keyboards that aren't
    /// listed have none.
    NotesChanged {
        notes: BTreeMap<u8, BTreeSet<u8>>,
    },
    /// Whether the MIDI file is played, and where, in seconds
    MidiFileProgress {
        is_playing: bool,
        position: u32,
        duration: u32,
    },
    /// Answers a client whose command was executed, so that it can tell a dead connection
    CommandDone,
    /// Answers a client whose command failed
    CommandFailed {
        reason: String,
    },
    /// A recording couldn't start or couldn't be saved
    RecordingFailed {
        reason: String,
    },
    /// The chosen reverb file can't be used, so there is no reverb
    ReverbFailed {
        reason: String,
    },
    /// Combinations, their buttons or what is typed
    CombinationsChanged,
    TremulantsChanged,
    ConcertsChanged,
    KeyboardsChanged,
    AudioChanged,
    /// Files were added to the reverb folder or removed
    ReverbsChanged,
    /// A recording was saved or deleted
    RecordingsChanged,
    /// A recording has ended. No name if nothing was played.
    RecordingDone {
        name: Option<String>,
    },
    /// Instructs the web client to reload all state. Pushed by the server
    /// to every newly-connected WebSocket and on every mode change.
    Refetch,
    MidiLearn {
        state: String,
        target_name: Option<String>,
        event_description: Option<String>,
    },
    /// What the MIDI events and keys press
    ControlsChanged,
    /// How far learning an input for a control is
    ControlLearning {
        control: Control,
        state: LearningState,
        input: Option<String>,
        /// What the input is used for already, or why it can't be used
        detail: Option<String>,
    },
    /// Periodic update from the organ-loading thread, mirroring the local
    /// progress bar. Web clients connected to the (single, long-lived)
    /// API server see this and open a loading modal.
    LoadingProgress {
        /// Progress in the 0.0..=1.0 range.
        percent: f32,
        /// Human-readable, already-localized status line (e.g. "Loading
        /// samples into RAM"). The web UI displays this verbatim.
        message: String,
    },
    /// Sent once at the end of an organ load. The web UI uses this as the
    /// authoritative signal to close the loading modal — relying on a
    /// final `LoadingProgress { percent: 1.0 }` is racy because the loader
    /// doesn't guarantee a 100% event before exiting.
    LoadingComplete,
}

/// Snapshot of the most recent organ-loading progress. Lives for the entire
/// program lifetime; the API server's WebSocket handler reads it on every
/// new connection so a freshly-connected client immediately learns whether
/// a load is in flight (and at what percentage).
#[derive(Debug, Clone, Default)]
pub struct LoadingState {
    pub active: bool,
    pub percent: f32,
    pub message: String,
}

/// Messages sent from the TUI and MIDI threads to the Audio thread.
#[derive(Debug)]
pub enum AppMessage {
    /// MIDI Note On event. (key, velocity, stop name)
    NoteOn(u8, u8, String),
    /// MIDI Note Off event. (key, stop name)
    NoteOff(u8, String),
    /// A command to stop all currently playing notes.
    AllNotesOff,
    /// Set the reverb impulse response file path, or no reverb.
    SetReverbIr(Option<PathBuf>),
    /// Set the reverb wet/dry mix.
    SetReverbWetDry(f32),
    SetGain(f32),
    SetPolyphony(usize),
    /// Activate or Deactivate a specific Tremulant (ID, Active)
    SetTremulantActive(String, bool),
    /// Volume of the ranks behind a swell pedal (index of the enclosure, volume)
    SetEnclosureVolume(usize, f32),
    /// Volume of the ranks that some microphones recorded (index of the microphones, volume)
    SetMicrophoneVolume(usize, f32),
    /// The pair of outputs for these ranks (index of the microphones, index of the pair)
    SetMicrophonePair(usize, usize),
    /// Play a sound on a pair of outputs, to find its speakers
    TestOutputPair(usize),
    StartAudioRecording(RecordingFormat),
    StopAudioRecording,
    StartMidiRecording,
    StopMidiRecording,
    /// TUI quit event.
    Quit,
}

#[allow(dead_code)]
#[derive(Debug, PartialEq, Clone)]
pub enum MainLoopAction {
    Continue,
    Exit,
    ReloadOrgan { file: PathBuf },
}

/// Messages sent from other threads (like MIDI) to the TUI thread.
#[derive(Debug, Clone)]
pub enum TuiMessage {
    /// A formatted string for the MIDI log.
    MidiLog(String),
    /// An error message to display.
    Error(String),
    /// A recording is complete. (path)
    RecordingSaved(PathBuf),
    /// No key was pressed during a MIDI recording, so there is no file
    NothingRecorded,
    /// An audio recording couldn't start
    AudioRecordingFailed(String),
    /// A recording couldn't be saved
    RecordingFailed(String),
    /// The chosen reverb file can't be used. (path, reason)
    ReverbFailed(PathBuf, String),
    /// Triggered whenever a buffer underrun occurs.
    AudioUnderrun,
    ActiveVoicesUpdate(usize),
    CpuLoadUpdate(f32),
    /// Messages for Piano Roll
    TuiNoteOn(u8, u8, Instant),
    TuiNoteOff(u8, u8, Instant),
    TuiAllNotesOff,
    /// --- Midi events to TUI---
    /// (note, velocity, channel, channel for learned controls)
    MidiNoteOn(u8, u8, u8, u8),
    /// (note, channel, channel for learned controls)
    MidiNoteOff(u8, u8, u8),
    /// (channel)
    MidiChannelNotesOff(u8),
    /// Notes of a MIDI file, which never press a learned button. (note, velocity, channel)
    FileNoteOn(u8, u8, u8),
    /// (note, channel)
    FileNoteOff(u8, u8),
    MidiPlaybackFinished,
    MidiProgress(f32, u32, u32),
    /// Takes the positions to jump to, in seconds
    MidiSeekChannel(Sender<u32>),
    MidiSysEx(Vec<u8>),
    /// A control change that isn't a note or an assigned pedal. (controller, value, channel for
    /// learned controls)
    MidiController(u8, u8, u8),
    /// (program, channel for learned controls)
    MidiProgram(u8, u8),
    /// An assigned swell pedal was moved. (index of the enclosure, position)
    MidiEnclosure(usize, u8),
    ForceClose,
}

/// Holds information about a currently playing note.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ActiveNote {
    /// The MIDI note number.
    pub note: u8,
    /// When the note-on was received.
    pub start_time: Instant,
    /// The stop this note is playing on.
    pub stop_index: usize,
    /// The rank this note is playing on.
    pub rank_id: String,
    pub voice_id: u64,
}

pub const PIPES: &str = r"
                   ███                   
        ▐          ███          ▌        
      ▐ ▐          ███          ▌ ▌      
      ▐ ▐      ▐█▋ ███ ▐█▋      ▌ ▌      
    ▐ ▐ ▐      ▐█▋ ███ ▐█▋      ▌ ▌ ▌    
    ▐ ▐ ▐  ▐█▋ ▐█▋ ███ ▐█▋ ▐█▋  ▌ ▌ ▌    
  ▐ ▐ ▐ ▐  ▐█▋ ▐█▋ ███ ▐█▋ ▐█▋  ▌ ▌ ▌ ▌  
  ▐ ▐ ▐ ▐  ▐█▋ ▐█▋ ███ ▐█▋ ▐█▋  ▌ ▌ ▌ ▌  
▐ ▐ ▐ ▐ ▐  ▐▅▋ ▐▄▋ ▐▄▋ ▐▄▋ ▐▄▋  ▌ ▌ ▌ ▌ ▌
▐ ▐ ▐ ▐ ▐   ▀   ▀   █   ▀   ▀   ▌ ▌ ▌ ▌ ▌
▐███████████████████████████████████████▌
                  ▀▀▀▀▀                  ";

pub const LOGO: &str = r"██████╗ ██╗   ██╗███████╗████████╗██╗   ██╗    ██████╗ ██╗██████╗ ███████╗███████╗
██╔══██╗██║   ██║██╔════╝╚══██╔══╝╚██╗ ██╔╝    ██╔══██╗██║██╔══██╗██╔════╝██╔════╝
██████╔╝██║   ██║███████╗   ██║    ╚████╔╝     ██████╔╝██║██████╔╝█████╗  ███████╗
██╔══██╗██║   ██║╚════██║   ██║     ╚██╔╝      ██╔═══╝ ██║██╔═══╝ ██╔══╝  ╚════██║
██║  ██║╚██████╔╝███████║   ██║      ██║       ██║     ██║██║     ███████╗███████║
╚═╝  ╚═╝ ╚═════╝ ╚══════╝   ╚═╝      ╚═╝       ╚═╝     ╚═╝╚═╝     ╚══════╝╚══════╝
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_message_carries_the_active_channels() {
        let message = WsMessage::StopsChanged {
            active_channels: BTreeMap::from([(3, BTreeSet::from([1, 0]))]),
        };
        assert_eq!(
            serde_json::to_string(&message).unwrap(),
            r#"{"type":"StopsChanged","active_channels":{"3":[0,1]}}"#
        );
    }
}
