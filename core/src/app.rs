//! The application without its windows: settings, models, history and the engine behind one object. The Windows and
//! Android shells feed it sound, call its methods and show the events it reports.

use crate::dictation::Dictation;
use crate::engine::{self, Engine, Event};
use crate::history::{Entry, History};
use crate::settings::{self, Settings, AUTO};
use crate::{catalog, logging, models};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

type Sink = Arc<dyn Fn(Value) + Send + Sync>;

struct Live {
    engine: Option<Engine>,
    paused: bool,
    restarted: Option<Instant>,
}

pub struct App {
    dir: PathBuf,
    settings: Mutex<settings::Store>,
    pub models: Arc<models::Store>,
    pub history: Arc<History>,
    live: Mutex<Live>,
    run: Arc<AtomicI64>,
    pub dictation: Arc<Dictation>,
    sink: Sink,
    me: OnceLock<std::sync::Weak<App>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Files the settings need before anything can be translated. With automatic detection the spoken language is not
/// known yet: its files are fetched when it is first heard.
pub fn required(s: &Settings) -> Vec<String> {
    let c = catalog::get();
    let mut v = vec![catalog::VAD.to_string()];
    let mut spoken = vec![];
    if s.source_lang == AUTO {
        v.push(catalog::LID.into());
        spoken.extend(s.auto_langs.iter().cloned());
    } else {
        spoken.push(s.source_lang.clone());
        if s.two_way {
            v.push(catalog::LID.into());
            spoken.extend(c.lang(&s.target_lang).map(|l| l.base.clone()));
        }
    }
    for l in &spoken {
        v.extend(c.speech_files(l));
        if s.show != "recognize" {
            v.extend(c.translation_files(l, &engine::target(s, l)));
        }
    }
    if s.show != "recognize" {
        if let (true, Some(t)) = (spoken.is_empty(), c.lang(&s.target_lang)) {
            v.extend([catalog::MT_CORE.into(), format!("{}.ttpack", t.base), format!("{}_out.ttpack", t.base)]);
        }
    }
    if s.speakers {
        v.push(catalog::VOICE.into());
    }
    v.sort();
    v.dedup();
    v
}

impl App {
    pub fn new(dir: &Path, sink: impl Fn(Value) + Send + Sync + 'static) -> Arc<App> {
        let _ = std::fs::create_dir_all(dir);
        let sink: Sink = Arc::new(sink);
        let store = settings::Store::load(&dir.join("settings.json"));
        logging::set_verbose(store.current.verbose_log);
        let out = sink.clone();
        let models = models::Store::new(dir.join("models"), catalog::get().files.clone(), move |c| {
            out(match c {
                models::Change::Status(s) => json!({"type": "downloads", "status": s}),
                models::Change::Installed(f) => json!({"type": "installed", "file": f}),
            })
        });
        let app = Arc::new(App {
            dir: dir.into(),
            settings: Mutex::new(store),
            models,
            history: Arc::new(History::new(dir.join("history.jsonl"))),
            live: Mutex::new(Live { engine: None, paused: false, restarted: None }),
            run: Arc::default(),
            dictation: Arc::default(),
            sink,
            me: OnceLock::new(),
        });
        let _ = app.me.set(Arc::downgrade(&app));
        app
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.dir.join("logs")
    }

    // ---- settings ----

    pub fn settings(&self) -> Settings {
        lock(&self.settings).current.clone()
    }

    /// Applies a partial change and returns the settings as they are now.
    pub fn patch(&self, patch: Value) -> Settings {
        let new = self.settings().patched(patch);
        self.replace(new)
    }

    fn replace(&self, new: Settings) -> Settings {
        {
            let mut st = lock(&self.settings);
            if st.current == new {
                return new;
            }
            st.current = new.clone();
            if let Err(e) = st.save(&self.dir.join("settings.json")) {
                log::error!("settings not saved: {e}");
            }
        }
        logging::set_verbose(new.verbose_log);
        let running = lock(&self.live).engine.as_ref().map(|e| e.configure(new.clone())).is_some();
        if running {
            self.fetch_required(&new);
        }
        (self.sink)(json!({"type": "settings", "settings": new}));
        new
    }

    /// Back to the defaults; profiles stay.
    pub fn reset_settings(&self) -> Settings {
        self.replace(Settings::default())
    }

    pub fn profiles(&self) -> Vec<String> {
        lock(&self.settings).profiles.keys().cloned().collect()
    }

    pub fn save_profile(&self, name: &str) {
        let mut st = lock(&self.settings);
        let mut v = serde_json::to_value(&st.current).unwrap_or(Value::Null);
        // where the window is belongs to the screen, not to the profile
        if let Some(o) = v.get_mut("overlay").and_then(Value::as_object_mut) {
            for k in ["x", "y", "width", "height", "visible"] {
                o.remove(k);
            }
        }
        st.profiles.insert(name.trim().chars().take(60).collect(), v);
        let _ = st.save(&self.dir.join("settings.json"));
    }

    pub fn delete_profile(&self, name: &str) {
        let mut st = lock(&self.settings);
        st.profiles.remove(name);
        let _ = st.save(&self.dir.join("settings.json"));
    }

    pub fn apply_profile(&self, name: &str) -> Settings {
        let p = lock(&self.settings).profiles.get(name).cloned();
        p.map_or_else(|| self.settings(), |p| self.patch(p))
    }

    // ---- listening ----

    pub fn running(&self) -> bool {
        lock(&self.live).engine.is_some()
    }

    pub fn paused(&self) -> bool {
        lock(&self.live).paused
    }

    fn fetch_required(&self, s: &Settings) {
        let missing = self.models.missing(&required(s));
        if !missing.is_empty() {
            if s.auto_download {
                self.models.download(&missing);
            } else {
                (self.sink)(json!({"type": "need", "lang": s.source_lang, "files": missing}));
            }
        }
    }

    pub fn start(&self) {
        let s = self.settings();
        let mut live = lock(&self.live);
        if live.engine.is_none() {
            self.run.store(now_ms(), Ordering::Relaxed);
            log::info!("listening: {} -> {}, from {}, show {}, fast {}, {}", s.source_lang, s.target_lang, s.audio.source, s.show, s.fast, s.performance);
            live.engine = Some(self.engine(s.clone()));
        }
        live.paused = false;
        drop(live);
        self.fetch_required(&s);
    }

    fn engine(&self, s: Settings) -> Engine {
        let (sink, history, run, me) = (self.sink.clone(), self.history.clone(), self.run.clone(), self.me.get().cloned().unwrap_or_default());
        Engine::start(s, self.models.clone(), move |e| {
            match &e {
                Event::Caption(c) if c.done => {
                    let keep = me.upgrade().is_some_and(|a| a.settings().history);
                    if keep {
                        let r = history.add(&Entry { at: now_ms(), run: run.load(Ordering::Relaxed), src: c.src.clone(), tgt: c.tgt.clone(), text: c.text.clone(), translation: c.translation.clone(), start: c.start, end: c.end });
                        if let Err(e) = r {
                            log::error!("history not saved: {e}");
                        }
                    }
                }
                Event::Need { lang, files } => {
                    log::info!("heard {lang}, its models are missing: {files:?}");
                    if let Some(a) = me.upgrade().filter(|a| a.settings().auto_download) {
                        a.models.download(files);
                    }
                }
                Event::Error { code, message } => log::error!("{code}: {message}"),
                _ => {}
            }
            sink(serde_json::to_value(&e).unwrap_or(Value::Null));
        })
    }

    /// `shared`: the translation is listening to the microphone already, so its sound is used. `false`: not yet, the
    /// models are being fetched.
    pub fn dictate(&self, shared: bool) -> bool {
        match self.dictation.start(self.settings(), self.models.clone(), shared, self.sink.clone()) {
            Ok(()) => true,
            Err(files) => {
                log::info!("dictation needs {files:?}");
                self.models.download(&files);
                (self.sink)(json!({"type": "dictation", "state": "models"}));
                false
            }
        }
    }

    pub fn stop(&self) {
        let e = {
            let mut live = lock(&self.live);
            live.paused = false;
            live.engine.take()
        };
        if e.is_some() {
            drop(e); // waits for the last phrase
            log::info!("stopped");
            (self.sink)(json!({"type": "state", "state": "stopped"}));
        }
    }

    /// Paused: the models stay in memory, but no sound is taken in.
    pub fn pause(&self, on: bool) {
        let mut live = lock(&self.live);
        if live.engine.is_none() || live.paused == on {
            return;
        }
        live.paused = on;
        if let Some(e) = live.engine.as_ref().filter(|_| on) {
            // finish the phrase that was being said
            for _ in 0..30 {
                e.push(vec![0.0; 1600]);
            }
        }
        drop(live);
        log::info!("{}", if on { "paused" } else { "resumed" });
        (self.sink)(json!({"type": "state", "state": if on { "paused" } else { "listening" }}));
    }

    /// Mono 16 kHz sound from the shell's capture.
    pub fn push(&self, pcm: Vec<f32>) {
        let pcm = self.dictation.divert(pcm);
        let mut live = lock(&self.live);
        if live.paused {
            return;
        }
        let Some(e) = &live.engine else { return };
        if !e.failed() {
            return e.push(pcm);
        }
        if live.restarted.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            log::warn!("starting the engine again after a crash");
            live.restarted = Some(Instant::now());
            live.engine = None;
            live.engine = Some(self.engine(self.settings()));
        }
    }

    /// The sound now comes from somewhere else.
    pub fn source_changed(&self) {
        if let Some(e) = &lock(&self.live).engine {
            e.reset();
        }
    }

    pub fn set_speaking(&self, on: bool) {
        if let Some(e) = &lock(&self.live).engine {
            e.set_speaking(on);
        }
    }

    /// Swaps the two languages where that makes sense.
    pub fn swap_languages(&self) {
        let s = self.settings();
        let c = catalog::get();
        // a language without recognition can't become the spoken one, nor "automatic" the target
        if let Some(l) = c.lang(&s.target_lang).and_then(|t| c.lang(&t.base)).filter(|l| l.asr.is_some() && s.source_lang != AUTO) {
            self.patch(json!({"source_lang": l.code, "target_lang": s.source_lang}));
        }
    }

    /// The part of the windows' first look at the app that is the same on every system.
    pub fn snapshot(&self) -> Value {
        json!({
            "settings": self.settings(),
            "profiles": self.profiles(),
            "running": self.running(),
            "paused": self.paused(),
            "downloads": self.models.status(),
            "languages": self.models.languages(),
            "disk": self.models.disk_usage(),
        })
    }

    /// What the windows may ask for. `None`: not something the core knows, the shell has to answer.
    pub fn call(&self, method: &str, a: &Value) -> Option<Result<Value, String>> {
        let text = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or_default();
        let on = |k: &str| a.get(k).and_then(Value::as_bool).unwrap_or_default();
        match method {
            "snapshot" => return Some(Ok(self.snapshot())),
            "patch" => return Some(Ok(json!(self.patch(a.clone())))),
            "reset_settings" => return Some(Ok(json!(self.reset_settings()))),
            "start" => self.start(),
            "stop" => self.stop(),
            "pause" => self.pause(on("on")),
            "swap" => self.swap_languages(),
            "dictate" if on("on") => return Some(Ok(json!(self.dictate(on("shared"))))),
            "dictate" => self.dictation.end(),
            "save_profile" => self.save_profile(text("name")),
            "delete_profile" => self.delete_profile(text("name")),
            "apply_profile" => return Some(Ok(json!(self.apply_profile(text("name"))))),
            "languages" => return Some(Ok(json!({"languages": self.models.languages(), "disk": self.models.disk_usage()}))),
            "download_language" => {
                let mut f = catalog::get().language_files(text("code"));
                f.push(catalog::LID.into());
                self.models.download(&f);
            }
            "download_files" => match serde_json::from_value::<Vec<String>>(a["files"].clone()) {
                Ok(f) => self.models.download(&f),
                Err(e) => return Some(Err(e.to_string())),
            },
            "retry_downloads" => self.models.download(&required(&self.settings())),
            "remove_language" => self.models.remove_language(text("code")),
            "pause_downloads" => self.models.set_paused(on("on")),
            "cancel_downloads" => self.models.cancel_downloads(),
            "update_models" => self.models.update_all(),
            "verify_models" => return Some(Ok(json!(self.models.verify()))),
            "history" => return Some(Ok(json!(self.history.search(text("query"), 500)))),
            "clear_history" => {
                if let Err(e) = self.history.clear() {
                    return Some(Err(e.to_string()));
                }
            }
            // the mark tells players and editors the file is UTF-8
            "export_text" => return Some(Ok(json!(format!("\u{feff}{}", self.history.export(if text("format") == "srt" { "srt" } else { "txt" }, text("what"), a.get("run").and_then(Value::as_i64)))))),
            "logs_text" => return Some(Ok(json!(logging::collect(&self.logs_dir())))),
            "erase_data" => self.erase_data(),
            "ui_error" => log::error!("window: {}", text("text").chars().take(2000).collect::<String>()),
            _ => return None,
        }
        Some(Ok(Value::Null))
    }

    /// History and models gone; settings stay.
    pub fn erase_data(&self) {
        self.stop();
        let _ = self.history.clear();
        self.models.remove_all();
        log::info!("history and models erased");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_files_follow_the_settings() {
        let s = |v: Value| required(&Settings::from_value(v));
        assert_eq!(s(json!({"source_lang": "en", "show": "recognize"})), ["en-ru-uk.tzf", "silero_vad.onnx"]);
        assert_eq!(s(json!({"source_lang": "auto", "target_lang": "ru"})), ["core.ttpack", "ru.ttpack", "ru_out.ttpack", "silero_vad.onnx", "tinylid.bin"]);
        let two = s(json!({"source_lang": "ru", "target_lang": "de", "two_way": true}));
        for f in ["en-ru-uk.tzf", "fr-de.tzf", "ru_in.ttpack", "ru_out.ttpack", "de_in.ttpack", "de_out.ttpack", "tinylid.bin"] {
            assert!(two.contains(&f.to_string()), "{f}");
        }
    }

    #[test]
    fn calls_reach_the_core_or_are_left_to_the_shell() {
        let d = tempfile::tempdir().unwrap();
        let a = App::new(d.path(), |_| {});
        assert!(a.call("copy", &Value::Null).is_none());
        a.call("patch", &json!({"source_lang": "de", "target_lang": "en-GB"})).unwrap().unwrap();
        a.call("swap", &Value::Null).unwrap().unwrap();
        let s = a.call("snapshot", &Value::Null).unwrap().unwrap();
        assert_eq!((s["settings"]["source_lang"].as_str(), s["settings"]["target_lang"].as_str()), (Some("en"), Some("de")));
        assert!(a.call("download_files", &json!({"files": 3})).unwrap().is_err());
        assert!(a.call("export_text", &json!({"format": "srt", "what": "both"})).unwrap().unwrap().is_string());
    }

    #[test]
    fn settings_survive_a_restart_and_profiles_apply() {
        let d = tempfile::tempdir().unwrap();
        let a = App::new(d.path(), |_| {});
        a.patch(json!({"target_lang": "es", "overlay": {"x": 5, "radius": 3}}));
        a.save_profile("mine");
        a.patch(json!({"overlay": {"x": 700, "radius": 9}}));
        let s = App::new(d.path(), |_| {}).apply_profile("mine");
        assert_eq!((s.target_lang.as_str(), s.overlay.radius, s.overlay.x), ("es", 3, Some(700)));
        a.delete_profile("mine");
        assert_eq!(a.profiles(), ["films", "games", "talk"]);
        assert_eq!(a.reset_settings(), Settings::default());
    }
}
