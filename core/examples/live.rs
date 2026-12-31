//! Plays recordings into the engine at real speed and prints what comes out.
//! `live <models dir> '<settings json>' a.wav [b.wav ...]` (16 kHz mono 16-bit; 1.5 s of silence after each)
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use translator_core::{catalog, engine::*, models::Store, settings::Settings};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let store = Store::new(a[1].clone().into(), catalog::get().files.clone(), |_| {});
    let s = Settings::from_value(serde_json::from_str(&a[2]).expect("settings"));
    let verbose = std::env::var("PARTIALS").is_ok();
    let t0 = Instant::now();
    let delays = Arc::new(Mutex::new(vec![]));
    let first = Arc::new(Mutex::new(None::<f32>));
    let (d2, f2) = (delays.clone(), first.clone());
    // EVENTS=1: every caption as JSON with its time, to replay in the subtitle window
    let events = std::env::var("EVENTS").is_ok();
    let e = Engine::start(s, store, move |ev| match ev {
        ev if events => {
            if matches!(ev, Event::Caption(_) | Event::Drop { .. } | Event::Speaker { .. }) {
                println!("{}", serde_json::json!({"at": t0.elapsed().as_millis() as u64, "e": ev}));
            }
        }
        Event::Level { .. } => {}
        Event::Caption(c) => {
            if !c.translation.is_empty() {
                f2.lock().unwrap().get_or_insert(t0.elapsed().as_secs_f32());
            }
            if c.done {
                d2.lock().unwrap().push(c.delay);
                println!("{:6.2} #{}{} {}->{} [{:.1}-{:.1}] {}\n          => {}   ({} ms)", t0.elapsed().as_secs_f32(), c.id, if c.hidden { " (hidden)" } else if c.other { " (other)" } else { "" }, c.src, c.tgt, c.start as f32 / 1e3, c.end as f32 / 1e3, c.text, c.translation, c.delay);
            } else if verbose {
                println!("{:6.2} #{} .. {} | {}", t0.elapsed().as_secs_f32(), c.id, c.text, c.translation);
            }
        }
        ev => println!("{:6.2} {ev:?}", t0.elapsed().as_secs_f32()),
    });
    let mut pcm: Vec<f32> = vec![];
    for f in &a[3..] {
        let b = std::fs::read(f).unwrap();
        let at = b.windows(4).position(|w| w == b"data").unwrap() + 8;
        pcm.extend(b[at..].chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]]) as f32 / 32768.0));
        pcm.extend(vec![0.0; 24_000]);
    }
    pcm.extend(vec![0.0; 40_000]);
    let start = Instant::now();
    for (i, c) in pcm.chunks(1600).enumerate() {
        std::thread::sleep((start + Duration::from_millis(100 * (i as u64 + 1))).saturating_duration_since(Instant::now()));
        e.push(c.to_vec());
    }
    drop(e);
    let d = delays.lock().unwrap();
    println!("phrases {} mean delay {} ms, first translation at {:?} s", d.len(), d.iter().sum::<u64>() / d.len().max(1) as u64, first.lock().unwrap());
}
