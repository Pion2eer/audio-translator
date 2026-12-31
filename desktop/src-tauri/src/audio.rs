//! Sound from the microphone or from what the computer plays (WASAPI loopback). Windows converts it to the 16 kHz
//! mono the recognizer takes. The thread follows device changes and opens the device again after any failure.

use serde::Serialize;
use serde_json::json;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use translator_core::app::App;
use translator_core::settings::Settings;
use wasapi::{AudioCaptureClient, AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

const RATE: usize = 16_000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Device {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Devices {
    pub mics: Vec<Device>,
    pub outputs: Vec<Device>,
}

/// Where the sound comes from right now.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Source {
    pub capturing: bool,
    /// "system" or "mic"
    pub kind: String,
    pub device: String,
    /// The microphone stands in for system sound that can't be captured.
    pub fallback: bool,
    /// Why nothing is captured: "no_device", "denied", "busy" or "failed".
    pub problem: Option<String>,
}

pub type Emit = Arc<dyn Fn(serde_json::Value) + Send + Sync>;

pub struct Capture {
    pub source: Mutex<Source>,
    pub devices: Mutex<Devices>,
    /// The app's own voice is left out of the captured sound by Windows itself.
    pub excludes_self: AtomicBool,
    /// The speakers are off in Windows; what plays is captured all the same.
    pub muted: AtomicBool,
    /// The device this app turned off, to turn it on again.
    silenced: Mutex<Option<String>>,
    emit: Emit,
}

fn list(e: &DeviceEnumerator, d: Direction) -> Vec<Device> {
    let Ok(c) = e.get_device_collection(d) else { return vec![] };
    let n = c.get_nbr_devices().unwrap_or(0);
    (0..n).filter_map(|i| c.get_device_at_index(i).ok()).filter_map(|d| Some(Device { id: d.get_id().ok()?, name: d.get_friendlyname().ok()? })).collect()
}

/// What to open, taken from the settings.
#[derive(Clone, PartialEq, Debug)]
struct Want {
    mic: bool,
    device: String,
    exclude_self: bool,
}

struct Open {
    client: AudioClient,
    capture: AudioCaptureClient,
    /// The endpoint's id; empty for process loopback, which isn't tied to one.
    id: String,
    name: String,
    /// The chosen device was missing and the default one is used.
    default: bool,
}

fn open(e: &DeviceEnumerator, w: &Want) -> Result<Open, wasapi::WasapiError> {
    let format = WaveFormat::new(32, 32, SampleType::Float, RATE, 1, None);
    let mode = StreamMode::PollingShared { autoconvert: true, buffer_duration_hns: 2_000_000 };
    let dir = if w.mic { Direction::Capture } else { Direction::Render };
    if w.exclude_self && !w.mic {
        let mut client = AudioClient::new_application_loopback_client(std::process::id(), false).join()?;
        client.initialize_client(&format, Direction::Capture, mode, None)?;
        let capture = client.get_audiocaptureclient()?;
        client.start_stream()?;
        return Ok(Open { client, capture, id: String::new(), name: String::new(), default: true });
    }
    let chosen = (!w.device.is_empty()).then(|| e.get_device(&w.device).ok().filter(|d| matches!(d.get_state(), Ok(wasapi::DeviceState::Active)))).flatten();
    let default = chosen.is_none();
    let dev = match chosen {
        Some(d) => d,
        None => e.get_default_device(dir)?,
    };
    let mut client = dev.get_iaudioclient()?;
    client.initialize_client(&format, Direction::Capture, mode, None)?;
    let capture = client.get_audiocaptureclient()?;
    client.start_stream()?;
    Ok(Open { client, capture, id: dev.get_id()?, name: dev.get_friendlyname().unwrap_or_default(), default })
}

fn problem(e: &wasapi::WasapiError) -> &'static str {
    let s = format!("{e:?} {e}").to_lowercase();
    if s.contains("80070490") || s.contains("not found") {
        "no_device"
    } else if s.contains("80070005") || s.contains("denied") {
        "denied"
    } else if s.contains("8889000a") || s.contains("in use") {
        "busy"
    } else {
        "failed"
    }
}

impl Capture {
    pub fn start(app: Arc<App>, emit: Emit) -> Arc<Capture> {
        let c = Arc::new(Capture { source: Mutex::default(), devices: Mutex::default(), excludes_self: AtomicBool::new(false), muted: AtomicBool::new(false), silenced: Mutex::default(), emit });
        let me = c.clone();
        std::thread::Builder::new()
            .name("capture".into())
            .spawn(move || loop {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.run(&app)));
                log::error!(target: "translator::audio", "capture ended ({}), starting it again", if r.is_err() { "crash" } else { "error" });
                std::thread::sleep(Duration::from_secs(2));
            })
            .expect("thread");
        c
    }

    fn set_source(&self, s: Source) {
        let mut cur = self.source.lock().unwrap();
        if *cur != s {
            log::info!(target: "translator::audio", "source: {s:?}");
            *cur = s.clone();
            drop(cur);
            (self.emit)(json!({"type": "source", "source": s}));
        }
    }

    /// Turns the sound of the output device off or on. The subtitles go on: capture takes the sound before that switch.
    pub fn mute(&self, device: &str, on: bool) -> Result<(), String> {
        let (volume, id) = endpoint(device).map_err(|e| e.message())?;
        unsafe { volume.SetMute(on, std::ptr::null()) }.map_err(|e| e.message())?;
        log::info!(target: "translator::audio", "output {}", if on { "muted" } else { "unmuted" });
        *self.silenced.lock().unwrap() = on.then_some(id);
        self.set_muted(on);
        Ok(())
    }

    /// Gives back the sound this app turned off; a mute the person made in Windows stays.
    pub fn unmute_own(&self) {
        let id = self.silenced.lock().unwrap().clone();
        if let Some(id) = id {
            if let Err(e) = self.mute(&id, false) {
                log::warn!(target: "translator::audio", "can't turn the sound on again: {e}");
            }
        }
    }

    fn set_muted(&self, on: bool) {
        if self.muted.swap(on, Ordering::Relaxed) != on {
            (self.emit)(json!({"type": "muted", "on": on}));
        }
    }

    /// Writes down what the person says into the microphone until `App::dictation` ends.
    pub fn dictate(&self, app: &Arc<App>) {
        if app.dictation.on() {
            return;
        }
        let shared = { let s = self.source.lock().unwrap(); s.capturing && s.kind == "mic" };
        if !app.dictate(shared) || shared {
            return;
        }
        let (app, emit) = (app.clone(), self.emit.clone());
        std::thread::spawn(move || {
            if let Err(e) = microphone(&app) {
                log::error!(target: "translator::audio", "dictation: no microphone: {e}");
                emit(json!({"type": "dictation", "state": "no_mic"}));
                app.dictation.end();
            }
        });
    }

    fn want(&self, s: &Settings, fallback: bool, no_exclude: bool) -> Want {
        let mic = s.audio.source == "mic" || fallback;
        Want { mic, device: if mic { s.audio.mic_device.clone() } else { s.audio.output_device.clone() }, exclude_self: (s.speak || self.muted.load(Ordering::Relaxed)) && !mic && !no_exclude }
    }

    fn run(&self, app: &App) {
        crate::audio::init_com();
        let Ok(e) = DeviceEnumerator::new() else { return };
        let mut opened: Option<(Want, Open)> = None;
        let mut next_look = Instant::now();
        let mut retry_at = Instant::now();
        let (mut failures, mut fallback, mut no_exclude) = (0u32, false, false);
        let mut chosen_source = String::new();
        // system sound comes only while something plays; the recognizer needs the silence too
        let mut clock = Instant::now();
        let mut given = 0usize;
        let mut bytes: VecDeque<u8> = VecDeque::new();
        loop {
            if Instant::now() >= next_look {
                next_look = Instant::now() + Duration::from_millis(1500);
                let now = Devices { mics: list(&e, Direction::Capture), outputs: list(&e, Direction::Render) };
                let mut old = self.devices.lock().unwrap();
                if *old != now {
                    log::info!(target: "translator::audio", "devices: {} microphones, {} outputs", now.mics.len(), now.outputs.len());
                    *old = now.clone();
                    drop(old);
                    (self.emit)(json!({"type": "devices", "devices": now}));
                    // something was plugged in: worth trying what failed before
                    fallback = false;
                    failures = 0;
                    retry_at = Instant::now();
                } else {
                    drop(old);
                }
                // the sound may also be turned off or on in Windows itself
                if let Ok(m) = endpoint(&app.settings().audio.output_device).and_then(|(v, _)| unsafe { v.GetMute() }) {
                    if !m.as_bool() {
                        // turned on again in Windows: nothing of ours to undo
                        *self.silenced.lock().unwrap() = None;
                    }
                    self.set_muted(m.as_bool());
                }
                // follow the system's default device; go back to the chosen one when it returns
                if let Some((w, o)) = &opened {
                    let default_id = || e.get_default_device(if w.mic { Direction::Capture } else { Direction::Render }).ok().and_then(|d| d.get_id().ok());
                    let back = !w.device.is_empty() && e.get_device(&w.device).is_ok_and(|d| matches!(d.get_state(), Ok(wasapi::DeviceState::Active)));
                    if !o.id.is_empty() && o.default && (back || default_id().is_some_and(|d| d != o.id)) {
                        log::info!(target: "translator::audio", "device changed");
                        opened = None;
                    }
                }
            }
            let s = app.settings();
            if s.audio.source != chosen_source {
                chosen_source = s.audio.source.clone();
                fallback = false;
                failures = 0;
                retry_at = Instant::now();
            }
            let active = app.running() && !app.paused();
            if !active {
                if opened.take().is_some() {
                    bytes.clear();
                }
                self.set_source(Source { capturing: false, kind: s.audio.source.clone(), ..Source::default() });
                std::thread::sleep(Duration::from_millis(60));
                continue;
            }
            let w = self.want(&s, fallback, no_exclude);
            if opened.as_ref().is_none_or(|(have, _)| *have != w) {
                if Instant::now() < retry_at {
                    std::thread::sleep(Duration::from_millis(60));
                    continue;
                }
                let had = opened.take().is_some();
                bytes.clear();
                match open(&e, &w) {
                    Ok(o) => {
                        self.excludes_self.store(w.exclude_self, Ordering::Relaxed);
                        self.set_source(Source { capturing: true, kind: if w.mic { "mic" } else { "system" }.into(), device: o.name.clone(), fallback, problem: None });
                        opened = Some((w, o));
                        failures = 0;
                        (clock, given) = (Instant::now(), 0);
                        if had {
                            app.source_changed();
                        }
                    }
                    Err(err) if w.exclude_self => {
                        log::warn!(target: "translator::audio", "can't leave out the app's own voice: {err}");
                        no_exclude = true;
                    }
                    Err(err) => {
                        failures += 1;
                        let why = problem(&err);
                        if failures == 1 || failures % 20 == 0 {
                            log::error!(target: "translator::audio", "can't open {w:?}: {err} (attempt {failures})");
                        }
                        if !w.mic && s.audio.fallback_to_mic && failures >= 3 {
                            log::warn!(target: "translator::audio", "system sound not available: using the microphone");
                            fallback = true;
                            failures = 0;
                        } else if failures >= 2 {
                            self.set_source(Source { capturing: false, kind: if w.mic { "mic" } else { "system" }.into(), problem: Some(why.into()), ..Source::default() });
                        }
                        retry_at = Instant::now() + Duration::from_millis(700 * failures.min(8) as u64);
                    }
                }
                continue;
            }
            let (w, o) = opened.as_ref().expect("opened");
            // Process loopback keeps only a few 10 ms packets whatever buffer is asked for, and drops the rest silently.
            let (reads, pause) = if w.exclude_self { (6, 5) } else { (1, 30) };
            let mut got = Ok(());
            for _ in 0..reads {
                std::thread::sleep(Duration::from_millis(pause));
                got = got.and_then(|_| read(&o.capture, &mut bytes));
            }
            if let Err(err) = got {
                log::warn!(target: "translator::audio", "capture stopped: {err}");
                let _ = o.client.stop_stream();
                opened = None;
                next_look = Instant::now();
                continue;
            }
            let raw: Vec<u8> = bytes.drain(..bytes.len() / 4 * 4).collect();
            let mut pcm: Vec<f32> = raw.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
            given += pcm.len();
            let due = (clock.elapsed().as_secs_f64() * RATE as f64) as usize;
            // more than 150 ms behind the clock: nothing is playing
            if due > given + RATE * 15 / 100 {
                let gap = due - given - RATE / 20;
                pcm.resize(pcm.len() + gap, 0.0);
                given += gap;
            } else if given > due + RATE {
                (clock, given) = (Instant::now(), 0);
            }
            if !pcm.is_empty() {
                app.push(pcm);
            }
        }
    }
}

fn microphone(app: &App) -> Result<(), wasapi::WasapiError> {
    init_com();
    let o = open(&DeviceEnumerator::new()?, &Want { mic: true, device: app.settings().audio.mic_device, exclude_self: false })?;
    let mut bytes = VecDeque::new();
    while app.dictation.on() {
        std::thread::sleep(Duration::from_millis(15));
        read(&o.capture, &mut bytes)?;
        let raw: Vec<u8> = bytes.drain(..bytes.len() / 4 * 4).collect();
        if !raw.is_empty() {
            app.dictation.push(raw.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect());
        }
    }
    let _ = o.client.stop_stream();
    Ok(())
}

/// The volume control and the id of an output device: the given one or, when it is empty or gone, the default one.
fn endpoint(id: &str) -> windows::core::Result<(windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume, String)> {
    use windows::core::HSTRING;
    use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE};
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
    init_com();
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let chosen = if id.is_empty() { None } else { e.GetDevice(&HSTRING::from(id)).ok().filter(|d| d.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE)) };
        let d = match chosen {
            Some(d) => d,
            None => e.GetDefaultAudioEndpoint(eRender, eConsole)?,
        };
        let p = d.GetId()?;
        let id = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        Ok((d.Activate(CLSCTX_ALL, None)?, id))
    }
}

fn read(c: &AudioCaptureClient, out: &mut VecDeque<u8>) -> Result<(), wasapi::WasapiError> {
    while c.get_next_packet_size()?.unwrap_or(0) > 0 {
        let before = out.len();
        let info = c.read_from_device_to_deque(out)?;
        if info.flags.silent {
            out.range_mut(before..).for_each(|b| *b = 0);
        }
    }
    Ok(())
}

/// Every thread that talks to Windows' sound and voices needs this once.
pub fn init_com() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}
