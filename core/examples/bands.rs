//! Prints the bands of a 16 kHz mono WAV, 30 ms pieces: `cargo run --example bands -- file.wav > bands.json`
fn main() {
    let raw = std::fs::read(std::env::args().nth(1).expect("file")).expect("read");
    let pcm: Vec<f32> = raw[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
    let mut m = translator_core::meter::Meter::default();
    let all: Vec<_> = pcm.chunks(480).filter_map(|c| m.feed(c)).collect();
    println!("{}", serde_json::to_string(&all).unwrap());
}
