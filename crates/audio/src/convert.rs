use std::f64::consts::PI;

use crate::RATE;

const TAPS: usize = 32;
const PHASES: usize = 256;

/// Turns captured packets of any layout and rate into 48 kHz 16-bit stereo.
pub struct Converter {
    channels: usize,
    resampler: Option<Resampler>,
}

impl Converter {
    pub fn new(rate: u32, channels: usize) -> Self {
        Self {
            channels,
            resampler: (rate != RATE).then(|| Resampler::new(rate)),
        }
    }

    pub fn convert(&mut self, input: &[f32]) -> Vec<i16> {
        let frames = input.chunks_exact(self.channels.max(1)).map(downmix);
        let to_i16 = |s: f32| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        match &mut self.resampler {
            None => frames.flatten().map(to_i16).collect(),
            Some(r) => r
                .process(frames)
                .into_iter()
                .flatten()
                .map(to_i16)
                .collect(),
        }
    }
}

fn downmix(frame: &[f32]) -> [f32; 2] {
    const HALF_POWER: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match *frame {
        [mono] => [mono, mono],
        // 5.1 and 7.1: L R C LFE then surround pairs. The LFE is dropped, as is usual.
        [l, r, c, _, ref surrounds @ ..] if matches!(surrounds.len(), 2 | 4) => {
            let mut out = [l + c * HALF_POWER, r + c * HALF_POWER];
            for pair in surrounds.chunks_exact(2) {
                out[0] += pair[0] * HALF_POWER;
                out[1] += pair[1] * HALF_POWER;
            }
            out
        }
        [l, r, ..] => [l, r],
        [] => [0.0; 2],
    }
}

/// Polyphase windowed-sinc resampler to [`RATE`].
struct Resampler {
    /// Input frames per output frame.
    step: f64,
    /// Position of the next output within `history`.
    position: f64,
    history: Vec<[f32; 2]>,
    /// `(PHASES + 1) * TAPS` filter coefficients.
    table: Vec<f32>,
}

impl Resampler {
    fn new(rate: u32) -> Self {
        let step = rate as f64 / RATE as f64;
        // Cut off below the lower Nyquist so downsampling does not alias.
        let cutoff = (1.0 / step).min(1.0) * 0.95;
        let half = TAPS as f64 / 2.0;
        let mut table = Vec::with_capacity((PHASES + 1) * TAPS);
        for phase in 0..=PHASES {
            let fraction = phase as f64 / PHASES as f64;
            let row: Vec<f64> = (0..TAPS)
                .map(|tap| {
                    let x = tap as f64 - (half - 1.0) - fraction;
                    let sinc = if x == 0.0 {
                        1.0
                    } else {
                        (PI * x * cutoff).sin() / (PI * x * cutoff)
                    };
                    let window =
                        0.42 + 0.5 * (PI * x / half).cos() + 0.08 * (2.0 * PI * x / half).cos();
                    sinc * window.max(0.0)
                })
                .collect();
            let sum: f64 = row.iter().sum();
            table.extend(row.iter().map(|c| (c / sum) as f32));
        }
        Self {
            step,
            position: 0.0,
            history: vec![[0.0; 2]; TAPS - 1],
            table,
        }
    }

    fn process(&mut self, input: impl Iterator<Item = [f32; 2]>) -> Vec<[f32; 2]> {
        self.history.extend(input);
        let mut out = Vec::with_capacity((self.history.len() as f64 / self.step) as usize + 1);
        while self.position as usize + TAPS <= self.history.len() {
            let start = self.position as usize;
            let phase = ((self.position - start as f64) * PHASES as f64).round() as usize;
            let row = &self.table[phase * TAPS..][..TAPS];
            let mut frame = [0.0; 2];
            for (c, s) in row.iter().zip(&self.history[start..]) {
                frame[0] += c * s[0];
                frame[1] += c * s[1];
            }
            out.push(frame);
            self.position += self.step;
        }
        let used = (self.position as usize).min(self.history.len());
        self.history.drain(..used);
        self.position -= used as f64;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Resample a sine in uneven packets and compare it with an ideal one.
    fn worst_error(rate: u32, hz: f64) -> f64 {
        let input: Vec<f32> = (0..rate)
            .flat_map(|i| [(2.0 * PI * hz * i as f64 / rate as f64).sin() as f32 * 0.5; 2])
            .collect();
        let mut converter = Converter::new(rate, 2);
        let out: Vec<i16> = input
            .chunks(2 * 441)
            .flat_map(|p| converter.convert(p))
            .collect();
        assert!(
            (out.len() as i64 / 2 - RATE as i64).abs() < 40,
            "wrong length {}",
            out.len() / 2
        );
        // The filter looks `TAPS / 2` input frames ahead of its history padding.
        let delay = TAPS as f64 / 2.0;
        out.chunks_exact(2)
            .enumerate()
            .skip(200)
            .map(|(i, s)| {
                let t = i as f64 / RATE as f64 - delay / rate as f64;
                ((2.0 * PI * hz * t).sin() * 0.5 - s[0] as f64 / 32767.0).abs()
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn resamples_cleanly() {
        for rate in [44_100, 88_200, 96_000, 192_000] {
            let error = worst_error(rate, 1000.0);
            assert!(error < 0.005, "{rate}: {error}");
        }
    }

    #[test]
    fn passthrough_and_downmix() {
        assert_eq!(
            Converter::new(RATE, 2).convert(&[1.0, -1.0]),
            [32767, -32767]
        );
        assert_eq!(Converter::new(RATE, 1).convert(&[0.5]), [16384, 16384]);
        // Sixteen-channel cables carry stereo in the first two channels.
        let mut wide = [0.0; 16];
        wide[0] = 0.5;
        assert_eq!(Converter::new(RATE, 16).convert(&wide), [16384, 0]);
        // Loud surround content clips instead of wrapping.
        assert_eq!(Converter::new(RATE, 6).convert(&[1.0; 6]), [32767, 32767]);
    }
}
