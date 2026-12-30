use anyhow::Result;
use midly::{
    Format, Header, MetaMessage, MidiMessage as MidlyMidiMessage, Smf, Timing, TrackEvent,
    TrackEventKind, num::*,
};
use std::path::PathBuf;
use std::time::Instant;

use crate::midi_file::RECORDING_MARK;
use crate::recordings::create_recording_path;

pub struct MidiRecorder {
    track: Vec<TrackEvent<'static>>,
    last_event_time: Instant,
    organ_name: String,
}

impl MidiRecorder {
    pub fn new(organ_name: String) -> Self {
        Self {
            track: Vec::new(),
            last_event_time: Instant::now(),
            organ_name,
        }
    }

    pub fn record(&mut self, channel: u8, status_byte: u8, param1: u8, param2: u8) {
        let now = Instant::now();
        let delta_micros = now.duration_since(self.last_event_time).as_micros() as u32;
        self.last_event_time = now;

        // Convert micros to MIDI ticks (approximate).
        // 120 BPM = 500,000 micros/beat. 480 ticks/beat.
        // Factor = 480 / 500,000 = 0.00096
        let delta_ticks = (delta_micros as f32 * 0.00096) as u32;

        // midly types require specific wrappers
        let u4_channel = u4::from(channel & 0x0F);
        let u7_p1 = u7::from(param1 & 0x7F);
        let u7_p2 = u7::from(param2 & 0x7F);

        let kind = match status_byte & 0xF0 {
            0x90 => Some(TrackEventKind::Midi {
                channel: u4_channel,
                message: MidlyMidiMessage::NoteOn {
                    key: u7_p1,
                    vel: u7_p2,
                },
            }),
            0x80 => Some(TrackEventKind::Midi {
                channel: u4_channel,
                message: MidlyMidiMessage::NoteOff {
                    key: u7_p1,
                    vel: u7_p2,
                },
            }),
            0xB0 => Some(TrackEventKind::Midi {
                channel: u4_channel,
                message: MidlyMidiMessage::Controller {
                    controller: u7_p1,
                    value: u7_p2,
                },
            }),
            _ => None,
        };

        if let Some(kind) = kind {
            self.track.push(TrackEvent {
                delta: u28::from(delta_ticks), // Wrap delta time in u28
                kind,
            });
        }
    }

    pub fn create_file(&self) -> Smf<'static> {
        // Use Format::SingleTrack (Type 0 MIDI file)
        // Wrap timing (480) in u15
        let header = Header::new(Format::SingleTrack, Timing::Metrical(u15::from(480)));

        let mut smf = Smf::new(header);

        let mut track = vec![TrackEvent {
            delta: u28::from(0),
            kind: TrackEventKind::Meta(MetaMessage::Text(RECORDING_MARK)),
        }];
        track.extend_from_slice(&self.track);
        // Smf expects a Vec of tracks. Since Format is SingleTrack, we push one track.
        smf.tracks.push(track);
        smf
    }

    /// Whether no key was pressed. Pedals alone make no sound.
    pub fn is_empty(&self) -> bool {
        !self.track.iter().any(|event| {
            matches!(
                event.kind,
                TrackEventKind::Midi {
                    message: MidlyMidiMessage::NoteOn { vel, .. },
                    ..
                } if vel > 0
            )
        })
    }

    pub fn save(&self) -> Result<PathBuf> {
        let path = create_recording_path(&self.organ_name, "_virtual.mid")?;
        self.create_file().save(&path)?;

        log::info!("Saved MIDI file to {:?}", path);
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_without_a_pressed_key_is_empty() {
        let mut recorder = MidiRecorder::new("Test".to_string());
        recorder.record(1, 0xB0, 11, 64);
        recorder.record(1, 0x80, 60, 0);
        recorder.record(1, 0x90, 60, 0);
        assert!(recorder.is_empty());
        recorder.record(1, 0x90, 60, 100);
        assert!(!recorder.is_empty());
    }
}
