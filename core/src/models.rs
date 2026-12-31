//! The model store: downloads (with pause and resume), checks, removes and lists model files.

use crate::catalog::{self, ModelFile};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const RETRIES: u32 = 5;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Status {
    /// Files waiting or being fetched, with the bytes that are already here.
    pub queue: Vec<Item>,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub paused: bool,
    /// Waiting for a network that isn't metered.
    pub waiting_wifi: bool,
    /// "network", "disk" or "damaged"; cleared by the next attempt.
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Item {
    pub file: String,
    pub done: u64,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct LanguageInfo {
    pub code: String,
    pub base: String,
    pub en: String,
    pub ru: String,
    pub native: String,
    pub speech: bool,
    /// Download size of everything for this language, without the parts every language shares.
    pub size: u64,
    /// "none", "partial", "loading", "ready" or "update".
    pub state: &'static str,
    pub done: u64,
}

#[derive(Default)]
struct State {
    /// file -> sha256 of the unpacked file that is installed
    installed: BTreeMap<String, String>,
    queue: VecDeque<String>,
    active: Option<String>,
    got: HashMap<String, u64>,
    /// Bytes of finished downloads since the queue was last empty.
    batch: (u64, u64),
    paused: bool,
    metered: bool,
    unmetered_only: bool,
    error: Option<String>,
    cancelled: BTreeSet<String>,
    quit: bool,
}

impl State {
    fn blocked(&self) -> bool {
        self.paused || (self.metered && self.unmetered_only)
    }
}

pub struct Store {
    dir: PathBuf,
    files: BTreeMap<String, ModelFile>,
    state: Mutex<State>,
    wake: Condvar,
    changed: Box<dyn Fn(Change) + Send + Sync>,
}

/// What the store reports.
pub enum Change {
    Status(Status),
    Installed(String),
}

enum Fail {
    Network(String),
    Disk(String),
    Damaged(String),
    /// Paused, cancelled or shutting down.
    Stopped,
}

impl Store {
    pub fn new(dir: PathBuf, files: BTreeMap<String, ModelFile>, changed: impl Fn(Change) + Send + Sync + 'static) -> Arc<Store> {
        let _ = std::fs::create_dir_all(&dir);
        let mut installed: BTreeMap<String, String> = std::fs::read(dir.join("installed.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        installed.retain(|f, _| dir.join(f).is_file());
        let s = Arc::new(Store { dir, files, state: Mutex::new(State { installed, ..State::default() }), wake: Condvar::new(), changed: Box::new(changed) });
        let w = s.clone();
        std::thread::Builder::new().name("download".into()).spawn(move || w.work()).expect("thread");
        s
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn path(&self, file: &str) -> PathBuf {
        self.dir.join(file)
    }

    /// Usable now, even if a newer version exists.
    pub fn has(&self, file: &str) -> bool {
        self.lock().installed.contains_key(file)
    }

    pub fn missing(&self, files: &[String]) -> Vec<String> {
        let s = self.lock();
        files.iter().filter(|f| !s.installed.contains_key(*f)).cloned().collect()
    }

    fn outdated(&self, s: &State, file: &str) -> bool {
        s.installed.get(file).zip(self.files.get(file)).is_some_and(|(have, want)| *have != want.raw_sha256)
    }

    /// Queues what is not installed in its newest version. Asking again retries after an error.
    pub fn download(&self, files: &[String]) {
        let mut s = self.lock();
        if s.queue.is_empty() && s.active.is_none() {
            s.batch = (0, 0);
        }
        s.error = None;
        for f in files {
            s.cancelled.remove(f);
            let wanted = self.files.contains_key(f) && (!s.installed.contains_key(f) || self.outdated(&s, f));
            if wanted && s.active.as_ref() != Some(f) && !s.queue.contains(f) {
                let have = self.part(f).metadata().map(|m| m.len()).unwrap_or(0);
                s.got.insert(f.clone(), have);
                s.queue.push_back(f.clone());
            }
        }
        drop(s);
        self.wake.notify_all();
        self.report();
    }

    pub fn update_all(&self) {
        let v: Vec<String> = {
            let s = self.lock();
            s.installed.keys().filter(|f| self.outdated(&s, f)).cloned().collect()
        };
        self.download(&v);
    }

    pub fn set_paused(&self, on: bool) {
        self.lock().paused = on;
        self.wake.notify_all();
        self.report();
    }

    pub fn set_network(&self, metered: bool, unmetered_only: bool) {
        let mut s = self.lock();
        if (s.metered, s.unmetered_only) == (metered, unmetered_only) {
            return;
        }
        (s.metered, s.unmetered_only) = (metered, unmetered_only);
        drop(s);
        self.wake.notify_all();
        self.report();
    }

    pub fn cancel_downloads(&self) {
        let mut s = self.lock();
        let q: Vec<String> = s.queue.drain(..).collect();
        let act = s.active.clone();
        s.cancelled.extend(act);
        drop(s);
        for f in q {
            let _ = std::fs::remove_file(self.part(&f));
        }
        self.wake.notify_all();
        self.report();
    }

    pub fn status(&self) -> Status {
        let s = self.lock();
        let item = |f: &String| Item { file: f.clone(), done: s.got.get(f).copied().unwrap_or(0), size: self.files[f].size };
        let queue: Vec<Item> = s.active.iter().filter(|f| !s.cancelled.contains(*f)).chain(&s.queue).map(item).collect();
        Status {
            done_bytes: s.batch.0 + queue.iter().map(|i| i.done).sum::<u64>(),
            total_bytes: s.batch.1 + queue.iter().map(|i| i.size).sum::<u64>(),
            waiting_wifi: !queue.is_empty() && s.metered && s.unmetered_only,
            paused: s.paused,
            error: s.error.clone(),
            queue,
        }
    }

    fn report(&self) {
        (self.changed)(Change::Status(self.status()));
    }

    /// Bytes of installed models on disk.
    pub fn disk_usage(&self) -> u64 {
        std::fs::read_dir(&self.dir).map(|d| d.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum()).unwrap_or(0)
    }

    pub fn languages(&self) -> Vec<LanguageInfo> {
        let c = catalog::get();
        let s = self.lock();
        let shared = [catalog::VAD, catalog::LID, catalog::MT_CORE];
        c.languages
            .iter()
            .map(|l| {
                let own: Vec<String> = c.language_files(&l.code).into_iter().filter(|f| !shared.contains(&f.as_str())).collect();
                let size = |f: &String| self.files.get(f).map_or(0, |m| m.size);
                let have: Vec<&String> = own.iter().filter(|f| s.installed.contains_key(*f)).collect();
                let waiting = own.iter().any(|f| s.queue.contains(f) || s.active.as_ref() == Some(f));
                let state = if waiting {
                    "loading"
                } else if own.iter().any(|f| self.outdated(&s, f)) {
                    "update"
                } else if have.len() == own.len() {
                    "ready"
                } else if have.is_empty() {
                    "none"
                } else {
                    "partial"
                };
                let done = own.iter().map(|f| if s.installed.contains_key(f) { size(f) } else { s.got.get(f).copied().unwrap_or(0) }).sum();
                LanguageInfo { code: l.code.clone(), base: l.base.clone(), en: l.en.clone(), ru: l.ru.clone(), native: l.native.clone(), speech: l.asr.is_some(), size: own.iter().map(size).sum(), state, done }
            })
            .collect()
    }

    /// Removes a language, but not the parts another installed language still uses.
    pub fn remove_language(&self, code: &str) {
        let c = catalog::get();
        let Some(l) = c.lang(code) else { return };
        let mut files = vec![format!("{}.ttpack", l.base), format!("{}_in.ttpack", l.base), format!("{}_out.ttpack", l.base)];
        if let Some(asr) = c.lang(&l.base).and_then(|b| b.asr.clone()) {
            let used = c.languages.iter().any(|o| o.base != l.base && o.asr.as_ref() == Some(&asr) && self.has(&format!("{}.ttpack", o.base)));
            if !used {
                files.push(asr);
            }
        }
        self.remove(&files);
    }

    pub fn remove_all(&self) {
        self.cancel_downloads();
        self.remove(&self.files.keys().cloned().collect::<Vec<_>>());
    }

    fn remove(&self, files: &[String]) {
        let mut s = self.lock();
        for f in files {
            s.queue.retain(|q| q != f);
            if s.active.as_ref() == Some(f) {
                s.cancelled.insert(f.clone());
            }
            s.got.remove(f);
            s.installed.remove(f);
            for p in [self.path(f), self.part(f)] {
                if let Err(e) = std::fs::remove_file(&p) {
                    if e.kind() != std::io::ErrorKind::NotFound {
                        log::warn!("can't remove {}: {e}", p.display());
                    }
                }
            }
        }
        self.save(&s);
        drop(s);
        self.report();
    }

    /// Re-reads every installed file; damaged ones are removed and returned.
    pub fn verify(&self) -> Vec<String> {
        let list = self.lock().installed.clone();
        let bad: Vec<String> = list.into_iter().filter(|(f, sha)| hash_file(&self.path(f)).ok().as_ref() != Some(sha)).map(|(f, _)| f).collect();
        if !bad.is_empty() {
            log::warn!("damaged model files: {bad:?}");
            self.remove(&bad);
        }
        bad
    }

    pub fn quit(&self) {
        self.lock().quit = true;
        self.wake.notify_all();
    }

    fn save(&self, s: &State) {
        let tmp = self.dir.join("installed.tmp");
        let r = serde_json::to_vec_pretty(&s.installed).map_err(std::io::Error::from).and_then(|b| std::fs::write(&tmp, b)).and_then(|_| std::fs::rename(&tmp, self.dir.join("installed.json")));
        if let Err(e) = r {
            log::error!("model list not saved: {e}");
        }
    }

    /// The unfinished download; named by its content, so a part of an old version is never continued as a new one.
    fn part(&self, file: &str) -> PathBuf {
        self.dir.join(format!("{file}.{}.part", self.files.get(file).map_or("", |m| &m.sha256[..12])))
    }

    fn work(&self) {
        loop {
            let file = {
                let mut s = self.lock();
                loop {
                    if s.quit {
                        return;
                    }
                    if !s.blocked() {
                        if let Some(f) = s.queue.pop_front() {
                            s.active = Some(f.clone());
                            break f;
                        }
                    }
                    s = self.wake.wait(s).unwrap_or_else(|e| e.into_inner());
                }
            };
            let t = Instant::now();
            let r = self.fetch(&file);
            let mut s = self.lock();
            s.active = None;
            let cancelled = s.cancelled.remove(&file);
            match r {
                Ok(()) if !cancelled => {
                    let m = &self.files[&file];
                    s.installed.insert(file.clone(), m.raw_sha256.clone());
                    s.batch.0 += m.size;
                    s.batch.1 += m.size;
                    s.got.remove(&file);
                    self.save(&s);
                    drop(s);
                    log::info!("model {file} installed in {:.1} s", t.elapsed().as_secs_f32());
                    (self.changed)(Change::Installed(file));
                }
                _ if cancelled => {
                    drop(s);
                    let _ = std::fs::remove_file(self.part(&file));
                    let _ = std::fs::remove_file(self.path(&file));
                }
                Err(Fail::Stopped) => {
                    s.queue.push_front(file);
                    drop(s);
                }
                Err(e) => {
                    let (code, why) = match e {
                        Fail::Network(w) => ("network", w),
                        Fail::Disk(w) => ("disk", w),
                        Fail::Damaged(w) => ("damaged", w),
                        Fail::Stopped => unreachable!(),
                    };
                    log::error!("model {file}: {code}: {why}");
                    // stop here: the rest would fail the same way; the next request starts again
                    s.error = Some(code.into());
                    s.queue.clear();
                    drop(s);
                }
                Ok(()) => unreachable!(),
            }
            self.report();
        }
    }

    fn stop_now(&self, file: &str) -> bool {
        let s = self.lock();
        s.quit || s.blocked() || s.cancelled.contains(file)
    }

    fn fetch(&self, file: &str) -> Result<(), Fail> {
        let m = &self.files[file];
        let part = self.part(file);
        let mut tries = 0;
        loop {
            match self.fetch_once(file, m, &part) {
                Ok(()) => break,
                Err(Fail::Network(e)) if tries < RETRIES => {
                    tries += 1;
                    log::warn!("model {file}: {e}; attempt {tries}");
                    let until = Instant::now() + Duration::from_millis(500 << tries);
                    while Instant::now() < until {
                        if self.stop_now(file) {
                            return Err(Fail::Stopped);
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                Err(e) => return Err(e),
            }
        }
        let r = unpack(&part, &self.path(file), m);
        // a damaged part must not be continued
        let _ = std::fs::remove_file(&part);
        r
    }

    fn fetch_once(&self, file: &str, m: &ModelFile, part: &Path) -> Result<(), Fail> {
        let disk = |e: std::io::Error| Fail::Disk(e.to_string());
        let net = |e: String| Fail::Network(e);
        let mut have = part.metadata().map(|x| x.len()).unwrap_or(0);
        if have > m.size {
            std::fs::remove_file(part).map_err(disk)?;
            have = 0;
        }
        if have == m.size {
            return Ok(());
        }
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(15))).timeout_recv_response(Some(Duration::from_secs(30))).timeout_recv_body(Some(Duration::from_secs(1800))).build().into();
        let mut req = agent.get(&m.url);
        if have > 0 {
            req = req.header("Range", format!("bytes={have}-"));
        }
        let res = req.call().map_err(|e| net(e.to_string()))?;
        if have > 0 && res.status() != 206 {
            have = 0; // the server starts over
        }
        let mut out = OpenOptions::new().create(true).write(true).append(have > 0).truncate(have == 0).open(part).map_err(disk)?;
        let mut body = res.into_body().into_reader();
        let mut buf = vec![0u8; 64 * 1024];
        let mut shown = Instant::now();
        loop {
            if self.stop_now(file) {
                return Err(Fail::Stopped);
            }
            let n = body.read(&mut buf).map_err(|e| net(e.to_string()))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(disk)?;
            have += n as u64;
            if have > m.size {
                return Err(Fail::Damaged("longer than expected".into()));
            }
            self.lock().got.insert(file.into(), have);
            if shown.elapsed() > Duration::from_millis(200) {
                shown = Instant::now();
                self.report();
            }
        }
        if have < m.size {
            return Err(net(format!("connection closed at {have} of {}", m.size)));
        }
        Ok(())
    }
}

/// Unpacks a downloaded .gz (or takes a file that isn't packed), checking both it and the result, and puts the result in place only if they are right.
fn unpack(part: &Path, to: &Path, m: &ModelFile) -> Result<(), Fail> {
    let disk = |e: std::io::Error| Fail::Disk(e.to_string());
    if hash_file(part).map_err(disk)? != m.sha256 {
        return Err(Fail::Damaged("checksum of the download".into()));
    }
    let tmp = to.with_extension("new");
    let file = std::io::BufReader::new(File::open(part).map_err(disk)?);
    let mut gz: Box<dyn Read> = if m.sha256 == m.raw_sha256 { Box::new(file) } else { Box::new(flate2::read::GzDecoder::new(file)) };
    let mut out = File::create(&tmp).map_err(disk)?;
    let (mut h, mut n, mut buf) = (Sha256::new(), 0u64, vec![0u8; 256 * 1024]);
    loop {
        let k = gz.read(&mut buf).map_err(|e| Fail::Damaged(e.to_string()))?;
        if k == 0 {
            break;
        }
        n += k as u64;
        if n > m.raw_size {
            break;
        }
        h.update(&buf[..k]);
        out.write_all(&buf[..k]).map_err(disk)?;
    }
    out.sync_all().map_err(disk)?;
    drop(out);
    if n != m.raw_size || hex(&h.finalize()) != m.raw_sha256 {
        let _ = std::fs::remove_file(&tmp);
        return Err(Fail::Damaged("checksum of the model".into()));
    }
    std::fs::rename(&tmp, to).map_err(disk)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn hash_file(p: &Path) -> std::io::Result<String> {
    let (mut f, mut h, mut buf) = (File::open(p)?, Sha256::new(), vec![0u8; 256 * 1024]);
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(hex(&h.finalize()));
        }
        h.update(&buf[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    struct Rig {
        store: Arc<Store>,
        rx: mpsc::Receiver<Change>,
        raw: Vec<u8>,
        requests: Arc<Mutex<Vec<String>>>,
        _dir: tempfile::TempDir,
    }

    /// A small web server that gives at most `per_request` bytes of the file per connection, then hangs up.
    fn rig(per_request: usize, delay: Duration, damage: bool) -> Rig {
        let raw: Vec<u8> = (0..400_000u32).flat_map(|i| (i.wrapping_mul(2654435761) >> 7).to_le_bytes()).collect();
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(&raw).unwrap();
        let gz = enc.finish().unwrap();
        let sha = |b: &[u8]| hex(&Sha256::digest(b));
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let m = ModelFile { url: format!("http://{}/x.gz", l.local_addr().unwrap()), size: gz.len() as u64, sha256: sha(&gz), raw_size: raw.len() as u64, raw_sha256: sha(&raw) };
        let requests = Arc::new(Mutex::new(vec![]));
        let (log, served) = (requests.clone(), AtomicUsize::new(0));
        std::thread::spawn(move || {
            for c in l.incoming().map_while(Result::ok) {
                let mut from = 0;
                let mut r = BufReader::new(c.try_clone().unwrap());
                let mut line = String::new();
                while r.read_line(&mut line).unwrap_or(0) > 2 {
                    if let Some(x) = line.to_lowercase().strip_prefix("range: bytes=") {
                        from = x.trim().trim_end_matches('-').parse().unwrap();
                    }
                    line.clear();
                }
                log.lock().unwrap().push(format!("{from}"));
                let mut c = c;
                let mut body = gz[from..].to_vec();
                if damage && served.fetch_add(1, Ordering::SeqCst) == 0 {
                    body[1000] ^= 0xff;
                }
                let _ = write!(c, "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", if from > 0 { "206 Partial Content" } else { "200 OK" }, body.len());
                for ch in body[..body.len().min(per_request)].chunks(50_000) {
                    if c.write_all(ch).is_err() {
                        break;
                    }
                    std::thread::sleep(delay);
                }
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = mpsc::channel();
        let store = Store::new(dir.path().into(), BTreeMap::from([("x".to_string(), m)]), move |c| drop(tx.send(c)));
        Rig { store, rx, raw, requests, _dir: dir }
    }

    impl Rig {
        fn wait(&self, mut f: impl FnMut(&Change) -> bool) {
            let end = Instant::now() + Duration::from_secs(20);
            loop {
                let c = self.rx.recv_timeout(end.saturating_duration_since(Instant::now())).expect("no change in time");
                if f(&c) {
                    return;
                }
            }
        }
        fn installed(&self) {
            self.wait(|c| matches!(c, Change::Installed(_)));
            assert_eq!(std::fs::read(self.store.path("x")).unwrap(), self.raw);
            assert!(self.store.has("x"));
        }
    }

    #[test]
    fn continues_after_a_lost_connection() {
        let r = rig(900_000, Duration::ZERO, false);
        r.store.download(&["x".into()]);
        r.installed();
        let q = r.requests.lock().unwrap().clone();
        assert!(q.len() >= 2 && q[1] != "0", "{q:?}");
    }

    #[test]
    fn pause_resume_cancel() {
        let r = rig(usize::MAX, Duration::from_millis(30), false);
        r.store.download(&["x".into()]);
        r.wait(|c| matches!(c, Change::Status(s) if s.done_bytes > 200_000));
        r.store.set_paused(true);
        std::thread::sleep(Duration::from_millis(200));
        let a = r.store.status();
        std::thread::sleep(Duration::from_millis(200));
        assert!(a.paused && a.done_bytes < a.total_bytes);
        assert_eq!(a.done_bytes, r.store.status().done_bytes);
        r.store.set_paused(false);
        r.installed();
        assert_ne!(r.requests.lock().unwrap()[1], "0");
        r.store.remove(&["x".into()]);
        assert!(!r.store.has("x") && !r.store.path("x").exists());
        r.store.download(&["x".into()]);
        std::thread::sleep(Duration::from_millis(150));
        r.store.cancel_downloads();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(r.store.status().queue, vec![]);
        assert!(!r.store.part("x").exists() && !r.store.has("x"));
    }

    #[test]
    fn damaged_downloads_are_not_installed() {
        let r = rig(usize::MAX, Duration::ZERO, true);
        r.store.download(&["x".into()]);
        r.wait(|c| matches!(c, Change::Status(s) if s.error.as_deref() == Some("damaged")));
        assert!(!r.store.has("x"));
        r.store.download(&["x".into()]);
        r.installed();
        let p = r.store.path("x");
        let mut b = std::fs::read(&p).unwrap();
        b[5] ^= 1;
        std::fs::write(&p, b).unwrap();
        assert_eq!(r.store.verify(), ["x"]);
        assert!(!r.store.has("x"));
    }

    #[test]
    fn waits_for_wifi() {
        let r = rig(usize::MAX, Duration::ZERO, false);
        r.store.set_network(true, true);
        r.store.download(&["x".into()]);
        std::thread::sleep(Duration::from_millis(200));
        assert!(r.store.status().waiting_wifi && r.requests.lock().unwrap().is_empty());
        r.store.set_network(false, true);
        r.installed();
    }
}
