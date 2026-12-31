//! User settings, saved as JSON. Missing or broken fields fall back to defaults, so old files keep loading.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

pub const AUTO: &str = "auto";

/// Phones have smaller windows and other fonts.
const PHONE: bool = cfg!(target_os = "android");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// "system", "ru" or "en".
    pub ui_language: String,
    /// "system", "light" or "dark".
    pub theme: String,
    pub audio: Audio,
    /// A language code or "auto".
    pub source_lang: String,
    pub target_lang: String,
    /// Automatic detection chooses among these; empty: among all.
    pub auto_langs: Vec<String>,
    /// Conversation mode: speech in `target_lang` is translated back into `source_lang`.
    pub two_way: bool,
    /// Speech already in the target language goes to the history only, not on the screen.
    pub hide_target: bool,
    /// A colour for each voice.
    pub speakers: bool,
    /// Language of dictation; empty: the language translated into.
    pub dictation_lang: String,
    /// "recognize", "translate" or "both": what the subtitles show.
    pub show: String,
    /// Fast: translate while the speaker talks; otherwise after each phrase.
    pub fast: bool,
    /// How many previous phrases the translator sees (0..=4).
    pub context_phrases: u32,
    /// 0 (only clear speech) ..= 100 (every whisper).
    pub sensitivity: u32,
    /// "eco", "balanced" or "max".
    pub performance: String,
    /// Free the models after this many minutes without work (0: never).
    pub unload_minutes: u32,
    pub dictionary: Vec<Term>,
    pub history: bool,
    pub speak: bool,
    pub speak_rate: f32,
    pub autostart: bool,
    /// Begin listening as soon as the app starts.
    pub listen_on_start: bool,
    pub auto_download: bool,
    pub unmetered_only: bool,
    pub check_updates: bool,
    /// Include debug detail in the log files.
    pub verbose_log: bool,
    pub hotkeys: Hotkeys,
    pub overlay: Overlay,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    /// "system" or "mic".
    pub source: String,
    /// Device ids; empty: the system default.
    pub mic_device: String,
    pub output_device: String,
    /// Switch to the microphone by itself when system sound can't be captured.
    pub fallback_to_mic: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Term {
    pub text: String,
    /// Empty: keep the term as it is.
    pub translation: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub toggle: String,
    pub pause: String,
    pub overlay: String,
    pub source: String,
    pub swap: String,
    pub lock: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overlay {
    pub visible: bool,
    /// Physical pixels; `None`: bottom centre of the main screen.
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: u32,
    pub height: u32,
    pub background: String,
    /// Two-way conversation: the text of the one who speaks the target language.
    pub other_color: String,
    /// The sphere that shows the state, and its size in pixels.
    pub orb: bool,
    pub orb_size: u32,
    pub background_opacity: u32,
    pub radius: u32,
    /// The original above the translation ("stacked") or to its left ("columns").
    pub layout: String,
    /// "left", "center" or "right".
    pub align: String,
    pub max_lines: u32,
    /// Seconds a finished phrase stays; 0: until pushed out.
    pub hold_seconds: u32,
    pub auto_scroll: bool,
    pub auto_hide: bool,
    pub locked: bool,
    pub click_through: bool,
    pub original: TextStyle,
    pub translation: TextStyle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    pub font: String,
    pub size: u32,
    pub bold: bool,
    pub color: String,
    pub opacity: u32,
    pub outline: u32,
    pub outline_color: String,
    pub shadow: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            ui_language: "system".into(),
            theme: "system".into(),
            audio: Audio::default(),
            source_lang: AUTO.into(),
            target_lang: "ru".into(),
            auto_langs: vec![],
            two_way: false,
            hide_target: true,
            speakers: false,
            dictation_lang: String::new(),
            show: "both".into(),
            fast: true,
            context_phrases: 2,
            sensitivity: 50,
            performance: "balanced".into(),
            unload_minutes: 10,
            dictionary: vec![],
            history: true,
            speak: false,
            speak_rate: 1.0,
            autostart: false,
            listen_on_start: false,
            auto_download: true,
            unmetered_only: false,
            check_updates: true,
            verbose_log: false,
            hotkeys: Hotkeys::default(),
            overlay: Overlay::default(),
        }
    }
}
impl Default for Audio {
    fn default() -> Self {
        Audio { source: "system".into(), mic_device: String::new(), output_device: String::new(), fallback_to_mic: false }
    }
}
impl Default for Hotkeys {
    fn default() -> Self {
        let k = |s: &str| format!("Ctrl+Alt+{s}");
        Hotkeys { toggle: k("T"), pause: k("P"), overlay: k("H"), source: k("M"), swap: k("S"), lock: k("L") }
    }
}
impl Default for Overlay {
    fn default() -> Self {
        Overlay {
            visible: true,
            x: None,
            y: None,
            width: 900,
            height: 190,
            background: "#101418".into(),
            other_color: "#7FD6FF".into(),
            orb: true,
            orb_size: if PHONE { 44 } else { 60 },
            background_opacity: 72,
            radius: 14,
            layout: "stacked".into(),
            align: "left".into(),
            max_lines: if PHONE { 6 } else { 4 },
            hold_seconds: 8,
            auto_scroll: true,
            auto_hide: true,
            locked: false,
            click_through: false,
            original: TextStyle { size: if PHONE { 15 } else { 18 }, color: "#C9D3DC".into(), ..TextStyle::default() },
            translation: TextStyle { size: if PHONE { 20 } else { 28 }, bold: true, ..TextStyle::default() },
        }
    }
}
impl Default for TextStyle {
    fn default() -> Self {
        TextStyle { font: if PHONE { "sans-serif" } else { "Segoe UI" }.into(), size: 24, bold: false, color: "#FFFFFF".into(), opacity: 100, outline: 0, outline_color: "#000000".into(), shadow: true }
    }
}

fn one_of(v: &mut String, allowed: &[&str]) {
    if !allowed.contains(&v.as_str()) {
        *v = allowed[0].into();
    }
}

fn colour(v: &mut String, default: &str) {
    if v.len() != 7 || !v.starts_with('#') || !v[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        *v = default.into();
    }
}

impl Settings {
    /// Brings every field into its range.
    pub fn sanitize(&mut self) {
        let c = crate::catalog::get();
        one_of(&mut self.ui_language, &["system", "ru", "en"]);
        one_of(&mut self.theme, &["system", "light", "dark"]);
        one_of(&mut self.audio.source, &["system", "mic"]);
        one_of(&mut self.show, &["both", "recognize", "translate"]);
        one_of(&mut self.performance, &["balanced", "eco", "max"]);
        if self.source_lang != AUTO && c.lang(&self.source_lang).is_none_or(|l| l.asr.is_none()) {
            self.source_lang = AUTO.into();
        }
        if c.lang(&self.target_lang).is_none() {
            self.target_lang = "ru".into();
        }
        if c.lang(&self.dictation_lang).is_none_or(|l| l.asr.is_none()) {
            self.dictation_lang.clear();
        }
        self.auto_langs.retain(|l| c.lang(l).is_some_and(|l| l.asr.is_some()));
        self.context_phrases = self.context_phrases.min(4);
        self.sensitivity = self.sensitivity.min(100);
        self.speak_rate = if self.speak_rate.is_finite() { self.speak_rate.clamp(0.5, 2.0) } else { 1.0 };
        self.dictionary.retain(|t| !t.text.trim().is_empty());
        let o = &mut self.overlay;
        o.width = o.width.clamp(160, 8000);
        o.height = o.height.clamp(48, 4000);
        o.background_opacity = o.background_opacity.min(100);
        o.radius = o.radius.min(60);
        o.orb_size = o.orb_size.clamp(24, 160);
        o.max_lines = o.max_lines.clamp(1, 20);
        o.hold_seconds = o.hold_seconds.min(600);
        one_of(&mut o.align, &["left", "center", "right"]);
        one_of(&mut o.layout, &["stacked", "columns"]);
        colour(&mut o.background, "#101418");
        colour(&mut o.other_color, "#7FD6FF");
        for t in [&mut o.original, &mut o.translation] {
            t.size = t.size.clamp(8, 120);
            t.opacity = t.opacity.min(100);
            t.outline = t.outline.min(8);
            colour(&mut t.color, "#FFFFFF");
            colour(&mut t.outline_color, "#000000");
            t.font.retain(|ch| !matches!(ch, '"' | '\'' | ';' | '{' | '}' | '\\' | '<' | '>'));
        }
    }

    /// From JSON that may be old, partial or damaged: whatever field can't be read keeps its default.
    pub fn from_value(mut v: Value) -> Settings {
        // 0.1.0 centred the text, so every new word moved the whole line; it had no layout yet
        if let Some(o) = v.get_mut("overlay").and_then(Value::as_object_mut).filter(|o| o.contains_key("align") && !o.contains_key("layout")) {
            o.remove("align");
        }
        let mut out = serde_json::to_value(Settings::default()).expect("settings");
        merge(&mut out, v);
        let mut s: Settings = serde_json::from_value(out).unwrap_or_default();
        s.sanitize();
        s
    }

    /// Applies a partial change such as `{"overlay":{"radius":4}}`.
    pub fn patched(&self, patch: Value) -> Settings {
        let mut v = serde_json::to_value(self).expect("settings");
        merge(&mut v, patch);
        let mut s: Settings = serde_json::from_value(v).unwrap_or_else(|_| self.clone());
        s.sanitize();
        s
    }
}

/// Copies `from` over `to` where the types agree (null stands for "not set").
fn merge(to: &mut Value, from: Value) {
    match (to, from) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                if let Some(x) = a.get_mut(&k) {
                    merge(x, v);
                }
            }
        }
        (a, b) => {
            let same = matches!((&*a, &b), (Value::Bool(_), Value::Bool(_)) | (Value::Number(_), Value::Number(_)) | (Value::String(_), Value::String(_)) | (Value::Array(_), Value::Array(_)));
            if same || (a.is_null() && b.is_number()) || (b.is_null() && a.is_number()) {
                *a = b;
            }
        }
    }
}

/// What is on disk: the current settings and the named profiles.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub current: Settings,
    pub profiles: BTreeMap<String, Value>,
}

impl Store {
    pub fn load(path: &Path) -> Store {
        let read = |p: &Path| std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        let v = read(path).or_else(|| read(&path.with_extension("bak")));
        let Some(mut v) = v else {
            return Store { current: Settings::default(), profiles: builtin_profiles() };
        };
        let profiles = v.get_mut("profiles").map(Value::take).and_then(|p| serde_json::from_value(p).ok()).unwrap_or_else(builtin_profiles);
        Store { current: Settings::from_value(v.get_mut("current").map(Value::take).unwrap_or(Value::Null)), profiles }
    }

    /// Writes a new file next to the old one and swaps them, so a crash can't leave half a file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        if path.exists() {
            let _ = std::fs::copy(path, path.with_extension("bak"));
        }
        std::fs::rename(tmp, path)
    }
}

/// Looks for films, games and talking to people. Only the listed fields change when one is applied.
pub fn builtin_profiles() -> BTreeMap<String, Value> {
    use serde_json::json;
    let size = |n: u32| if PHONE { n * 7 / 10 } else { n };
    BTreeMap::from([
        ("films".to_string(), json!({"fast": false, "show": "translate", "audio": {"source": "system"}, "two_way": false, "overlay": {"background_opacity": 0, "align": "center", "max_lines": 2, "hold_seconds": 6, "translation": {"size": size(36), "bold": true, "color": "#FFFFFF", "outline": 3, "shadow": true}}})),
        ("games".to_string(), json!({"fast": true, "show": "translate", "audio": {"source": "system"}, "two_way": false, "performance": "eco", "overlay": {"background_opacity": 45, "align": "left", "max_lines": 3, "hold_seconds": 5, "click_through": true, "translation": {"size": size(22), "bold": true, "color": "#FFE9A8", "outline": 1, "shadow": true}}})),
        ("talk".to_string(), json!({"fast": true, "show": "both", "audio": {"source": "mic"}, "two_way": true, "overlay": {"background_opacity": 85, "align": "left", "max_lines": 8, "hold_seconds": 30, "original": {"size": size(18)}, "translation": {"size": size(26), "bold": true, "color": "#FFFFFF", "outline": 0, "shadow": false}}})),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn damaged_fields_keep_defaults() {
        let s = Settings::from_value(json!({"target_lang": "de", "fast": "yes", "sensitivity": 900, "junk": 1, "overlay": {"radius": 5, "background": "red", "x": 40}}));
        assert_eq!((s.target_lang.as_str(), s.fast, s.sensitivity), ("de", true, 100));
        assert_eq!((s.overlay.radius, s.overlay.x, s.overlay.background.as_str()), (5, Some(40), "#101418"));
        assert_eq!(s.overlay.max_lines, 4);
        // one number of the wrong kind must not reset everything else
        let s = Settings::from_value(json!({"target_lang": "de"})).patched(json!({"overlay": {"radius": -3}}));
        assert_eq!(s.target_lang, "de");
    }

    #[test]
    fn centred_text_of_the_first_version_becomes_left() {
        let align = |v: Value| Settings::from_value(json!({ "overlay": v })).overlay.align;
        assert_eq!(align(json!({"align": "center"})), "left");
        assert_eq!(align(json!({"align": "center", "layout": "columns"})), "center");
    }

    #[test]
    fn saves_and_recovers_from_the_backup() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.json");
        let mut st = Store::load(&p);
        st.current.target_lang = "fr".into();
        st.save(&p).unwrap();
        st.save(&p).unwrap();
        std::fs::write(&p, b"{ broken").unwrap();
        assert_eq!(Store::load(&p).current.target_lang, "fr");
    }

    #[test]
    fn builtin_profiles_change_what_they_say() {
        for (name, p) in builtin_profiles() {
            let s = Settings::default().patched(p.clone());
            assert_ne!(s, Settings::default(), "{name}");
            assert_eq!(s.show, p["show"], "{name}");
            assert_eq!(s.target_lang, "ru");
        }
    }
}
