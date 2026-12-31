//! Dictates a 16 kHz mono 16-bit WAV at real speed: `dictate <models dir> '<settings json>' a.wav`
use std::sync::Arc;
use std::time::{Duration, Instant};
use translator_core::{catalog, dictation::Dictation, models::Store, settings::Settings};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let store = Store::new(a[1].clone().into(), catalog::get().files.clone(), |_| {});
    let s = Settings::from_value(serde_json::from_str(&a[2]).expect("settings"));
    let (t0, d) = (Instant::now(), Arc::new(Dictation::default()));
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let sink = move |e: serde_json::Value| {
        if e["type"] != "level" {
            println!("{:6.2} {e}", t0.elapsed().as_secs_f32());
            let _ = tx.lock().unwrap().send(e["state"].as_str().unwrap_or_default().to_string());
        }
    };
    if let Err(m) = d.start(s, store, false, Arc::new(sink)) {
        return println!("missing: {m:?}");
    }
    let b = std::fs::read(&a[3]).expect("sound");
    let pcm: Vec<f32> = b[44..].chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]]) as f32 / 32768.0).collect();
    for (i, c) in pcm.chunks(320).enumerate() {
        std::thread::sleep((t0 + Duration::from_millis(20 * (i as u64 + 1))).saturating_duration_since(Instant::now()));
        d.push(c.to_vec());
    }
    d.end();
    while rx.recv().is_ok_and(|s| s == "listening" || s == "thinking") {}
}
