use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};

use crate::CHANNELS;

/// Must exceed the largest distance between output and input time.
const FRAMES: usize = 32_768;

/// Loopback buffer addressed by device sample time. Lock-free: it is used from
/// coreaudiod's real-time thread.
pub struct Ring {
    samples: [AtomicU32; FRAMES * CHANNELS],
    /// Sample time just past the newest written frame.
    end: AtomicI64,
}

impl Ring {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Self {
            samples: [const { AtomicU32::new(0) }; FRAMES * CHANNELS],
            end: AtomicI64::new(0),
        }
    }

    /// Forget everything; the clock restarts at zero.
    pub fn reset(&self) {
        self.samples
            .iter()
            .for_each(|s| s.store(0, Ordering::Relaxed));
        self.end.store(0, Ordering::Release);
    }

    fn frame(&self, time: i64) -> &[AtomicU32] {
        let at = time.rem_euclid(FRAMES as i64) as usize * CHANNELS;
        &self.samples[at..at + CHANNELS]
    }

    pub fn write(&self, time: i64, audio: &[f32]) {
        let end = self.end.load(Ordering::Acquire);
        // Blank frames nobody wrote, or old audio would be heard again.
        for t in end.max(time - FRAMES as i64)..time {
            self.frame(t)
                .iter()
                .for_each(|s| s.store(0, Ordering::Relaxed));
        }
        for (i, frame) in audio.chunks_exact(CHANNELS).enumerate() {
            for (slot, sample) in self.frame(time + i as i64).iter().zip(frame) {
                slot.store(sample.to_bits(), Ordering::Relaxed);
            }
        }
        let new_end = time + (audio.len() / CHANNELS) as i64;
        self.end.fetch_max(new_end, Ordering::Release);
    }

    pub fn read(&self, time: i64, out: &mut [f32]) {
        let end = self.end.load(Ordering::Acquire);
        for (i, frame) in out.chunks_exact_mut(CHANNELS).enumerate() {
            let t = time + i as i64;
            if t < end && t >= end - FRAMES as i64 {
                for (sample, slot) in frame.iter_mut().zip(self.frame(t)) {
                    *sample = f32::from_bits(slot.load(Ordering::Relaxed));
                }
            } else {
                frame.fill(0.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loops_back_and_never_repeats_old_audio() {
        let ring = Box::new(Ring::new());
        let mut out = [9.0; 8];
        ring.write(100, &[1.0, 2.0, 3.0, 4.0]);
        ring.read(99, &mut out);
        assert_eq!(out, [0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 0.0, 0.0]);

        // After a pause, the wrapped-around old audio must be gone.
        ring.write(100 + FRAMES as i64 + 10, &[5.0, 6.0]);
        ring.read(100 + FRAMES as i64, &mut out);
        assert_eq!(out, [0.0; 8]);

        // Reading ahead of the writer is silence.
        ring.read(100 + 3 * FRAMES as i64, &mut out);
        assert_eq!(out, [0.0; 8]);
    }
}
