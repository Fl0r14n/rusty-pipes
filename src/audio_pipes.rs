//! Which pipes sound because of the keys that are held. Several stops or keys can play the same
//! pipe, for example if a pedal stop borrows from a manual. It still sounds only once.

use std::collections::HashMap;
use std::time::Instant;

use crate::organ::PipeId;

struct HeldPipe {
    voice_id: u64,
    start_time: Instant,
    holders: usize,
}

#[derive(Default)]
pub struct HeldPipes {
    pipes: HashMap<PipeId, HeldPipe>,
}

impl HeldPipes {
    /// Adds a holder to a pipe that sounds already. Returns its voice and when it started, or
    /// nothing if it has to be started.
    pub fn join(
        &mut self,
        pipe: PipeId,
        is_playing: impl Fn(u64) -> bool,
    ) -> Option<(u64, Instant)> {
        // A sample without a loop can end while the key is held
        let held = self.pipes.get_mut(&pipe);
        let held = held.filter(|held| is_playing(held.voice_id))?;
        held.holders += 1;
        Some((held.voice_id, held.start_time))
    }

    pub fn start(&mut self, pipe: PipeId, voice_id: u64, start_time: Instant) {
        let held = HeldPipe {
            voice_id,
            start_time,
            holders: 1,
        };
        self.pipes.insert(pipe, held);
    }

    /// Another recording of a pipe takes over while it is held.
    pub fn replace_voice(&mut self, pipe: PipeId, old_id: u64, new_id: u64) {
        let held = self.pipes.get_mut(&pipe);
        if let Some(held) = held.filter(|held| held.voice_id == old_id) {
            held.voice_id = new_id;
        }
    }

    /// Returns whether the voice has to end, because nothing else holds it.
    pub fn let_go(&mut self, pipe: PipeId, voice_id: u64) -> bool {
        // The pipe may have been started again with another voice
        let held = self.pipes.get_mut(&pipe);
        let Some(held) = held.filter(|held| held.voice_id == voice_id) else {
            return true;
        };
        held.holders -= 1;
        let is_last = held.holders == 0;
        if is_last {
            self.pipes.remove(&pipe);
        }
        is_last
    }
}
