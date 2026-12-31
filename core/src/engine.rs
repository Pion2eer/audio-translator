//! The live pipeline: sound in, captions out. One thread listens and recognizes, another translates, so a slow
//! translation never holds up recognition.

use crate::catalog::{self, LID, VAD, VOICE};
use crate::models::Store;
use crate::settings::{Settings, AUTO};
use crate::translate::{Mt, Request};
use crate::voices::{self, Net, Voices};
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tinyasr::{Event as Asr, Models, Session, Vad, VadState, Word};

pub const SR: usize = 16_000;
/// Sound kept from before speech was noticed, so its first syllable isn't lost.
const PREROLL: usize = SR * 6 / 10;
/// Speech needed before the language is judged, and before the judgement is final.
const LID_FIRST: usize = SR * 3 / 2;
const LID_SURE: usize = SR * 3;
/// In a dialogue the other person often answers at once: after a pause this long the language is judged anew,
/// between the languages of the dialogue only, which takes less speech.
const TURN_PAUSE: usize = SR * 3 / 10;
const TURN_FIRST: usize = SR;
const TURN_SURE: usize = SR * 2;
/// Speech between checks that the language is still the same.
const LID_AGAIN: usize = SR * 4;
const MAX_BACKLOG: usize = SR * 12;
/// Sound kept to hear whose voice a phrase was.
const TAPE: usize = SR * 30;
/// A pause after which earlier phrases no longer help with the next one.
const CONTEXT_GAP: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// `listening`: waiting for speech; `speech`: someone is talking; `loading`: models are being read.
    State { state: State },
    Caption(Caption),
    /// The caption turned out to be nothing (a cough, or speech in another language).
    Drop { id: u64 },
    /// Whose voice said the phrase: 0 is the first one heard. Comes after its text; not at all when it is unclear.
    Speaker { id: u64, voice: usize },
    Language { code: String, sure: f32 },
    /// Speech in a language whose models aren't installed.
    Need { lang: String, files: Vec<String> },
    /// How loud it is, and how strong each frequency band is (0 to 100, low to high); about 30 times a second.
    Level { rms: f32, bands: [u8; crate::meter::BANDS] },
    /// The device can't keep up; this much sound was skipped.
    Skipped { ms: u64 },
    Error { code: &'static str, message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Stopped,
    Paused,
    Loading,
    Listening,
    Speech,
}

/// One phrase; later versions with the same id replace earlier ones.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Caption {
    pub id: u64,
    pub src: String,
    pub tgt: String,
    pub text: String,
    pub translation: String,
    /// The text won't change any more.
    pub text_final: bool,
    /// Neither will the translation: the phrase is complete.
    pub done: bool,
    /// Already in the language of the translation: for the history, not for the screen.
    pub hidden: bool,
    /// Two-way conversation: said by the one who speaks the target language.
    pub other: bool,
    /// From the start of the run, ms.
    pub start: u64,
    pub end: u64,
    /// How long after the phrase's last sound it was complete, ms.
    pub delay: u64,
}

enum Msg {
    Audio(Vec<f32>, Instant),
    Reset,
    Quit,
}

type Sink = Arc<dyn Fn(Event) + Send + Sync>;

struct Shared {
    settings: Mutex<Arc<Settings>>,
    store: Arc<Store>,
    sink: Sink,
    queued: AtomicUsize,
    skipped: AtomicU64,
    /// The app's own voice is playing: what the microphone hears now is not to be recognized.
    muted: Mutex<Mute>,
    jobs: Mutex<Jobs>,
    wake: Condvar,
    meter: Mutex<crate::meter::Meter>,
    failed: AtomicBool,
}

#[derive(Default)]
struct Mute {
    on: bool,
    until: Option<Instant>,
}

#[derive(Default)]
struct Jobs {
    finals: VecDeque<Job>,
    partial: Option<Job>,
    quit: bool,
    reset: bool,
}

struct Job {
    c: Caption,
    heard: Instant,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Engine {
    tx: Sender<Msg>,
    sh: Arc<Shared>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

pub fn thread_count(performance: &str) -> usize {
    let n = std::thread::available_parallelism().map_or(4, |n| n.get());
    match performance {
        "eco" => 2.min(n),
        "max" => (n / 2).clamp(2, 8),
        _ => (n / 2).clamp(2, 4),
    }
}

impl Engine {
    pub fn start(settings: Settings, store: Arc<Store>, sink: impl Fn(Event) + Send + Sync + 'static) -> Engine {
        let (tx, rx) = std::sync::mpsc::channel();
        let sh = Arc::new(Shared {
            settings: Mutex::new(Arc::new(settings)),
            store,
            sink: Arc::new(sink),
            queued: AtomicUsize::new(0),
            skipped: AtomicU64::new(0),
            muted: Mutex::default(),
            jobs: Mutex::default(),
            wake: Condvar::new(),
            meter: Mutex::default(),
            failed: AtomicBool::new(false),
        });
        let spawn = |name: &str, f: Box<dyn FnOnce() + Send>| std::thread::Builder::new().name(name.into()).stack_size(8 << 20).spawn(f).expect("thread");
        let (a, b, c) = (sh.clone(), sh.clone(), sh.clone());
        let (say, said) = std::sync::mpsc::channel();
        let threads = vec![
            spawn("speech", Box::new(move || {
                let mut l = Listener::new(a.clone(), rx, say);
                guard(&a, "speech", || l.run());
            })),
            spawn("translate", Box::new(move || guard(&b, "translate", || translate_loop(&b)))),
            spawn("voices", Box::new(move || guard(&c, "voices", || voice_loop(&c, said)))),
        ];
        Engine { tx, sh, threads }
    }

    /// Mono 16 kHz sound, as it is captured; silence too. Never blocks.
    pub fn push(&self, pcm: Vec<f32>) {
        // measured here, not where speech is recognized: that thread may be busy, and the picture has to keep up
        let level = lock(&self.sh.meter).feed(&pcm);
        if let Some((rms, bands)) = level {
            (self.sh.sink)(Event::Level { rms, bands });
        }
        let n = pcm.len();
        if self.sh.queued.load(Ordering::Relaxed) + n > MAX_BACKLOG {
            self.sh.skipped.fetch_add(n as u64, Ordering::Relaxed);
            return;
        }
        self.sh.queued.fetch_add(n, Ordering::Relaxed);
        let _ = self.tx.send(Msg::Audio(pcm, Instant::now()));
    }

    pub fn configure(&self, s: Settings) {
        let old = std::mem::replace(&mut *lock(&self.sh.settings), Arc::new(s.clone()));
        let hears = |s: &Settings| (s.source_lang.clone(), s.target_lang.clone(), s.auto_langs.clone(), s.two_way, s.hide_target, s.performance.clone(), s.dictionary.clone(), s.show == "recognize", s.sensitivity, s.audio.clone());
        if hears(&old) != hears(&s) {
            self.reset();
        }
    }

    /// Ends the current phrase and starts afresh (another source, another language).
    pub fn reset(&self) {
        let _ = self.tx.send(Msg::Reset);
    }

    pub fn set_speaking(&self, on: bool) {
        // the room echoes a little longer than the voice plays
        *lock(&self.sh.muted) = Mute { on, until: (!on).then(|| Instant::now() + Duration::from_millis(350)) };
    }

    /// A worker thread crashed: the engine has to be started again.
    pub fn failed(&self) -> bool {
        self.sh.failed.load(Ordering::Relaxed)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
        for t in self.threads.drain(..1) {
            let _ = t.join();
        }
        // the last phrase still gets its translation
        lock(&self.sh.jobs).quit = true;
        self.sh.wake.notify_all();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

fn guard(sh: &Shared, what: &str, f: impl FnOnce()) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err() {
        log::error!("the {what} thread crashed");
        sh.failed.store(true, Ordering::Relaxed);
        (sh.sink)(Event::Error { code: "crash", message: what.into() });
    }
}

// ---- recognition ----------------------------------------------------------------------------------------------

/// Why a stretch of recognition ended.
enum End {
    Silence,
    Reset,
    Quit,
    /// It is another language: start again in it with this sound. `true`: no need to check the language again.
    Switch(String, Vec<f32>, bool),
}

struct Heard {
    pcm: Vec<f32>,
    /// Samples of speech / of silence since the last speech, in this gate's opinion.
    voiced: usize,
}

struct Listener {
    sh: Arc<Shared>,
    rx: Receiver<Msg>,
    vad: Option<(Vad, VadState)>,
    vad_rest: Vec<f32>,
    vad_on: bool,
    quiet: usize,
    lid: Option<tinyasr::lid::Model>,
    /// Recognizers in memory, the last used first.
    asr: Vec<(String, Arc<Models>)>,
    last_lang: Option<String>,
    /// The language spoken before the current one.
    other_lang: Option<String>,
    next_id: u64,
    /// Samples since the start of the run.
    clock: u64,
    heard_at: Instant,
    state: State,
    needed: Option<(String, Instant)>,
    /// The last sound, up to `clock`.
    tape: VecDeque<f32>,
    phrases: Sender<Said>,
}

impl Listener {
    fn new(sh: Arc<Shared>, rx: Receiver<Msg>, phrases: Sender<Said>) -> Listener {
        Listener { sh, rx, vad: None, vad_rest: vec![], vad_on: false, quiet: 0, lid: None, asr: vec![], last_lang: None, other_lang: None, next_id: 1, clock: 0, heard_at: Instant::now(), state: State::Stopped, needed: None, tape: VecDeque::new(), phrases }
    }

    fn emit(&self, e: Event) {
        (self.sh.sink)(e);
    }

    fn set_state(&mut self, s: State) {
        if self.state != s {
            self.state = s;
            self.emit(Event::State { state: s });
        }
    }

    fn cfg(&self) -> Arc<Settings> {
        lock(&self.sh.settings).clone()
    }

    /// The next sound with everything already waiting (up to 1 s), checked for speech. `Err(None)`: nothing yet.
    fn next(&mut self) -> Result<Heard, Option<End>> {
        let mut pcm = match self.rx.recv_timeout(Duration::from_secs(1)) {
            Ok(Msg::Audio(p, at)) => {
                self.heard_at = at;
                p
            }
            Ok(Msg::Reset) => return Err(Some(End::Reset)),
            Ok(Msg::Quit) | Err(RecvTimeoutError::Disconnected) => return Err(Some(End::Quit)),
            Err(RecvTimeoutError::Timeout) => return Err(None),
        };
        self.sh.queued.fetch_sub(pcm.len(), Ordering::Relaxed);
        let skipped = self.sh.skipped.swap(0, Ordering::Relaxed);
        if skipped > 0 {
            log::warn!("too slow: {} ms of sound skipped", skipped * 1000 / SR as u64);
            self.emit(Event::Skipped { ms: skipped * 1000 / SR as u64 });
            self.clock += skipped;
            self.tape.clear();
        }
        {
            let m = lock(&self.sh.muted);
            if m.on || m.until.is_some_and(|t| self.heard_at < t) {
                pcm.fill(0.0);
            }
        }
        self.clock += pcm.len() as u64;
        if self.cfg().speakers {
            self.tape.extend(&pcm);
            let extra = self.tape.len().saturating_sub(TAPE);
            self.tape.drain(..extra);
        } else if !self.tape.is_empty() {
            self.tape = VecDeque::new();
        }
        let voiced = self.gate(&pcm);
        Ok(Heard { pcm, voiced })
    }

    /// Sends the sound of a finished phrase to find out whose voice it is.
    fn ask_whose(&self, c: &Caption) {
        let begin = self.clock - self.tape.len() as u64;
        let at = |ms: u64| (ms * SR as u64 / 1000).clamp(begin, self.clock) as usize - begin as usize;
        let (a, b) = (at(c.start), at(c.end));
        if !c.hidden && b >= a + voices::MIN {
            let _ = self.phrases.send(Said { id: c.id, pcm: self.tape.range(a..b).copied().collect() });
        }
    }

    /// Samples of speech in `pcm`; also keeps count of the silence after it.
    fn gate(&mut self, pcm: &[f32]) -> usize {
        let on = 0.85 - 0.006 * self.cfg().sensitivity as f32;
        let Some((vad, st)) = &mut self.vad else { return 0 };
        self.vad_rest.extend_from_slice(pcm);
        let mut voiced = 0;
        let n = self.vad_rest.len() / tinyasr_chunk() * tinyasr_chunk();
        for c in self.vad_rest[..n].chunks_exact(tinyasr_chunk()) {
            let p = vad.chunk(st, c);
            self.vad_on = p >= if self.vad_on { on - 0.15 } else { on };
            if self.vad_on {
                voiced += c.len();
                self.quiet = 0;
            } else {
                self.quiet += c.len();
            }
        }
        self.vad_rest.drain(..n);
        voiced
    }

    fn run(&mut self) {
        let mut before: VecDeque<f32> = VecDeque::new();
        let mut run_of_speech = 0;
        let mut worked = Instant::now();
        loop {
            if self.vad.is_none() && self.sh.store.has(VAD) {
                match std::fs::read(self.sh.store.path(VAD)).map_err(|e| e.to_string()).and_then(|b| Vad::from_onnx(&b).map_err(String::from)) {
                    Ok(v) => self.vad = Some((v, VadState::new())),
                    Err(e) => return self.emit(Event::Error { code: "model", message: format!("{VAD}: {e}") }),
                }
            }
            let ready = self.vad.is_some();
            self.set_state(if ready { State::Listening } else { State::Loading });
            let h = match self.next() {
                Ok(h) => h,
                Err(Some(End::Quit)) => return,
                Err(Some(_)) => {
                    before.clear();
                    self.last_lang = None;
                    self.other_lang = None;
                    self.needed = None;
                    lock(&self.sh.jobs).reset = true;
                    continue;
                }
                Err(None) => {
                    self.rest(worked);
                    continue;
                }
            };
            before.extend(&h.pcm);
            run_of_speech = if h.voiced > 0 { run_of_speech + h.voiced } else { 0 };
            // a click isn't speech: ask for 0.1 s of it
            if run_of_speech < SR / 10 {
                let extra = before.len().saturating_sub(PREROLL);
                before.drain(..extra);
                self.rest(worked);
                continue;
            }
            run_of_speech = 0;
            self.set_state(State::Speech);
            let sound: Vec<f32> = before.drain(..).collect();
            match self.turn(sound) {
                Ok(End::Quit) => return,
                Ok(End::Reset) => {
                    self.last_lang = None;
                    self.other_lang = None;
                    lock(&self.sh.jobs).reset = true;
                }
                Ok(_) => {}
                Err(e) => {
                    log::error!("recognition: {e}");
                    self.emit(Event::Error { code: "model", message: e });
                }
            }
            worked = Instant::now();
        }
    }

    /// Frees the models after a long quiet time.
    fn rest(&mut self, worked: Instant) {
        let m = self.cfg().unload_minutes as u64;
        if m > 0 && !self.asr.is_empty() && worked.elapsed() > Duration::from_secs(m * 60) {
            log::info!("recognition models freed after {m} min without speech");
            self.asr.clear();
            self.lid = None;
        }
    }

    /// The languages to choose among; one: no choice.
    fn candidates(&self, s: &Settings) -> Vec<String> {
        let c = catalog::get();
        let base = |l: &str| c.lang(l).map(|x| x.base.clone()).unwrap_or_default();
        if s.two_way {
            let other = base(&s.target_lang);
            if s.source_lang != AUTO && c.lang(&other).is_some_and(|l| l.asr.is_some()) {
                return vec![s.source_lang.clone(), other];
            }
        }
        if s.source_lang != AUTO {
            let own = base(&s.target_lang);
            // to tell the target language from the spoken one; without its models everything counts as spoken
            if hides(s) && own != base(&s.source_lang) && c.lang(&own).is_some_and(|l| l.asr.is_some()) {
                let mut files = c.speech_files(&own);
                files.push(LID.into());
                if self.sh.store.missing(&files).is_empty() {
                    return vec![s.source_lang.clone(), own];
                }
            }
            return vec![s.source_lang.clone()];
        }
        if !s.auto_langs.is_empty() {
            return s.auto_langs.clone();
        }
        c.languages.iter().filter(|l| l.asr.is_some()).map(|l| l.code.clone()).collect()
    }

    fn detect(&mut self, pcm: &[f32], cands: &[String]) -> Result<Option<(String, f32)>, String> {
        if self.lid.is_none() {
            let read = |f: &str| std::fs::read(self.sh.store.path(f)).map_err(|e| format!("{f}: {e}"));
            let mut m = tinyasr::lid::Model::from_bytes(&read(LID)?)?;
            m.set_vad(&read(VAD)?)?;
            m.set_threads(thread_count(&self.cfg().performance));
            self.lid = Some(m);
        }
        let list: Vec<&str> = cands.iter().map(String::as_str).collect();
        let t = Instant::now();
        let r = self.lid.as_ref().and_then(|m| m.detect(pcm, &list));
        log::debug!("language of {} ms: {r:?} in {} ms", pcm.len() * 1000 / SR, t.elapsed().as_millis());
        Ok(r.and_then(|(l, p)| catalog::get().by_spoken(&l).map(|x| (x.code.clone(), p))))
    }

    fn recognizer(&mut self, lang: &str) -> Result<Arc<Models>, String> {
        let file = catalog::get().lang(lang).and_then(|l| l.asr.clone()).ok_or_else(|| format!("no recognition for {lang}"))?;
        if let Some(i) = self.asr.iter().position(|a| a.0 == file) {
            let a = self.asr.remove(i);
            self.asr.insert(0, a);
        } else {
            let t = Instant::now();
            let mut m = Models::load_file(self.sh.store.path(&file), self.sh.store.path(VAD)).map_err(|e| format!("{file}: {e}"))?;
            m.set_threads(thread_count(&self.cfg().performance));
            self.asr.truncate(1);
            self.asr.insert(0, (file.clone(), Arc::new(m)));
            log::info!("recognizer {file} loaded in {} ms", t.elapsed().as_millis());
        }
        Ok(self.asr[0].1.clone())
    }

    /// Everything from the first sound of speech to the silence after it.
    fn turn(&mut self, mut sound: Vec<f32>) -> Result<End, String> {
        let s = self.cfg();
        let cands = self.candidates(&s);
        let choose = cands.len() > 1;
        // a chosen language is assumed until the speech proves to be the other one
        let mut lang = if choose && (s.source_lang == AUTO || s.two_way) { self.last_lang.clone().filter(|l| cands.contains(l)) } else { cands.first().cloned() };
        if lang.is_none() {
            let mut voiced = SR / 10;
            while voiced < LID_FIRST && self.quiet < SR * 7 / 10 {
                match self.next() {
                    Ok(h) => {
                        voiced += h.voiced;
                        sound.extend(h.pcm);
                    }
                    Err(Some(e)) => return Ok(e),
                    Err(None) => {}
                }
            }
            let Some((l, p)) = self.detect(&sound, &cands)? else { return Ok(End::Silence) };
            self.emit(Event::Language { code: l.clone(), sure: p });
            lang = Some(l);
        }
        let mut sure = false;
        loop {
            let l = lang.clone().expect("language");
            if !self.installed(&s, &l) {
                // wait for the end of this speech; the app is fetching the models meanwhile
                self.last_lang = None;
                while self.quiet < SR {
                    if let Err(Some(e)) = self.next() {
                        return Ok(e);
                    }
                }
                return Ok(End::Silence);
            }
            if let Some(p) = self.last_lang.replace(l.clone()).filter(|p| *p != l) {
                self.other_lang = Some(p);
            }
            let models = self.recognizer(&l)?;
            match self.session(&models, &s, &l, std::mem::take(&mut sound), &cands, sure)? {
                End::Switch(to, rest, known) => {
                    log::info!("language changed: {l} -> {to}");
                    self.emit(Event::Language { code: to.clone(), sure: 1.0 });
                    lang = Some(to);
                    sound = rest;
                    sure = known;
                }
                e => return Ok(e),
            }
        }
    }

    fn installed(&mut self, s: &Settings, lang: &str) -> bool {
        let c = catalog::get();
        let mut files = c.speech_files(lang);
        if s.show != "recognize" {
            files.extend(c.translation_files(lang, &target(s, lang)));
        }
        let missing = self.sh.store.missing(&files);
        if missing.is_empty() {
            return true;
        }
        if self.needed.as_ref().is_none_or(|(l, t)| l != lang || t.elapsed() > Duration::from_secs(20)) {
            self.needed = Some((lang.into(), Instant::now()));
            self.emit(Event::Need { lang: lang.into(), files: missing });
        }
        false
    }

    /// One recognition session, in one language.
    fn session(&mut self, models: &Models, s: &Settings, lang: &str, sound: Vec<f32>, cands: &[String], sure: bool) -> Result<End, String> {
        let eco = s.performance == "eco";
        let code = catalog::get().lang(lang).and_then(|l| l.asr_code.clone()).unwrap_or_else(|| lang.into());
        let opt = tinyasr::Options { beam: match s.performance.as_str() { "eco" => 1, "max" => 6, _ => 4 }, low_cpu: eco, ..Default::default() };
        let mut asr = Session::new(models, &code, opt)?;
        let terms: Vec<&str> = s.dictionary.iter().map(|t| t.text.trim()).filter(|t| !t.is_empty()).collect();
        if !terms.is_empty() {
            asr.set_context_phrases(&terms, tinyasr::DEFAULT_CONTEXT_SCORE);
        }
        let mut out = Phrases::new(self, lang, &target(s, lang), self.clock.saturating_sub(sound.len() as u64));
        let choose = cands.len() > 1;
        let mut settled = !choose || sure;
        // the languages of this dialogue: this one, the target and the one spoken before
        let mut pair = vec![lang.to_string()];
        if choose {
            let own = catalog::get().lang(&s.target_lang).map(|t| t.base.clone());
            for l in own.into_iter().chain(self.other_lang.clone()) {
                if cands.contains(&l) && !pair.contains(&l) {
                    pair.push(l);
                }
            }
        }
        // a chosen language is left only for good reasons, the more so when the two sound alike; back to it, for any
        let strict = if s.source_lang == AUTO || s.two_way || s.source_lang != lang { 0.0 } else if cands.last().is_some_and(|l| alike(lang, l)) { 0.2 } else { 0.05 };
        let mut total = sound.len();
        let mut paused = false;
        let mut turn: Option<Turn> = None;
        let mut held: Vec<Asr> = vec![];
        let mut voiced = sound.len().saturating_sub(PREROLL / 2);
        // for checking the language: everything until it is settled, then the last seconds
        let mut recent = sound.clone();
        let (mut since_check, mut doubts) = (0, 0);
        let mut pcm = sound;
        loop {
            let mut news = asr.push(&pcm);
            if let Some(t) = &mut turn {
                // what was said before the pause goes on; what came after it waits for its language
                out.take(self, s, t.split(news));
                news = vec![];
                let ended = self.quiet > SR / 2;
                if t.voiced >= TURN_FIRST || ended {
                    let last = ended || t.voiced >= TURN_SURE;
                    match self.detect(&t.pcm, &pair)? {
                        Some((l, p)) if l != lang && p > strict + if last { 0.5 } else { 0.6 } => {
                            let rest = t.split(asr.finish());
                            out.take(self, s, rest);
                            out.finish(self, s);
                            return Ok(End::Switch(l, std::mem::take(&mut t.pcm), true));
                        }
                        Some((l, _)) if l != lang && !last => {}
                        None if !ended => {}
                        _ => news = turn.take().map(Turn::release).unwrap_or_default(),
                    }
                }
            }
            held.extend(news);
            if choose {
                let ended = self.quiet > SR / 2;
                let first = if cands.len() == 2 { TURN_FIRST } else { LID_FIRST };
                if !settled && (voiced >= first || ended) {
                    let other = self.detect(&recent, cands)?.filter(|(l, _)| l != lang);
                    match other {
                        Some((l, p)) if p > 0.6 + strict || ((ended || voiced >= LID_SURE) && p > 0.45 + strict) => {
                            out.discard(self);
                            return Ok(End::Switch(l, recent, false));
                        }
                        Some(_) if voiced < LID_SURE && !ended => {}
                        _ => settled = true,
                    }
                } else if settled && since_check >= LID_AGAIN {
                    since_check = 0;
                    let keep = recent.len().saturating_sub(6 * SR);
                    recent.drain(..keep);
                    match self.detect(&recent, cands)? {
                        Some((l, p)) if l != lang && p > 0.8 => {
                            doubts += 1;
                            if doubts == 2 {
                                held.extend(asr.finish());
                                out.take(self, s, held);
                                out.finish(self, s);
                                return Ok(End::Switch(l, vec![], false));
                            }
                        }
                        _ => doubts = 0,
                    }
                }
            }
            if settled {
                out.take(self, s, std::mem::take(&mut held));
            }
            // In a conversation the next speaker may use the other language, so sessions end sooner there.
            let patience = if choose { SR * 12 / 10 } else { SR * 25 / 10 };
            if self.quiet >= patience {
                held.extend(asr.finish());
                out.take(self, s, held);
                out.finish(self, s);
                return Ok(End::Silence);
            }
            match self.next() {
                Ok(h) => {
                    voiced += h.voiced;
                    since_check += h.voiced;
                    if choose {
                        recent.extend_from_slice(&h.pcm);
                        total += h.pcm.len();
                        if let Some(t) = &mut turn {
                            t.pcm.extend_from_slice(&h.pcm);
                            t.voiced += h.voiced;
                        } else if h.voiced > 0 && std::mem::take(&mut paused) && settled && pair.len() > 1 {
                            let from = recent.len().saturating_sub(h.pcm.len() + TURN_PAUSE);
                            let pcm = recent[from..].to_vec();
                            turn = Some(Turn { from: (total - pcm.len()) as f32 / SR as f32, pcm, voiced: h.voiced, words: vec![], partial: None });
                        }
                        paused |= self.quiet >= TURN_PAUSE;
                    }
                    pcm = h.pcm;
                }
                Err(None) => pcm = vec![],
                Err(Some(e)) => {
                    held.extend(turn.take().map(Turn::release).unwrap_or_default());
                    held.extend(asr.finish());
                    out.take(self, s, held);
                    out.finish(self, s);
                    return Ok(e);
                }
            }
        }
    }
}

/// Speech after a pause whose language isn't known yet.
struct Turn {
    /// When it began, in the session's seconds.
    from: f32,
    pcm: Vec<f32>,
    voiced: usize,
    words: Vec<Word>,
    partial: Option<Asr>,
}

impl Turn {
    /// Keeps the words of this turn and gives back the events with those before it.
    fn split(&mut self, events: Vec<Asr>) -> Vec<Asr> {
        let from = self.from;
        let before = |w: &Word| w.start < from;
        let mut out = vec![];
        for e in events {
            match e {
                Asr::Commit(w) => {
                    let (a, b): (Vec<Word>, Vec<Word>) = w.into_iter().partition(before);
                    self.words.extend(b);
                    self.partial = None;
                    if !a.is_empty() {
                        out.push(Asr::Commit(a));
                    }
                }
                Asr::Partial { open, tail } => {
                    let old = |w: &[Word]| w.iter().filter(|w| before(w)).cloned().collect::<Vec<_>>();
                    out.push(Asr::Partial { open: old(&open), tail: old(&tail) });
                    self.partial = Some(Asr::Partial { open, tail });
                }
                e => out.push(e),
            }
        }
        out
    }

    /// The same language after all: everything that waited.
    fn release(self) -> Vec<Asr> {
        let words = (!self.words.is_empty()).then_some(Asr::Commit(self.words));
        words.into_iter().chain(self.partial).collect()
    }
}

/// Languages easily taken for each other by ear.
fn alike(a: &str, b: &str) -> bool {
    const GROUPS: [&[&str]; 8] = [&["ru", "uk", "be"], &["cs", "sk"], &["hr", "sr", "bs", "sl"], &["es", "pt", "gl", "ca", "it"], &["da", "no", "nb", "nn", "sv"], &["hi", "ur"], &["tr", "az"], &["id", "ms"]];
    let base = |l: &str| l.split('-').next().unwrap_or_default().to_string();
    let (a, b) = (base(a), base(b));
    GROUPS.iter().any(|g| g.contains(&a.as_str()) && g.contains(&b.as_str()))
}

/// Speech in the target language is kept off the screen (in a two-way conversation it is translated instead).
fn hides(s: &Settings) -> bool {
    s.hide_target && s.show != "recognize" && !(s.two_way && s.source_lang != AUTO)
}

fn tinyasr_chunk() -> usize {
    512
}

/// Speech in `lang` is translated into this.
pub fn target(s: &Settings, lang: &str) -> String {
    let c = catalog::get();
    let base = |l: &str| c.lang(l).map(|x| x.base.clone());
    if s.two_way && s.source_lang != AUTO && base(&s.target_lang) == base(lang) { s.source_lang.clone() } else { s.target_lang.clone() }
}

// ---- words into phrases ---------------------------------------------------------------------------------------

struct Phrases {
    lang: String,
    tgt: String,
    hidden: bool,
    other: bool,
    /// Run time (samples) at which the session's own clock was 0.
    origin: u64,
    cur: Caption,
    /// Final words of the phrase so far; `cur.text` also has the words that may change.
    fixed: String,
    shown: bool,
}

impl Phrases {
    fn new(l: &mut Listener, lang: &str, tgt: &str, origin: u64) -> Phrases {
        let (s, c) = (l.cfg(), catalog::get());
        let own = c.lang(&s.target_lang).is_some_and(|t| t.base == lang);
        let mut p = Phrases { lang: lang.into(), tgt: tgt.into(), hidden: own && hides(&s), other: own && s.two_way && s.source_lang != AUTO, origin, cur: Caption::default(), fixed: String::new(), shown: false };
        p.fresh(l);
        p
    }

    fn fresh(&mut self, l: &mut Listener) {
        self.cur = Caption { id: l.next_id, src: self.lang.clone(), tgt: self.tgt.clone(), hidden: self.hidden, other: self.other, ..Caption::default() };
        l.next_id += 1;
        self.fixed.clear();
        self.shown = false;
    }

    fn translates(&self, s: &Settings) -> bool {
        s.show != "recognize" && catalog::get().lang(&self.tgt).is_some_and(|t| t.base != self.lang)
    }

    fn ms(&self, t: f32) -> u64 {
        self.origin * 1000 / SR as u64 + (t.max(0.0) * 1000.0) as u64
    }

    fn take(&mut self, l: &mut Listener, s: &Settings, events: Vec<Asr>) {
        let mut open = None;
        for e in events {
            match e {
                Asr::Commit(words) => {
                    open = None;
                    for (i, w) in words.iter().enumerate() {
                        if self.fixed.is_empty() {
                            self.cur.start = self.ms(w.start);
                        }
                        add(&mut self.fixed, w);
                        self.cur.end = self.ms(w.end);
                        let last = i + 1 == words.len();
                        if ends_sentence(&w.text, last) || self.fixed.chars().count() > 300 {
                            self.finish(l, s);
                        }
                    }
                }
                Asr::Partial { open: a, tail: b } => open = Some((a, b)),
                Asr::Replace(_) | Asr::Eou { .. } => {}
            }
        }
        if let Some((a, b)) = open {
            let mut text = self.fixed.clone();
            for w in a.iter().chain(&b) {
                if text.is_empty() {
                    self.cur.start = self.ms(w.start);
                }
                add(&mut text, w);
                self.cur.end = self.ms(w.end);
            }
            if text != self.cur.text && (!text.is_empty() || self.shown) {
                self.cur.text = text;
                self.shown = true;
                (l.sh.sink)(Event::Caption(self.cur.clone()));
                // the first word or two are mostly guesses: translating them only makes the window flicker
                if s.fast && self.translates(s) && self.cur.text.chars().count() >= 8 {
                    lock(&l.sh.jobs).partial = Some(Job { c: self.cur.clone(), heard: l.heard_at });
                    l.sh.wake.notify_all();
                }
            }
        }
    }

    /// The phrase is complete: its text is final and goes to be translated.
    fn finish(&mut self, l: &mut Listener, s: &Settings) {
        let text = self.fixed.trim().to_string();
        if !text.chars().any(char::is_alphanumeric) {
            return self.discard(l);
        }
        self.cur.text = text;
        self.cur.text_final = true;
        let translate = self.translates(s);
        // the time since the phrase's last word, by the run's clock, plus what is still waiting
        let late = (l.clock * 1000 / SR as u64).saturating_sub(self.cur.end) + l.heard_at.elapsed().as_millis() as u64;
        self.cur.delay = late;
        self.cur.done = !translate;
        (l.sh.sink)(Event::Caption(self.cur.clone()));
        l.ask_whose(&self.cur);
        if translate {
            let mut j = lock(&l.sh.jobs);
            if j.partial.as_ref().is_some_and(|p| p.c.id <= self.cur.id) {
                j.partial = None;
            }
            j.finals.push_back(Job { c: self.cur.clone(), heard: Instant::now() });
            drop(j);
            l.sh.wake.notify_all();
        }
        self.fresh(l);
    }

    fn discard(&mut self, l: &mut Listener) {
        if self.shown {
            let mut j = lock(&l.sh.jobs);
            if j.partial.as_ref().is_some_and(|p| p.c.id == self.cur.id) {
                j.partial = None;
            }
            drop(j);
            (l.sh.sink)(Event::Drop { id: self.cur.id });
        }
        self.fresh(l);
    }
}

pub(crate) fn add(s: &mut String, w: &Word) {
    if !s.is_empty() && !w.join {
        s.push(' ');
    }
    s.push_str(&w.text);
}

/// Does a sentence end with this word? A short word with a dot inside a row of words may be an abbreviation ("Dr.").
fn ends_sentence(w: &str, last: bool) -> bool {
    let w = w.trim_end_matches(['"', '\'', '»', '”', '’', ')', '」', '』']);
    if w.ends_with("...") || w.ends_with('…') {
        return false;
    }
    match w.chars().last() {
        Some('.') => last || w.chars().count() > 4 || w.chars().next().is_some_and(char::is_lowercase),
        Some(c) => matches!(c, '!' | '?' | '。' | '！' | '？' | '؟' | '۔' | '।' | '॥' | '։' | '။' | '។' | '።' | '؛'),
        None => false,
    }
}

// ---- whose voice ----------------------------------------------------------------------------------------------

struct Said {
    id: u64,
    pcm: Vec<f32>,
}

/// Apart from the rest, so that text never waits for it.
fn voice_loop(sh: &Shared, phrases: Receiver<Said>) {
    let (mut net, mut voices, mut broken) = (None, Voices::default(), false);
    loop {
        let p = match phrases.recv_timeout(Duration::from_secs(60)) {
            Ok(p) => p,
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                net = None; // read again in a moment when needed
                continue;
            }
        };
        if broken || !sh.store.has(VOICE) {
            continue;
        }
        let t = Instant::now();
        if net.is_none() {
            match std::fs::read(sh.store.path(VOICE)).map_err(|e| e.to_string()).and_then(|b| Net::new(&b)) {
                Ok(n) => net = Some(n),
                Err(e) => {
                    broken = true;
                    log::error!("{VOICE}: {e}");
                    continue;
                }
            }
        }
        let who = net.as_ref().and_then(|n| n.voice(voices::middle(&p.pcm))).and_then(|v| voices.whose(&v, p.pcm.len()));
        log::debug!("phrase {}: voice {who:?} by {} ms of sound, in {} ms", p.id, p.pcm.len() * 1000 / SR, t.elapsed().as_millis());
        if let Some(voice) = who {
            (sh.sink)(Event::Speaker { id: p.id, voice });
        }
    }
}

// ---- translation ----------------------------------------------------------------------------------------------

fn translate_loop(sh: &Shared) {
    let mut mt = Mt::new(sh.store.clone());
    let mut before: HashMap<String, VecDeque<String>> = HashMap::new();
    let mut last = Instant::now();
    let mut done_id = 0;
    let mut threads = 0;
    loop {
        let (job, is_final) = {
            let mut j = lock(&sh.jobs);
            loop {
                if std::mem::take(&mut j.reset) {
                    before.clear();
                }
                if let Some(x) = j.finals.pop_front() {
                    break (x, true);
                }
                if j.quit {
                    return;
                }
                if let Some(x) = j.partial.take() {
                    break (x, false);
                }
                let (g, timeout) = sh.wake.wait_timeout(j, Duration::from_secs(30)).unwrap_or_else(|e| e.into_inner());
                j = g;
                let m = lock(&sh.settings).unload_minutes as u64;
                if timeout.timed_out() && m > 0 && mt.loaded() && last.elapsed() > Duration::from_secs(m * 60) {
                    log::info!("translation models freed after {m} min without work");
                    mt.unload();
                }
            }
        };
        if !is_final && job.c.id <= done_id {
            continue;
        }
        let s = lock(&sh.settings).clone();
        let n = thread_count(&s.performance);
        if n != threads {
            threads = n;
            mt.unload();
            mt.threads = n;
        }
        if last.elapsed() > CONTEXT_GAP {
            before.clear();
        }
        last = Instant::now();
        let ctx = before.entry(job.c.src.clone()).or_default();
        while ctx.len() > s.context_phrases as usize {
            ctx.pop_front();
        }
        let eco = s.performance == "eco";
        let context: &[String] = if is_final || !eco { ctx.make_contiguous() } else { &[] };
        let r = mt.translate(&Request { src: &job.c.src, tgt: &job.c.tgt, text: &job.c.text, context, dictionary: &s.dictionary, beam: if !is_final { 1 } else if eco { 2 } else { 4 } });
        let mut c = job.c;
        match r {
            Ok(t) => c.translation = t,
            Err(e) => {
                log::error!("translation {} -> {}: {e}", c.src, c.tgt);
                (sh.sink)(Event::Error { code: "model", message: e });
            }
        }
        if is_final {
            done_id = c.id;
            c.done = true;
            c.delay += job.heard.elapsed().as_millis() as u64;
            ctx.push_back(c.text.clone());
            log::debug!("phrase {}: {} chars {} -> {}, translated in {} ms, {} ms after its last word", c.id, c.text.chars().count(), c.src, c.tgt, last.elapsed().as_millis(), c.delay);
        }
        (sh.sink)(Event::Caption(c));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentence_ends() {
        for (w, last, is) in [("done.", false, true), ("Dr.", false, false), ("Dr.", true, true), ("so...", true, false), ("What?\"", false, true), ("好。", false, true), ("word", true, false), ("он.", false, true)] {
            assert_eq!(ends_sentence(w, last), is, "{w} {last}");
        }
    }

    #[test]
    fn a_turn_waits_for_its_language() {
        let w = |t: &str, start: f32| Word { text: t.into(), start, end: start + 0.2, join: false };
        let mut t = Turn { from: 2.0, pcm: vec![], voiced: 0, words: vec![], partial: None };
        let out = t.split(vec![Asr::Commit(vec![w("a", 1.0), w("b", 2.1)]), Asr::Partial { open: vec![w("c", 2.4)], tail: vec![] }]);
        assert_eq!(out, vec![Asr::Commit(vec![w("a", 1.0)]), Asr::Partial { open: vec![], tail: vec![] }]);
        assert_eq!(t.release(), vec![Asr::Commit(vec![w("b", 2.1)]), Asr::Partial { open: vec![w("c", 2.4)], tail: vec![] }]);
    }

    #[test]
    fn target_language_is_hidden_unless_the_conversation_is_two_way() {
        let mut s = Settings { source_lang: AUTO.into(), target_lang: "ru".into(), two_way: true, ..Settings::default() };
        assert!(hides(&s), "two-way needs a chosen language");
        s.source_lang = "tr".into();
        assert!(!hides(&s));
        s.two_way = false;
        assert!(hides(&s));
        s.show = "recognize".into();
        assert!(!hides(&s));
    }

    #[test]
    fn conversation_translates_both_ways() {
        let mut s = Settings { source_lang: "ru".into(), target_lang: "en-GB".into(), two_way: true, ..Settings::default() };
        assert_eq!(target(&s, "ru"), "en-GB");
        assert_eq!(target(&s, "en"), "ru");
        s.two_way = false;
        assert_eq!(target(&s, "en"), "en-GB");
    }
}
