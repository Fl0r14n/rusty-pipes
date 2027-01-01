use anyhow::Result;
use midir::{MidiInput, MidiInputPort, MidiOutput, MidiOutputConnection};
use midly::{MetaMessage, MidiMessage as MidlyMidiMessage, Smf, TrackEventKind};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::app::TuiMessage;
use crate::config::{MidiDeviceConfig, MidiMappingMode, stable_midi_name};
use crate::midi_file::{SharedFileRoutes, SoundingFileNotes};
use crate::midi_keyboards::SharedKeyboardRouter;
use crate::midi_recorder::MidiRecorder;

/// Returns a list of all available MIDI input device names.
pub fn get_midi_device_names() -> Result<Vec<String>> {
    let midi_in = MidiInput::new("rusty-pipes-lister")?;
    let mut names = Vec::new();
    for port in midi_in.ports() {
        names.push(midi_in.port_name(&port)?);
    }
    Ok(names)
}

/// Converts a MIDI note number to its name (e.g., 60 -> "C4").
pub fn midi_note_to_name(note: u8) -> String {
    const NOTES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let octave = (note / 12).saturating_sub(1); // MIDI note 0 is C-1
    let note_name = NOTES[(note % 12) as usize];
    format!("{}{}", note_name, octave)
}

/// The keys currently held on one MIDI device, as (channel sent by the device, note),
/// with the internal channel they play. A key has to be released on that channel, even
/// if its keyboard was assigned to another one in the meantime.
pub type HeldNotes = Arc<Mutex<HashMap<(u8, u8), u8>>>;

/// Connects to a specific MIDI port with a specific configuration.
/// `held_notes` always contains the keys that are down on this device.
pub fn connect_to_midi(
    midi_input: MidiInput,
    port: &MidiInputPort,
    device_name: &str,
    tui_tx: &Sender<TuiMessage>,
    config: MidiDeviceConfig,
    shared_recorder: Arc<Mutex<Option<MidiRecorder>>>,
    held_notes: HeldNotes,
    keyboard_router: SharedKeyboardRouter,
) -> Result<midir::MidiInputConnection<()>> {
    let tx_clone = tui_tx.clone();
    let stable_name = stable_midi_name(device_name).to_string();

    midi_input
        .connect(
            port,
            device_name,
            move |_, message, _| {
                process_live_midi_message(
                    message,
                    &tx_clone,
                    &config,
                    &stable_name,
                    &shared_recorder,
                    &held_notes,
                    &keyboard_router,
                );
            },
            (),
        )
        .map_err(|e| anyhow::anyhow!("Failed to connect to MIDI device {}: {}", device_name, e))
}

/// Processes raw MIDI bytes, applies channel mapping, and sends events to the App.
fn process_live_midi_message(
    message: &[u8],
    tui_tx: &Sender<TuiMessage>,
    config: &MidiDeviceConfig,
    device_name: &str,
    shared_recorder: &Arc<Mutex<Option<MidiRecorder>>>,
    held_notes: &HeldNotes,
    keyboard_router: &SharedKeyboardRouter,
) {
    let Some(&status) = message.first() else {
        return;
    };
    let is_program = status & 0xF0 == 0xC0;
    if message.len() < if is_program { 2 } else { 3 } {
        return;
    }

    // Ignore system real-time messages (0xF8-0xFF)
    if status >= 0xF8 {
        return;
    }

    if status == 0xF0 {
        let _ = tui_tx.send(TuiMessage::MidiSysEx(message.to_vec()));
        return;
    }

    let raw_channel = status & 0x0F;
    let msg_type = status & 0xF0;

    // --- APPLY MAPPING ---
    let mut default_channel = None;
    let mut is_pedal = false;
    let assigned_channel = keyboard_router.lock().ok().and_then(|mut router| {
        default_channel = router.get_default_channel();
        if msg_type == 0x90 && message[2] > 0 {
            router.key_pressed(device_name, raw_channel);
        }
        if msg_type == 0xB0 {
            is_pedal = router.is_fine_half(device_name, raw_channel, message[1]);
            if let Some(index) = router.pedal_moved(device_name, raw_channel, message[1]) {
                let _ = tui_tx.send(TuiMessage::MidiEnclosure(index, message[2]));
                is_pedal = true;
            }
        }
        router.get_channel(device_name, raw_channel)
    });
    // Keyboards that aren't assigned use the mapping of their device
    let control_channel = assigned_channel.unwrap_or_else(|| match config.mapping_mode {
        MidiMappingMode::Simple => config.simple_target_channel,
        MidiMappingMode::Complex => {
            // Safety check for array bounds (0-15)
            config
                .complex_mapping
                .get(raw_channel as usize)
                .cloned()
                .unwrap_or(raw_channel)
        }
    });
    if is_program {
        let _ = tui_tx.send(TuiMessage::MidiProgram(message[1], control_channel));
        return;
    }
    if msg_type == 0xB0 && !is_pedal && can_be_button(message[1]) {
        let (controller, value) = (message[1], message[2]);
        let message = TuiMessage::MidiController(controller, value, control_channel);
        let _ = tui_tx.send(message);
    }
    // Channel 1 is the preset, not a choice. Learned controls keep the mapped channel.
    let is_preset =
        config.mapping_mode == MidiMappingMode::Simple && config.simple_target_channel == 0;
    let target_channel = match default_channel {
        Some(channel) if assigned_channel.is_none() && is_preset => channel,
        _ => control_channel,
    };

    let channels = track_held_notes(
        held_notes,
        msg_type,
        raw_channel,
        target_channel,
        message[1],
        message[2],
    );

    for channel in channels {
        if let Ok(mut recorder_guard) = shared_recorder.lock() {
            if let Some(recorder) = recorder_guard.as_mut() {
                // Record using the MAPPED channel, not the raw_channel
                recorder.record(channel, status, message[1], message[2]);
            }
        }

        // Reconstruct the status byte with the new channel
        let new_status = msg_type | (channel & 0x0F);

        // Create new message buffer
        let mut mapped_message = Vec::with_capacity(message.len());
        mapped_message.push(new_status);
        mapped_message.extend_from_slice(&message[1..]);

        // Pass to the parser
        let control_channel = if channel == target_channel {
            control_channel
        } else {
            channel
        };
        parse_and_send(
            &mapped_message,
            tui_tx,
            raw_channel,
            channel,
            control_channel,
        );
    }
}

/// Some controllers only belong to other messages: the bank before a program, the exact
/// velocity before a note, the numbers of parameters, and the channel modes.
fn can_be_button(controller: u8) -> bool {
    !matches!(controller, 0 | 6 | 32 | 38 | 88 | 96..=101 | 120..)
}

/// Updates the held keys and returns the internal channels the message is for.
/// That's `target_channel`, except for keys pressed before their keyboard was
/// assigned to it.
fn track_held_notes(
    held_notes: &HeldNotes,
    msg_type: u8,
    raw_channel: u8,
    target_channel: u8,
    data1: u8,
    data2: u8,
) -> Vec<u8> {
    let mut channels = vec![target_channel];
    let Ok(mut held) = held_notes.lock() else {
        return channels;
    };
    match (msg_type, data1, data2) {
        (0x90, note, velocity) if velocity > 0 => {
            held.insert((raw_channel, note), target_channel);
        }
        (0x80 | 0x90, note, _) => {
            if let Some(channel) = held.remove(&(raw_channel, note)) {
                channels = vec![channel];
            }
        }
        // All Notes Off
        (0xB0, 123, _) => held.retain(|&(held_channel, _), channel| {
            if held_channel == raw_channel && !channels.contains(channel) {
                channels.push(*channel);
            }
            held_channel != raw_channel
        }),
        _ => {}
    }
    channels
}

/// Parses the (mapped) message and sends TUI/Audio events. The log shows the channel
/// that the device sent.
/// Notes are played on `channel`, and matched with learned controls on `control_channel`.
fn parse_and_send(
    message: &[u8],
    tui_tx: &Sender<TuiMessage>,
    raw_channel: u8,
    channel: u8,
    control_channel: u8,
) {
    let now = Instant::now();
    let status = message[0];

    match status & 0xF0 {
        0x90 => {
            // Note On
            let note = message[1];
            let velocity = message[2];
            if velocity > 0 {
                let note_name = midi_note_to_name(note);
                let log_msg = format!(
                    "Note On: {} (Ch {}, Vel {})",
                    note_name,
                    raw_channel + 1,
                    velocity
                );
                let _ = tui_tx.send(TuiMessage::MidiLog(log_msg));
                let _ = tui_tx.send(TuiMessage::MidiNoteOn(
                    note,
                    velocity,
                    channel,
                    control_channel,
                ));
                let _ = tui_tx.send(TuiMessage::TuiNoteOn(note, channel, now));
            } else {
                // Velocity 0 = Note Off
                let note_name = midi_note_to_name(note);
                let log_msg = format!("Note Off: {} (Ch {})", note_name, raw_channel + 1);
                let _ = tui_tx.send(TuiMessage::MidiLog(log_msg));
                let _ = tui_tx.send(TuiMessage::MidiNoteOff(note, channel, control_channel));
                let _ = tui_tx.send(TuiMessage::TuiNoteOff(note, channel, now));
            }
        }
        0x80 => {
            // Note Off
            let note = message[1];
            let note_name = midi_note_to_name(note);
            let log_msg = format!("Note Off: {} (Ch {})", note_name, raw_channel + 1);
            let _ = tui_tx.send(TuiMessage::MidiLog(log_msg));
            let _ = tui_tx.send(TuiMessage::MidiNoteOff(note, channel, control_channel));
            let _ = tui_tx.send(TuiMessage::TuiNoteOff(note, channel, now));
        }
        0xB0 => {
            // Control Change
            let controller = message[1];
            if controller == 123 {
                // All Notes Off
                let log_msg = format!("All Off (Ch {})", raw_channel + 1);
                let _ = tui_tx.send(TuiMessage::MidiLog(log_msg));
                let _ = tui_tx.send(TuiMessage::MidiChannelNotesOff(channel));
                let _ = tui_tx.send(TuiMessage::TuiAllNotesOff);
            }
        }
        _ => {}
    }
}

// Helper to scan file for total duration in seconds
pub fn get_midi_duration_seconds(smf: &Smf) -> f64 {
    let mut duration = 0.0;
    let mut micros_per_quarter = 500_000.0;

    let tpqn = match smf.header.timing {
        midly::Timing::Metrical(t) => t.as_int() as f64,
        // As the player does
        _ => 480.0,
    };

    // Estimate duration by dry-running all MIDI events
    let mut tracks: Vec<_> = smf.tracks.iter().map(|t| t.iter().peekable()).collect();
    let mut track_next_tick: Vec<u32> = vec![0; tracks.len()];
    let mut global_ticks = 0;

    loop {
        let mut next_event_tick = u32::MAX;
        let mut next_track_idx = None;

        for (i, track) in tracks.iter_mut().enumerate() {
            if let Some(event) = track.peek() {
                let t = track_next_tick[i] + event.delta.as_int();
                if t < next_event_tick {
                    next_event_tick = t;
                    next_track_idx = Some(i);
                }
            }
        }

        let idx = match next_track_idx {
            Some(i) => i,
            None => break,
        };

        let event = tracks[idx].next().unwrap();
        track_next_tick[idx] = next_event_tick;

        let delta_ticks = next_event_tick - global_ticks;
        global_ticks = next_event_tick;

        if delta_ticks > 0 {
            let micros_per_tick = micros_per_quarter / tpqn;
            duration += (delta_ticks as f64 * micros_per_tick) / 1_000_000.0;
        }

        if let TrackEventKind::Meta(MetaMessage::Tempo(micros)) = event.kind {
            micros_per_quarter = micros.as_int() as f64;
        }
    }
    duration
}

/// Spawns a new thread to play a MIDI file.
pub fn play_midi_file(
    path: PathBuf,
    tui_tx: Sender<TuiMessage>,
    stop_signal: Arc<AtomicBool>,
    routes: SharedFileRoutes,
) -> Result<JoinHandle<()>> {
    // Create a channel for seek commands
    let (seek_tx, seek_rx) = mpsc::channel::<u32>();

    // Send the seek channel back to the main thread so the GUI can use it
    let _ = tui_tx.send(TuiMessage::MidiSeekChannel(seek_tx));

    let handle = thread::spawn(move || {
        // Load and parse the MIDI file
        let data = match fs::read(&path) {
            Ok(d) => d,
            Err(e) => {
                let _ = tui_tx.send(TuiMessage::Error(format!("Read fail: {}", e)));
                let _ = tui_tx.send(TuiMessage::MidiPlaybackFinished);
                return;
            }
        };
        let smf = match Smf::parse(&data) {
            Ok(s) => s,
            Err(e) => {
                let _ = tui_tx.send(TuiMessage::Error(format!("Parse fail: {}", e)));
                let _ = tui_tx.send(TuiMessage::MidiPlaybackFinished);
                return;
            }
        };

        let tpqn = match smf.header.timing {
            midly::Timing::Metrical(t) => t.as_int() as f64,
            _ => 480.0,
        };

        // Calculate Total Duration
        let _ = tui_tx.send(TuiMessage::MidiLog("Calculating duration...".into()));
        let total_seconds = get_midi_duration_seconds(&smf);
        let _ = tui_tx.send(TuiMessage::MidiLog(format!(
            "Duration: {:.0}s",
            total_seconds
        )));

        // For restarting playback (rewind/seek)
        let mut start_at_seconds = 0.0;
        let mut sounding = SoundingFileNotes::default();

        loop {
            // Yield
            thread::yield_now();

            // Check stop before starting a loop
            if stop_signal.load(Ordering::Relaxed) {
                break;
            }

            let mut micros_per_quarter = 500_000.0;
            let mut tracks: Vec<_> = smf.tracks.iter().map(|t| t.iter().peekable()).collect();
            let mut track_next_tick: Vec<u32> = vec![0; tracks.len()];
            let mut global_ticks = 0;
            let mut current_time_seconds = 0.0;

            // Should we play audio?
            // If fast-forwarding to a seek point, we mute NoteOns.
            let mut is_fast_forwarding = start_at_seconds > 0.0;

            // Delay start only if we are at the very beginning
            if start_at_seconds == 0.0 {
                let _ = tui_tx.send(TuiMessage::MidiProgress(0.0, 0, total_seconds as u32));
                thread::sleep(Duration::from_millis(500));
            } else {
                let _ = tui_tx.send(TuiMessage::MidiLog(format!(
                    "Seeking to {:.0}s...",
                    start_at_seconds
                )));
            }

            let mut last_progress_update = Instant::now();
            let mut send_progress = |seconds: f64| {
                if last_progress_update.elapsed().as_millis() <= 250 {
                    return;
                }
                let progress = if total_seconds > 0.0 {
                    seconds / total_seconds
                } else {
                    0.0
                };
                let _ = tui_tx.send(TuiMessage::MidiProgress(
                    progress as f32,
                    seconds as u32,
                    total_seconds as u32,
                ));
                last_progress_update = Instant::now();
            };
            let mut pending_seek = None;

            // Event processing loop
            loop {
                // Yield
                thread::yield_now();

                // Check stop signal
                if stop_signal.load(Ordering::Relaxed) {
                    return;
                }

                // Check Seek Command
                let seek = match pending_seek.take() {
                    Some(position) => Ok(position),
                    None => seek_rx.try_recv(),
                };
                match seek {
                    Ok(position) => {
                        // Only the last of several quick jumps counts
                        let position = seek_rx.try_iter().last().unwrap_or(position);
                        let new_time = position as f64;

                        // Prevent endless restart loop if rewinding past 0 while already at 0
                        if new_time == 0.0 && current_time_seconds < 0.5 {
                            // Do nothing, just continue playing
                        } else {
                            start_at_seconds = new_time;
                            // Clear hanging notes
                            for (note, channel) in sounding.stop_all(None) {
                                let _ =
                                    tui_tx.send(TuiMessage::MidiNoteOff(note, channel, channel));
                            }
                            let _ = tui_tx.send(TuiMessage::TuiAllNotesOff);

                            break; // BREAK inner loop -> Restarts Outer Loop with new `start_at_seconds`
                        }
                    }
                    Err(TryRecvError::Disconnected) => return,
                    Err(TryRecvError::Empty) => {}
                }

                // Find next event
                let mut next_event_tick = u32::MAX;
                let mut next_track_idx = None;

                for (i, track) in tracks.iter_mut().enumerate() {
                    if let Some(event) = track.peek() {
                        let t = track_next_tick[i] + event.delta.as_int();
                        if t < next_event_tick {
                            next_event_tick = t;
                            next_track_idx = Some(i);
                        }
                    }
                }

                // Get the index of the track with the next event
                let idx = match next_track_idx {
                    Some(i) => i,
                    None => {
                        // End of song
                        let _ = tui_tx.send(TuiMessage::MidiLog("Playback finished.".into()));
                        let _ = tui_tx.send(TuiMessage::MidiPlaybackFinished);
                        return; // Exit thread
                    }
                };

                let event = tracks[idx].next().unwrap();
                track_next_tick[idx] = next_event_tick;

                let ticks_to_wait = next_event_tick - global_ticks;
                global_ticks = next_event_tick;

                // Time math
                let micros_per_tick = micros_per_quarter / tpqn;
                let delta_seconds = (ticks_to_wait as f64 * micros_per_tick) / 1_000_000.0;

                let event_time = current_time_seconds + delta_seconds;
                // If we were fast forwarding, check if we reached the target
                if is_fast_forwarding && event_time >= start_at_seconds {
                    is_fast_forwarding = false;
                    current_time_seconds = start_at_seconds;
                }

                // Sleep logic
                if !is_fast_forwarding {
                    let wait =
                        Duration::from_secs_f64((event_time - current_time_seconds).max(0.0));
                    let end = Instant::now() + wait;
                    // In short steps, so that long notes don't delay a stop or a jump
                    while !stop_signal.load(Ordering::Relaxed) {
                        let remaining = end.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            break;
                        }
                        thread::sleep(remaining.min(Duration::from_millis(20)));
                        let remaining = end.saturating_duration_since(Instant::now());
                        current_time_seconds = event_time - remaining.as_secs_f64();
                        pending_seek = seek_rx.try_iter().last();
                        pending_seek =
                            pending_seek.filter(|&p| p > 0 || current_time_seconds >= 0.5);
                        if pending_seek.is_some() {
                            break;
                        }
                        send_progress(current_time_seconds);
                    }
                    if pending_seek.is_some() {
                        continue;
                    }
                }
                current_time_seconds = event_time;

                // Check stop signal again after sleep
                if stop_signal.load(Ordering::Relaxed) {
                    return;
                }

                send_progress(current_time_seconds);

                // Process the MIDI event
                match event.kind {
                    TrackEventKind::Midi { channel, message } => {
                        // If fast-forwarding, we SKIP NoteOn messages to avoid noise bursts,
                        // but we process other events (controllers) if needed.
                        if !is_fast_forwarding {
                            let channel_num = channel.as_int();
                            match message {
                                MidlyMidiMessage::NoteOn { key, vel } if vel > 0 => {
                                    let key = key.as_int();
                                    let (ended, route) = sounding.start(&routes, channel_num, key);
                                    if let Some(channel) = ended {
                                        let _ = tui_tx
                                            .send(TuiMessage::FileNoteOff(key, channel));
                                        let _ = tui_tx.send(TuiMessage::TuiNoteOff(
                                            key,
                                            channel,
                                            Instant::now(),
                                        ));
                                    }
                                    if let Some(channel) = route {
                                        let _ = tui_tx.send(TuiMessage::FileNoteOn(
                                            key,
                                            vel.as_int(),
                                            channel,
                                        ));
                                        let _ = tui_tx.send(TuiMessage::TuiNoteOn(
                                            key,
                                            channel,
                                            Instant::now(),
                                        ));
                                    }
                                }
                                MidlyMidiMessage::NoteOn { key, .. }
                                | MidlyMidiMessage::NoteOff { key, .. } => {
                                    let key = key.as_int();
                                    if let Some(channel) = sounding.stop(channel_num, key) {
                                        let _ = tui_tx
                                            .send(TuiMessage::FileNoteOff(key, channel));
                                        let _ = tui_tx.send(TuiMessage::TuiNoteOff(
                                            key,
                                            channel,
                                            Instant::now(),
                                        ));
                                    }
                                }
                                MidlyMidiMessage::Controller { controller, .. } => {
                                    // CC #123 is "All Notes Off"
                                    if controller.as_int() == 123 {
                                        let stopped = sounding.stop_all(Some(channel_num));
                                        for (note, channel) in stopped {
                                            let _ = tui_tx.send(TuiMessage::MidiNoteOff(
                                                note, channel, channel,
                                            ));
                                            let _ = tui_tx.send(TuiMessage::TuiNoteOff(
                                                note,
                                                channel,
                                                Instant::now(),
                                            ));
                                        }
                                    }
                                    // TODO: Handle Sustain command (CC #64)
                                }
                                _ => {} // Ignore other MIDI messages
                            }
                        }
                    }
                    TrackEventKind::Meta(MetaMessage::Tempo(micros)) => {
                        micros_per_quarter = micros.as_int() as f64;
                    }
                    _ => {} // Ignore Sysex or other meta events
                }
            } // End Inner Loop
        } // End Outer Loop
    });
    Ok(handle)
}

/// Connects to a specific MIDI output port by name.
pub fn connect_midi_out(device_name: &str) -> Result<MidiOutputConnection> {
    let midi_out = MidiOutput::new("rusty-pipes-out")?;
    let mut selected_port = None;
    for port in midi_out.ports() {
        if midi_out.port_name(&port)? == device_name {
            selected_port = Some(port);
            break;
        }
    }

    if let Some(port) = selected_port {
        midi_out
            .connect(&port, "rusty-pipes-out-conn")
            .map_err(|e| {
                anyhow::anyhow!(
                    "Failed to connect to MIDI out device {}: {}",
                    device_name,
                    e
                )
            })
    } else {
        Err(anyhow::anyhow!(
            "MIDI output device not found: {}",
            device_name
        ))
    }
}

/// Sends a Sysex message to update an LCD display.
pub fn send_lcd_sysex(
    conn: &mut MidiOutputConnection,
    display_id: u8,
    color_code: u8,
    line1: &str,
    line2: &str,
) {
    log::info!("LCD {:?}: {} | {}", display_id, line1, line2);

    // defined: F0 7D 01 <ID LSB> <ID MSB> <Color> <32 bytes text> F7

    // Construct 32 bytes of text (pad with spaces)
    let full_text = format!("{:16.16}{:16.16}", line1, line2);
    let text_bytes = full_text.as_bytes();
    // Hauptwerk IDs are 0-based, so subtract 1
    let hauptwerk_display_id = display_id - 1;

    let mut msg = Vec::with_capacity(39);
    msg.push(0xF0);
    msg.push(0x7D);
    msg.push(0x01);
    msg.push(hauptwerk_display_id & 0x7F); // LSB of ID (assuming ID fits in 7 bits, ignoring MSB/Extension logic for simplicity unless user asked for >127)
    msg.push(0x00); // MSB of ID (0 for valid IDs 1-127)
    msg.push(color_code & 0x7F);

    // Ensure we push exactly 32 bytes
    for i in 0..32 {
        if i < text_bytes.len() {
            // ASCII 7-bit only
            msg.push(text_bytes[i] & 0x7F);
        } else {
            msg.push(0x20); // space
        }
    }

    msg.push(0xF7);

    log::debug!("Sending Sysex message: {:?}", msg);

    let _ = conn.send(&msg);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_the_keys_held_on_a_device() {
        let held = HeldNotes::default();
        let notes = |held: &HeldNotes| {
            let mut notes: Vec<_> = held.lock().unwrap().keys().copied().collect();
            notes.sort();
            notes
        };
        track_held_notes(&held, 0x90, 0, 0, 60, 100);
        track_held_notes(&held, 0x90, 1, 1, 60, 100);
        track_held_notes(&held, 0x90, 1, 1, 64, 100);
        track_held_notes(&held, 0x90, 2, 2, 67, 100);
        track_held_notes(&held, 0x80, 0, 0, 60, 0);
        // Velocity 0 is a note off, too
        track_held_notes(&held, 0x90, 2, 2, 67, 0);
        assert_eq!(notes(&held), [(1, 60), (1, 64)]);
        // Other controllers don't matter, All Notes Off does
        track_held_notes(&held, 0xB0, 1, 1, 11, 0);
        assert_eq!(notes(&held).len(), 2);
        track_held_notes(&held, 0xB0, 1, 1, 123, 0);
        assert!(notes(&held).is_empty());
    }

    #[test]
    fn releases_keys_on_the_channel_they_were_pressed_on() {
        let held = HeldNotes::default();
        assert_eq!(track_held_notes(&held, 0x90, 0, 0, 60, 100), [0]);
        assert_eq!(track_held_notes(&held, 0x90, 0, 0, 64, 100), [0]);
        // Now the keyboard is assigned to channel 2
        assert_eq!(track_held_notes(&held, 0x80, 0, 2, 60, 0), [0]);
        assert_eq!(track_held_notes(&held, 0x90, 0, 2, 60, 100), [2]);
        assert_eq!(track_held_notes(&held, 0xB0, 0, 2, 123, 0), [2, 0]);
        assert!(held.lock().unwrap().is_empty());
    }

    #[test]
    fn devices_that_are_not_assigned_play_the_first_manual() {
        let router = SharedKeyboardRouter::default();
        router.lock().unwrap().set_default_channel(Some(1));
        let play = |config: &MidiDeviceConfig| {
            let (tui_tx, rx) = std::sync::mpsc::channel();
            let held = HeldNotes::default();
            let recorder = Arc::default();
            process_live_midi_message(
                &[0x90, 60, 100],
                &tui_tx,
                config,
                "Piano",
                &recorder,
                &held,
                &router,
            );
            let note = rx.try_iter().find_map(|message| match message {
                TuiMessage::MidiNoteOn(_, _, channel, control_channel) => {
                    Some((channel, control_channel))
                }
                _ => None,
            });
            note.unwrap()
        };
        let mut config = MidiDeviceConfig::default();
        // Controls that were learned before still match
        assert_eq!(play(&config), (1, 0));
        config.simple_target_channel = 3;
        assert_eq!(play(&config), (3, 3));
    }

    #[test]
    fn buttons_can_send_control_and_program_changes() {
        let router = SharedKeyboardRouter::default();
        let send = |message: &[u8]| {
            let (tui_tx, rx) = std::sync::mpsc::channel();
            process_live_midi_message(
                message,
                &tui_tx,
                &MidiDeviceConfig::default(),
                "Console",
                &Arc::default(),
                &HeldNotes::default(),
                &router,
            );
            rx.try_iter().collect::<Vec<_>>()
        };
        let sent = send(&[0xB0, 80, 127]);
        assert!(matches!(sent[..], [TuiMessage::MidiController(80, 127, 0)]));
        // Only two bytes long
        let sent = send(&[0xC0, 5]);
        assert!(matches!(sent[..], [TuiMessage::MidiProgram(5, 0)]));
        // The bank comes before each program
        assert!(send(&[0xB0, 0, 127]).is_empty());
    }
}
