//! Per-output processing: a five-band equalizer and a delay, to fix tone and to
//! line up outputs that play out of sync (a Bluetooth headset lags speakers).
//!
//! The bands and limits here are shared by every backend. PipeWire runs them as
//! a `filter-chain` (its builtin biquads and delay); [`Processor`] runs the same
//! thing in Rust for audio Choral Chambers renders itself (Windows echoes).

/// What kind of filter a band is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandKind {
    LowShelf,
    Peaking,
    HighShelf,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band {
    pub kind: BandKind,
    pub freq: f32,
    pub q: f32,
}

/// The equalizer's bands, low to high.
pub const BANDS: [Band; 5] = [
    Band { kind: BandKind::LowShelf, freq: 80.0, q: 0.707 },
    Band { kind: BandKind::Peaking, freq: 250.0, q: 1.0 },
    Band { kind: BandKind::Peaking, freq: 1000.0, q: 1.0 },
    Band { kind: BandKind::Peaking, freq: 4000.0, q: 1.0 },
    Band { kind: BandKind::HighShelf, freq: 10000.0, q: 0.707 },
];

/// Band gain range, dB.
pub const GAIN_DB: std::ops::RangeInclusive<f32> = -12.0..=12.0;
/// Delay range, milliseconds.
pub const DELAY_MS: std::ops::RangeInclusive<f32> = 0.0..=500.0;

/// One output's processing, and where it plays.
#[derive(Debug, Clone, PartialEq)]
pub struct DspOutput {
    /// Stable id. Routes and echoes that name it play through this processing;
    /// on PipeWire it is also the `node.name` of the output's virtual sink.
    pub key: String,
    /// The device it plays on.
    pub device: String,
    /// Band gains, dB, in [`BANDS`] order.
    pub eq_db: [f32; 5],
    pub delay_ms: f32,
}

impl DspOutput {
    /// Gains and delay within their ranges.
    pub fn clamped(mut self) -> Self {
        for g in &mut self.eq_db {
            *g = g.clamp(*GAIN_DB.start(), *GAIN_DB.end());
        }
        self.delay_ms = self.delay_ms.clamp(*DELAY_MS.start(), *DELAY_MS.end());
        self
    }
}

/// Whether these settings change the sound at all.
pub fn is_active(eq_db: &[f32; 5], delay_ms: f32) -> bool {
    eq_db.iter().any(|g| g.abs() >= 0.05) || delay_ms >= 0.5
}

/// Biquad coefficients (RBJ audio EQ cookbook), normalized so a0 = 1.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Coeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Coeffs {
    fn new(band: Band, gain_db: f32, rate: f32) -> Self {
        use std::f32::consts::PI;
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * band.freq.min(rate * 0.45) / rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * band.q);
        let (b0, b1, b2, a0, a1, a2) = match band.kind {
            BandKind::Peaking => (
                1.0 + alpha * a,
                -2.0 * cos,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cos,
                1.0 - alpha / a,
            ),
            BandKind::LowShelf => {
                let s = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cos + s),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                    a * ((a + 1.0) - (a - 1.0) * cos - s),
                    (a + 1.0) + (a - 1.0) * cos + s,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                    (a + 1.0) + (a - 1.0) * cos - s,
                )
            }
            BandKind::HighShelf => {
                let s = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cos + s),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                    a * ((a + 1.0) + (a - 1.0) * cos - s),
                    (a + 1.0) - (a - 1.0) * cos + s,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos),
                    (a + 1.0) - (a - 1.0) * cos - s,
                )
            }
        };
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
    }
}

/// Transposed direct form II state, one per band and channel.
#[derive(Debug, Clone, Copy, Default)]
struct State {
    z1: f32,
    z2: f32,
}

/// The equalizer and delay over interleaved audio, in place.
pub struct Processor {
    rate: f32,
    channels: usize,
    eq_db: [f32; 5],
    delay_ms: f32,
    /// Bands that change the sound, with their coefficients (flat bands are skipped).
    filters: Vec<(usize, Coeffs)>,
    state: Vec<[State; 5]>,
    /// Delay line, interleaved, as a ring.
    line: Vec<f32>,
    pos: usize,
    delay_frames: usize,
}

impl Processor {
    pub fn new(rate: u32, channels: usize) -> Self {
        let max_frames = (*DELAY_MS.end() / 1000.0 * rate as f32).ceil() as usize + 1;
        Self {
            rate: rate as f32,
            channels,
            eq_db: [0.0; 5],
            delay_ms: 0.0,
            filters: Vec::new(),
            state: vec![[State::default(); 5]; channels],
            line: vec![0.0; max_frames * channels],
            pos: 0,
            delay_frames: 0,
        }
    }

    /// New settings; takes effect on the next block. Filter state is kept, so a
    /// slider moving doesn't click.
    pub fn set(&mut self, eq_db: [f32; 5], delay_ms: f32) {
        if eq_db != self.eq_db {
            self.eq_db = eq_db;
            self.filters = BANDS
                .iter()
                .zip(eq_db)
                .enumerate()
                .filter(|(_, (_, g))| g.abs() >= 0.05)
                .map(|(i, (b, g))| (i, Coeffs::new(*b, g, self.rate)))
                .collect();
        }
        if delay_ms != self.delay_ms {
            self.delay_ms = delay_ms;
            let max = self.line.len() / self.channels - 1;
            self.delay_frames = ((delay_ms / 1000.0) * self.rate).round().clamp(0.0, max as f32) as usize;
        }
    }

    /// Process interleaved samples in place.
    pub fn process(&mut self, samples: &mut [f32]) {
        let ch = self.channels;
        if !self.filters.is_empty() {
            for frame in samples.chunks_exact_mut(ch) {
                for (c, x) in frame.iter_mut().enumerate() {
                    let mut v = *x;
                    for (i, k) in &self.filters {
                        let s = &mut self.state[c][*i];
                        let y = k.b0 * v + s.z1;
                        s.z1 = k.b1 * v - k.a1 * y + s.z2;
                        s.z2 = k.b2 * v - k.a2 * y;
                        v = y;
                    }
                    *x = v;
                }
            }
        }
        // The delay line always runs, so changing the delay later starts from real audio.
        let frames = self.line.len() / ch;
        for frame in samples.chunks_exact_mut(ch) {
            let read = (self.pos + frames - self.delay_frames) % frames;
            for (c, x) in frame.iter_mut().enumerate() {
                self.line[self.pos * ch + c] = *x;
                *x = self.line[read * ch + c];
            }
            self.pos = (self.pos + 1) % frames;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, rate: u32, frames: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let v = (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin();
                [v, v]
            })
            .collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn flat_and_no_delay_leaves_audio_untouched() {
        let mut p = Processor::new(48_000, 2);
        p.set([0.0; 5], 0.0);
        let input = sine(440.0, 48_000, 4800);
        let mut out = input.clone();
        p.process(&mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn a_peaking_boost_raises_its_frequency_and_leaves_others() {
        let rate = 48_000;
        let gain_at = |freq: f32| {
            let mut p = Processor::new(rate, 2);
            p.set([0.0, 0.0, 6.0, 0.0, 0.0], 0.0);
            let mut x = sine(freq, rate, 48_000);
            p.process(&mut x);
            // Skip the filter's settling time.
            20.0 * (rms(&x[24_000..]) / rms(&sine(freq, rate, 48_000)[24_000..])).log10()
        };
        assert!((gain_at(1000.0) - 6.0).abs() < 0.3, "{} dB at 1 kHz", gain_at(1000.0));
        assert!(gain_at(60.0).abs() < 0.5, "{} dB at 60 Hz", gain_at(60.0));
        assert!(gain_at(15_000.0).abs() < 0.5, "{} dB at 15 kHz", gain_at(15_000.0));
    }

    #[test]
    fn shelves_lift_their_ends() {
        let rate = 48_000;
        let mut p = Processor::new(rate, 2);
        p.set([9.0, 0.0, 0.0, 0.0, -9.0], 0.0);
        let mut low = sine(30.0, rate, 48_000);
        p.process(&mut low);
        let lift = 20.0 * (rms(&low[24_000..]) / rms(&sine(30.0, rate, 48_000)[24_000..])).log10();
        assert!((lift - 9.0).abs() < 1.0, "{lift} dB at 30 Hz");
    }

    #[test]
    fn the_delay_shifts_audio_by_whole_frames_across_blocks() {
        let mut p = Processor::new(48_000, 2);
        p.set([0.0; 5], 10.0); // 480 frames
        let mut x: Vec<f32> = (0..2000).flat_map(|i| [i as f32, -(i as f32)]).collect();
        let (a, b) = x.split_at_mut(700 * 2);
        p.process(a);
        p.process(b);
        assert_eq!(&x[..480 * 2], &vec![0.0; 480 * 2][..], "silence first");
        assert_eq!(x[480 * 2], 0.0);
        assert_eq!(x[500 * 2], 20.0);
        assert_eq!(x[1500 * 2 + 1], -1020.0);
    }

    #[test]
    fn activity_and_clamping() {
        assert!(!is_active(&[0.0; 5], 0.0));
        assert!(is_active(&[0.0, 0.0, 0.5, 0.0, 0.0], 0.0));
        assert!(is_active(&[0.0; 5], 40.0));
        let o = DspOutput { key: "k".into(), device: "d".into(), eq_db: [30.0, -30.0, 0.0, 0.0, 0.0], delay_ms: 900.0 }
            .clamped();
        assert_eq!(o.eq_db[..2], [12.0, -12.0]);
        assert_eq!(o.delay_ms, 500.0);
    }
}
