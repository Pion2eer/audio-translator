//! Translating phrases with what was said just before them, and with the user's dictionary.

use crate::catalog;
use crate::models::Store;
use crate::settings::Term;
use std::sync::Arc;
use tinytranslate::{SharedCore, TranslateOptions, Translator};

/// Previous phrases are shown to the model only as far as they fit its window together with the new one.
const CONTEXT_CHARS: usize = 260;
const WINDOW_CHARS: usize = 480;

pub struct Mt {
    store: Arc<Store>,
    core: Option<Arc<SharedCore>>,
    /// Most recently used first. Two, so a conversation keeps both directions.
    pairs: Vec<(String, String, Translator)>,
    pub threads: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Request<'a> {
    pub src: &'a str,
    pub tgt: &'a str,
    pub text: &'a str,
    /// Earlier phrases in the source language, oldest first.
    pub context: &'a [String],
    pub dictionary: &'a [Term],
    pub beam: usize,
}

impl Mt {
    pub fn new(store: Arc<Store>) -> Mt {
        Mt { store, core: None, pairs: vec![], threads: 1 }
    }

    pub fn loaded(&self) -> bool {
        self.core.is_some()
    }

    pub fn unload(&mut self) {
        self.pairs.clear();
        self.core = None;
    }

    fn pair(&mut self, src: &str, tgt: &str) -> Result<&Translator, String> {
        if let Some(i) = self.pairs.iter().position(|p| p.0 == src && p.1 == tgt) {
            let p = self.pairs.remove(i);
            self.pairs.insert(0, p);
        } else {
            let t = std::time::Instant::now();
            let core = match &self.core {
                Some(c) => c.clone(),
                None => {
                    let c = Arc::new(SharedCore::from_file(self.store.path(catalog::MT_CORE))?);
                    self.core = Some(c.clone());
                    c
                }
            };
            let p = |s: String| self.store.path(&s);
            let mut tr = Translator::load_with_core(core, p(format!("{src}.ttpack")), p(format!("{src}_in.ttpack")), p(format!("{tgt}.ttpack")), p(format!("{tgt}_out.ttpack")))?;
            tr.set_threads(self.threads);
            self.pairs.truncate(1);
            self.pairs.insert(0, (src.into(), tgt.into(), tr));
            log::info!("translation {src} -> {tgt} loaded in {} ms", t.elapsed().as_millis());
        }
        Ok(&self.pairs[0].2)
    }

    pub fn translate(&mut self, r: &Request) -> Result<String, String> {
        let c = catalog::get();
        let base = |l: &str| c.lang(l).map(|x| x.base.clone()).ok_or_else(|| format!("unknown language {l}"));
        let (src, tgt) = (base(r.src)?, base(r.tgt)?);
        let text = r.text.trim().replace('\n', " ");
        if text.is_empty() || src == tgt {
            return Ok(text);
        }
        let ctrl = tinytranslate::ctrl_mask_for_locale(r.tgt);
        let tr = self.pair(&src, &tgt)?;
        let run = |s: &str, html: bool| tr.translate_with_options(s, TranslateOptions { is_html: html, beam: r.beam.max(1), ctrl_mask: ctrl, ..TranslateOptions::default() });

        let (masked, terms) = mask(&text, r.dictionary);
        let html = !terms.is_empty();
        let ctx = context(r.context, text.chars().count());
        if !ctx.is_empty() {
            // the model keeps line breaks: what follows the only one is the new phrase
            let out = run(&format!("{ctx}\n{masked}"), html);
            let mut parts = out.split('\n').map(str::trim).filter(|p| !p.is_empty());
            if let (Some(_), Some(new), None) = (parts.next(), parts.next(), parts.next()) {
                if let Some(s) = unmask(new, &terms) {
                    return Ok(s);
                }
            }
            log::debug!("context dropped: the translation lost its line break");
        }
        let out = run(&masked, html);
        // a term the model lost: better a plain translation than a hole
        Ok(unmask(&out, &terms).unwrap_or_else(|| run(&text, false)).replace('\n', " ").trim().to_string())
    }
}

fn context(prev: &[String], new_chars: usize) -> String {
    let room = CONTEXT_CHARS.min(WINDOW_CHARS.saturating_sub(new_chars));
    let (mut from, mut n) = (prev.len(), 0);
    while from > 0 {
        n += prev[from - 1].chars().count() + 1;
        if n > room {
            break;
        }
        from -= 1;
    }
    prev[from..].join(" ").replace('\n', " ").replace(['<', '>'], " ")
}

fn tag(i: usize) -> String {
    format!("<emoji doc-id=\"{i}\">#</emoji>")
}

/// Replaces dictionary terms (whole words, any case) with marks the model carries over untouched.
fn mask(text: &str, dict: &[Term]) -> (String, Vec<String>) {
    let mut terms: Vec<&Term> = dict.iter().filter(|t| !t.text.trim().is_empty()).collect();
    terms.sort_by_key(|t| std::cmp::Reverse(t.text.chars().count()));
    if terms.is_empty() {
        return (text.into(), vec![]);
    }
    let chars: Vec<char> = text.chars().collect();
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let (mut out, mut found, mut i) = (String::new(), vec![], 0);
    while i < chars.len() {
        let starts_word = i == 0 || !chars[i - 1].is_alphanumeric();
        let hit = terms.iter().filter(|_| starts_word && found.len() < 24).find_map(|t| {
            let w: Vec<char> = t.text.trim().chars().collect();
            let end = i + w.len();
            let fits = end <= chars.len() && w.iter().zip(&chars[i..end]).all(|(a, b)| same(*a, *b)) && chars.get(end).is_none_or(|c| !c.is_alphanumeric());
            fits.then(|| (end, if t.translation.trim().is_empty() { t.text.trim() } else { t.translation.trim() }))
        });
        if let Some((end, to)) = hit {
            out.push_str(&tag(found.len()));
            found.push(to.to_string());
            i = end;
        } else {
            out.push(if matches!(chars[i], '<' | '>') { ' ' } else { chars[i] });
            i += 1;
        }
    }
    if found.is_empty() { (text.into(), found) } else { (out, found) }
}

/// `None` when a mark went missing.
fn unmask(s: &str, terms: &[String]) -> Option<String> {
    let mut s = s.to_string();
    for (i, t) in terms.iter().enumerate() {
        if !s.contains(&tag(i)) {
            return None;
        }
        s = s.replace(&tag(i), t);
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_marks_whole_words() {
        let d = [Term { text: "Rust".into(), translation: String::new() }, Term { text: "night city".into(), translation: "Найт-Сити".into() }];
        let (m, t) = mask("RUST in Night City, not trust.", &d);
        assert_eq!(m, format!("{} in {}, not trust.", tag(0), tag(1)));
        assert_eq!(unmask(&m, &t).unwrap(), "Rust in Найт-Сити, not trust.");
        assert_eq!(unmask("gone", &t), None);
    }

    #[test]
    fn context_fits_the_window() {
        let p: Vec<String> = ["a".repeat(200), "b".repeat(100), "c".repeat(100)].into();
        assert_eq!(context(&p, 10), format!("{} {}", p[1], p[2]));
        assert_eq!(context(&p, 460), "");
        assert_eq!(context(&[], 10), "");
    }
}
