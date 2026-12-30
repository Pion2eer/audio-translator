//! Recognized phrases and translations, one JSON object per line. Text only: sound is never stored.

use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Unix time, ms.
    pub at: i64,
    /// Start of the listening run the phrase belongs to (unix ms): one run is one subtitle file.
    pub run: i64,
    pub src: String,
    pub tgt: String,
    pub text: String,
    pub translation: String,
    /// From the start of the run, ms.
    pub start: u64,
    pub end: u64,
}

pub struct History {
    path: PathBuf,
    lock: Mutex<()>,
}

impl History {
    pub fn new(path: PathBuf) -> History {
        History { path, lock: Mutex::new(()) }
    }

    pub fn add(&self, e: &Entry) -> std::io::Result<()> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut line = serde_json::to_string(e)?;
        line.push('\n');
        OpenOptions::new().create(true).append(true).open(&self.path)?.write_all(line.as_bytes())
    }

    fn each(&self, mut f: impl FnMut(Entry)) {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(file) = File::open(&self.path) {
            for line in BufReader::new(file).split(b'\n').map_while(Result::ok) {
                // a line cut off by a power loss is skipped
                if let Ok(e) = serde_json::from_slice(&line) {
                    f(e);
                }
            }
        }
    }

    /// The newest `limit` phrases containing `query` (any case) in either text, newest first.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Entry> {
        let q = query.trim().to_lowercase();
        let mut v = std::collections::VecDeque::new();
        self.each(|e| {
            if q.is_empty() || e.text.to_lowercase().contains(&q) || e.translation.to_lowercase().contains(&q) {
                v.push_back(e);
                if v.len() > limit {
                    v.pop_front();
                }
            }
        });
        v.into_iter().rev().collect()
    }

    pub fn clear(&self) -> std::io::Result<()> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// `format`: "txt" or "srt"; `what`: "original", "translation" or "both"; `run`: one run, or everything.
    /// Runs exported together into one SRT follow each other in time.
    pub fn export(&self, format: &str, what: &str, run: Option<i64>) -> String {
        let mut out = String::new();
        let (mut n, mut shift, mut last_run, mut last_end) = (0, 0, None, 0);
        self.each(|e| {
            if run.is_some_and(|r| r != e.run) {
                return;
            }
            let text = match what {
                "original" => e.text.clone(),
                "translation" if !e.translation.is_empty() => e.translation.clone(),
                "translation" => e.text.clone(),
                _ if e.translation.is_empty() => e.text.clone(),
                _ => format!("{}\n{}", e.text, e.translation),
            };
            if format == "srt" {
                if last_run != Some(e.run) {
                    shift = last_end;
                    last_run = Some(e.run);
                }
                n += 1;
                let (a, b) = (shift + e.start, shift + e.end.max(e.start + 300));
                last_end = last_end.max(b);
                out.push_str(&format!("{n}\n{} --> {}\n{text}\n\n", srt_time(a), srt_time(b)));
            } else {
                out.push_str(&text);
                out.push_str(if what == "both" { "\n\n" } else { "\n" });
            }
        });
        out
    }
}

fn srt_time(ms: u64) -> String {
    format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(run: i64, start: u64, text: &str, tr: &str) -> Entry {
        Entry { at: run + start as i64, run, src: "en".into(), tgt: "ru".into(), text: text.into(), translation: tr.into(), start, end: start + 1000 }
    }

    #[test]
    fn search_export_clear() {
        let d = tempfile::tempdir().unwrap();
        let h = History::new(d.path().join("h.jsonl"));
        h.add(&e(1, 0, "Hello there", "Привет")).unwrap();
        OpenOptions::new().append(true).open(d.path().join("h.jsonl")).unwrap().write_all(b"{\"at\": 1, \n").unwrap();
        h.add(&e(1, 61_500, "Goodbye", "Пока")).unwrap();
        h.add(&e(2, 0, "Again", "")).unwrap();
        assert_eq!(h.search("ПРИВ", 10).len(), 1);
        assert_eq!(h.search("", 2).iter().map(|e| e.text.as_str()).collect::<Vec<_>>(), ["Again", "Goodbye"]);
        assert_eq!(h.export("srt", "translation", Some(1)), "1\n00:00:00,000 --> 00:00:01,000\nПривет\n\n2\n00:01:01,500 --> 00:01:02,500\nПока\n\n");
        assert!(h.export("srt", "both", None).contains("3\n00:01:02,500 --> 00:01:03,500\nAgain\n"));
        h.clear().unwrap();
        h.clear().unwrap();
        assert!(h.search("", 5).is_empty());
    }
}
