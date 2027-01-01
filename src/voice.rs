use anyhow::Result;
use decibel::{AmplitudeRatio, DecibelRatio};
use ringbuf::HeapCons;
use ringbuf::traits::{Consumer, Observer};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::audio_loader::{LoaderPool, StreamJob};
use crate::organ::PreloadedSample;

// Common Audio Constants
pub const CHANNEL_COUNT: usize = 2;
pub const VOICE_BUFFER_FRAMES: usize = 14400;
pub const CROSSFADE_TIME: f32 = 0.10;
/// How long a held pipe takes to change to its recording with or without tremulant, in seconds
const SWITCH_TIME: f32 = 1.0;
pub const VOICE_STEALING_FADE_TIME: f32 = 1.00;
/// Seconds that a swell box takes to open, at least
pub const ENCLOSURE_TRAVEL_TIME: f32 = 0.10;
pub const MAX_NEW_VOICES_PER_BLOCK: usize = 28;
pub const TREMULANT_AM_BOOST: f32 = 1.0;

pub struct TremulantLfo {
    pub phase: f32,
    pub current_level: f32,
}

/// Connects a voice to the loader thread that provides the rest of its sample.
#[derive(Default)]
pub struct VoiceStream {
    /// Set by the loader once it has allocated the ring buffer, so that the
    /// audio thread doesn't have to. Taken by the voice.
    pub consumer: Mutex<Option<HeapCons<f32>>>,
    pub is_finished: AtomicBool,
    pub is_cancelled: AtomicBool,
}

/// Represents one playing sample, either attack or release.
pub struct Voice {
    pub gain: f32,

    /// Part of the sample that is in memory, played first
    preloaded: Option<Arc<PreloadedSample>>,
    preloaded_position: usize,
    /// Provides what follows the preloaded part, if anything does
    stream: Option<Arc<VoiceStream>>,
    stream_consumer: Option<HeapCons<f32>>,

    pub fade_level: f32,
    pub is_fading_out: bool,
    pub is_fading_in: bool,
    pub is_awaiting_release_sample: bool,
    pub release_voice_id: Option<u64>,

    pub note_on_time: Instant,
    pub is_attack_sample: bool,
    pub fade_increment: f32,

    pub windchest_group_id: Option<String>,
    pub enclosures: Arc<[usize]>,
    pub microphone: Option<usize>,

    /// Whether the pipe was recorded with its tremulant on
    pub is_tremmed: bool,
    /// Changes places with another recording of the same pipe, so that both together stay as loud
    is_switching: bool,
    /// The voice that it takes the place of as soon as it has data
    pub waits_to_replace: Option<u64>,
    /// The other recording, which fades out meanwhile
    pub replaced_voice_id: Option<u64>,

    pub input_buffer: Vec<f32>,
    pub buffer_start_idx: usize,
    pub cursor_pos: f32,
}

impl Voice {
    /// Called on the audio thread, so this must not read files or copy samples.
    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    pub fn new(
        path: &Path,
        sample_rate: u32,
        gain_db: f32,
        start_fading_in: bool,
        is_attack_sample: bool,
        note_on_time: Instant,
        preloaded: Option<Arc<PreloadedSample>>,
        loader_pool: &LoaderPool,
        windchest_group_id: Option<String>,
        enclosures: Arc<[usize]>,
        microphone: Option<usize>,
    ) -> Result<Self> {
        let fade_frames = (sample_rate as f32 * CROSSFADE_TIME) as usize;
        let fade_increment = if fade_frames > 0 {
            1.0 / fade_frames as f32
        } else {
            1.0
        };

        let amplitude_ratio: AmplitudeRatio<f64> = DecibelRatio(gain_db as f64).into();
        let gain = amplitude_ratio.amplitude_value() as f32;

        // Only attack samples loop, as they have to last as long as the key is held
        let is_in_memory = preloaded
            .as_ref()
            .is_some_and(|p| p.is_complete(is_attack_sample));
        let stream = if is_in_memory {
            None
        } else {
            let stream = Arc::new(VoiceStream::default());
            loader_pool.send(StreamJob {
                path: path.to_path_buf(),
                sample_rate,
                is_looping: is_attack_sample,
                preloaded: preloaded.clone(),
                stream: Arc::clone(&stream),
            });
            Some(stream)
        };

        Ok(Self {
            gain,
            preloaded,
            preloaded_position: 0,
            stream,
            stream_consumer: None,
            fade_level: if start_fading_in { 0.0 } else { 1.0 },
            is_fading_out: false,
            is_fading_in: start_fading_in,
            is_awaiting_release_sample: false,
            release_voice_id: None,
            note_on_time,
            is_attack_sample,
            fade_increment,
            windchest_group_id,
            enclosures,
            microphone,
            is_tremmed: false,
            is_switching: false,
            waits_to_replace: None,
            replaced_voice_id: None,
            input_buffer: Vec::new(),
            buffer_start_idx: 0,
            cursor_pos: 0.0,
        })
    }

    /// Takes the place of another recording of the same pipe, from the volume that it has now.
    pub fn switch_in(&mut self, replaced_voice_id: u64, sample_rate: u32) {
        self.is_fading_in = true;
        self.is_fading_out = false;
        self.is_switching = true;
        self.fade_increment = 1.0 / (sample_rate as f32 * SWITCH_TIME);
        self.waits_to_replace = None;
        self.replaced_voice_id = Some(replaced_voice_id);
    }

    /// Ends slowly, because another recording of the same pipe takes its place.
    pub fn switch_out(&mut self, sample_rate: u32) {
        // The other one may just have been on its way in
        let level = self.fade_gain();
        self.is_fading_in = false;
        self.is_fading_out = true;
        self.is_switching = true;
        self.replaced_voice_id = None;
        self.fade_level = level * level;
        self.fade_increment = 1.0 / (sample_rate as f32 * SWITCH_TIME);
    }

    /// Stays at the volume that it has reached, and fades as usual from now on.
    pub fn end_switch(&mut self, sample_rate: u32) {
        self.fade_level = self.fade_gain();
        self.is_fading_in = false;
        self.is_fading_out = false;
        self.is_switching = false;
        self.fade_increment = 1.0 / (sample_rate as f32 * CROSSFADE_TIME);
    }

    pub fn is_switching(&self) -> bool {
        self.is_switching
    }

    /// The volume for the fade level. Two recordings never vibrate in step, so their powers add up
    /// and not their amplitudes.
    pub fn fade_gain(&self) -> f32 {
        if self.is_switching {
            self.fade_level.sqrt()
        } else {
            self.fade_level
        }
    }

    /// Stops loading the rest of the sample. What is already in memory can still be played.
    pub fn cancel_stream(&self) {
        if let Some(stream) = &self.stream {
            stream.is_cancelled.store(true, Ordering::SeqCst);
        }
    }

    /// True if no more data will arrive from the loader thread.
    pub fn is_stream_finished(&self) -> bool {
        self.stream
            .as_ref()
            .is_none_or(|s| s.is_finished.load(Ordering::Acquire))
    }

    /// Picks up the ring buffer as soon as the loader has provided it. Never waits.
    fn connect_stream(&mut self) {
        if self.stream_consumer.is_none() {
            if let Some(stream) = &self.stream {
                if let Ok(mut consumer) = stream.consumer.try_lock() {
                    self.stream_consumer = consumer.take();
                }
            }
        }
    }

    /// Checks if at least `frames` more frames can be read right now.
    pub fn has_frames(&mut self, frames: usize) -> bool {
        self.connect_stream();
        let in_memory = self.preloaded.as_ref().map_or(0, |p| {
            p.frames_after(self.preloaded_position, self.is_attack_sample)
        });
        let in_stream = self
            .stream_consumer
            .as_ref()
            .map_or(0, |c| c.occupied_len() / CHANNEL_COUNT);
        in_memory.saturating_add(in_stream) >= frames
    }

    /// Tops up the input buffer to `frames` unread frames, or less if there aren't enough.
    pub fn fill_input_buffer(&mut self, frames: usize) {
        self.connect_stream();

        let wanted = frames * CHANNEL_COUNT;
        if self.buffer_start_idx + wanted > self.input_buffer.capacity() {
            // Move unread data to the front. This only allocates for a new voice.
            self.input_buffer.copy_within(self.buffer_start_idx.., 0);
            self.input_buffer
                .truncate(self.input_buffer.len() - self.buffer_start_idx);
            self.buffer_start_idx = 0;
            if self.input_buffer.capacity() < wanted * 2 {
                self.input_buffer
                    .reserve_exact(wanted * 2 - self.input_buffer.len());
            }
        }

        let end = self.buffer_start_idx + wanted;
        if let Some(preloaded) = &self.preloaded {
            preloaded.read(
                &mut self.preloaded_position,
                self.is_attack_sample,
                end.saturating_sub(self.input_buffer.len()) / CHANNEL_COUNT,
                &mut self.input_buffer,
            );
        }
        if let Some(consumer) = &mut self.stream_consumer {
            let filled = self.input_buffer.len();
            let missing = end.saturating_sub(filled).min(consumer.occupied_len());
            // Whole frames only
            let missing = missing - missing % CHANNEL_COUNT;
            if missing > 0 {
                self.input_buffer.resize(filled + missing, 0.0);
                consumer.pop_slice(&mut self.input_buffer[filled..]);
            }
        }
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.cancel_stream();
    }
}
