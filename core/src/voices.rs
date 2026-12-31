//! Tells voices apart. A network (WeSpeaker ResNet34, trained on VoxCeleb, CC BY 4.0) turns a stretch of speech into
//! 256 numbers that are alike for the same person; `Voices` keeps the ones heard so far and says whose turn it was.

use crate::engine::SR;
use std::collections::HashMap;

/// Shorter speech says too little about the voice.
pub const MIN: usize = 2 * SR;
/// Speech enough to add someone new.
const NEW: usize = 3 * SR;
/// More of it makes the answer no better, only slower.
const ENOUGH: usize = 4 * SR;
/// Alike enough to be one of the known voices / too close to one of them to be someone new.
const SAME: f32 = 0.35;
const PERHAPS: f32 = 0.25;
pub const MAX: usize = 8;

const MEL: usize = 80;
const FRAME: usize = 400;
const STEP: usize = 160;
const FFT: usize = 512;

/// The voices of this run.
#[derive(Default)]
pub struct Voices {
    known: Vec<Vec<f32>>,
}

impl Voices {
    /// The number of the voice (from 0) behind `v`, made from `samples` of speech; `None`: can't tell.
    pub fn whose(&mut self, v: &[f32], samples: usize) -> Option<usize> {
        let near = |k: &Vec<f32>| dot(k, v) / dot(k, k).sqrt().max(1e-9);
        let best = self.known.iter().map(near).enumerate().max_by(|a, b| a.1.total_cmp(&b.1));
        let weight = samples.min(ENOUGH) as f32 / SR as f32;
        match best {
            Some((i, p)) if p >= SAME => {
                self.known[i].iter_mut().zip(v).for_each(|(a, b)| *a += b * weight);
                Some(i)
            }
            _ if samples >= NEW && self.known.len() < MAX => {
                self.known.push(v.iter().map(|x| x * weight).collect());
                Some(self.known.len() - 1)
            }
            Some((i, p)) if p >= PERHAPS => Some(i),
            _ => None,
        }
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// The middle of a phrase: its ends may hold someone else's words.
pub fn middle(pcm: &[f32]) -> &[f32] {
    let extra = pcm.len().saturating_sub(ENOUGH);
    &pcm[extra / 2..pcm.len() - extra.div_ceil(2)]
}

// ---- the network ----------------------------------------------------------------------------------------------

/// Channels last: `d[(y * w + x) * c + channel]`, y = frequency, x = time.
struct Map {
    h: usize,
    w: usize,
    c: usize,
    d: Vec<f32>,
}

struct Conv {
    from: usize,
    to: usize,
    size: usize,
    stride: usize,
    /// Panels of `LANES` output channels; in each, for every input value of the window, its `LANES` weights.
    weights: Vec<f32>,
    bias: Vec<f32>,
}

pub struct Net {
    first: Conv,
    blocks: Vec<(Conv, Conv, Option<Conv>)>,
    out: Vec<f32>,
    bias: Vec<f32>,
    mean: Vec<f32>,
    window: Vec<f32>,
    mel: Vec<(usize, Vec<f32>)>,
}

const LANES: usize = 16;
const ROWS: usize = if cfg!(target_arch = "aarch64") { 5 } else { 6 };

impl Net {
    /// From the ONNX file. Its layers are known; only the weights are read.
    pub fn new(file: &[u8]) -> Result<Net, String> {
        let bad = || "not the expected voice model".to_string();
        let (mut tensors, nodes) = onnx(file).ok_or_else(bad)?;
        let mut convs = nodes.into_iter();
        let mut conv = |from: usize, to: usize, size: usize, stride: usize| -> Result<Conv, String> {
            let (w, b) = convs.next().ok_or_else(bad)?;
            let (w, bias) = (tensors.remove(&w).ok_or_else(bad)?, tensors.remove(&b).ok_or_else(bad)?);
            if w.len() != from * to * size * size || bias.len() != to {
                return Err(bad());
            }
            let k = size * size * from;
            let mut weights = vec![0.0; to.div_ceil(LANES) * k * LANES];
            for o in 0..to {
                for i in 0..from {
                    for s in 0..size * size {
                        weights[(o / LANES * k + s * from + i) * LANES + o % LANES] = w[(o * from + i) * size * size + s];
                    }
                }
            }
            Ok(Conv { from, to, size, stride, weights, bias })
        };
        let first = conv(1, 32, 3, 1)?;
        let mut blocks = vec![];
        let mut from = 32;
        for (to, n) in [(32, 3), (64, 4), (128, 6), (256, 3)] {
            for i in 0..n {
                let stride = if i == 0 && to > 32 { 2 } else { 1 };
                let (a, b) = (conv(from, to, 3, stride)?, conv(to, to, 3, 1)?);
                blocks.push((a, b, if stride == 2 { Some(conv(from, to, 1, 2)?) } else { None }));
                from = to;
            }
        }
        let mut take = |name: &str, n: usize| tensors.remove(name).filter(|t| t.len() == n).ok_or_else(bad);
        let (out, bias, mean) = (take("model.seg_1.weight", 256 * 5120)?, take("model.seg_1.bias", 256)?, take("mean_vec", 256)?);
        let window = (0..FRAME).map(|i| 0.54 - 0.46 * (std::f32::consts::TAU * i as f32 / (FRAME - 1) as f32).cos()).collect();
        Ok(Net { first, blocks, out, bias, mean, window, mel: mel() })
    }

    /// What this voice is like: 256 numbers of length 1. `None`: too little sound.
    pub fn voice(&self, pcm: &[f32]) -> Option<Vec<f32>> {
        let mut x = self.first.run(&self.sound(pcm)?);
        relu(&mut x.d);
        for (a, b, side) in &self.blocks {
            let mut y = a.run(&x);
            relu(&mut y.d);
            let mut y = b.run(&y);
            let old = side.as_ref().map(|s| s.run(&x)).unwrap_or(x);
            y.d.iter_mut().zip(&old.d).for_each(|(a, b)| *a = (*a + b).max(0.0));
            x = y;
        }
        // over time: the mean and the spread of every channel at every frequency
        let n = x.c * x.h;
        let mut stats = vec![0.0; 2 * n];
        for c in 0..x.c {
            for y in 0..x.h {
                let line = || (0..x.w).map(|t| x.d[(y * x.w + t) * x.c + c]);
                let mean = line().sum::<f32>() / x.w as f32;
                let var = line().map(|v| (v - mean) * (v - mean)).sum::<f32>() / (x.w.max(2) - 1) as f32;
                stats[c * x.h + y] = mean;
                stats[n + c * x.h + y] = (var + 1e-7).sqrt();
            }
        }
        let mut v: Vec<f32> = self.out.chunks_exact(stats.len()).zip(self.bias.iter().zip(&self.mean)).map(|(w, (b, m))| dot(w, &stats) + b - m).collect();
        let len = dot(&v, &v).sqrt();
        v.iter_mut().for_each(|a| *a /= len);
        len.is_normal().then_some(v)
    }

    /// Log mel spectrum as Kaldi makes it, less its mean over time.
    fn sound(&self, pcm: &[f32]) -> Option<Map> {
        let n = pcm.len().checked_sub(FRAME)? / STEP + 1;
        if n < 16 {
            return None;
        }
        let mut d = vec![0.0; MEL * n];
        for t in 0..n {
            let x = &pcm[t * STEP..t * STEP + FRAME];
            let mean = x.iter().sum::<f32>() / FRAME as f32;
            let (mut re, mut im) = ([0f32; FFT], [0f32; FFT]);
            for i in 0..FRAME {
                let v = (x[i] - mean) - 0.97 * (x[i.max(1) - 1] - mean);
                re[i] = v * 32768.0 * self.window[i];
            }
            crate::meter::fft(&mut re, &mut im);
            for (m, (from, w)) in self.mel.iter().enumerate() {
                let e: f32 = w.iter().enumerate().map(|(i, w)| w * (re[from + i] * re[from + i] + im[from + i] * im[from + i])).sum();
                d[m * n + t] = e.max(f32::EPSILON).ln();
            }
        }
        for line in d.chunks_exact_mut(n) {
            let mean = line.iter().sum::<f32>() / n as f32;
            line.iter_mut().for_each(|v| *v -= mean);
        }
        Some(Map { h: MEL, w: n, c: 1, d })
    }
}

/// Kaldi's 80 triangular filters from 20 to 8000 Hz: the first frequency of each and its weights.
fn mel() -> Vec<(usize, Vec<f32>)> {
    let scale = |f: f64| 1127.0 * (1.0 + f / 700.0).ln();
    let (lo, hi) = (scale(20.0), scale(8000.0));
    let edge = |i: usize| lo + (hi - lo) * i as f64 / (MEL + 1) as f64;
    (0..MEL)
        .map(|m| {
            let (l, c, r) = (edge(m), edge(m + 1), edge(m + 2));
            let w: Vec<(usize, f32)> = (0..FFT / 2)
                .map(|i| (i, scale(i as f64 * SR as f64 / FFT as f64)))
                .map(|(i, f)| (i, ((f - l) / (c - l)).min((r - f) / (r - c)) as f32))
                .filter(|x| x.1 > 0.0)
                .collect();
            (w.first().map_or(0, |x| x.0), w.into_iter().map(|x| x.1).collect())
        })
        .collect()
}

fn relu(x: &mut [f32]) {
    x.iter_mut().for_each(|v| *v = v.max(0.0));
}

/// Adds the product of `ROWS` lines of input with a piece of a weight panel to `acc`.
type Tile = fn(part: &[f32], src: [&[f32]; ROWS], acc: &mut [[f32; LANES]; ROWS]);

fn tile() -> Tile {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
        // SAFETY: the processor has just been found to have these instructions
        return |p, s, a| unsafe { tile_avx2(p, s, a) };
    }
    #[cfg(target_arch = "aarch64")]
    return tile_neon;
    #[cfg(not(target_arch = "aarch64"))]
    tile_plain
}

#[cfg(not(target_arch = "aarch64"))]
fn tile_plain(part: &[f32], src: [&[f32]; ROWS], acc: &mut [[f32; LANES]; ROWS]) {
    for (i, w) in part.chunks_exact(LANES).enumerate() {
        for r in 0..ROWS {
            let v = src[r][i];
            acc[r].iter_mut().zip(w).for_each(|(a, w)| *a += v * w);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn tile_avx2(part: &[f32], src: [&[f32]; ROWS], acc: &mut [[f32; LANES]; ROWS]) {
    use std::arch::x86_64::*;
    let n = part.len() / LANES;
    assert!(src.iter().all(|s| s.len() >= n));
    // SAFETY: `n` groups of `LANES` weights and `n` values of each line are there, as just checked
    unsafe {
        let mut a: [[__m256; 2]; ROWS] = std::array::from_fn(|r| [_mm256_loadu_ps(acc[r].as_ptr()), _mm256_loadu_ps(acc[r].as_ptr().add(8))]);
        for i in 0..n {
            let w = part.as_ptr().add(i * LANES);
            let (w0, w1) = (_mm256_loadu_ps(w), _mm256_loadu_ps(w.add(8)));
            for r in 0..ROWS {
                let v = _mm256_broadcast_ss(&*src[r].as_ptr().add(i));
                a[r][0] = _mm256_fmadd_ps(v, w0, a[r][0]);
                a[r][1] = _mm256_fmadd_ps(v, w1, a[r][1]);
            }
        }
        for r in 0..ROWS {
            _mm256_storeu_ps(acc[r].as_mut_ptr(), a[r][0]);
            _mm256_storeu_ps(acc[r].as_mut_ptr().add(8), a[r][1]);
        }
    }
}

#[cfg(target_arch = "aarch64")]
fn tile_neon(part: &[f32], src: [&[f32]; ROWS], acc: &mut [[f32; LANES]; ROWS]) {
    use std::arch::aarch64::*;
    let n = part.len() / LANES;
    assert!(src.iter().all(|s| s.len() >= n));
    // SAFETY: every 64-bit ARM has NEON; `n` groups of `LANES` weights and `n` values of each line are there
    unsafe {
        let mut a: [float32x4x4_t; ROWS] = std::array::from_fn(|r| vld1q_f32_x4(acc[r].as_ptr()));
        for i in 0..n {
            let w = vld1q_f32_x4(part.as_ptr().add(i * LANES));
            for r in 0..ROWS {
                let v = *src[r].as_ptr().add(i);
                a[r].0 = vfmaq_n_f32(a[r].0, w.0, v);
                a[r].1 = vfmaq_n_f32(a[r].1, w.1, v);
                a[r].2 = vfmaq_n_f32(a[r].2, w.2, v);
                a[r].3 = vfmaq_n_f32(a[r].3, w.3, v);
            }
        }
        for r in 0..ROWS {
            vst1q_f32_x4(acc[r].as_mut_ptr(), a[r]);
        }
    }
}

impl Conv {
    fn run(&self, x: &Map) -> Map {
        assert_eq!(x.c, self.from);
        let add = tile();
        let pad = self.size / 2;
        // zeros around the picture, so the window never leaves it
        let (pw, row) = (x.w + 2 * pad, x.w * x.c);
        let mut p = vec![0.0; (x.h + 2 * pad) * pw * x.c];
        for y in 0..x.h {
            let at = ((y + pad) * pw + pad) * x.c;
            p[at..at + row].copy_from_slice(&x.d[y * row..(y + 1) * row]);
        }
        let (h, w) = (x.h.div_ceil(self.stride), x.w.div_ceil(self.stride));
        let (line, k) = (self.size * self.from, self.size * self.size * self.from);
        let mut d = vec![0.0; h * w * self.to];
        for y in 0..h {
            for (o, panel) in self.weights.chunks_exact(k * LANES).enumerate() {
                let mut bias = [0f32; LANES];
                let lanes = LANES.min(self.to - o * LANES);
                bias[..lanes].copy_from_slice(&self.bias[o * LANES..o * LANES + lanes]);
                for x0 in (0..w).step_by(ROWS) {
                    // the last few places: a full tile that begins outside is moved back to fit
                    let x0 = x0.min(w.saturating_sub(ROWS));
                    let mut acc = [bias; ROWS];
                    let n = ROWS.min(w);
                    for s in 0..self.size {
                        let from = (y * self.stride + s) * pw;
                        let src: [&[f32]; ROWS] = std::array::from_fn(|r| {
                            let at = (from + (x0 + r.min(n - 1)) * self.stride) * self.from;
                            &p[at..at + line]
                        });
                        let part = &panel[s * line * LANES..(s + 1) * line * LANES];
                        add(part, src, &mut acc);
                    }
                    for (r, a) in acc.iter().enumerate().take(n) {
                        let at = (y * w + x0 + r) * self.to + o * LANES;
                        d[at..at + lanes].copy_from_slice(&a[..lanes]);
                    }
                }
            }
        }
        Map { h, w, c: self.to, d }
    }
}

// ---- reading the file -----------------------------------------------------------------------------------------

/// The fields of a protobuf message: their numbers and contents.
struct Fields<'a>(&'a [u8]);

enum Field<'a> {
    Number,
    Bytes(&'a [u8]),
}

impl<'a> Fields<'a> {
    fn int(&mut self) -> Option<u64> {
        let mut r = 0;
        for i in 0..10 {
            let (&b, rest) = self.0.split_first()?;
            self.0 = rest;
            r |= u64::from(b & 127) << (7 * i);
            if b < 128 {
                return Some(r);
            }
        }
        None
    }

    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }

    /// `Some(None)`: the end; `None`: broken.
    fn field(&mut self) -> Option<Option<(u64, Field<'a>)>> {
        if self.0.is_empty() {
            return Some(None);
        }
        let k = self.int()?;
        let v = match k & 7 {
            0 => {
                self.int()?;
                Field::Number
            }
            1 => Field::Bytes(self.bytes(8)?),
            5 => Field::Bytes(self.bytes(4)?),
            2 => {
                let n = self.int()?;
                Field::Bytes(self.bytes(usize::try_from(n).ok()?)?)
            }
            _ => return None,
        };
        Some(Some((k >> 3, v)))
    }

    /// The byte fields with these numbers.
    fn all(mut self, want: &[u64]) -> Option<Vec<(u64, &'a [u8])>> {
        let mut out = vec![];
        while let Some((n, v)) = self.field()? {
            if let (true, Field::Bytes(b)) = (want.contains(&n), v) {
                out.push((n, b));
            }
        }
        Some(out)
    }
}

type Tensors = HashMap<String, Vec<f32>>;

/// The tensors of an ONNX file by name, and the names of the weights and the bias of its convolutions, in order.
fn onnx(file: &[u8]) -> Option<(Tensors, Vec<(String, String)>)> {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let (mut tensors, mut convs) = (HashMap::new(), vec![]);
    let graph = Fields(file).all(&[7])?.first()?.1;
    for (n, b) in Fields(graph).all(&[1, 5])? {
        if n == 1 {
            let node = Fields(b).all(&[1, 4])?;
            if node.iter().any(|(n, b)| *n == 4 && *b == b"Conv") {
                let inputs: Vec<String> = node.iter().filter(|x| x.0 == 1).map(|x| text(x.1)).collect();
                convs.push((inputs.get(1)?.clone(), inputs.get(2)?.clone()));
            }
        } else {
            let t = Fields(b).all(&[4, 8, 9])?;
            let name = text(t.iter().find(|x| x.0 == 8)?.1);
            let data = t.iter().find(|x| x.0 == 9).or_else(|| t.iter().find(|x| x.0 == 4)).map_or(&[][..], |x| x.1);
            tensors.insert(name, data.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect());
        }
    }
    Some((tensors, convs))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(i: usize, tilt: f32) -> Vec<f32> {
        let mut v = vec![0.0; 16];
        v[i] = (1.0 - tilt * tilt).sqrt();
        v[15] = tilt;
        v
    }

    #[test]
    fn voices_get_numbers_in_the_order_they_are_heard() {
        let mut v = Voices::default();
        assert_eq!(v.whose(&unit(0, 0.1), 2 * SR), None, "too short to add someone");
        assert_eq!(v.whose(&unit(0, 0.1), 4 * SR), Some(0));
        assert_eq!(v.whose(&unit(1, 0.1), 4 * SR), Some(1));
        assert_eq!(v.whose(&unit(0, 0.3), 2 * SR), Some(0));
        assert_eq!(v.whose(&unit(2, 0.0), 2 * SR), None);
        for i in 2..12 {
            let n = v.whose(&unit(i, 0.0), 5 * SR);
            assert_eq!(n, (i < MAX).then_some(i));
        }
    }

    #[test]
    fn convolution_is_the_textbook_one() {
        let (from, to, h, w) = (3usize, 20usize, 7usize, 9usize);
        let mut seed = 1u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as f32 / 65536.0 - 0.5
        };
        for (size, stride) in [(3, 1), (3, 2), (1, 2)] {
            let k = size * size * from;
            let raw: Vec<f32> = (0..to * k).map(|_| rnd()).collect(); // output, place in the window, input
            let mut weights = vec![0.0; to.div_ceil(LANES) * k * LANES];
            for o in 0..to {
                for i in 0..k {
                    weights[(o / LANES * k + i) * LANES + o % LANES] = raw[o * k + i];
                }
            }
            let c = Conv { from, to, size, stride, weights, bias: (0..to).map(|_| rnd()).collect() };
            for w in [w, 2] {
                let x = Map { h, w, c: from, d: (0..h * w * from).map(|_| rnd()).collect() };
                let got = c.run(&x);
                assert_eq!((got.h, got.w), (h.div_ceil(stride), w.div_ceil(stride)));
                let pad = (size / 2) as isize;
                for y in 0..got.h {
                    for t in 0..got.w {
                        for o in 0..to {
                            let mut sum = c.bias[o];
                            for i in 0..k {
                                let (s, ch) = (i / from, i % from);
                                let (yy, xx) = ((y * stride + s / size) as isize - pad, (t * stride + s % size) as isize - pad);
                                if (0..h as isize).contains(&yy) && (0..w as isize).contains(&xx) {
                                    sum += raw[o * k + i] * x.d[(yy as usize * w + xx as usize) * from + ch];
                                }
                            }
                            assert!((got.d[(y * got.w + t) * to + o] - sum).abs() < 1e-4, "{size} {stride} {y} {t} {o}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_broken_file_is_refused() {
        for f in [&b""[..], b"hello", &[0x3a, 0xff, 0xff, 0xff, 0xff, 0x7f], &[0x3a, 0]] {
            assert!(Net::new(f).is_err());
        }
    }
}
