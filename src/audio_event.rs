use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::TuiMessage;
use crate::app::{ActiveNote, AppMessage};
use crate::audio_convolver::{LoadedReverb, StereoConvolver};
use crate::audio_loader::LoaderPool;
use crate::audio_pipes::HeldPipes;
use crate::audio_recorder::AudioRecorder;
use crate::midi_recorder::MidiRecorder;
use crate::organ::Organ;
use crate::voice::{VOICE_STEALING_FADE_TIME, Voice};

/// If voice limit is exceeded, this finds the oldest *release* samples
/// and forces them to fade out quickly.
pub fn enforce_voice_limit(voices: &mut HashMap<u64, Voice>, sample_rate: u32, polyphony: usize) {
    let active_musical_voices = voices.values().filter(|v| !v.is_fading_out).count();

    if active_musical_voices <= polyphony {
        return;
    }

    let voices_to_steal = active_musical_voices - polyphony;
    let min_age = Duration::from_millis(50);

    let mut candidates: Vec<(u64, Instant)> = voices
        .iter()
        .filter(|(_, v)| {
            !v.is_attack_sample && !v.is_fading_out && v.note_on_time.elapsed() > min_age
        })
        .map(|(id, v)| (*id, v.note_on_time))
        .collect();

    candidates.sort_by_key(|(_, time)| *time);

    for (voice_id, _) in candidates.iter().take(voices_to_steal) {
        if let Some(voice) = voices.get_mut(voice_id) {
            log::debug!("[AudioThread] Stealing Voice ID {}", voice_id);
            voice.is_fading_out = true;
            voice.is_fading_in = false;

            let steal_fade_frames = (sample_rate as f32 * VOICE_STEALING_FADE_TIME) as usize;
            voice.fade_increment = if steal_fade_frames > 0 {
                1.0 / steal_fade_frames as f32
            } else {
                1.0
            };
        }
    }
}

pub fn trigger_note_release(
    stopped_note: ActiveNote,
    held_pipes: &mut HeldPipes,
    organ: &Arc<Organ>,
    voices: &mut HashMap<u64, Voice>,
    sample_rate: u32,
    voice_counter: &mut u64,
    loader_pool: &LoaderPool,
) {
    let press_duration = stopped_note.start_time.elapsed().as_millis() as i64;
    let note = stopped_note.note;

    if let Some(rank) = organ.ranks.get(&stopped_note.rank_id) {
        if let Some(pipe) = rank.pipes.get(&note) {
            if !held_pipes.let_go(pipe.id, stopped_note.voice_id) {
                return;
            }
            let release_sample = pipe
                .releases
                .iter()
                .find(|r| {
                    r.max_key_press_time_ms == -1 || press_duration <= r.max_key_press_time_ms
                })
                .or_else(|| pipe.releases.last());

            let mut release_created = false;

            if let Some(release) = release_sample {
                let total_gain = rank.gain_db + pipe.gain_db;
                match Voice::new(
                    &release.path,
                    sample_rate,
                    total_gain,
                    false,
                    false,
                    Instant::now(),
                    release.preloaded_bytes.clone(),
                    loader_pool,
                    rank.windchest_group_id.clone(),
                    rank.enclosures.clone(),
                    rank.microphone,
                ) {
                    Ok(mut voice) => {
                        voice.fade_level = 0.0;
                        let release_voice_id = *voice_counter;
                        *voice_counter += 1;
                        voices.insert(release_voice_id, voice);

                        if let Some(attack_voice) = voices.get_mut(&stopped_note.voice_id) {
                            attack_voice.cancel_stream();
                            attack_voice.is_awaiting_release_sample = true;
                            attack_voice.release_voice_id = Some(release_voice_id);
                        } else {
                            if let Some(rv) = voices.get_mut(&release_voice_id) {
                                rv.is_fading_in = true;
                            }
                        }
                        release_created = true;
                    }
                    Err(e) => log::error!("Error creating release: {}", e),
                }
            }

            if !release_created {
                if let Some(voice) = voices.get_mut(&stopped_note.voice_id) {
                    voice.cancel_stream();
                    voice.is_fading_out = true;
                }
            }
        }
    }
}

pub fn handle_note_off(
    note: u8,
    organ: &Arc<Organ>,
    voices: &mut HashMap<u64, Voice>,
    active_notes: &mut HashMap<u8, Vec<ActiveNote>>,
    held_pipes: &mut HeldPipes,
    sample_rate: u32,
    voice_counter: &mut u64,
    loader_pool: &LoaderPool,
) {
    if let Some(notes_to_stop) = active_notes.remove(&note) {
        for stopped_note in notes_to_stop {
            trigger_note_release(
                stopped_note,
                held_pipes,
                organ,
                voices,
                sample_rate,
                voice_counter,
                loader_pool,
            );
        }
    }
}

pub fn process_note_on(
    msg: AppMessage,
    active_notes: &mut HashMap<u8, Vec<ActiveNote>>,
    held_pipes: &mut HeldPipes,
    organ: &Arc<Organ>,
    voices: &mut HashMap<u64, Voice>,
    voice_counter: &mut u64,
    stop_map: &HashMap<String, usize>,
    sample_rate: u32,
    loader_pool: &LoaderPool,
    microphone_volumes: &[f32],
) -> usize {
    let mut voice_count = 0;
    if let AppMessage::NoteOn(note, _vel, stop_name) = msg {
        let note_on_time = Instant::now();
        if let Some(stop_index) = stop_map.get(&stop_name) {
            let stop = &organ.stops[*stop_index];
            let mut new_notes = Vec::new();

            for rank_id in &stop.rank_ids {
                if let Some(rank) = organ.ranks.get(rank_id) {
                    // Silent microphones would only cost voices
                    let volume = rank.microphone.map(|i| microphone_volumes[i]);
                    let is_sounding = |other: &ActiveNote| {
                        other.stop_index == *stop_index && other.rank_id == *rank_id
                    };
                    // The others already sound if microphones were turned up while a key is held
                    let is_held = volume.is_some()
                        && active_notes
                            .get(&note)
                            .is_some_and(|notes| notes.iter().any(is_sounding));
                    if volume == Some(0.0) || is_held {
                        continue;
                    }
                    if let Some(pipe) = rank.pipes.get(&note) {
                        let is_playing = |voice_id| voices.contains_key(&voice_id);
                        // Every key strikes a bell again
                        if !rank.is_percussive
                            && let Some((voice_id, start_time)) =
                                held_pipes.join(pipe.id, is_playing)
                        {
                            new_notes.push(ActiveNote {
                                note,
                                start_time,
                                stop_index: *stop_index,
                                rank_id: rank_id.clone(),
                                voice_id,
                            });
                            continue;
                        }
                        let total_gain = rank.gain_db + pipe.gain_db;
                        match Voice::new(
                            &pipe.attack_sample_path,
                            sample_rate,
                            total_gain,
                            false,
                            true,
                            note_on_time,
                            pipe.preloaded_bytes.clone(),
                            loader_pool,
                            rank.windchest_group_id.clone(),
                            rank.enclosures.clone(),
                            rank.microphone,
                        ) {
                            Ok(voice) => {
                                let voice_id = *voice_counter;
                                *voice_counter += 1;
                                voices.insert(voice_id, voice);
                                if !rank.is_percussive {
                                    held_pipes.start(pipe.id, voice_id, note_on_time);
                                }
                                voice_count += 1;
                                new_notes.push(ActiveNote {
                                    note,
                                    start_time: note_on_time,
                                    stop_index: *stop_index,
                                    rank_id: rank_id.clone(),
                                    voice_id,
                                });
                            }
                            Err(e) => log::error!("Error creating attack voice: {}", e),
                        }
                    }
                }
            }
            if !new_notes.is_empty() {
                active_notes.entry(note).or_default().extend(new_notes);
            }
        }
    }
    voice_count
}

/// The keys and stops that sound now and that some microphones have recorded.
pub fn list_held_notes(
    active_notes: &HashMap<u8, Vec<ActiveNote>>,
    organ: &Organ,
    microphone: usize,
) -> BTreeSet<(u8, usize)> {
    let is_recorded = |stop_index: usize| {
        let mut ranks = organ.stops[stop_index].rank_ids.iter();
        ranks.any(|id| organ.ranks.get(id).and_then(|rank| rank.microphone) == Some(microphone))
    };
    let held = active_notes.values().flatten();
    held.filter(|held| is_recorded(held.stop_index))
        .map(|held| (held.note, held.stop_index))
        .collect()
}

pub fn process_message(
    msg: AppMessage,
    wet_dry_ratio: &mut f32,
    system_gain: &mut f32,
    polyphony: &mut usize,
    ir_loader_tx: &mpsc::Sender<(u64, LoadedReverb)>,
    ir_request: &mut u64,
    sample_rate: u32,
    buffer_size_frames: usize,
    active_notes: &mut HashMap<u8, Vec<ActiveNote>>,
    held_pipes: &mut HeldPipes,
    organ: &Arc<Organ>,
    voices: &mut HashMap<u64, Voice>,
    voice_counter: &mut u64,
    stop_map: &HashMap<String, usize>,
    loader_pool: &LoaderPool,
    pending_queue: &mut VecDeque<AppMessage>,
    active_tremulants: &mut HashMap<String, bool>,
    audio_recorder: &mut Option<AudioRecorder>,
    tui_tx: &mpsc::Sender<TuiMessage>,
    shared_midi_recorder: &Arc<Mutex<Option<MidiRecorder>>>,
) {
    match msg {
        AppMessage::NoteOff(n, s) => {
            let mut removed_from_queue = false;
            if !pending_queue.is_empty() {
                pending_queue.retain(|pending_msg| {
                    if let AppMessage::NoteOn(pending_note, _, pending_stop) = pending_msg {
                        if *pending_note == n && *pending_stop == s {
                            removed_from_queue = true;
                            return false;
                        }
                    }
                    true
                });
            }

            if let Some(idx) = stop_map.get(&s) {
                if let Some(list) = active_notes.get_mut(&n) {
                    // Partition into notes to release and notes to keep
                    let (to_release, to_keep) = list
                        .drain(..)
                        .partition(|active_note| active_note.stop_index == *idx);
                    *list = to_keep;

                    for stopped in to_release {
                        trigger_note_release(
                            stopped,
                            held_pipes,
                            organ,
                            voices,
                            sample_rate,
                            voice_counter,
                            loader_pool,
                        );
                    }

                    if list.is_empty() {
                        active_notes.remove(&n);
                    }
                }
            }
        }
        AppMessage::AllNotesOff => {
            pending_queue.clear();
            let notes: Vec<u8> = active_notes.keys().cloned().collect();
            for note in notes {
                handle_note_off(
                    note,
                    organ,
                    voices,
                    active_notes,
                    held_pipes,
                    sample_rate,
                    voice_counter,
                    loader_pool,
                );
            }
        }
        AppMessage::SetTremulantActive(id, active) => {
            active_tremulants.insert(id, active);
        }
        AppMessage::StartAudioRecording(format) => {
            match AudioRecorder::start(organ.name.clone(), sample_rate, format) {
                Ok(rec) => {
                    *audio_recorder = Some(rec);
                    let _ = tui_tx.send(TuiMessage::MidiLog("Audio Recording Started".into()));
                }
                Err(e) => {
                    let _ = tui_tx.send(TuiMessage::AudioRecordingFailed(e.to_string()));
                }
            }
        }
        AppMessage::StopAudioRecording => {
            if let Some(rec) = audio_recorder.take() {
                let tui_tx = tui_tx.clone();
                // Waiting for the file here would interrupt the sound
                thread::spawn(move || {
                    let _ = tui_tx.send(match rec.stop() {
                        Ok(path) => TuiMessage::RecordingSaved(path),
                        Err(e) => TuiMessage::RecordingFailed(e.to_string()),
                    });
                });
            }
        }
        AppMessage::StartMidiRecording => {
            let mut guard = shared_midi_recorder.lock().unwrap();
            if guard.is_none() {
                *guard = Some(MidiRecorder::new(organ.name.clone()));
                let _ = tui_tx.send(TuiMessage::MidiLog("MIDI Recording Started".into()));
            }
        }
        AppMessage::StopMidiRecording => {
            // Take the recorder under a short-held lock, then drop the lock before
            // doing any file I/O — otherwise we'd block the audio thread on disk.
            let recorder_opt = shared_midi_recorder.lock().unwrap().take();
            if recorder_opt.as_ref().is_some_and(|r| r.is_empty()) {
                let _ = tui_tx.send(TuiMessage::NothingRecorded);
            } else if let Some(recorder) = recorder_opt {
                let tui_tx_bg = tui_tx.clone();
                thread::spawn(move || match recorder.save() {
                    Ok(path) => {
                        let _ = tui_tx_bg.send(TuiMessage::RecordingSaved(path));
                    }
                    Err(e) => {
                        let _ =
                            tui_tx_bg.send(TuiMessage::RecordingFailed(e.to_string()));
                    }
                });
            }
        }
        AppMessage::SetReverbWetDry(r) => *wet_dry_ratio = r.clamp(0.0, 1.0),
        AppMessage::SetReverbIr(file) => {
            // Files take different times to load, so only the last one that was asked for counts
            *ir_request += 1;
            let request = *ir_request;
            let Some(path) = file else {
                let none = StereoConvolver::new(buffer_size_frames);
                let _ = ir_loader_tx.send((request, Ok(none)));
                return;
            };
            let tx = ir_loader_tx.clone();
            thread::spawn(move || {
                let convolver = StereoConvolver::from_file(&path, sample_rate, buffer_size_frames)
                    .inspect_err(|e| log::error!("The reverb file can't be used: {:#}", e))
                    .map_err(|e| (path, format!("{:#}", e)));
                let _ = tx.send((request, convolver));
            });
        }
        AppMessage::SetGain(g) => *system_gain = g,
        AppMessage::SetPolyphony(p) => *polyphony = p,
        AppMessage::Quit => {
            // tell the Logic Thread to close the Window.
            // This allows main.rs to finish the loop and handle the respawn.
            let _ = tui_tx.send(TuiMessage::ForceClose);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::{Pipe, PipeId, Rank, Stop};

    struct Player {
        organ: Arc<Organ>,
        stop_map: HashMap<String, usize>,
        active_notes: HashMap<u8, Vec<ActiveNote>>,
        held_pipes: HeldPipes,
        voices: HashMap<u64, Voice>,
        voice_counter: u64,
        loader_pool: LoaderPool,
    }

    impl Player {
        /// A manual stop, and a pedal stop that plays its pipes an octave lower
        fn new(is_percussive: bool) -> Self {
            let pipe = |note: u8| Pipe {
                id: PipeId::new(),
                attack_sample_path: format!("missing {}", note).into(),
                gain_db: 0.0,
                pitch_tuning_cents: 0.0,
                releases: Vec::new(),
                preloaded_bytes: None,
            };
            let own: HashMap<u8, Pipe> = (36..=72).map(|note| (note, pipe(note))).collect();
            let borrowed = own.iter().filter(|(note, _)| **note >= 48);
            let borrowed = borrowed
                .map(|(note, pipe)| (note - 12, pipe.clone()))
                .collect();
            let rank = |id: &str, pipes: HashMap<u8, Pipe>| {
                let rank = Rank {
                    name: id.into(),
                    id_str: id.into(),
                    division_id: String::new(),
                    first_midi_note: 36,
                    pipe_count: pipes.len(),
                    gain_db: 0.0,
                    tracker_delay_ms: 0,
                    windchest_group_id: None,
                    enclosures: Default::default(),
                    microphone: None,
                    pipes,
                    is_percussive,
                    length: None,
                    probes: Default::default(),
                };
                (id.to_string(), rank)
            };
            let stop = |id: &str| Stop {
                name: id.into(),
                rank_ids: vec![id.into()],
                ..Default::default()
            };
            let organ = Organ {
                stops: vec![stop("Violon"), stop("Cello")],
                ranks: HashMap::from([rank("Violon", own), rank("Cello", borrowed)]),
                ..Default::default()
            };
            Self {
                organ: Arc::new(organ),
                stop_map: HashMap::from([("Violon".into(), 0), ("Cello".into(), 1)]),
                active_notes: HashMap::new(),
                held_pipes: HeldPipes::default(),
                voices: HashMap::new(),
                voice_counter: 0,
                loader_pool: LoaderPool::new(),
            }
        }

        /// Returns how many pipes have started
        fn press(&mut self, note: u8, stop: &str) -> usize {
            process_note_on(
                AppMessage::NoteOn(note, 100, stop.into()),
                &mut self.active_notes,
                &mut self.held_pipes,
                &self.organ,
                &mut self.voices,
                &mut self.voice_counter,
                &self.stop_map,
                48_000,
                &self.loader_pool,
                &[],
            )
        }

        fn release(&mut self, note: u8) {
            handle_note_off(
                note,
                &self.organ,
                &mut self.voices,
                &mut self.active_notes,
                &mut self.held_pipes,
                48_000,
                &mut self.voice_counter,
                &self.loader_pool,
            )
        }

        fn count_sounding(&self) -> usize {
            self.voices.values().filter(|v| !v.is_fading_out).count()
        }
    }

    #[test]
    fn a_shared_pipe_sounds_once_until_the_last_key_is_released() {
        let mut player = Player::new(false);
        assert_eq!(player.press(60, "Violon"), 1);
        assert_eq!(player.press(48, "Cello"), 0);
        assert_eq!(player.press(60, "Cello"), 1);
        assert_eq!(player.count_sounding(), 2);

        // Takes away the Violon and the other pipe of the Cello
        player.release(60);
        assert_eq!(player.count_sounding(), 1);
        player.release(48);
        assert_eq!(player.count_sounding(), 0);

        assert_eq!(player.press(48, "Cello"), 1);
        assert_eq!(player.count_sounding(), 1);
    }

    #[test]
    fn a_pipe_whose_sample_has_ended_starts_again() {
        let mut player = Player::new(false);
        player.press(60, "Violon");
        player.voices.clear();
        assert_eq!(player.press(48, "Cello"), 1);
        player.release(60);
        assert_eq!(player.count_sounding(), 1);
        player.release(48);
        assert_eq!(player.count_sounding(), 0);
    }

    #[test]
    fn a_bell_is_struck_by_every_key() {
        let mut player = Player::new(true);
        assert_eq!(player.press(60, "Violon"), 1);
        assert_eq!(player.press(48, "Cello"), 1);
        player.release(60);
        assert_eq!(player.count_sounding(), 1);
        player.release(48);
        assert_eq!(player.count_sounding(), 0);
    }
}
