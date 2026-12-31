//! Whose voice each phrase of a 16 kHz mono WAV is: `cargo run --release --example voices -- voice.onnx file.wav 0.5-3.2 4-9.1 …`
use translator_core::{engine::SR, voices::{middle, Net, Voices, MIN}};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let net = Net::new(&std::fs::read(&a[0]).expect("model")).expect("model");
    let raw = std::fs::read(&a[1]).expect("sound");
    let pcm: Vec<f32> = raw[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
    let mut all = Voices::default();
    let t = std::time::Instant::now();
    for p in &a[2..] {
        let (s, e) = p.split_once('-').expect("from-to");
        let at = |x: &str| ((x.parse::<f64>().expect("seconds") * SR as f64) as usize).min(pcm.len());
        let x = &pcm[at(s)..at(e)];
        let v = if x.len() >= MIN { net.voice(middle(x)) } else { None };
        let who = v.as_ref().and_then(|v| all.whose(v, x.len()));
        println!("{p} {} {:?}", who.map_or("-".into(), |w| w.to_string()), v.unwrap_or_default().iter().take(4).collect::<Vec<_>>());
    }
    eprintln!("{} ms", t.elapsed().as_millis());
}
