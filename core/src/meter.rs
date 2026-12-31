//! What the sound looks like: its loudness and its spectrum, for the sphere and the level bar.

use crate::engine::SR;

pub const BANDS: usize = 16;
const N: usize = 1024;
/// Lowest and highest frequency shown, Hz.
const RANGE: (f32, f32) = (90.0, 7000.0);
/// Quieter than this (dB) is silence, whatever was heard before.
const FLOOR: f32 = -62.0;
/// From the loudest band down to nothing, dB.
const SPAN: f32 = 34.0;

pub struct Meter {
    last: [f32; N],
    fresh: usize,
    sum: f32,
    /// The loudest band of the last seconds, dB: quiet films move the sphere as much as loud ones.
    top: f32,
}

impl Default for Meter {
    fn default() -> Self {
        Meter { last: [0.0; N], fresh: 0, sum: 0.0, top: FLOOR + SPAN }
    }
}

impl Meter {
    /// Loudness and bands (0 to 100, low to high), once enough new sound has come.
    pub fn feed(&mut self, pcm: &[f32]) -> Option<(f32, [u8; BANDS])> {
        self.sum += pcm.iter().map(|x| x * x).sum::<f32>();
        self.fresh += pcm.len();
        let tail = &pcm[pcm.len().saturating_sub(N)..];
        self.last.copy_within(tail.len().., 0);
        self.last[N - tail.len()..].copy_from_slice(tail);
        if self.fresh < SR / 40 {
            return None;
        }
        let rms = (self.sum / self.fresh as f32).sqrt();
        self.top = (self.top - 4.0 * self.fresh as f32 / SR as f32).max(FLOOR + SPAN);
        (self.sum, self.fresh) = (0.0, 0);
        let power = spectrum(&self.last);
        let hz = SR as f32 / N as f32;
        let edge = |i: usize| RANGE.0 * (RANGE.1 / RANGE.0).powf(i as f32 / BANDS as f32) / hz;
        let db: [f32; BANDS] = std::array::from_fn(|i| {
            let from = edge(i).round() as usize;
            let to = (edge(i + 1).round() as usize).max(from + 1);
            // speech and music lose about 4 dB an octave: without that the high bands would never move
            10.0 * (power[from..to].iter().sum::<f32>() + 1e-12).log10() + 4.0 * (i * 6) as f32 / BANDS as f32
        });
        self.top = db.iter().fold(self.top, |a, &b| a.max(b));
        Some((rms, db.map(|d| if d < FLOOR { 0 } else { (100.0 * (1.0 + (d - self.top) / SPAN)).clamp(0.0, 100.0) as u8 })))
    }
}

/// Power at each frequency; a full-scale sine sums to 1.
fn spectrum(x: &[f32; N]) -> [f32; N / 2] {
    let mut re = std::array::from_fn(|i| x[i] * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos()));
    let mut im = [0f32; N];
    fft(&mut re, &mut im);
    let scale = 4.0 / (N as f32 * N as f32) * 8.0 / 3.0;
    std::array::from_fn(|i| (re[i] * re[i] + im[i] * im[i]) * scale)
}

/// Fourier transform in place; `N` is a power of two.
pub fn fft<const N: usize>(re: &mut [f32; N], im: &mut [f32; N]) {
    for i in 0..N {
        let j = i.reverse_bits() >> (usize::BITS - N.trailing_zeros());
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= N {
        for k in 0..len / 2 {
            let (s, c) = (-std::f32::consts::TAU * k as f32 / len as f32).sin_cos();
            for a in (k..N).step_by(len) {
                let b = a + len / 2;
                let (r, i) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - r, im[a] - i);
                re[a] += r;
                im[a] += i;
            }
        }
        len *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, loud: f32) -> [u8; BANDS] {
        let pcm: Vec<f32> = (0..4800).map(|i| loud * (std::f32::consts::TAU * hz * i as f32 / SR as f32).sin()).collect();
        let mut m = Meter::default();
        pcm.chunks(480).filter_map(|c| m.feed(c)).last().unwrap().1
    }

    #[test]
    fn each_band_answers_to_its_own_frequency() {
        for i in 1..BANDS {
            let hz = RANGE.0 * (RANGE.1 / RANGE.0).powf((i as f32 + 0.5) / BANDS as f32);
            let b = tone(hz, 0.3);
            let top = (0..BANDS).max_by_key(|&k| b[k]).unwrap();
            assert!(top.abs_diff(i) <= usize::from(i < 5), "{hz} Hz: {b:?}");
            assert!(b.iter().enumerate().all(|(k, &v)| k.abs_diff(i) < 4 || v < 40), "{hz} Hz: {b:?}");
        }
        assert_eq!(tone(500.0, 0.0), [0; BANDS]);
        assert_eq!(tone(500.0, 0.0001), [0; BANDS]);
    }
}
