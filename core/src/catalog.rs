//! The languages the app offers and the model files behind them (built in: `core/catalog.json`).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub const VAD: &str = "silero_vad.onnx";
pub const LID: &str = "tinylid.bin";
pub const MT_CORE: &str = "core.ttpack";
/// Tells voices apart (`voices`).
pub const VOICE: &str = "voice.onnx";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Language {
    /// What settings store; a written variant ("zh-Hant") has a `base` ("zh") whose model it uses.
    pub code: String,
    pub base: String,
    pub en: String,
    pub ru: String,
    pub native: String,
    /// Recognition model file; `None`: this language can only be translated.
    pub asr: Option<String>,
    /// The language's code inside that file.
    pub asr_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelFile {
    /// The file packed with gzip, or as it is (then both sizes and checksums are the same).
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub raw_size: u64,
    pub raw_sha256: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Catalog {
    pub version: u32,
    pub languages: Vec<Language>,
    pub files: BTreeMap<String, ModelFile>,
}

pub fn get() -> &'static Catalog {
    static C: OnceLock<Catalog> = OnceLock::new();
    C.get_or_init(|| serde_json::from_str(include_str!("../catalog.json")).expect("built-in catalog"))
}

impl Catalog {
    pub fn lang(&self, code: &str) -> Option<&Language> {
        self.languages.iter().find(|l| l.code == code)
    }

    /// Files for recognizing a language.
    pub fn speech_files(&self, code: &str) -> Vec<String> {
        match self.lang(code).and_then(|l| l.asr.clone()) {
            Some(asr) => vec![VAD.into(), asr],
            None => vec![],
        }
    }

    /// Files for translating `src` into `tgt`.
    pub fn translation_files(&self, src: &str, tgt: &str) -> Vec<String> {
        let (Some(s), Some(t)) = (self.lang(src), self.lang(tgt)) else { return vec![] };
        if s.base == t.base {
            return vec![];
        }
        vec![MT_CORE.into(), format!("{}.ttpack", s.base), format!("{}_in.ttpack", s.base), format!("{}.ttpack", t.base), format!("{}_out.ttpack", t.base)]
    }

    /// Everything one language can use, in either direction.
    pub fn language_files(&self, code: &str) -> Vec<String> {
        let Some(l) = self.lang(code) else { return vec![] };
        let mut v = self.speech_files(code);
        v.extend([MT_CORE.into(), format!("{}.ttpack", l.base), format!("{}_in.ttpack", l.base), format!("{}_out.ttpack", l.base)]);
        v
    }

    /// The language a spoken-language code (tinylid's or a recognizer's) stands for.
    pub fn by_spoken(&self, code: &str) -> Option<&Language> {
        let base = code.split(['-', '_']).next().unwrap_or(code);
        self.languages.iter().find(|l| l.asr.is_some() && l.code == code).or_else(|| self.languages.iter().find(|l| l.asr.is_some() && l.code == base))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_its_files() {
        let c = get();
        for l in &c.languages {
            for f in c.language_files(&l.code) {
                assert!(c.files.contains_key(&f), "{}: {f}", l.code);
            }
        }
        for f in [VAD, LID, MT_CORE, VOICE] {
            assert!(c.files.contains_key(f));
        }
    }

    #[test]
    fn spoken_codes_map_to_languages() {
        let c = get();
        assert_eq!(c.by_spoken("ku-Kurmanji").unwrap().code, "ku");
        assert_eq!(c.by_spoken("zh").unwrap().code, "zh");
        assert!(c.by_spoken("other").is_none());
        assert!(c.translation_files("zh", "zh-Hant").is_empty());
    }
}
