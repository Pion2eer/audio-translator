//! Dictation: while it is on, the microphone is written down as it is, without translation. The shells open the
//! microphone, push its sound here and put the finished text into whatever field the person is typing in.

use crate::catalog::{self, VAD};
use crate::engine::{add, thread_count, SR};
use crate::meter::Meter;
use crate::models::Store;
use crate::settings::Settings;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tinyasr::{Models, Transcription};

/// People let go on the last syllable: this much more is heard.
const TAIL: Duration = Duration::from_millis(350);
/// Somebody forgot about it.
const LONGEST: Duration = Duration::from_secs(300);

type Sink = Arc<dyn Fn(Value) + Send + Sync>;

/// Its states go to the windows as `{"type":"dictation","state":…}`: "listening", "thinking", then one of "text" (with
/// `text` and `lang`), "nothing", "silent" (the
/// microphone gives no sound at all: it is unplugged, muted or a virtual one), "error".
#[derive(Default)]
pub struct Dictation {
    now: Mutex<Option<Now>>,
    count: AtomicU64,
}

struct Now {
    id: u64,
    tx: Sender<Vec<f32>>,
    released: Arc<AtomicBool>,
    /// The sound comes from the microphone the translation listens to.
    shared: bool,
    /// To say "listening" once the microphone really gives sound: words said before that are lost.
    waiting: Option<Sink>,
}

impl Now {
    fn hear(&mut self, pcm: Vec<f32>) {
        if let Some(sink) = self.waiting.take() {
            sink(json!({"type": "dictation", "state": "listening"}));
        }
        let _ = self.tx.send(pcm);
    }
}

/// The language dictated in: the chosen one or else the person's own, which is the one they translate into.
pub fn language(s: &Settings) -> Option<&'static catalog::Language> {
    let c = catalog::get();
    let base = |l: &str| c.lang(l).and_then(|l| c.lang(&l.base)).filter(|l| l.asr.is_some());
    base(&s.dictation_lang).or_else(|| base(&s.target_lang)).or_else(|| base(&s.source_lang)).or_else(|| base("en"))
}

impl Dictation {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Now>> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Sound is wanted; a little longer than the person holds on.
    pub fn on(&self) -> bool {
        self.lock().is_some()
    }

    /// `Err`: the models it needs, which aren't there.
    pub fn start(self: &Arc<Self>, s: Settings, store: Arc<Store>, shared: bool, sink: Sink) -> Result<(), Vec<String>> {
        let lang = language(&s).expect("English is in the catalogue");
        let missing = store.missing(&catalog::get().speech_files(&lang.code));
        if !missing.is_empty() {
            return Err(missing);
        }
        let mut now = self.lock();
        if now.is_some() {
            return Ok(());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (id, released) = (self.count.fetch_add(1, Ordering::Relaxed), Arc::new(AtomicBool::new(false)));
        *now = Some(Now { id, tx, released: released.clone(), shared, waiting: Some(sink.clone()) });
        drop(now);
        let me = self.clone();
        std::thread::Builder::new()
            .name("dictation".into())
            .stack_size(8 << 20)
            .spawn(move || {
                let begun = Instant::now();
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    write_down(&s, &store, lang, rx, &released, &sink, &|| me.close(id))
                }));
                me.close(id);
                let e = match r {
                    Ok(Ok(None)) => json!({"type": "dictation", "state": "silent"}),
                    Ok(Ok(Some(t))) if t.is_empty() => json!({"type": "dictation", "state": "nothing"}),
                    Ok(Ok(Some(t))) => json!({"type": "dictation", "state": "text", "text": t, "lang": lang.code}),
                    Ok(Err(e)) => {
                        log::error!("dictation: {e}");
                        json!({"type": "dictation", "state": "error"})
                    }
                    Err(_) => json!({"type": "dictation", "state": "error"}),
                };
                log::info!("dictation in {}: {}, {} characters, {} ms", lang.code, e["state"].as_str().unwrap_or_default(), e["text"].as_str().map_or(0, |t| t.chars().count()), begun.elapsed().as_millis());
                sink(e);
            })
            .expect("thread");
        Ok(())
    }

    pub fn push(&self, pcm: Vec<f32>) {
        if let Some(n) = &mut *self.lock() {
            n.hear(pcm);
        }
    }

    /// Sound for the translation: while the person dictates into the same microphone it isn't to be translated.
    pub fn divert(&self, pcm: Vec<f32>) -> Vec<f32> {
        match &mut *self.lock() {
            Some(n) if n.shared => {
                let silence = vec![0.0; pcm.len()];
                n.hear(pcm);
                silence
            }
            _ => pcm,
        }
    }

    pub fn end(&self) {
        if let Some(n) = &*self.lock() {
            n.released.store(true, Ordering::Relaxed);
        }
    }

    fn close(&self, id: u64) {
        let mut n = self.lock();
        if n.as_ref().is_some_and(|n| n.id == id) {
            *n = None;
        }
    }
}

fn write_down(s: &Settings, store: &Store, lang: &catalog::Language, rx: Receiver<Vec<f32>>, released: &AtomicBool, sink: &Sink, close: &dyn Fn()) -> Result<Option<String>, String> {
    let file = lang.asr.as_ref().ok_or("no recognition")?;
    let mut m = Models::load_file(store.path(file), store.path(VAD)).map_err(|e| format!("{file}: {e}"))?;
    m.set_threads(thread_count(&s.performance));
    let mut t = Transcription::new(&m, lang.asr_code.as_ref().unwrap_or(&lang.code), if s.performance == "eco" { 2 } else { 4 })?;
    let terms: Vec<&str> = s.dictionary.iter().map(|t| t.text.trim()).filter(|t| !t.is_empty()).collect();
    if !terms.is_empty() {
        t.set_context_phrases(&terms, tinyasr::DEFAULT_CONTEXT_SCORE);
    }
    // a first word that begins right with the sound is lost: the recognizer needs some silence before it
    t.push(&[0.0; SR / 2]);
    let (mut text, mut meter) = (String::new(), Meter::default());
    let (begun, mut let_go) = (Instant::now(), None::<Instant>);
    let (mut heard, mut alive) = (0, false);
    loop {
        if released.load(Ordering::Relaxed) || begun.elapsed() > LONGEST {
            if let_go.is_none() {
                sink(json!({"type": "dictation", "state": "thinking"}));
            }
            if let_go.get_or_insert_with(Instant::now).elapsed() >= TAIL {
                break;
            }
        }
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(pcm) => {
                if let Some((rms, bands)) = meter.feed(&pcm) {
                    sink(json!({"type": "level", "rms": rms, "bands": bands, "dictation": true}));
                }
                heard += pcm.len();
                alive |= pcm.iter().any(|x| x.abs() > 1e-6);
                t.push(&pcm);
                t.by_ref().for_each(|w| w.iter().for_each(|w| add(&mut text, w)));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    close();
    // what came while the models were being read
    for pcm in rx.try_iter() {
        heard += pcm.len();
        alive |= pcm.iter().any(|x| x.abs() > 1e-6);
        t.push(&pcm);
    }
    if !alive {
        return Ok(None);
    }
    if heard < SR / 5 {
        return Ok(Some(String::new()));
    }
    t.finish();
    t.for_each(|w| w.iter().for_each(|w| add(&mut text, w)));
    Ok(Some(text.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictates_in_the_persons_own_language_unless_told_otherwise() {
        let mut s = Settings { source_lang: "tr".into(), target_lang: "en-GB".into(), ..Settings::default() };
        assert_eq!(language(&s).unwrap().code, "en");
        s.dictation_lang = "de".into();
        assert_eq!(language(&s).unwrap().code, "de");
        s.dictation_lang = "nonsense".into();
        assert_eq!(language(&s).unwrap().code, "en");
    }

    #[test]
    fn says_which_models_are_missing() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into(), Default::default(), |_| {});
        let d = Arc::new(Dictation::default());
        let missing = d.start(Settings::default(), store, false, Arc::new(|_| {})).unwrap_err();
        assert!(missing.contains(&VAD.to_string()) && missing.len() == 2, "{missing:?}");
        assert!(!d.on());
        assert_eq!(d.divert(vec![1.0]), [1.0]);
    }
}
