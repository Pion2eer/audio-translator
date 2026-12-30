//! Log files for finding bugs: `logs/app.log`, rolled over by size. They hold events and errors, never what was said.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const KEEP: usize = 5;

struct Out {
    dir: PathBuf,
    file: Option<File>,
    size: u64,
}

struct Logger(Mutex<Out>);

static LOGGER: OnceLock<Logger> = OnceLock::new();

/// The local time zone in minutes, for systems where only the shell can find it out (Android).
pub static UTC_OFFSET: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

fn stamp() -> String {
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| {
        let o = time::UtcOffset::from_whole_seconds(UTC_OFFSET.load(std::sync::atomic::Ordering::Relaxed) * 60).unwrap_or(time::UtcOffset::UTC);
        time::OffsetDateTime::now_utc().to_offset(o)
    });
    now.format(time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]:[second].[subsecond digits:3][offset_hour sign:mandatory]")).unwrap_or_default()
}

impl Out {
    fn open(&mut self) {
        let p = self.dir.join("app.log");
        self.size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        self.file = OpenOptions::new().create(true).append(true).open(p).ok();
    }

    fn roll(&mut self) {
        self.file = None;
        let name = |i: usize| self.dir.join(format!("app.{i}.log"));
        let _ = std::fs::remove_file(name(KEEP - 1));
        for i in (1..KEEP - 1).rev() {
            let _ = std::fs::rename(name(i), name(i + 1));
        }
        let _ = std::fs::rename(self.dir.join("app.log"), name(1));
        self.open();
    }

    fn write(&mut self, line: &str) {
        if self.size > MAX_BYTES {
            self.roll();
        }
        if let Some(f) = &mut self.file {
            if f.write_all(line.as_bytes()).is_ok() {
                self.size += line.len() as u64;
            }
        }
    }
}

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        // libraries: only what went wrong
        m.level() <= log::max_level() && (m.target().starts_with("translator") || m.level() <= log::Level::Warn)
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            let t = std::thread::current();
            let line = format!("{} {:5} [{}] {}: {}\n", stamp(), r.level(), t.name().unwrap_or("-"), r.target(), r.args());
            #[cfg(debug_assertions)]
            eprint!("{line}");
            self.0.lock().unwrap_or_else(|e| e.into_inner()).write(&line);
        }
    }
    fn flush(&self) {}
}

/// Starts logging into `dir`; later calls do nothing. Crashes of any thread are written down too.
pub fn init(dir: &Path, app: &str) {
    let _ = std::fs::create_dir_all(dir);
    let mut out = Out { dir: dir.into(), file: None, size: 0 };
    out.open();
    if LOGGER.set(Logger(Mutex::new(out))).is_err() {
        return;
    }
    let _ = log::set_logger(LOGGER.get().expect("logger"));
    set_verbose(false);
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        log::error!(target: "translator", "crash: {p}\n{}", std::backtrace::Backtrace::force_capture());
        before(p);
    }));
    log::info!(target: "translator", "=== {app} started on {} {}, {} CPU threads", std::env::consts::OS, std::env::consts::ARCH, std::thread::available_parallelism().map_or(0, |n| n.get()));
}

pub fn set_verbose(on: bool) {
    log::set_max_level(if on { log::LevelFilter::Debug } else { log::LevelFilter::Info });
}

/// All log files as one text, oldest first, for sending with a bug report.
pub fn collect(dir: &Path) -> String {
    let mut s = String::new();
    for i in (0..KEEP).rev() {
        let p = if i == 0 { dir.join("app.log") } else { dir.join(format!("app.{i}.log")) };
        if let Ok(b) = std::fs::read(p) {
            s.push_str(&String::from_utf8_lossy(&b));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolls_over_and_keeps_a_few() {
        let d = tempfile::tempdir().unwrap();
        let mut o = Out { dir: d.path().into(), file: None, size: 0 };
        o.open();
        let line = "x".repeat(1024 * 1024);
        for _ in 0..30 {
            o.write(&line);
        }
        drop(o);
        let n = std::fs::read_dir(d.path()).unwrap().count();
        assert_eq!(n, KEEP);
        assert!(collect(d.path()).len() > MAX_BYTES as usize);
    }
}
